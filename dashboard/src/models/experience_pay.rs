use laravel::db;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Company {
    Amazon,
    Anthropic,
    Apple,
    Google,
    Microsoft,
    Netflix,
    Nvidia,
    Openai,
}

impl Company {
    fn as_str(self) -> &'static str {
        match self {
            Company::Amazon => "amazon",
            Company::Anthropic => "anthropic",
            Company::Apple => "apple",
            Company::Google => "google",
            Company::Microsoft => "microsoft",
            Company::Netflix => "netflix",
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
    /// Groups the scraped `jobs` table by years of experience. Hourly and monthly
    /// (intern) rates are excluded so they don't read as $30 or $8,000 salaries,
    /// and only US dollar pay counts.
    pub async fn by_years(filters: &ExperiencePayFilters) -> laravel::Result<Vec<Self>> {
        let company = filters.company.map(Company::as_str);
        let min_jobs = filters.min_jobs;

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
               AND coalesce(compensation_text, '') NOT ILIKE '%(/mo)%'
               AND coalesce(compensation_currency, 'USD') = 'USD'
               AND ({company}::text IS NULL OR company = {company}::text)
             GROUP BY years_experience
             HAVING count(*) >= {min_jobs}
             ORDER BY years_experience"
        )
        .select_as::<Self>()
        .await?;

        Ok(rows)
    }
}
