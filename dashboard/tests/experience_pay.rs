use laravel::db;
use laravel::testing::prelude::*;

async fn seed_jobs() {
    db::query!(
        "CREATE TABLE jobs (
             company TEXT NOT NULL,
             years_experience INTEGER,
             compensation_min NUMERIC(12, 2),
             compensation_max NUMERIC(12, 2),
             compensation_text TEXT
         );
         INSERT INTO jobs VALUES
             ('apple', 3, 100000, 200000, 'between $100,000 and $200,000'),
             ('apple', 3, 120000, 220000, 'between $120,000 and $220,000'),
             ('google', 3, 140000, 240000, 'US: $140000 - $240000'),
             ('apple', 3, 25, 35, 'between $25.00 and $35.00/hr'),
             ('apple', 5, 150000, 250000, 'between $150,000 and $250,000'),
             ('apple', NULL, 90000, 190000, 'between $90,000 and $190,000'),
             ('apple', 4, NULL, NULL, NULL);"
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
async fn the_dashboard_renders_the_chart_data(app: Application) {
    seed_jobs().await;

    app.get("/?company=apple")
        .await
        .assert_inertia()
        .component("Dashboard")
        .equals("company", "apple")
        .equals("minJobs", 5)
        .has("points");
}
