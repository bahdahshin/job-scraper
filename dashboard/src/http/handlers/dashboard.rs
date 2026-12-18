use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::{ExperiencePay, ExperiencePayFilters, PostingMonth};

pub async fn show(Query(mut filters): Query<ExperiencePayFilters>) -> laravel::Result<Page> {
    // The chart shows every year; its tooltip gives each point's posting count.
    filters.min_jobs = 1;
    let points = ExperiencePay::by_years(&filters).await?;
    let months = PostingMonth::all(&filters).await?;

    Ok(inertia::render(
        "Dashboard",
        props! {
            points,
            company => filters.company,
            category => filters.category,
            month => filters.month,
            months,
        },
    ))
}
