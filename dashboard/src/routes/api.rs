use laravel::prelude::*;
use serde_json::json;

use crate::http::handlers::experience_pay;

pub fn routes(route: &mut Router) {
    route.get("/version", async || Json(json!({ "laravel": laravel::VERSION })));
    route.get("/experience-pay", experience_pay::index);
}
