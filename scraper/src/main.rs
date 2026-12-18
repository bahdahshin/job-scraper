mod db;
mod extract;
mod sources {
    pub mod amazon;
    pub mod anthropic;
    pub mod ashby;
    pub mod apple;
    pub mod google;
    mod http;
    pub mod microsoft;
    pub mod netflix;
    pub mod nvidia;
    pub mod xai;
}

use anyhow::{bail, Context, Result};
use sqlx::postgres::PgPoolOptions;
use std::{env, time::Duration};

/// One posting, in the shape every source produces.
#[derive(Debug)]
pub struct Job {
    pub company: String,
    pub external_id: String,
    pub title: String,
    pub summary: Option<String>,
    pub years_experience: Option<i32>,
    pub compensation: extract::Compensation,
    pub location: Option<String>,
    pub url: Option<String>,
    /// RFC 3339 timestamp, as the source reports it.
    pub posted_at: Option<String>,
}

pub struct Config {
    database_url: String,
    sources: Vec<String>,
    /// 0 = every page.
    max_pages: u32,
    concurrency: usize,
    delay: Duration,
    apple_locations: Vec<String>,
    /// ISO country codes to keep from Google's worldwide list; empty = all.
    google_countries: Vec<String>,
    /// ISO country codes to keep from the other boards; empty = all. Amazon is US-only.
    countries: Vec<String>,
    /// 0 = run once and exit.
    interval: Duration,
}

impl Config {
    fn from_env() -> Result<Self> {
        let var = |k: &str, d: &str| env::var(k).unwrap_or_else(|_| d.to_string());
        let list = |s: String| -> Vec<String> {
            s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
        };
        Ok(Self {
            database_url: env::var("DATABASE_URL").context("DATABASE_URL is not set")?,
            sources: list(var("SOURCES", "apple")),
            max_pages: var("MAX_PAGES", "0").parse()?,
            concurrency: var("CONCURRENCY", "4").parse::<usize>()?.max(1),
            delay: Duration::from_millis(var("REQUEST_DELAY_MS", "250").parse()?),
            apple_locations: list(var("APPLE_LOCATIONS", "postLocation-USA")),
            google_countries: list(var("GOOGLE_COUNTRIES", "US")),
            countries: list(var("COUNTRIES", "US")),
            interval: Duration::from_secs(var("SCRAPE_INTERVAL_HOURS", "0").parse::<u64>()? * 3600),
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env()?;

    // Postgres may still be starting even after the healthcheck; retry for a bit.
    let pool = {
        let mut attempt = 0;
        loop {
            match PgPoolOptions::new().max_connections(5).connect(&cfg.database_url).await {
                Ok(p) => break p,
                Err(e) if attempt < 10 => {
                    attempt += 1;
                    eprintln!("database not ready ({e}); retrying");
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
                Err(e) => return Err(e).context("connecting to Postgres"),
            }
        }
    };
    db::migrate(&pool).await.context("creating schema")?;

    loop {
        for source in &cfg.sources {
            let saved = match source.as_str() {
                "apple" => sources::apple::scrape(&cfg, &pool).await,
                "google" => sources::google::scrape(&cfg, &pool).await,
                "anthropic" => sources::anthropic::scrape(&cfg, &pool).await,
                "nvidia" => sources::nvidia::scrape(&cfg, &pool).await,
                "amazon" => sources::amazon::scrape(&cfg, &pool).await,
                "microsoft" => sources::microsoft::scrape(&cfg, &pool).await,
                "netflix" => sources::netflix::scrape(&cfg, &pool).await,
                "xai" => sources::xai::scrape(&cfg, &pool).await,
                other => match sources::ashby::board(other) {
                    Some(board) => sources::ashby::scrape(&cfg, &pool, board).await,
                    None => bail!("unknown source {other:?}"),
                },
            };
            match saved {
                Ok(n) => println!("{source}: saved {n} jobs"),
                Err(e) => eprintln!("{source}: failed: {e:#}"),
            }
        }
        if cfg.interval.is_zero() {
            break;
        }
        println!("next run in {}h", cfg.interval.as_secs() / 3600);
        tokio::time::sleep(cfg.interval).await;
    }
    Ok(())
}
