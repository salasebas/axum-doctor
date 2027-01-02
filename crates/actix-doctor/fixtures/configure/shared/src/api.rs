use actix_web::web::{self, get, scope};

use crate::reexported;

pub fn config(cfg: &mut web::ServiceConfig) {
    cfg.service(scope("/shared").route("/x", get().to(reexported)));
}
