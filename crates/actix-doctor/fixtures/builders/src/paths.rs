use actix_web::{web, Scope};

use super::list;

const BASE: &str = "/paths";
pub const ITEM: &str = concat!("/items", "/{id}");

struct Endpoints;

impl Endpoints {
    const SEARCH: &'static str = "/search";
}

pub fn routes() -> Scope {
    const LOCAL: &str = "/local";
    let prefix = "/v2";
    let versioned = format!("{BASE}{}", prefix);
    web::scope(&versioned)
        .route(self::ITEM, web::get().to(list))
        .route(Endpoints::SEARCH, web::get().to(list))
        .route(LOCAL, web::get().to(list))
        .route(&format!("{prefix}/{{name}}"), web::get().to(list))
        .route(&std::env::var("ROUTE").unwrap(), web::get().to(list))
}
