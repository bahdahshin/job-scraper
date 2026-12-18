use laravel::db;
use laravel::testing::prelude::*;

async fn seed_jobs() {
    db::query!(
        "CREATE TABLE jobs (
             company TEXT NOT NULL,
             years_experience INTEGER,
             compensation_min NUMERIC(12, 2),
             compensation_max NUMERIC(12, 2),
             compensation_text TEXT,
             compensation_currency TEXT DEFAULT 'USD',
             posted_at TIMESTAMPTZ,
             first_seen_at TIMESTAMPTZ NOT NULL DEFAULT '2026-12-01'
         );
         INSERT INTO jobs (company, years_experience, compensation_min, compensation_max, compensation_text) VALUES
             ('apple', 3, 100000, 200000, 'between $100,000 and $200,000'),
             ('apple', 3, 120000, 220000, 'between $120,000 and $220,000'),
             ('google', 3, 140000, 240000, 'US: $140000 - $240000'),
             ('apple', 3, 25, 35, 'between $25.00 and $35.00/hr'),
             ('apple', 5, 150000, 250000, 'between $150,000 and $250,000'),
             ('apple', NULL, 90000, 190000, 'between $90,000 and $190,000'),
             ('apple', 4, NULL, NULL, NULL);
         INSERT INTO jobs VALUES ('openai', 3, 150000, 200000, '£150K – £200K', 'GBP');"
    )
    .unprepared()
    .await
    .unwrap();
}

#[laravel::test]
async fn medians_are_grouped_by_years_without_hourly_rates(app: Application) {
    seed_jobs().await;

    app.get("/api/experience-pay?min_jobs=1")
        .await
        .assert_ok()
        .assert_exact_json(json!([
            { "years": 3, "jobs": 3, "median_min": 120000.0, "median_max": 220000.0 },
            { "years": 5, "jobs": 1, "median_min": 150000.0, "median_max": 250000.0 },
        ]));
}

#[laravel::test]
async fn filters_by_company_and_minimum_jobs(app: Application) {
    seed_jobs().await;

    app.get("/api/experience-pay?company=google&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 1, "median_min": 140000.0, "median_max": 240000.0 },
        ]));

    app.get("/api/experience-pay?min_jobs=2")
        .await
        .assert_json_count(1)
        .assert_json_path("0.years", 3);
}

#[laravel::test]
async fn openai_and_anthropic_count_only_dollar_pay(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('openai', 3, 207000, 285000, '$207K – $285K • Offers Equity', 'USD'),
             ('anthropic', 3, 190000, 235000, 'Annual Salary: $190,000—$235,000 USD', 'USD');"
    )
    .unprepared()
    .await
    .unwrap();

    app.get("/api/experience-pay?company=openai&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 1, "median_min": 207000.0, "median_max": 285000.0 },
        ]));

    app.get("/api/experience-pay?company=anthropic&min_jobs=1")
        .await
        .assert_json_count(1)
        .assert_json_path("0.median_max", 235000.0);
}

#[laravel::test]
async fn nvidia_counts_salaries_but_not_intern_hourly_rates(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('nvidia', 8, 187500, 442000, '187,500 USD – 364,000 USD for Level 4; and 232,500 USD – 442,000 USD for Level 5.', 'USD'),
             ('nvidia', 8, 20, 71, 'The expected hourly rate for this position is 20 USD – 71 USD. (/hr)', 'USD');"
    )
    .unprepared()
    .await
    .unwrap();

    app.get("/api/experience-pay?company=nvidia&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 8, "jobs": 1, "median_min": 187500.0, "median_max": 442000.0 },
        ]));
}

#[laravel::test]
async fn the_dashboard_charts_every_year(app: Application) {
    seed_jobs().await;

    app.get("/?company=apple")
        .await
        .assert_inertia()
        .component("Dashboard")
        .equals("company", "apple")
        // Every year, however few postings back it: here two and one.
        .equals(
            "points",
            json!([
                { "years": 3, "jobs": 2, "median_min": 110000.0, "median_max": 210000.0 },
                { "years": 5, "jobs": 1, "median_min": 150000.0, "median_max": 250000.0 },
            ]),
        )
        .has("months");
}

#[laravel::test]
async fn filters_by_posting_month(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('google', 3, 300000, 400000, '$300,000 - $400,000', 'USD', '2026-10-15T12:00:00Z', '2026-12-01'),
             ('google', 7, 310000, 410000, '$310,000 - $410,000', 'USD', NULL, '2026-11-03');"
    )
    .unprepared()
    .await
    .unwrap();

    app.get("/api/experience-pay?month=2026-10&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 1, "median_min": 300000.0, "median_max": 400000.0 },
        ]));

    app.get("/api/experience-pay?month=2026-11&min_jobs=1")
        .await
        .assert_json_count(1)
        .assert_json_path("0.years", 7);

    app.get("/?month=2026-10")
        .await
        .assert_inertia()
        .equals("month", "2026-10")
        .equals(
            "months",
            json!([
                { "month": "2026-10", "jobs": 1 },
                { "month": "2026-11", "jobs": 1 },
                { "month": "2026-12", "jobs": 4 },
            ]),
        );
}

#[laravel::test]
async fn amazon_microsoft_and_netflix_can_be_charted(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('amazon', 3, 143700, 213800, 'USA, WA, Seattle - 143,700.00 - 194,400.00 USD annually', 'USD'),
             ('amazon', 2, 22, 31, 'USA, TX, Austin - 22.00 - 31.00 USD hourly (/hr)', 'USD'),
             ('microsoft', 4, 119800, 234700, 'The typical base pay range for this role across the U.S. is USD $119,800 - $234,700 per year.', 'USD'),
             ('microsoft', 4, 6810, 13480, 'The base pay range for this internship is USD $6,810 - $13,480 per month. (/mo)', 'USD'),
             ('netflix', 3, 500000, 860000, 'The range for this role is $500,000.00 - $860,000.00.', 'USD');"
    )
    .unprepared()
    .await
    .unwrap();

    app.get("/api/experience-pay?company=amazon&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 1, "median_min": 143700.0, "median_max": 213800.0 },
        ]));

    // The monthly intern pay is left out, from the chart and the month list.
    app.get("/?company=microsoft")
        .await
        .assert_inertia()
        .equals("months", json!([{ "month": "2026-12", "jobs": 1 }]));

    app.get("/api/experience-pay?company=microsoft&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 4, "jobs": 1, "median_min": 119800.0, "median_max": 234700.0 },
        ]));

    for company in ["microsoft", "netflix"] {
        app.get(format!("/api/experience-pay?company={company}&min_jobs=1"))
            .await
            .assert_json_count(1);
    }
}

#[laravel::test]
async fn big_tech_charts_its_companies_together(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('microsoft', 3, 160000, 260000, 'USD $160,000 - $260,000 per year.', 'USD'),
             ('anthropic', 3, 300000, 400000, 'Annual Salary: $300,000—$400,000 USD', 'USD');"
    )
    .unprepared()
    .await
    .unwrap();

    // Apple and Google from the seed, plus Microsoft; not Anthropic.
    app.get("/api/experience-pay?category=big_tech&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 4, "median_min": 130000.0, "median_max": 230000.0 },
            { "years": 5, "jobs": 1, "median_min": 150000.0, "median_max": 250000.0 },
        ]));

    // A company narrows the group.
    app.get("/api/experience-pay?category=big_tech&company=microsoft&min_jobs=1")
        .await
        .assert_json_count(1)
        .assert_json_path("0.median_max", 260000.0);

    // The month list counts the same postings: Apple ×3, Google, Microsoft.
    app.get("/?category=big_tech")
        .await
        .assert_inertia()
        .equals("category", "big_tech")
        .equals("months", json!([{ "month": "2026-12", "jobs": 5 }]));
}

#[laravel::test]
async fn ai_labs_charts_its_companies_together(app: Application) {
    seed_jobs().await;
    db::query!(
        "INSERT INTO jobs VALUES
             ('anthropic', 3, 300000, 400000, 'Annual Salary: $300,000—$400,000 USD', 'USD'),
             ('xai', 3, 180000, 330000, '$180,000 - $330,000 USD', 'USD'),
             ('thinking_machines', 3, 400000, 500000, 'the expected annual salary range for this position is $400,000 - $500,000 USD.', 'USD'),
             ('xai', 3, 35, 45, 'US-based candidates: $35/hour - $45/hour (/hr)', 'USD');"
    )
    .unprepared()
    .await
    .unwrap();

    // Anthropic, xAI and Thinking Machines; not Apple or Google from the seed,
    // OpenAI's pound salary or xAI's hourly tutors.
    app.get("/api/experience-pay?category=ai_labs&min_jobs=1")
        .await
        .assert_exact_json(json!([
            { "years": 3, "jobs": 3, "median_min": 300000.0, "median_max": 400000.0 },
        ]));

    app.get("/api/experience-pay?company=thinking_machines&min_jobs=1")
        .await
        .assert_json_count(1)
        .assert_json_path("0.median_max", 500000.0);
}
