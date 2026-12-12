# job-scraper

A Rust scraper that collects job posts and stores them in Postgres, run with Docker Compose. Apple (jobs.apple.com, US postings) is the only source so far.

```bash
docker compose up --build            # full run: ~4,800 Apple postings, roughly 10–20 min
MAX_PAGES=2 docker compose up --build   # quick test: 40 postings
```

Query the results:

```bash
docker compose exec db psql -U jobs -d jobs -c "SELECT title, years_experience, compensation_min, compensation_max FROM jobs LIMIT 20;"
```

## Table `jobs`

| column | source (Apple) |
|---|---|
| `title` | `postingTitle` |
| `summary` | `jobSummary` |
| `years_experience` | highest "N+ years" in minimum qualifications (falls back to preferred qualifications, then description) |
| `compensation_min` / `_max` | base pay range parsed from the "Pay & Benefits" section |
| `compensation_text` | the sentence the range came from |
| `location`, `url`, `posted_at` | from the search result |

Rows are upserted on `(company, external_id)`, so rerunning refreshes existing jobs instead of duplicating them. Many retail postings publish no pay range; those rows have `NULL` compensation.

## Settings (environment)

`MAX_PAGES` (0 = all), `CONCURRENCY` (default 4), `REQUEST_DELAY_MS` (default 250), `SCRAPE_INTERVAL_HOURS` (0 = run once), `POSTGRES_USER`/`POSTGRES_PASSWORD`/`POSTGRES_DB`/`POSTGRES_PORT`.

## Adding a company

Add `src/sources/<company>.rs` with a `scrape(&Config, &PgPool)` function that builds `Job`s, register it in the `sources` module and the `match` in `main.rs`, and add the name to `SOURCES`.
