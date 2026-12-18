//! amazon.jobs, Amazon's careers site. Its search JSON returns full postings,
//! qualifications and pay included, 100 at a time, so no per-job requests are
//! needed. The search stops at 10,000 results and the US has more, so the US
//! is searched one state at a time (the largest, Washington, has ~5,400).
//! robots.txt only disallows the /internal pages.

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Deserializer};
use sqlx::PgPool;
use std::{collections::HashSet, sync::LazyLock};

const SEARCH: &str = "https://www.amazon.jobs/en/search.json";
const SITE: &str = "https://www.amazon.jobs";
const COMPANY: &str = "amazon";
const PAGE_SIZE: usize = 100;
/// The search answers nothing past this offset.
const MAX_RESULTS: usize = 10_000;

/// As amazon.jobs spells them in `normalized_state_name`.
const STATES: &[&str] = &[
    "Alabama", "Alaska", "Arizona", "Arkansas", "California", "Colorado", "Connecticut", "Delaware",
    "District of Columbia", "Florida", "Georgia", "Hawaii", "Idaho", "Illinois", "Indiana", "Iowa",
    "Kansas", "Kentucky", "Louisiana", "Maine", "Maryland", "Massachusetts", "Michigan", "Minnesota",
    "Mississippi", "Missouri", "Montana", "Nebraska", "Nevada", "New Hampshire", "New Jersey",
    "New Mexico", "New York", "North Carolina", "North Dakota", "Ohio", "Oklahoma", "Oregon",
    "Pennsylvania", "Puerto Rico", "Rhode Island", "South Carolina", "South Dakota", "Tennessee",
    "Texas", "Utah", "Vermont", "Virginia", "Washington", "West Virginia", "Wisconsin", "Wyoming",
];

/// "USA, WA, Seattle - 143,700.00 - 194,400.00 USD annually", one line per location.
static PAY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([\d,]+(?:\.\d+)?)\s*-\s*([\d,]+(?:\.\d+)?)\s*([A-Z]{3})\s*(annually|hourly|monthly)").unwrap()
});

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    hits: usize,
    jobs: Option<Vec<Posting>>,
}

#[derive(Deserialize)]
struct Posting {
    id_icims: String,
    title: String,
    location: Option<String>,
    job_path: Option<String>,
    /// "December 18, 2026"
    posted_date: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty")]
    description: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    basic_qualifications: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    preferred_qualifications: String,
}

/// Some postings (seasonal warehouse roles) send `null` for a text field.
fn null_as_empty<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    if !cfg.countries.iter().any(|c| c.eq_ignore_ascii_case("US")) {
        println!("amazon: only scrapes US postings; COUNTRIES {:?} leaves it out", cfg.countries);
        return Ok(0);
    }
    let client = http::client()?;
    let limit = (cfg.max_pages > 0).then(|| cfg.max_pages as usize * 20);

    // Postings listed in several states come back once per state.
    let mut seen = HashSet::new();
    let mut saved = 0usize;
    for state in STATES {
        let mut offset = 0usize;
        loop {
            let url = format!(
                "{SEARCH}?normalized_country_code%5B%5D=USA&normalized_state_name%5B%5D={}&sort=recent&result_limit={PAGE_SIZE}&offset={offset}",
                state.replace(' ', "+")
            );
            tokio::time::sleep(cfg.delay).await;
            let body = http::fetch(&client, &url).await.with_context(|| format!("{state} at {offset}"))?;
            let page: Search = serde_json::from_str(&body).with_context(|| format!("parsing {state} at {offset}"))?;
            let postings = page.jobs.unwrap_or_default();
            if postings.is_empty() {
                break;
            }
            offset += postings.len();

            for p in postings.into_iter().filter(|p| seen.insert(p.id_icims.clone())) {
                let job = to_job(p);
                db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
                saved += 1;
            }
            if offset >= page.hits.min(MAX_RESULTS) || limit.is_some_and(|l| saved >= l) {
                break;
            }
        }
        println!("amazon: {state} done, saved {saved}");
        if limit.is_some_and(|l| saved >= l) {
            break;
        }
    }
    Ok(saved)
}

fn to_job(p: Posting) -> Job {
    let description = extract::html_lines(&p.description);
    let basic = extract::html_lines(&p.basic_qualifications);
    let preferred = extract::html_lines(&p.preferred_qualifications);

    Job {
        company: COMPANY.into(),
        external_id: p.id_icims,
        title: p.title.trim().to_string(),
        years_experience: extract::years_of_experience(&basic),
        summary: (!description.is_empty()).then_some(description),
        compensation: pay(&preferred),
        location: p.location,
        url: p.job_path.map(|path| format!("{SITE}{path}")),
        posted_at: p.posted_date.as_deref().and_then(posted_at),
    }
}

/// The lowest and highest figures across every location listed.
fn pay(text: &str) -> extract::Compensation {
    let num = |s: &str| s.replace(',', "").parse::<f64>().ok();
    let ranges: Vec<_> = PAY_RE.captures_iter(text).collect();
    let Some(first) = ranges.first() else {
        return extract::Compensation::default();
    };
    let lines: Vec<&str> = text.lines().filter(|l| PAY_RE.is_match(l)).collect();
    let mut line = lines.join("; ");
    // The dashboard leaves out hourly and monthly pay by these markers.
    if ranges.iter().any(|c| &c[4] == "hourly") {
        line.push_str(" (/hr)");
    } else if ranges.iter().any(|c| &c[4] == "monthly") {
        line.push_str(" (/mo)");
    }
    extract::Compensation {
        min: ranges.iter().filter_map(|c| num(&c[1])).reduce(f64::min),
        max: ranges.iter().filter_map(|c| num(&c[2])).reduce(f64::max),
        currency: Some(first[3].to_string()),
        text: Some(line),
    }
}

/// "December 18, 2026" to "2026-12-18T00:00:00Z".
fn posted_at(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
        "November", "December",
    ];
    let (month, rest) = date.trim().split_once(' ')?;
    let (day, year) = rest.split_once(',')?;
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    let day: u32 = day.trim().parse().ok()?;
    let year: u32 = year.trim().parse().ok()?;
    Some(format!("{year:04}-{month:02}-{day:02}T00:00:00Z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posting() -> Posting {
        Posting {
            id_icims: "10632900".into(),
            title: " Software Development Engineer ".into(),
            location: Some("US, WA, Seattle".into()),
            job_path: Some("/en/jobs/10632900/software-development-engineer".into()),
            posted_date: Some("December 8, 2026".into()),
            description: "Build things.<br/><br/>Amazon has been around for 30 years.".into(),
            basic_qualifications: "- 3+ years of software development experience<br/>- 2+ years of design experience"
                .into(),
            preferred_qualifications: "- 5+ years of Rust<br/><br/>Our compensation reflects the cost of labor.\
                </p><br/><br/>USA, NY, New York - 158,100.00 - 213,800.00 USD annually<br/>\
                USA, WA, Seattle - 143,700.00 - 194,400.00 USD annually"
                .into(),
        }
    }

    #[test]
    fn reads_basic_years_and_pay_across_locations() {
        let job = to_job(posting());
        // Basic qualifications only: not the preferred 5 or the description's 30.
        assert_eq!(job.years_experience, Some(3));
        assert_eq!((job.compensation.min, job.compensation.max), (Some(143_700.0), Some(213_800.0)));
        assert_eq!(job.compensation.currency.as_deref(), Some("USD"));
        assert_eq!(
            job.compensation.text.as_deref(),
            Some(
                "USA, NY, New York - 158,100.00 - 213,800.00 USD annually; \
                 USA, WA, Seattle - 143,700.00 - 194,400.00 USD annually"
            )
        );
        assert_eq!(job.title, "Software Development Engineer");
        assert_eq!(job.url.as_deref(), Some("https://www.amazon.jobs/en/jobs/10632900/software-development-engineer"));
        assert_eq!(job.posted_at.as_deref(), Some("2026-12-08T00:00:00Z"));
    }

    #[test]
    fn marks_hourly_pay_and_handles_none() {
        let c = pay("USA, TX, Austin - 22.50 - 31.00 USD hourly");
        assert_eq!((c.min, c.max), (Some(22.5), Some(31.0)));
        assert!(c.text.unwrap().ends_with("(/hr)"));
        assert!(pay("USA, WA, Seattle - 7,000.00 - 9,000.00 USD monthly").text.unwrap().ends_with("(/mo)"));
        assert_eq!(pay("No pay listed."), extract::Compensation::default());
    }

    #[test]
    fn reads_null_text_as_empty() {
        let p: Posting = serde_json::from_str(
            r#"{"id_icims": "SF1", "title": "Associate", "location": null, "job_path": null,
                "posted_date": null, "description": "x", "basic_qualifications": null,
                "preferred_qualifications": null}"#,
        )
        .unwrap();
        assert_eq!(p.preferred_qualifications, "");
    }

    #[test]
    fn parses_posting_dates() {
        assert_eq!(posted_at("January 2, 2027").as_deref(), Some("2027-01-02T00:00:00Z"));
        assert_eq!(posted_at("yesterday"), None);
    }
}
