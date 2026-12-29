mod users;
pub mod v1;

pub use users::nested::health as nested_health;
pub use users::{create as create_user, detail as reexported_detail, list as list_users};

pub async fn unused_api_handler() -> &'static str {
    "unused"
}
