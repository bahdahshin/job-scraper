//! explore.jobs.netflix.net, Netflix's careers site, run on Eightfold. Its
//! `/api/apply/v2/jobs` list returns 10 jobs a page without descriptions, so
//! each job is fetched once more for the description, which states the pay
//! range (robots.txt allows /api/apply). The job calls answer 429 to a few
//! parallel requests, so this source goes one at a time, a second apart (~8 min).

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use futures::{stream, StreamExt};
use serde::Deserialize;
use sqlx::PgPool;
use std::time::Duration;

const API: &str = "https://explore.jobs.netflix.net/api/apply/v2/jobs";
const SITE: &str = "https://explore.jobs.netflix.net/careers/job/";
const COMPANY: &str = "netflix";
const MIN_DELAY: Duration = Duration::from_secs(1);

/// Netflix names countries ("Los Gatos,California,United States of America");
/// COUNTRIES holds ISO codes. Countries missing here match only when COUNTRIES is empty.
const COUNTRY_CODES: &[(&str, &str)] = &[
    ("United States of America", "US"),
    ("United States", "US"),
    ("Canada", "CA"),
    ("Mexico", "MX"),
    ("Brazil", "BR"),
    ("United Kingdom", "GB"),
    ("Netherlands", "NL"),
    ("Spain", "ES"),
    ("France", "FR"),
    ("Germany", "DE"),
    ("Poland", "PL"),
    ("India", "IN"),
    ("Japan", "JP"),
    ("South Korea", "KR"),
    ("Korea, Republic of", "KR"),
    ("Singapore", "SG"),
    ("Australia", "AU"),
];

/// Where the pay paragraph starts.
const PAY_STARTS: &[&str] = &["compensation structure", "range for this role", "market range"];
/// Where the requirements end: extras, then the pay paragraph.
const REQUIREMENTS_END: &[&str] =
    &["nice to have", "nice-to-have", "compensation structure", "range for this role", "market range"];

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    positions: Vec<Position>,
    #[serde(default)]
    count: usize,
}

#[derive(Deserialize)]
struct Position {
    id: u64,
    display_job_id: Option<String>,
    name: String,
    #[serde(default)]
    locations: Vec<String>,
    /// Unix seconds.
    t_create: Option<i64>,
    #[serde(rename = "canonicalPositionUrl")]
    canonical_position_url: Option<String>,
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    job_description: String,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    let client = http::client()?;
    let limit = (cfg.max_pages > 0).then(|| cfg.max_pages as usize * 20);
    let delay = cfg.delay.max(MIN_DELAY);

    let mut positions = Vec::new();
    let mut start = 0usize;
    loop {
        let url = format!("{API}?domain=netflix.com&start={start}&num=10");
        let body = http::fetch_patiently(&client, &url, COMPANY).await.with_context(|| format!("list at {start}"))?;
        let page: List = serde_json::from_str(&body).with_context(|| format!("parsing list at {start}"))?;
        if page.positions.is_empty() {
            break;
        }
        start += page.positions.len();
        positions.extend(page.positions);
        if start >= page.count || limit.is_some_and(|l| start >= l) {
            break;
        }
        tokio::time::sleep(delay).await;
    }
    let listed = positions.len();
    positions.retain(|p| in_countries(&p.locations, &cfg.countries));
    println!("netflix: {listed} jobs listed, {} in countries {:?}", positions.len(), cfg.countries);

    let mut jobs = stream::iter(positions)
        .map(|p| {
            let client = &client;
            async move {
                tokio::time::sleep(delay).await;
                let url = format!("{API}/{}?domain=netflix.com", p.id);
                let body = http::fetch_patiently(client, &url, COMPANY).await.with_context(|| format!("job {}", p.id))?;
                let details: Details =
                    serde_json::from_str(&body).with_context(|| format!("parsing job {}", p.id))?;
                Ok::<_, anyhow::Error>(to_job(p, &details))
            }
        })
        .buffered(1);

    let mut saved = 0usize;
    while let Some(job) = jobs.next().await {
        match job {
            Ok(job) => {
                db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
                saved += 1;
            }
            Err(e) => eprintln!("netflix: skipped: {e:#}"),
        }
    }
    Ok(saved)
}

fn in_countries(locations: &[String], countries: &[String]) -> bool {
    countries.is_empty()
        || locations.iter().any(|loc| {
            let name = loc.rsplit(',').next().unwrap_or(loc).trim();
            COUNTRY_CODES
                .iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                .any(|(_, code)| countries.iter().any(|c| c.eq_ignore_ascii_case(code)))
        })
}

fn to_job(p: Position, d: &Details) -> Job {
    let text = extract::html_lines(&d.job_description);
    // The inclusion and equal-opportunity paragraphs close every posting.
    let summary = match text.find("At Netflix, we believe inclusion") {
        Some(end) => text[..end].trim().to_string(),
        None => text.clone(),
    };

    Job {
        company: COMPANY.into(),
        external_id: p.display_job_id.unwrap_or_else(|| p.id.to_string()),
        title: p.name.trim().to_string(),
        years_experience: extract::years_of_experience(requirements(&summary)),
        compensation: pay(&summary),
        summary: (!summary.is_empty()).then_some(summary),
        location: (!p.locations.is_empty()).then(|| p.locations.join("; ")),
        url: Some(p.canonical_position_url.unwrap_or_else(|| format!("{SITE}{}", p.id))),
        posted_at: p.t_create.map(extract::rfc3339),
    }
}

/// The description up to the nice-to-haves and the pay paragraph.
fn requirements(text: &str) -> &str {
    // ASCII lowercasing keeps byte offsets, so indexes carry over to `text`.
    let lower = text.to_ascii_lowercase();
    let end = REQUIREMENTS_END.iter().filter_map(|h| lower.find(h)).min().unwrap_or(text.len());
    &text[..end]
}

/// "The range for this role is $500,000.00 - $860,000.00." Netflix pays salary
/// only, no bonus, so this is the whole cash range.
fn pay(text: &str) -> extract::Compensation {
    // Only the pay paragraph, so a figure elsewhere ("a $5 billion ads business") isn't read as pay.
    let lower = text.to_ascii_lowercase();
    let Some(start) = PAY_STARTS.iter().filter_map(|h| lower.find(h)).min() else {
        return extract::Compensation::default();
    };
    let mut c = extract::compensation(&text[start..]);
    // The dashboard leaves out hourly pay by looking for "/hr".
    if let Some(t) = c.text.as_mut().filter(|t| t.to_lowercase().contains("per hour") || t.contains("/hour")) {
        t.push_str(" (/hr)");
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESCRIPTION: &str = "<p>Netflix is one of the world&rsquo;s leading entertainment services, \
        with over 300 million paid memberships in over 190 countries.</p><p>Skills &amp; experience we&rsquo;re seeking:</p>\
        <ul><li>3&#43; years of applied AI</li></ul><p>Nice-to-haves:</p><ul><li>10+ years of Java</li></ul>\
        <p>Generally, our compensation structure consists solely of an annual salary; we do not have bonuses. \
        The range for this role is $500,000.00 - $860,000.00.</p>\
        <p>At Netflix, we believe inclusion unlocks our ability to innovate.</p>";

    fn position(locations: &[&str]) -> Position {
        Position {
            id: 790298014263,
            display_job_id: Some("AJRT30201".into()),
            name: " AI Engineer 6 ".into(),
            locations: locations.iter().map(|s| s.to_string()).collect(),
            t_create: Some(1_796_860_800),
            canonical_position_url: None,
        }
    }

    #[test]
    fn reads_years_before_the_extras_and_the_pay_range() {
        let d = Details { job_description: DESCRIPTION.into() };
        let job = to_job(position(&["Los Gatos,California,United States of America"]), &d);
        // Not the nice-to-have 10.
        assert_eq!(job.years_experience, Some(3));
        assert_eq!((job.compensation.min, job.compensation.max), (Some(500_000.0), Some(860_000.0)));
        assert!(!job.summary.unwrap().contains("inclusion"));
        assert_eq!(job.external_id, "AJRT30201");
        assert_eq!(pay("A $5 billion business.\nNo pay listed."), extract::Compensation::default());
        assert_eq!(job.title, "AI Engineer 6");
        assert_eq!(job.url.as_deref(), Some("https://explore.jobs.netflix.net/careers/job/790298014263"));
        assert_eq!(job.posted_at.as_deref(), Some("2026-12-10T00:00:00Z"));
    }

    #[test]
    fn keeps_only_listed_countries() {
        let us = ["US".to_string()];
        assert!(in_countries(&["Los Gatos,California,United States of America".into()], &us));
        assert!(in_countries(&["Remote, United States".into()], &us));
        assert!(!in_countries(&["Amsterdam,North Holland,Netherlands".into()], &us));
        assert!(in_countries(&["Amsterdam,North Holland,Netherlands".into()], &[]));
    }
}
