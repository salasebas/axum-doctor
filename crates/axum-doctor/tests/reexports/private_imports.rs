use super::{app, assert_handlers, resolved_handlers};

#[test]
fn private_imports_are_visible_to_descendants() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "use self::users::list; mod routes { APP }",
            "super::list",
            Some("users::list"),
        ),
        (
            "use self::users::list; mod routes { use super::*; APP }",
            "list",
            Some("users::list"),
        ),
        (
            "use self::users::*; mod routes { APP }",
            "super::list",
            Some("users::list"),
        ),
        (
            "mod api { use super::users::list; } mod routes { APP }",
            "super::api::list",
            None,
        ),
    ])
}

#[test]
fn method_imports_do_not_shadow_module_handlers() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[(
        "use self::users::*;
        struct Server;
        impl Server { fn run() { use self::admins::list; let _ = list; } }
        mod routes { APP }",
        "super::list",
        Some("users::list"),
    )])
}

#[test]
fn private_imports_stay_in_their_cargo_target() -> Result<(), Box<dyn std::error::Error>> {
    let other = "mod users { pub fn list() {} } use users::list;";
    assert_eq!(
        resolved_handlers(&[
            ("src/lib.rs", "mod routes;"),
            ("src/routes.rs", &app("super::list")),
            ("src/main.rs", other),
            ("tests/api.rs", other),
        ])?,
        [("src/routes.rs".to_owned(), None)]
    );
    Ok(())
}

#[test]
fn macro_imports_do_not_compete_with_handlers() -> Result<(), Box<dyn std::error::Error>> {
    assert_handlers(&[
        (
            "mod logging { macro_rules! emit { () => {} } pub(crate) use emit as list; }
            use self::logging::list;
            mod routes { use super::*; use super::users::*; APP }",
            "list",
            Some("users::list"),
        ),
        (
            "mod logging { macro_rules! list { () => {} } pub(crate) use list; }
            use self::logging::list;
            mod routes { use super::*; use super::users::*; APP }",
            "list",
            Some("users::list"),
        ),
        (
            "mod logging {
                macro_rules! emit { () => {} }
                pub async fn list() {}
                pub(crate) use emit as list;
            }
            use self::logging::list;
            mod routes { use super::*; use super::users::*; APP }",
            "list",
            None,
        ),
        (
            "use unknown::list;
            mod routes { use super::*; use super::users::*; APP }",
            "list",
            None,
        ),
    ])
}
