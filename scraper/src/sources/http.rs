//! HTTP shared by the sources.

use anyhow::{anyhow, Result};
use reqwest::{Client, StatusCode};
use std::time::Duration;

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) job-scraper/0.1")
        .build()?)
}

/// GET with retries and backoff for transient failures; a 404 is an empty body.
pub async fn fetch(client: &Client, url: &str) -> Result<String> {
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
