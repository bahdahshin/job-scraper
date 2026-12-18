use laravel::db;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Company {
    Amazon,
    Anthropic,
    Apple,
    Cohere,
    Google,
    Microsoft,
    Mistral,
    Netflix,
    Nvidia,
    Openai,
    Reflection,
    ThinkingMachines,
    Xai,
}

impl Company {
    fn as_str(self) -> &'static str {
        match self {
            Company::Amazon => "amazon",
            Company::Anthropic => "anthropic",
            Company::Apple => "apple",
            Company::Cohere => "cohere",
            Company::Google => "google",
            Company::Microsoft => "microsoft",
            Company::Mistral => "mistral",
            Company::Netflix => "netflix",
            Company::Nvidia => "nvidia",
            Company::Openai => "openai",
            Company::Reflection => "reflection",
            Company::ThinkingMachines => "thinking_machines",
            Company::Xai => "xai",
        }
    }
}

/// A group of companies charted together.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    BigTech,
    AiLabs,
}

impl Category {
    fn companies(self) -> &'static [Company] {
        match self {
            Category::BigTech => &[
                Company::Amazon,
                Company::Apple,
                Company::Google,
                Company::Microsoft,
                Company::Netflix,
                Company::Nvidia,
            ],
            Category::AiLabs => &[
                Company::Anthropic,
                Company::Cohere,
                Company::Mistral,
                Company::Openai,
                Company::Reflection,
                Company::ThinkingMachines,
                Company::Xai,
            ],
        }
    }
}

#[laravel::query]
pub struct ExperiencePayFilters {
    /// Takes precedence over `category`.
    pub company: Option<Company>,
    pub category: Option<Category>,
    /// Years of experience backed by fewer postings than this are left out; a
    /// median of two or three jobs is noise.
    #[default = 5]
    #[validate(min_value(1))]
    pub min_jobs: i64,
    /// A `YYYY-MM` month; only postings dated in that month are counted.
    pub month: Option<String>,
}

impl ExperiencePayFilters {
    /// The company, else the category's companies comma-separated for
    /// string_to_array (one bind whatever the group's size).
    fn companies(&self) -> (Option<&'static str>, Option<String>) {
        let company = self.company.map(Company::as_str);
        let category = self
            .category
            .filter(|_| company.is_none())
            .map(|c| c.companies().iter().map(|&c| c.as_str()).collect::<Vec<_>>().join(","));
        (company, category)
    }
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
        let (company, category) = filters.companies();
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
               AND coalesce(compensation_text, '') NOT ILIKE '%(/mo)%'
               AND coalesce(compensation_currency, 'USD') = 'USD'
               AND ({company}::text IS NULL OR company = {company}::text)
               AND ({category}::text IS NULL OR company = ANY(string_to_array({category}::text, ',')))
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
        let (company, category) = filters.companies();

        let rows = db::query!(
            "SELECT to_char(coalesce(posted_at, first_seen_at) AT TIME ZONE 'UTC', 'YYYY-MM') AS month,
                    count(*) AS jobs
             FROM jobs
             WHERE years_experience IS NOT NULL
               AND compensation_min IS NOT NULL
               AND compensation_max >= 10000
               AND coalesce(compensation_text, '') NOT ILIKE '%/hr%'
               AND coalesce(compensation_text, '') NOT ILIKE '%(/mo)%'
               AND coalesce(compensation_currency, 'USD') = 'USD'
               AND ({company}::text IS NULL OR company = {company}::text)
               AND ({category}::text IS NULL OR company = ANY(string_to_array({category}::text, ',')))
             GROUP BY 1
             ORDER BY 1"
        )
        .select_as::<Self>()
        .await?;

        Ok(rows)
    }
}
