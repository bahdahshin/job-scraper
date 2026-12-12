use crate::Job;
use sqlx::PgPool;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS jobs (
    id                    BIGSERIAL PRIMARY KEY,
    company               TEXT        NOT NULL,
    external_id           TEXT        NOT NULL,
    title                 TEXT        NOT NULL,
    summary               TEXT,
    years_experience      INTEGER,
    compensation_min      NUMERIC(12, 2),
    compensation_max      NUMERIC(12, 2),
    compensation_currency TEXT,
    compensation_text     TEXT,
    location              TEXT,
    url                   TEXT,
    posted_at             TIMESTAMPTZ,
    first_seen_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    scraped_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (company, external_id)
);
CREATE INDEX IF NOT EXISTS jobs_company_idx ON jobs (company);
-- Supabase serves public tables through its web API; with RLS on and no
-- policies, that API can't touch the table, while the owner (this scraper's
-- login) still can. Harmless on plain Postgres.
ALTER TABLE jobs ENABLE ROW LEVEL SECURITY;
"#;

pub async fn migrate(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(SCHEMA).execute(pool).await?;
    Ok(())
}

/// Insert a job, or refresh it if this company/id was scraped before.
pub async fn upsert(pool: &PgPool, job: &Job) -> sqlx::Result<()> {
    sqlx::query(
        r#"
        INSERT INTO jobs (company, external_id, title, summary, years_experience,
                          compensation_min, compensation_max, compensation_currency,
                          compensation_text, location, url, posted_at)
        VALUES ($1, $2, $3, $4, $5, $6::float8::numeric, $7::float8::numeric, $8, $9, $10, $11,
                $12::text::timestamptz)
        ON CONFLICT (company, external_id) DO UPDATE SET
            title                 = EXCLUDED.title,
            summary               = EXCLUDED.summary,
            years_experience      = EXCLUDED.years_experience,
            compensation_min      = EXCLUDED.compensation_min,
            compensation_max      = EXCLUDED.compensation_max,
            compensation_currency = EXCLUDED.compensation_currency,
            compensation_text     = EXCLUDED.compensation_text,
            location              = EXCLUDED.location,
            url                   = EXCLUDED.url,
            posted_at             = EXCLUDED.posted_at,
            scraped_at            = now()
        "#,
    )
    .bind(&job.company)
    .bind(&job.external_id)
    .bind(&job.title)
    .bind(&job.summary)
    .bind(job.years_experience)
    .bind(job.compensation.min)
    .bind(job.compensation.max)
    .bind(&job.compensation.currency)
    .bind(&job.compensation.text)
    .bind(&job.location)
    .bind(&job.url)
    .bind(&job.posted_at)
    .execute(pool)
    .await?;
    Ok(())
}
