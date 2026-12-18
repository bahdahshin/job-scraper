use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::{ExperiencePay, ExperiencePayFilters};

pub async fn show(Query(filters): Query<ExperiencePayFilters>) -> laravel::Result<Page> {
    let points = ExperiencePay::by_years(&filters).await?;

    Ok(inertia::render(
        "Dashboard",
        props! {
            points,
            company => filters.company,
            category => filters.category,
            minJobs => filters.min_jobs,
        },
    ))
}
