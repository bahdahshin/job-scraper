//! google.com/about/careers.
//!
//! Google's robots.txt disallows crawling its paginated search results, but it
//! publishes a sitemap of every job and allows the individual job pages. So:
//!
//! 1. GET /about/careers/applications/jobs/sitemap.xml -> one URL per job
//! 2. GET each job page and read the job record the page embeds as JSON
//!    (`AF_initDataCallback({key: 'ds:0', ... data: [...] ...})`).
//!
//! The record is a positional array; the indexes used are listed in `to_job`.

use crate::{db, extract, Config, Job};
use anyhow::{anyhow, Context, Result};
use futures::{stream, StreamExt};
use regex::Regex;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use sqlx::PgPool;
use std::sync::LazyLock;
use std::time::Duration;

const SITEMAP: &str = "https://www.google.com/about/careers/applications/jobs/sitemap.xml";
const JOB_BASE: &str = "https://www.google.com/about/careers/applications/jobs/results/";
const COMPANY: &str = "google";

static LOC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<loc>[^<]*/jobs/results/(\d+)-([^/<]*)/?</loc>").unwrap());
static DATA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)AF_initDataCallback\(\{key: 'ds:0',.*?data:(.*?), sideChannel:").unwrap()
});

struct Entry {
    id: String,
    slug: String,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    let client = Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) job-scraper/0.1")
        .build()?;

    let xml = fetch(&client, SITEMAP).await.context("fetching sitemap")?;
    let mut entries: Vec<Entry> = LOC_RE
        .captures_iter(&xml)
        .map(|c| Entry { id: c[1].to_string(), slug: c[2].to_string() })
        .collect();
    // MAX_PAGES means pages of 20 for every source, so tests stay comparable.
    if cfg.max_pages > 0 {
        entries.truncate(cfg.max_pages as usize * 20);
    }
    let total = entries.len();
    println!("google: {total} jobs in sitemap; keeping countries {:?}", cfg.google_countries);

    let mut saved = 0usize;
    let mut checked = 0usize;
    // Fetch in batches so progress shows and rows are saved as we go.
    for batch in entries.chunks(100) {
        let jobs: Vec<Result<Option<Job>>> = stream::iter(batch)
            .map(|e| {
                let client = &client;
                async move {
                    tokio::time::sleep(cfg.delay).await;
                    let page = fetch(client, &format!("{JOB_BASE}{}-{}/", e.id, e.slug))
                        .await
                        .with_context(|| format!("job {}", e.id))?;
                    let Some(record) = parse_record(&page) else {
                        return Ok(None); // Job closed since the sitemap was built.
                    };
                    Ok(to_job(e, &record, &cfg.google_countries))
                }
            })
            .buffer_unordered(cfg.concurrency)
            .collect()
            .await;

        for job in jobs {
            match job {
                Ok(Some(job)) => {
                    db::upsert(pool, &job)
                        .await
                        .with_context(|| format!("saving {}", job.external_id))?;
                    saved += 1;
                }
                Ok(None) => {}
                Err(e) => eprintln!("google: skipped: {e:#}"),
            }
        }
        checked += batch.len();
        println!("google: checked {checked}/{total}, saved {saved}");
    }
    Ok(saved)
}

/// GET with retries and backoff for transient failures.
async fn fetch(client: &Client, url: &str) -> Result<String> {
    let mut last_err = anyhow!("no attempts");
    for attempt in 0..4u32 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
        }
        match client.get(url).send().await {
            Ok(r) if r.status().is_success() => return Ok(r.text().await?),
            Ok(r) if r.status() == StatusCode::NOT_FOUND => return Ok(String::new()),
            Ok(r) => last_err = anyhow!("HTTP {}", r.status()),
            Err(e) => last_err = e.into(),
        }
    }
    Err(last_err)
}

fn parse_record(page: &str) -> Option<Value> {
    let raw = DATA_RE.captures(page)?.get(1)?.as_str();
    let data: Value = serde_json::from_str(raw).ok()?;
    let record = data.get(0)?;
    record.get(1)?.as_str()?; // must have a title
    Some(record.clone())
}

/// Record layout (positional):
///   0 id · 1 title · 3[1] responsibilities · 4[1] min + preferred qualifications
///   7 team · 9 locations [[display, _, city, _, state, country], ...]
///   10[1] "about the job" HTML, ending with the pay line · 12 [secs, nanos] posted
///   19[1] minimum qualifications only
fn to_job(e: &Entry, d: &Value, countries: &[String]) -> Option<Job> {
    let html = |i: usize| d[i][1].as_str().unwrap_or_default();

    let locations: Vec<&Value> = d[9].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    if !countries.is_empty()
        && !locations.iter().any(|l| {
            l[5].as_str().is_some_and(|c| countries.iter().any(|k| k.eq_ignore_ascii_case(c)))
        })
    {
        return None;
    }
    let location = locations
        .iter()
        .filter_map(|l| l[0].as_str())
        .collect::<Vec<_>>()
        .join("; ");

    let about = extract::strip_html(html(10));
    // The pay line sits at the end of "about the job"; keep it out of the summary.
    let summary_end = ["Individual pay is determined", "The US base salary range", "US: $"]
        .iter()
        .filter_map(|m| about.find(m))
        .min()
        .unwrap_or(about.len());
    let summary = about[..summary_end].trim().to_string();

    let years_experience = extract::years_of_experience(html(19))
        .or_else(|| extract::years_of_experience(html(4)));

    let posted_at = d[12][0]
        .as_i64()
        .and_then(|secs| rfc3339_utc(secs));

    Some(Job {
        company: COMPANY.into(),
        external_id: e.id.clone(),
        title: d[1].as_str()?.to_string(),
        summary: (!summary.is_empty()).then_some(summary),
        years_experience,
        compensation: extract::compensation(html(10)),
        location: (!location.is_empty()).then_some(location),
        url: Some(format!("{JOB_BASE}{}-{}/", e.id, e.slug)),
        posted_at,
    })
}

/// Unix seconds -> "YYYY-MM-DDTHH:MM:SSZ" (UTC), without pulling in a date crate.
fn rfc3339_utc(secs: i64) -> Option<String> {
    if secs < 0 {
        return None;
    }
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil-from-days, Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(rfc3339_utc(0).unwrap(), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(1_796_306_775).unwrap(), "2026-12-03T14:06:15Z");
    }

    #[test]
    fn google_pay_line() {
        let c = extract::compensation(
            "training.  <br><br>US: $163000 - $236000 (USD) + 15% bonus target + equity + benefits<br><br>",
        );
        assert_eq!((c.min, c.max), (Some(163_000.0), Some(236_000.0)));
    }
}
