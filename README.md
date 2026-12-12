# job-scraper

A Rust scraper that collects job posts and stores them in Postgres (hosted on Supabase), run with Docker Compose.

| Source | What it scrapes | How |
|---|---|---|
| `apple` | jobs.apple.com, US postings (~4,800) | the site's JSON search and job-detail API |
| `google` | Google careers, US postings (~1,600 of ~2,900 worldwide) | the published jobs sitemap, then each job page's embedded data (Google's robots.txt disallows paging through search results but allows job pages) |

Put the database connection string in `.env` (git-ignored); percent-encode special characters in the password:

```bash
DATABASE_URL=postgresql://postgres:<password>@db.<project>.supabase.co:5432/postgres?sslmode=require
```

The scraper creates the `jobs` table on first run. Any Postgres works; for Supabase's IPv6-only direct host the scraper runs on the host network (`network_mode: host`).

```bash
docker compose up --build                         # full run, all sources: about 1h10m (Apple ~1h, Google ~6 min)
SOURCES=google docker compose run --rm scraper    # one source only
MAX_PAGES=2 docker compose up --build             # quick test: 40 jobs per source
```

Query the results in the Supabase SQL editor or Table editor, or from a shell:

```bash
set -a && . ./.env && set +a && docker run --rm --network host postgres:17 psql "$DATABASE_URL" -c "SELECT company, title, years_experience, compensation_min, compensation_max, url FROM jobs LIMIT 20;"
```

Row-level security is enabled on `jobs` with no policies, so Supabase's public web API (anon/authenticated keys) can't read or write it; the database owner login used here can. Add a policy if you want the API to read it.

## Table `jobs`

| column | Apple | Google |
|---|---|---|
| `company` | `apple` | `google` |
| `title` | `postingTitle` | job title |
| `summary` | `jobSummary` | "About the job", without the pay line |
| `years_experience` | highest "N years" in minimum qualifications (falls back to preferred, then description) | highest "N years" in minimum qualifications (falls back to all qualifications) |
| `compensation_min` / `_max` | base pay range from "Pay & Benefits" | US base salary range from the pay line |
| `compensation_text` | the sentence the range came from | same |
| `location` | first location | all locations, `; `-separated |
| `url`, `posted_at` | job page, posting date | job page, posting date |
| `first_seen_at`, `scraped_at` | first and latest time the job was scraped | same |

Rows are upserted on `(company, external_id)`, so rerunning refreshes existing jobs instead of duplicating them. Jobs that disappear from a site stay in the table with an old `scraped_at`.

Compensation is stored as published: a few postings (mostly Apple hourly roles) give `$/hr` figures, which you can spot by `/hr` in `compensation_text`. Postings without a pay range or a stated number of years have `NULL` there.

## Settings (environment)

| variable | default | meaning |
|---|---|---|
| `SOURCES` | `apple,google` | sources to run, in order |
| `MAX_PAGES` | `0` (all) | per source, in pages of 20 jobs |
| `CONCURRENCY` | `4` | parallel requests |
| `REQUEST_DELAY_MS` | `250` | pause before each job request |
| `SCRAPE_INTERVAL_HOURS` | `0` (run once) | rescrape on a loop inside the container |
| `APPLE_LOCATIONS` | `postLocation-USA` | Apple location filter |
| `GOOGLE_COUNTRIES` | `US` | ISO country codes to keep from Google (empty = all) |
| `DATABASE_URL` | (required, from `.env`) | Postgres connection string |

## Adding a company

Add `src/sources/<company>.rs` with a `scrape(&Config, &PgPool)` function that builds `Job`s, register it in the `sources` module and the `match` in `main.rs`, and add the name to `SOURCES`.
