//! apply.careers.microsoft.com, Microsoft's careers site, run on Eightfold like
//! NVIDIA's. Its search API answers 429 to scripts, so the job ids come from
//! the site's sitemap instead, then one `position_details` call per job (robots.txt
//! allows /careers and /api/pcsx). Those calls answer 403/429 to a few parallel
//! requests, so this source goes one at a time, a second apart (~40 min).

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use futures::{stream, StreamExt};
use regex::Regex;
use serde::Deserialize;
use sqlx::PgPool;
use std::{sync::LazyLock, time::Duration};

const SITEMAP: &str = "https://apply.careers.microsoft.com/careers/sitemap.xml?domain=microsoft.com";
const API: &str = "https://apply.careers.microsoft.com/api/pcsx/position_details";
const SITE: &str = "https://apply.careers.microsoft.com/careers/job/";
const COMPANY: &str = "microsoft";
const MIN_DELAY: Duration = Duration::from_secs(1);

static JOB_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/careers/job/(\d+)").unwrap());

/// Headings that open the required-experience list, most specific first.
const REQUIRED: &[&str] = &["required/minimum qualifications", "required qualifications", "minimum qualifications"];
/// Headings that close it.
const REQUIRED_ENDS: &[&str] = &["other requirements", "preferred qualifications", "additional or preferred"];

#[derive(Deserialize)]
struct Envelope {
    data: Details,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    id: u64,
    display_job_id: Option<String>,
    name: String,
    #[serde(default)]
    locations: Vec<String>,
    /// "Redmond, WA, US": the ISO country code is last.
    #[serde(default)]
    standardized_locations: Vec<String>,
    /// Unix seconds.
    posted_ts: Option<i64>,
    #[serde(default)]
    job_description: String,
    public_url: Option<String>,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    let client = http::client()?;
    let sitemap = http::fetch(&client, SITEMAP).await.context("fetching the sitemap")?;
    let mut ids: Vec<String> = JOB_ID_RE.captures_iter(&sitemap).map(|c| c[1].to_string()).collect();
    ids.dedup();
    if cfg.max_pages > 0 {
        ids.truncate(cfg.max_pages as usize * 20);
    }
    println!("microsoft: {} jobs in the sitemap; keeping countries {:?}", ids.len(), cfg.countries);
    let delay = cfg.delay.max(MIN_DELAY);

    let mut jobs = stream::iter(&ids)
        .map(|id| {
            let client = &client;
            async move {
                tokio::time::sleep(delay).await;
                let url = format!("{API}?position_id={id}&domain=microsoft.com&hl=en");
                let body = http::fetch_patiently(client, &url, COMPANY).await.with_context(|| format!("job {id}"))?;
                // Empty: the job was taken down after the sitemap was built.
                if body.is_empty() {
                    return Ok(None);
                }
                let details = serde_json::from_str::<Envelope>(&body).with_context(|| format!("parsing job {id}"))?.data;
                Ok::<_, anyhow::Error>(Some(details))
            }
        })
        .buffered(1);

    let (mut checked, mut saved) = (0usize, 0usize);
    while let Some(details) = jobs.next().await {
        checked += 1;
        match details {
            Ok(Some(d)) if in_countries(&d.standardized_locations, &cfg.countries) => {
                let job = to_job(d);
                db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
                saved += 1;
            }
            Ok(_) => {}
            Err(e) => eprintln!("microsoft: skipped: {e:#}"),
        }
        if checked % 200 == 0 {
            println!("microsoft: checked {checked}/{}, saved {saved}", ids.len());
        }
    }
    Ok(saved)
}

fn in_countries(standardized: &[String], countries: &[String]) -> bool {
    countries.is_empty()
        || standardized.iter().any(|loc| {
            let code = loc.rsplit(',').next().unwrap_or(loc).trim();
            countries.iter().any(|c| c.eq_ignore_ascii_case(code))
        })
}

fn to_job(d: Details) -> Job {
    let text = extract::html_lines(&d.job_description);
    // Everything before the pay line; the rest is pay and legal boilerplate.
    let summary = match text.lines().position(|l| l.to_lowercase().contains("base pay range")) {
        Some(n) => text.lines().take(n).collect::<Vec<_>>().join("\n"),
        None => text.clone(),
    };

    Job {
        company: COMPANY.into(),
        external_id: d.display_job_id.unwrap_or_else(|| d.id.to_string()),
        title: d.name.trim().to_string(),
        years_experience: extract::years_of_experience(required(&summary)),
        summary: (!summary.is_empty()).then_some(summary),
        compensation: pay(&text),
        location: (!d.locations.is_empty()).then(|| d.locations.join("; ")),
        url: Some(d.public_url.unwrap_or_else(|| format!("{SITE}{}", d.id))),
        posted_at: d.posted_ts.map(extract::rfc3339),
    }
}

/// The minimum qualifications, so preferred ones don't count. They give years
/// per degree ("Bachelor's AND 4+ years OR Master's AND 3+ years"); the highest
/// is what a bachelor's degree needs. The whole text if there's no such heading.
fn required(text: &str) -> &str {
    // ASCII lowercasing keeps byte offsets, so indexes carry over to `text`.
    let lower = text.to_ascii_lowercase();
    let Some(start) = REQUIRED.iter().find_map(|h| lower.find(h)) else {
        return text;
    };
    let end = REQUIRED_ENDS.iter().filter_map(|h| lower[start..].find(h)).min().map_or(text.len(), |e| start + e);
    &text[start..end]
}

/// "The typical base pay range for this role across the U.S. is USD $119,800 -
/// $234,700 per year." A second range for the Bay Area and New York follows; the
/// first, nationwide one is kept.
fn pay(text: &str) -> extract::Compensation {
    // Only the pay line, so a figure elsewhere ("a $20 billion business") isn't read as pay.
    let Some(line) = text.lines().find(|l| l.to_lowercase().contains("base pay range")) else {
        return extract::Compensation::default();
    };
    let mut c = extract::compensation(line);
    // The shared sentence finder would stop at the period in "U.S.".
    if c.min.is_some() {
        c.text = Some(line.to_string());
    }
    // The dashboard leaves out hourly and monthly (intern) pay by these markers.
    if let Some(t) = c.text.as_mut() {
        let lower = t.to_lowercase();
        if lower.contains("per hour") {
            t.push_str(" (/hr)");
        } else if lower.contains("per month") {
            t.push_str(" (/mo)");
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESCRIPTION: &str = "<p>Overview</p><p>Join a team with 50 years of history.</p>\
        <p>Qualifications</p><p>Required/Minimum Qualifications:</p>\
        <ul><li>Master's Degree AND 3+ years experience</li><li>OR Bachelor's Degree AND 4+ years experience</li>\
        <li>OR equivalent experience.</li></ul><p>Other Requirements:</p>\
        <p>Pass a background check every 2 years.</p><p>Preferred Qualifications:</p>\
        <ul><li>Bachelor's Degree AND 8+ years experience</li></ul>\
        <p>Security Research IC4 - The typical base pay range for this role across the U.S. is USD $119,800 - \
        $234,700 per year. There is a different range applicable to specific work locations, within the San \
        Francisco Bay area and New York City metropolitan area, and the base pay range for this role in those \
        locations is USD $160,200 - $261,000 per year.</p><p>Microsoft is an equal opportunity employer.</p>";

    fn details() -> Details {
        Details {
            id: 1970393557137423,
            display_job_id: Some("200071037".into()),
            name: " Senior Security Researcher ".into(),
            locations: vec!["United States, Washington, Redmond".into()],
            standardized_locations: vec!["Redmond, WA, US".into()],
            posted_ts: Some(1_796_860_800),
            job_description: DESCRIPTION.into(),
            public_url: None,
        }
    }

    #[test]
    fn reads_required_years_and_the_nationwide_range() {
        let job = to_job(details());
        // Not the intro's 50, the check's 2 or the preferred 8.
        assert_eq!(job.years_experience, Some(4));
        assert_eq!((job.compensation.min, job.compensation.max), (Some(119_800.0), Some(234_700.0)));
        assert!(job.compensation.text.unwrap().contains("across the U.S."));
        assert!(!job.summary.unwrap().contains("base pay"));
        assert_eq!(job.external_id, "200071037");
        assert_eq!(job.title, "Senior Security Researcher");
        assert_eq!(job.url.as_deref(), Some("https://apply.careers.microsoft.com/careers/job/1970393557137423"));
        assert_eq!(job.posted_at.as_deref(), Some("2026-12-10T00:00:00Z"));
    }

    #[test]
    fn marks_hourly_and_monthly_pay() {
        let c = pay("The typical base pay range for this role across the U.S. is USD $25.00 - $40.00 per hour.");
        assert_eq!((c.min, c.max), (Some(25.0), Some(40.0)));
        assert!(c.text.unwrap().ends_with("(/hr)"));
        let intern = pay("The base pay range for this internship is USD $6,810 - $13,480 per month.");
        assert!(intern.text.unwrap().ends_with("(/mo)"));
        assert_eq!(pay("A $20 billion business.\nNo pay listed."), extract::Compensation::default());
    }

    #[test]
    fn keeps_only_listed_countries() {
        let us = ["US".to_string()];
        assert!(in_countries(&["Redmond, WA, US".into()], &us));
        assert!(!in_countries(&["Beijing, Beijing, CN".into()], &us));
        assert!(in_countries(&["Beijing, Beijing, CN".into()], &[]));
    }
}
