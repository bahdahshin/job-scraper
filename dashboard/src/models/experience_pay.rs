use laravel::db;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Company {
    Anthropic,
    Apple,
    Google,
    Nvidia,
    Openai,
}

impl Company {
    fn as_str(self) -> &'static str {
        match self {
            Company::Anthropic => "anthropic",
            Company::Apple => "apple",
            Company::Google => "google",
            Company::Nvidia => "nvidia",
            Company::Openai => "openai",
        }
    }
}

#[laravel::query]
pub struct ExperiencePayFilters {
    pub company: Option<Company>,
    /// Years of experience backed by fewer postings than this are left out; a
    /// median of two or three jobs is noise.
    #[default = 5]
    #[validate(min_value(1))]
    pub min_jobs: i64,
    /// A `YYYY-MM` month; only postings dated in that month are counted.
    pub month: Option<String>,
}

/// Median advertised pay range for one "years of experience" value.
#[derive(Debug, Serialize, db::FromRow)]
pub struct ExperiencePay {
    pub years: i32,
    pub jobs: i64,
    pub median_min: f64,
    pub median_max: f64,
}

impl ExperiencePay {
    /// Groups the scraped `jobs` table by years of experience. Hourly rates are
    /// excluded so they don't read as $30 salaries, and only US dollar pay counts.
    pub async fn by_years(filters: &ExperiencePayFilters) -> laravel::Result<Vec<Self>> {
        let company = filters.company.map(Company::as_str);
        let min_jobs = filters.min_jobs;
        let month = filters.month.as_deref();

        let rows = db::query!(
            "SELECT years_experience AS years,
                    count(*) AS jobs,
                    percentile_cont(0.5) WITHIN GROUP (ORDER BY compensation_min)::float8 AS median_min,
                    percentile_cont(0.5) WITHIN GROUP (ORDER BY compensation_max)::float8 AS median_max
             FROM jobs
             WHERE years_experience IS NOT NULL
               AND compensation_min IS NOT NULL
               AND compensation_max >= 10000
               AND coalesce(compensation_text, '') NOT ILIKE '%/hr%'
               AND coalesce(compensation_currency, 'USD') = 'USD'
               AND ({company}::text IS NULL OR company = {company}::text)
               AND ({month}::text IS NULL OR to_char(coalesce(posted_at, first_seen_at) AT TIME ZONE 'UTC', 'YYYY-MM') = {month}::text)
             GROUP BY years_experience
             HAVING count(*) >= {min_jobs}
             ORDER BY years_experience"
        )
        .select_as::<Self>()
        .await?;

        Ok(rows)
    }
}

/// A month that has charted postings, for the dashboard's month scroller.
#[derive(Debug, Serialize, db::FromRow)]
pub struct PostingMonth {
    /// `YYYY-MM`
    pub month: String,
    pub jobs: i64,
}

impl PostingMonth {
    /// Months are dated by when a job was posted, or first scraped when the
    /// source gives no posting date. Counts the same postings the chart does.
    pub async fn all(filters: &ExperiencePayFilters) -> laravel::Result<Vec<Self>> {
        let company = filters.company.map(Company::as_str);

        let rows = db::query!(
            "SELECT to_char(coalesce(posted_at, first_seen_at) AT TIME ZONE 'UTC', 'YYYY-MM') AS month,
                    count(*) AS jobs
             FROM jobs
             WHERE years_experience IS NOT NULL
               AND compensation_min IS NOT NULL
               AND compensation_max >= 10000
               AND coalesce(compensation_text, '') NOT ILIKE '%/hr%'
               AND coalesce(compensation_currency, 'USD') = 'USD'
               AND ({company}::text IS NULL OR company = {company}::text)
             GROUP BY 1
             ORDER BY 1"
        )
        .select_as::<Self>()
        .await?;

        Ok(rows)
    }
}
