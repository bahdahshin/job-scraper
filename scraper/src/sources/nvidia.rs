//! jobs.nvidia.com, NVIDIA's careers site, run on Eightfold. Its public search
//! API lists jobs 10 at a time; a second call per job returns the description,
//! which holds the pay ranges. (The Workday board behind it sits behind a
//! Cloudflare bot challenge; robots.txt allows /api/pcsx.)

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use futures::{stream, StreamExt};
use regex::Regex;
use serde::Deserialize;
use sqlx::PgPool;
use std::{sync::LazyLock, time::Duration};

const API: &str = "https://jobs.nvidia.com/api/pcsx";
const SITE: &str = "https://jobs.nvidia.com/careers/job/";
const COMPANY: &str = "nvidia";
const PAGE_SIZE: usize = 10;
/// The API answers 403 for a while after a few hundred quick requests, so this
/// source goes one request at a time, at least a second apart (~30 min in all).
const MIN_DELAY: Duration = Duration::from_secs(1);
/// When it still blocks us (403/429), wait this long and try again, this many times.
const BLOCKED_WAIT: Duration = Duration::from_secs(180);
const BLOCKED_TRIES: u32 = 10;

/// "187,500 USD – 364,000 USD" (one per level; a posting may list several).
static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([\d,]+(?:\.\d+)?)\s*([A-Z]{3})\s*(?:-|–|—|to)\s*([\d,]+(?:\.\d+)?)\s*[A-Z]{3}").unwrap()
});

/// "for more than 30 years", "for over 25 years": the company's age, in its intro.
static COMPANY_AGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)for (?:more than|over|nearly|almost) \d+ years").unwrap());

/// Where the role description ends and the pay and company boilerplate begin.
const SUMMARY_ENDS: &[&str] = &[
    "Your base salary will be determined",
    "Your cash compensation will be determined",
    "The base salary range",
    "NVIDIA is widely considered",
    "Widely considered to be one of",
    "#LI-",
    "NVIDIA is considered one of",
    "We are an equal opportunity employer",
    "NVIDIA is committed to fostering",
];

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    positions: Vec<Position>,
    #[serde(default)]
    count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    id: u64,
    display_job_id: Option<String>,
    name: String,
    #[serde(default)]
    locations: Vec<String>,
    /// "Santa Clara, CA, US", "NC,US" or "US": the ISO country code is last.
    #[serde(default)]
    standardized_locations: Vec<String>,
    /// Unix seconds.
    posted_ts: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    #[serde(default)]
    job_description: String,
    public_url: Option<String>,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    let client = http::client()?;
    let limit = (cfg.max_pages > 0).then(|| cfg.max_pages as usize * 20);
    let delay = cfg.delay.max(MIN_DELAY);

    let mut saved = 0usize;
    let mut start = 0usize;
    loop {
        let url = format!("{API}/search?domain=nvidia.com&query=&location=&start={start}&num={PAGE_SIZE}");
        let body = fetch_patiently(&client, &url).await.with_context(|| format!("search page at {start}"))?;
        let page = serde_json::from_str::<Envelope<Search>>(&body).context("parsing search page")?.data;
        if start == 0 {
            println!("nvidia: {} jobs on the board; keeping countries {:?}", page.count, cfg.countries);
        }
        if page.positions.is_empty() {
            break;
        }
        start += page.positions.len();

        let wanted = page.positions.into_iter().filter(|p| in_countries(p, &cfg.countries));
        let jobs: Vec<Result<Job>> = stream::iter(wanted)
            .map(|p| {
                let client = &client;
                async move {
                    tokio::time::sleep(delay).await;
                    let url = format!("{API}/position_details?position_id={}&domain=nvidia.com&hl=en", p.id);
                    let body = fetch_patiently(client, &url).await.with_context(|| format!("job {}", p.id))?;
                    let details = serde_json::from_str::<Envelope<Details>>(&body)
                        .with_context(|| format!("parsing job {}", p.id))?
                        .data;
                    Ok(to_job(&p, &details))
                }
            })
            .buffered(1)
            .collect()
            .await;

        for job in jobs {
            match job {
                Ok(job) => {
                    db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
                    saved += 1;
                }
                Err(e) => eprintln!("nvidia: skipped: {e:#}"),
            }
        }
        if start % 200 == 0 {
            println!("nvidia: checked {start}/{}, saved {saved}", page.count);
        }
        if start >= page.count || limit.is_some_and(|l| start >= l) {
            break;
        }
        tokio::time::sleep(delay).await;
    }
    Ok(saved)
}

/// `http::fetch`, but riding out the site's rate limit instead of giving up.
async fn fetch_patiently(client: &reqwest::Client, url: &str) -> Result<String> {
    let mut tries = 1;
    loop {
        match http::fetch(client, url).await {
            Ok(body) => return Ok(body),
            Err(e) if tries < BLOCKED_TRIES && (e.to_string().contains("403") || e.to_string().contains("429")) => {
                eprintln!("nvidia: rate-limited ({e}); waiting {}s", BLOCKED_WAIT.as_secs());
                tokio::time::sleep(BLOCKED_WAIT).await;
                tries += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

fn in_countries(p: &Position, countries: &[String]) -> bool {
    countries.is_empty()
        || p.standardized_locations.iter().any(|loc| {
            let code = loc.rsplit(',').next().unwrap_or(loc).trim();
            countries.iter().any(|c| c.eq_ignore_ascii_case(code))
        })
}

fn to_job(p: &Position, d: &Details) -> Job {
    let html = &d.job_description;
    let end = SUMMARY_ENDS.iter().filter_map(|m| html.find(m)).min().unwrap_or(html.len());
    let summary = text(&html[..end]);

    Job {
        company: COMPANY.into(),
        external_id: p.display_job_id.clone().unwrap_or_else(|| p.id.to_string()),
        title: p.name.trim().to_string(),
        years_experience: extract::years_of_experience(&requirements(&summary)),
        summary: (!summary.is_empty()).then_some(summary),
        compensation: pay(&text(html)),
        location: (!p.locations.is_empty()).then(|| p.locations.join("; ")),
        url: Some(d.public_url.clone().unwrap_or_else(|| format!("{SITE}{}", p.id))),
        posted_at: p.posted_ts.map(rfc3339),
    }
}

/// The "What we need to see" list, so the company intro ("for more than 25
/// years") isn't read as an experience requirement; the whole summary if
/// there's no such heading.
fn requirements(summary: &str) -> String {
    // ASCII lowercasing keeps byte offsets, so indexes carry over to `summary`.
    let lower = summary.to_ascii_lowercase();
    let section = match lower.find("what we need to see") {
        Some(start) => {
            let end = lower[start..].find("ways to stand out").map_or(summary.len(), |e| start + e);
            &summary[start..end]
        }
        None => summary,
    };
    // The intro sometimes sits inside the section too.
    COMPANY_AGE_RE.replace_all(section, "").into_owned()
}

/// HTML to plain text, one paragraph or list item per line.
fn text(html: &str) -> String {
    let html = ["<p", "<div", "<li", "<ul"]
        .iter()
        .fold(html.to_string(), |h, tag| h.replace(tag, &format!("\n{tag}")));
    // Non-breaking spaces (raw or &nbsp;) would hide headings from `requirements`.
    let plain = extract::decode_entities(&extract::strip_html(&html)).replace('\u{a0}', " ");
    plain.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// The lowest and highest figures across every level the posting lists.
fn pay(text: &str) -> extract::Compensation {
    let num = |s: &str| s.replace(',', "").parse::<f64>().ok();
    let ranges: Vec<_> = RANGE_RE.captures_iter(text).collect();
    let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
        return extract::Compensation::default();
    };
    let min = ranges.iter().filter_map(|c| num(&c[1])).reduce(f64::min);
    let max = ranges.iter().filter_map(|c| num(&c[3])).reduce(f64::max);

    // Keep the line the figures are on, e.g. "... USD for Level 4; and ... for Level 5."
    let from = text[..first.get(0).unwrap().start()].rfind('\n').map_or(0, |i| i + 1);
    let to = text[last.get(0).unwrap().end()..].find('\n').map_or(text.len(), |i| last.get(0).unwrap().end() + i);
    let mut line = text[from..to].trim().to_string();
    // The dashboard leaves out hourly pay by looking for "/hr".
    let lower = line.to_lowercase();
    if lower.contains("per hour") || lower.contains("hourly") {
        line.push_str(" (/hr)");
    }
    extract::Compensation { min, max, currency: Some(first[2].to_string()), text: Some(line) }
}

/// Unix seconds to "YYYY-MM-DDTHH:MM:SSZ" (days-to-civil, Howard Hinnant's method).
fn rfc3339(ts: i64) -> String {
    let (days, secs) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(locs: &[&str]) -> Position {
        Position {
            id: 893397232031,
            display_job_id: Some("JR2023962".into()),
            name: " Senior Infrastructure Engineer ".into(),
            locations: vec!["US, TX, Austin".into()],
            standardized_locations: locs.iter().map(|s| s.to_string()).collect(),
            posted_ts: Some(1_796_860_800),
        }
    }

    const DESCRIPTION: &str = "<p>NVIDIA has led accelerated computing for over 30 years. \
        We are looking for an engineer.</p><p><b>What we need to see:</b></p>\
        <ul><li>8+ years of experience</li></ul><p>Ways to stand out from the crowd:</p>\
        <ul><li>10 years of CUDA</li></ul><p>#LI-Hybrid</p><p>Widely considered to be one of the most \
        desirable employers. Founded over 30 years ago.</p>Your base salary will be determined by location. \
        The expected base salary ranges for this position are:<br>187,500 USD &ndash; 364,000 USD for \
        Level 4; and 232,500 USD – 442,000 USD for Level 5.<p>You will also be eligible for equity.</p>";

    #[test]
    fn reads_pay_across_levels_years_and_summary() {
        let d = Details { job_description: DESCRIPTION.into(), public_url: None };
        let job = to_job(&position(&["Austin, TX, US"]), &d);
        assert_eq!((job.compensation.min, job.compensation.max), (Some(187_500.0), Some(442_000.0)));
        assert_eq!(job.compensation.currency.as_deref(), Some("USD"));
        assert!(job.compensation.text.unwrap().ends_with("for Level 5."));
        assert_eq!(
            job.summary.as_deref(),
            Some(
                "NVIDIA has led accelerated computing for over 30 years. We are looking for an engineer.\n\
                 What we need to see:\n8+ years of experience\nWays to stand out from the crowd:\n10 years of CUDA"
            )
        );
        // Only "What we need to see" counts: not the intro's 30 or the extras' 10.
        assert_eq!(job.years_experience, Some(8));
        assert_eq!(job.external_id, "JR2023962");
        assert_eq!(job.title, "Senior Infrastructure Engineer");
        assert_eq!(job.url.as_deref(), Some("https://jobs.nvidia.com/careers/job/893397232031"));
        assert_eq!(job.posted_at.as_deref(), Some("2026-12-10T00:00:00Z"));
    }

    #[test]
    fn heading_case_varies_and_the_intro_age_never_counts() {
        let years = |s: &str| extract::years_of_experience(&requirements(s));
        assert_eq!(years("Intro, 9 years.\nWhat We Need To See:\n6+ years\nWays To Stand Out:\n12 years"), Some(6));
        let no_heading = "NVIDIA has been transforming computing for more than 25 years.\nYou need 4+ years of Go.";
        assert_eq!(years(no_heading), Some(4));
        assert_eq!(text("<p>What We Need\u{a0}to See:</p><p>8+ years</p>"), "What We Need to See:\n8+ years");
        let inside = "What We Need to See:\n8+ years in science.\nNVIDIA has been at the forefront for over 25 years.";
        assert_eq!(years(inside), Some(8));
    }

    #[test]
    fn marks_hourly_pay() {
        let c = pay("The hourly pay range is 30.00 USD - 70.00 USD per hour.");
        assert_eq!((c.min, c.max), (Some(30.0), Some(70.0)));
        assert!(c.text.unwrap().contains("/hr"));
    }

    #[test]
    fn keeps_only_listed_countries() {
        let us = ["US".to_string()];
        assert!(in_countries(&position(&["NC,US"]), &us));
        assert!(in_countries(&position(&["Taipei City,TW", "US"]), &us));
        assert!(!in_countries(&position(&["Hsinchu, Hsinchu City, TW"]), &us));
        assert!(in_countries(&position(&["Hsinchu, Hsinchu City, TW"]), &[]));
    }
}
