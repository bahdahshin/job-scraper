//! anthropic.com/careers, published through Greenhouse's public job board API:
//! one GET returns every open job with its description.
//! <https://developers.greenhouse.io/job-board.html>

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use serde::Deserialize;
use sqlx::PgPool;

const BOARD: &str = "https://boards-api.greenhouse.io/v1/boards/anthropic/jobs?content=true";
const COMPANY: &str = "anthropic";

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
    offices: Vec<Office>,
    /// HTML, escaped once more as text.
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct Named {
    name: Option<String>,
}

#[derive(Deserialize)]
struct Office {
    /// ISO country code, e.g. "US".
    location: Option<String>,
}

pub async fn scrape(cfg: &Config, pool: &PgPool) -> Result<usize> {
    let client = http::client()?;
    let body = http::fetch(&client, BOARD).await.context("fetching job board")?;
    let mut postings = serde_json::from_str::<Board>(&body).context("parsing job board")?.jobs;
    if cfg.max_pages > 0 {
        postings.truncate(cfg.max_pages as usize * 20);
    }
    println!("anthropic: {} jobs on the board; keeping countries {:?}", postings.len(), cfg.countries);

    let mut saved = 0;
    for p in &postings {
        let Some(job) = to_job(p, &cfg.countries) else { continue };
        db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
        saved += 1;
    }
    Ok(saved)
}

fn to_job(p: &Posting, countries: &[String]) -> Option<Job> {
    let in_country = |code: &str| countries.iter().any(|c| c.eq_ignore_ascii_case(code));
    if !countries.is_empty() && !p.offices.iter().any(|o| o.location.as_deref().is_some_and(in_country)) {
        return None;
    }

    let html = extract::decode_entities(&p.content);
    // Layout: intro about Anthropic, the role, then the pay section and boilerplate.
    let pay_at = html.find(r#"<div class="content-pay-transparency""#);
    let role = &html[..pay_at.unwrap_or(html.len())];
    let role = match role.find(r#"<div class="content-intro""#) {
        Some(i) => role[i..].find("</div>").map_or(role, |end| &role[i + end + 6..]),
        None => role,
    };
    let text = |h: &str| extract::decode_entities(&extract::strip_html(h)).trim().to_string();
    let summary = text(role);

    let compensation = match pay_at {
        Some(i) => {
            let pay = &html[i..];
            let pay = &pay[..pay.find(r#"<div class="content-conclusion""#).unwrap_or(pay.len())];
            extract::compensation(&text(pay))
        }
        None => extract::Compensation::default(),
    };

    Some(Job {
        company: COMPANY.into(),
        external_id: p.id.to_string(),
        title: p.title.trim().to_string(),
        years_experience: extract::years_of_experience(&summary),
        summary: (!summary.is_empty()).then_some(summary),
        compensation,
        location: p.location.as_ref().and_then(|l| l.name.clone()),
        url: p.absolute_url.clone(),
        posted_at: p.first_published.clone().or_else(|| p.updated_at.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posting(content: &str, countries: &[&str]) -> Posting {
        Posting {
            id: 7,
            title: " Research Engineer ".into(),
            absolute_url: Some("https://job-boards.greenhouse.io/anthropic/jobs/7".into()),
            first_published: Some("2026-10-19T11:17:24-04:00".into()),
            updated_at: None,
            location: Some(Named { name: Some("San Francisco, CA".into()) }),
            offices: countries.iter().map(|c| Office { location: Some(c.to_string()) }).collect(),
            content: content.into(),
        }
    }

    const CONTENT: &str = "&lt;div class=&quot;content-intro&quot;&gt;&lt;p&gt;About Anthropic&lt;/p&gt;&lt;/div&gt;\
        &lt;p&gt;You have 5+ years of ML experience.&lt;/p&gt;\
        &lt;div class=&quot;content-pay-transparency&quot;&gt;&lt;div class=&quot;pay-range&quot;&gt;\
        Annual Salary: &lt;span&gt;$190,000&lt;/span&gt; &amp;mdash; &lt;span&gt;$235,000 USD&lt;/span&gt;&lt;/div&gt;&lt;/div&gt;\
        &lt;div class=&quot;content-conclusion&quot;&gt;Visa sponsorship: $0 fees&lt;/div&gt;";

    #[test]
    fn reads_role_pay_and_years() {
        let job = to_job(&posting(CONTENT, &["US"]), &["US".into()]).unwrap();
        assert_eq!(job.title, "Research Engineer");
        assert_eq!(job.summary.as_deref(), Some("You have 5+ years of ML experience."));
        assert_eq!(job.years_experience, Some(5));
        assert_eq!((job.compensation.min, job.compensation.max), (Some(190_000.0), Some(235_000.0)));
    }

    #[test]
    fn keeps_only_listed_countries() {
        assert!(to_job(&posting(CONTENT, &["GB"]), &["US".into()]).is_none());
        assert!(to_job(&posting(CONTENT, &["GB", "US"]), &["US".into()]).is_some());
        assert!(to_job(&posting(CONTENT, &["GB"]), &[]).is_some());
    }
}
