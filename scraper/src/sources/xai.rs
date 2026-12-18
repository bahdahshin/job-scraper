//! xAI, now part of SpaceX: its roles sit on SpaceX's Greenhouse job board
//! (x.ai/careers links there), marked with the program "SpaceXSI". One GET
//! returns the whole board (~3,600 jobs) with descriptions.
//! <https://developers.greenhouse.io/job-board.html>

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use serde::Deserialize;
use sqlx::PgPool;

const BOARD: &str = "https://boards-api.greenhouse.io/v1/boards/spacex/jobs?content=true";
const COMPANY: &str = "xai";
const PROGRAM: &str = "SpaceXSI";

/// Section headings, in the order postings use them.
const REQUIREMENTS: &str = "BASIC QUALIFICATIONS";
const REQUIREMENTS_END: &[&str] = &["PREFERRED SKILLS", "ADDITIONAL REQUIREMENTS", "COMPENSATION AND BENEFITS"];
const PAY: &str = "COMPENSATION AND BENEFITS";
const PAY_END: &[&str] = &["ITAR REQUIREMENTS", "SpaceX is an Equal Opportunity Employer"];

#[derive(Deserialize)]
struct Board {
    jobs: Vec<Posting>,
}

#[derive(Deserialize)]
struct Posting {
    id: u64,
    title: String,
    absolute_url: Option<String>,
    first_published: Option<String>,
    updated_at: Option<String>,
    location: Option<Named>,
    #[serde(default)]
    metadata: Option<Vec<Metadata>>,
    /// HTML, escaped once more as text.
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct Named {
    name: Option<String>,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
    /// A string, a list of strings or null.
    value: serde_json::Value,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    // The roles are US-only (US export rules apply), with US city locations.
    if !cfg.countries.is_empty() && !cfg.countries.iter().any(|c| c.eq_ignore_ascii_case("US")) {
        println!("xai: only lists US roles; COUNTRIES {:?} leaves it out", cfg.countries);
        return Ok(0);
    }
    let client = http::client()?;
    let body = http::fetch(&client, BOARD).await.context("fetching job board")?;
    let board = serde_json::from_str::<Board>(&body).context("parsing job board")?;
    let mut postings: Vec<Posting> = board.jobs.into_iter().filter(is_xai).collect();
    if cfg.max_pages > 0 {
        postings.truncate(cfg.max_pages as usize * 20);
    }
    println!("xai: {} {PROGRAM} jobs on SpaceX's board", postings.len());

    let mut saved = 0;
    for p in &postings {
        let job = to_job(p);
        db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
        saved += 1;
    }
    Ok(saved)
}

fn is_xai(p: &Posting) -> bool {
    p.metadata.iter().flatten().any(|m| {
        m.name == "Program"
            && match &m.value {
                serde_json::Value::String(s) => s == PROGRAM,
                serde_json::Value::Array(v) => v.iter().any(|s| s.as_str() == Some(PROGRAM)),
                _ => false,
            }
    })
}

fn to_job(p: &Posting) -> Job {
    let text = extract::html_lines(&extract::decode_entities(&p.content));
    let pay_at = text.find(PAY);
    // The role, without the pay, export-rule and equal-opportunity sections.
    let summary = text[..pay_at.unwrap_or(text.len())].trim().to_string();

    Job {
        company: COMPANY.into(),
        external_id: p.id.to_string(),
        title: p.title.trim().to_string(),
        years_experience: extract::years_of_experience(section(&summary, REQUIREMENTS, REQUIREMENTS_END)),
        summary: (!summary.is_empty()).then_some(summary.clone()),
        compensation: pay_at.map_or_else(extract::Compensation::default, |at| pay(section(&text[at..], PAY, PAY_END))),
        location: p.location.as_ref().and_then(|l| l.name.clone()),
        url: p.absolute_url.clone(),
        posted_at: p.first_published.clone().or_else(|| p.updated_at.clone()),
    }
}

/// From `start` to the first of `ends`; the whole text if `start` is missing,
/// so a posting laid out differently still counts.
fn section<'a>(text: &'a str, start: &str, ends: &[&str]) -> &'a str {
    let Some(from) = text.find(start) else {
        return text;
    };
    let rest = &text[from + start.len()..];
    let to = ends.iter().filter_map(|e| rest.find(e)).min().unwrap_or(rest.len());
    &rest[..to]
}

/// "The expected annual base salary range for this role is $125,000 - $150,000."
fn pay(text: &str) -> extract::Compensation {
    let mut c = extract::compensation(text);
    // The dashboard leaves out hourly pay by looking for "/hr".
    if let Some(t) = c.text.as_mut().filter(|t| {
        let lower = t.to_lowercase();
        lower.contains("hour") || lower.contains("/hr")
    }) {
        t.push_str(" (/hr)");
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTENT: &str = "&lt;p&gt;SpaceX was founded over 20 years ago.&lt;/p&gt;\
        &lt;p&gt;SpaceXSI is building Super Intelligence.&lt;/p&gt;&lt;p&gt;RESPONSIBILITIES:&lt;/p&gt;\
        &lt;ul&gt;&lt;li&gt;Close $1,000,000 - $5,000,000 deals&lt;/li&gt;&lt;/ul&gt;\
        &lt;p&gt;BASIC QUALIFICATIONS:&lt;/p&gt;&lt;ul&gt;&lt;li&gt;5+ years of closing experience with at least \
        1-3 years in enterprise&lt;/li&gt;&lt;/ul&gt;&lt;p&gt;PREFERRED SKILLS AND EXPERIENCE:&lt;/p&gt;\
        &lt;ul&gt;&lt;li&gt;10+ years of SaaS&lt;/li&gt;&lt;/ul&gt;&lt;p&gt;COMPENSATION AND BENEFITS:&lt;/p&gt;\
        &lt;p&gt;The expected annual base salary range for this role is $125,000 - $150,000. This role is \
        also eligible for commissions.&lt;/p&gt;&lt;p&gt;ITAR REQUIREMENTS:&lt;/p&gt;&lt;p&gt;U.S. persons only.&lt;/p&gt;";

    fn posting(program: serde_json::Value) -> Posting {
        Posting {
            id: 8966861002,
            title: " Account Executive, Geo Enterprise ".into(),
            absolute_url: Some("https://boards.greenhouse.io/spacex/jobs/8966861002?gh_jid=8966861002".into()),
            first_published: Some("2026-12-01T10:00:00-05:00".into()),
            updated_at: None,
            location: Some(Named { name: Some("San Francisco, CA".into()) }),
            metadata: Some(vec![Metadata { name: "Program".into(), value: program }]),
            content: CONTENT.into(),
        }
    }

    #[test]
    fn reads_basic_qualification_years_and_the_salary() {
        let job = to_job(&posting(serde_json::json!(["SpaceXSI"])));
        // Not the intro's 20 or the preferred 10.
        assert_eq!(job.years_experience, Some(5));
        // Not the deal sizes in the responsibilities.
        assert_eq!((job.compensation.min, job.compensation.max), (Some(125_000.0), Some(150_000.0)));
        assert_eq!(job.title, "Account Executive, Geo Enterprise");
        let summary = job.summary.unwrap();
        assert!(summary.contains("BASIC QUALIFICATIONS") && !summary.contains("salary"));
    }

    #[test]
    fn keeps_only_the_xai_program() {
        assert!(is_xai(&posting(serde_json::json!(["SpaceXSI"]))));
        assert!(is_xai(&posting(serde_json::json!(["SpaceXSI", "Starlink"]))));
        assert!(is_xai(&posting(serde_json::json!("SpaceXSI"))));
        assert!(!is_xai(&posting(serde_json::json!(["Starlink"]))));
        assert!(!is_xai(&posting(serde_json::Value::Null)));
    }

    #[test]
    fn marks_hourly_pay() {
        let c = pay("The expected hourly rate for this role is $30.00 - $45.00.");
        assert!(c.text.unwrap().ends_with("(/hr)"));
    }
}
