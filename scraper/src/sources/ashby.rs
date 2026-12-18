//! Job boards hosted on Ashby, through its public job posting API: one GET
//! returns every listed job. Pay comes as structured numbers where the company
//! fills them in (OpenAI, Cohere), else from the salary line in the description
//! (Thinking Machines). Mistral and Reflection AI publish no US pay.
//! <https://developers.ashbyhq.com/docs/public-job-posting-api>

use super::http;
use crate::{db, extract, Config, Job};
use anyhow::{Context, Result};
use serde::Deserialize;
use sqlx::PgPool;

const API: &str = "https://api.ashbyhq.com/posting-api/job-board";

/// One company's board.
pub struct Ashby {
    /// The `company` value in the jobs table, and the name in SOURCES.
    pub company: &'static str,
    /// The board's name in Ashby's URLs (jobs.ashbyhq.com/<board>).
    board: &'static str,
    /// Where the closing section about the company starts, so its "founded
    /// 10 years ago" isn't read as an experience requirement.
    closing: &'static [&'static str],
}

pub const BOARDS: &[Ashby] = &[
    Ashby { company: "openai", board: "openai", closing: &["ABOUT OPENAI", "About OpenAI"] },
    Ashby { company: "cohere", board: "cohere", closing: &[] },
    Ashby { company: "mistral", board: "mistral.ai", closing: &["About Mistral"] },
    Ashby { company: "thinking_machines", board: "thinkingmachines", closing: &[] },
    Ashby { company: "reflection", board: "reflectionai", closing: &["About Reflection"] },
];

pub fn board(company: &str) -> Option<&'static Ashby> {
    BOARDS.iter().find(|b| b.company == company)
}

#[derive(Deserialize)]
struct Board {
    jobs: Vec<Posting>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Posting {
    id: String,
    title: String,
    location: Option<String>,
    #[serde(default)]
    secondary_locations: Vec<Secondary>,
    address: Option<Address>,
    published_at: Option<String>,
    #[serde(default = "listed")]
    is_listed: bool,
    job_url: Option<String>,
    #[serde(default)]
    description_plain: String,
    compensation: Option<Pay>,
}

fn listed() -> bool {
    true
}

#[derive(Deserialize)]
struct Secondary {
    address: Option<Address>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Address {
    postal_address: Option<PostalAddress>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostalAddress {
    /// A country name, e.g. "United States".
    address_country: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pay {
    compensation_tier_summary: Option<String>,
    #[serde(default)]
    summary_components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    compensation_type: Option<String>,
    interval: Option<String>,
    currency_code: Option<String>,
    min_value: Option<f64>,
    max_value: Option<f64>,
}

pub async fn scrape(cfg: &Config, pool: &PgPool, board: &Ashby) -> Result<usize> {
    let client = http::client()?;
    let url = format!("{API}/{}?includeCompensation=true", board.board);
    let body = http::fetch(&client, &url).await.context("fetching job board")?;
    let mut postings = serde_json::from_str::<Board>(&body).context("parsing job board")?.jobs;
    if cfg.max_pages > 0 {
        postings.truncate(cfg.max_pages as usize * 20);
    }
    println!("{}: {} jobs on the board; keeping countries {:?}", board.company, postings.len(), cfg.countries);

    let mut saved = 0;
    for p in &postings {
        let Some(job) = to_job(board, p, &cfg.countries) else { continue };
        db::upsert(pool, &job).await.with_context(|| format!("saving {}", job.external_id))?;
        saved += 1;
    }
    Ok(saved)
}

fn to_job(board: &Ashby, p: &Posting, countries: &[String]) -> Option<Job> {
    if !p.is_listed {
        return None;
    }
    let country = |a: &Option<Address>| {
        a.as_ref()?.postal_address.as_ref()?.address_country.clone()
    };
    let job_countries: Vec<String> = std::iter::once(country(&p.address))
        .chain(p.secondary_locations.iter().map(|s| country(&s.address)))
        .flatten()
        .collect();
    if !countries.is_empty()
        && !job_countries.iter().any(|name| countries.iter().any(|c| same_country(c, name)))
    {
        return None;
    }

    let description = p.description_plain.trim();
    let summary = board
        .closing
        .iter()
        .filter_map(|m| description.find(m))
        .min()
        .map_or(description, |i| &description[..i])
        .trim()
        .to_string();

    let compensation = match p.compensation.as_ref().map(pay) {
        Some(c) if c.min.is_some() => c,
        _ => pay_in_text(description),
    };

    Some(Job {
        company: board.company.into(),
        external_id: p.id.clone(),
        title: p.title.trim().to_string(),
        years_experience: extract::years_of_experience(&summary),
        summary: (!summary.is_empty()).then_some(summary),
        compensation,
        location: p.location.clone(),
        url: p.job_url.clone(),
        posted_at: p.published_at.clone(),
    })
}

fn pay(p: &Pay) -> extract::Compensation {
    let Some(salary) = p
        .summary_components
        .iter()
        .find(|c| c.compensation_type.as_deref() == Some("Salary") && c.min_value.is_some())
    else {
        return extract::Compensation::default();
    };
    let mut text = p.compensation_tier_summary.clone().unwrap_or_default();
    // The dashboard leaves out hourly pay by looking for "/hr".
    if salary.interval.as_deref().is_some_and(|i| i.contains("HOUR")) {
        text.push_str(" (/hr)");
    }
    extract::Compensation {
        min: salary.min_value,
        max: salary.max_value.or(salary.min_value),
        currency: salary.currency_code.clone(),
        text: (!text.is_empty()).then_some(text),
    }
}

/// "the expected annual salary range for this position is $400,000 - $500,000
/// USD." Only a line about salary or compensation counts, so a figure elsewhere
/// ("a $2 billion round") isn't read as pay.
fn pay_in_text(description: &str) -> extract::Compensation {
    let Some(line) = description.lines().find(|l| {
        let lower = l.to_lowercase();
        (lower.contains("salary") || lower.contains("compensation")) && l.contains('$')
    }) else {
        return extract::Compensation::default();
    };
    let mut c = extract::compensation(line);
    // The dashboard leaves out hourly pay by looking for "/hr".
    if let Some(t) = c.text.as_mut().filter(|t| t.to_lowercase().contains("per hour")) {
        t.push_str(" (/hr)");
    }
    c
}

/// Ashby gives country names, the setting gives ISO codes.
fn same_country(code: &str, name: &str) -> bool {
    let known = match code.to_ascii_uppercase().as_str() {
        "US" => "United States",
        "GB" | "UK" => "United Kingdom",
        "CA" => "Canada",
        "IE" => "Ireland",
        "DE" => "Germany",
        "FR" => "France",
        "JP" => "Japan",
        "KR" => "South Korea",
        "SG" => "Singapore",
        "IN" => "India",
        "AU" => "Australia",
        _ => code,
    };
    known.eq_ignore_ascii_case(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posting(json: &str) -> Posting {
        serde_json::from_str(json).unwrap()
    }

    const JOB: &str = r#"{
        "id": "8fb1", "title": "Technical Program Manager", "location": "San Francisco",
        "secondaryLocations": [], "isListed": true,
        "address": {"postalAddress": {"addressCountry": "United States"}},
        "publishedAt": "2026-11-05T02:20:02.702+00:00",
        "jobUrl": "https://jobs.ashbyhq.com/openai/8fb1",
        "descriptionPlain": "ABOUT THE TEAM\n\nYou have 7+ years in TPM roles.\n\nABOUT OPENAI\n\nWe were founded 10 years ago.",
        "compensation": {"compensationTierSummary": "$207K – $285K • Offers Equity",
            "summaryComponents": [
                {"compensationType": "Salary", "interval": "1 YEAR", "currencyCode": "USD", "minValue": 207000, "maxValue": 285000},
                {"compensationType": "EquityCashValue", "interval": "1 YEAR", "currencyCode": "USD", "minValue": null, "maxValue": null}]}
    }"#;

    fn openai() -> &'static Ashby {
        board("openai").unwrap()
    }

    #[test]
    fn reads_pay_years_and_summary() {
        let job = to_job(openai(), &posting(JOB), &["US".into()]).unwrap();
        assert_eq!((job.compensation.min, job.compensation.max), (Some(207_000.0), Some(285_000.0)));
        assert_eq!(job.compensation.currency.as_deref(), Some("USD"));
        assert_eq!(job.summary.as_deref(), Some("ABOUT THE TEAM\n\nYou have 7+ years in TPM roles."));
        // "founded 10 years ago" in the closing section doesn't count.
        assert_eq!(job.years_experience, Some(7));
    }

    #[test]
    fn marks_hourly_pay() {
        let job = posting(&JOB.replace("1 YEAR", "1 HOUR"));
        let c = to_job(openai(), &job, &[]).unwrap().compensation;
        assert!(c.text.unwrap().contains("/hr"));
    }

    #[test]
    fn keeps_only_listed_countries() {
        let uk = JOB.replace("United States", "United Kingdom");
        assert!(to_job(openai(), &posting(&uk), &["US".into()]).is_none());
        assert!(to_job(openai(), &posting(&uk), &["GB".into()]).is_some());
    }

    #[test]
    fn falls_back_to_the_salary_line_in_the_description() {
        let tm = board("thinking_machines").unwrap();
        let text = JOB.replace(
            "You have 7+ years in TPM roles.",
            "We raised $2,000,000 - $3,000,000 last year.\\nYou have 7+ years in TPM roles.\\n\
             - Salary: the expected annual salary range for this position is $400,000 - $500,000 USD.",
        );
        let no_structured = text.replace(r#""minValue": 207000, "maxValue": 285000"#, r#""minValue": null, "maxValue": null"#);
        let job = to_job(tm, &posting(&no_structured), &["US".into()]).unwrap();
        assert_eq!(job.company, "thinking_machines");
        assert_eq!((job.compensation.min, job.compensation.max), (Some(400_000.0), Some(500_000.0)));
        // Without a salary line, a dollar range elsewhere isn't pay.
        let none = no_structured.replace("Salary: the expected annual salary", "Range: the expected annual");
        assert_eq!(to_job(tm, &posting(&none), &[]).unwrap().compensation.min, None);
    }
}
