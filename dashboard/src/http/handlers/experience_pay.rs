use laravel::prelude::*;

use crate::models::{ExperiencePay, ExperiencePayFilters};

pub async fn index(
    Query(filters): Query<ExperiencePayFilters>,
) -> laravel::Result<Json<Vec<ExperiencePay>>> {
    Ok(Json(ExperiencePay::by_years(&filters).await?))
}
