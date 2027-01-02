use super::{assert_crate_handlers, finding_files, project, HANDLERS};
use axum_doctor::{unstable::build_project_snapshot, Confidence};

#[test]
fn block_items_prevent_guesses_from_imports() -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        ("", "use crate::admins::*; async fn list() {}", "list"),
        ("use crate::admins::list;", "async fn list() {}", "list"),
        (
            "use crate::admins::list;",
            "const list: fn() = || {};",
            "list",
        ),
        (
            "use crate::admins::list;",
            "static list: fn() = || {};",
            "list",
        ),
        (
            "use crate::admins as api;",
            "mod api { pub async fn list() {} }",
            "api::list",
        ),
        (
            "",
            "mod users { pub async fn list() {} } use users::list;",
            "list",
        ),
        (
            "use crate::admins::list;",
            "let (list, _) = (crate::users::list, 1);",
            "list",
        ),
    ]
    .map(|(outer, inner, handler)| {
        let source = format!(
            "{HANDLERS}
            fn app() -> axum::Router {{
                {outer}
                {{ {inner} axum::Router::new().route(\"/\", axum::routing::get({handler})) }}
            }}"
        );
        (source, None)
    });
    assert_crate_handlers(&cases)
}

#[test]
fn a_let_binding_shadows_only_subsequent_uses_in_its_scope(
) -> Result<(), Box<dyn std::error::Error>> {
    let source = format!(
        "{HANDLERS}
        fn app() -> axum::Router {{
            use crate::admins::list;
            let router = axum::Router::new().route(\"/before\", axum::routing::get(list));
            let list = crate::users::list;
            let router = router.route(\"/after\", axum::routing::get(list));
            {{ use crate::users::list; router.route(\"/inner\", axum::routing::get(list)) }}
        }}"
    );
    let (_temp, options) = project(&[("src/lib.rs", &source)])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    let mut routes = snapshot
        .route_index
        .routes
        .iter()
        .map(|r| {
            (
                r.path.as_str(),
                r.handler_qualified_path
                    .as_deref()
                    .filter(|_| r.confidence != Confidence::Low),
            )
        })
        .collect::<Vec<_>>();
    routes.sort();
    assert_eq!(
        routes,
        [
            ("/after", Some("users::list")),
            ("/before", Some("admins::list")),
            ("/inner", Some("users::list"))
        ]
    );
    Ok(())
}

#[test]
fn a_shadowed_handler_does_not_trigger_body_rules() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"
        mod admins { pub async fn list() { todo!(); } }
        fn app() -> axum::Router {
            use crate::admins::list as selected;
            let selected = || async {};
            axum::Router::new().route("/", axum::routing::get(selected))
        }"#;
    let (_temp, options) = project(&[("src/lib.rs", source)])?;
    assert!(finding_files(&options, "AXD8003")?.is_empty());
    Ok(())
}

#[test]
fn a_bare_handler_prefers_local_values_and_follows_renamed_functions(
) -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        ("list: H", "", None),
        ("", "let list = || async {};", None),
        ("", "let list = users::list;", Some("users::list")),
        (
            "",
            "let first = users::list; let list: fn() -> _ = first;",
            Some("users::list"),
        ),
        ("", "let list = list;", Some("list")),
        ("", "let list = users::list; let list = wrap(list);", None),
        ("users: H", "let list = users;", None),
        ("", "let mut list = users::list; list = other;", None),
        (
            "",
            "let list = users::list; use admins::list as other; { let list = || async {}; }",
            Some("users::list"),
        ),
    ]
    .map(|(params, bindings, expected)| {
        let source = format!(
            "{HANDLERS} pub async fn list() {{}}
            fn app<H>({params}) -> axum::Router {{
                {bindings}
                axum::Router::new().route(\"/\", axum::routing::get(list))
            }}"
        );
        (source, expected)
    });
    assert_crate_handlers(&cases)
}

#[test]
fn a_renamed_handler_keeps_its_body_findings() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"
        mod admins { pub async fn list() { todo!() } }
        fn app() -> axum::Router {
            let selected = admins::list;
            axum::Router::new().route("/", axum::routing::get(selected))
        }"#;
    let (_temp, options) = project(&[("src/lib.rs", source)])?;
    assert_eq!(finding_files(&options, "AXD8003")?, ["src/lib.rs"]);
    Ok(())
}

#[test]
fn importing_a_type_does_not_hide_a_function() -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        "pub type Handler = ();",
        "pub trait Handler {}",
        "pub struct Handler {}",
    ]
    .map(|item| {
        let source = format!(
            "{HANDLERS}
            mod types {{ {item} }}
            use users::list;
            fn app() -> axum::Router {{
                use crate::types::Handler as list;
                axum::Router::new().route(\"/\", axum::routing::get(list))
            }}"
        );
        (source, Some("users::list"))
    });
    assert_crate_handlers(&cases)
}

#[test]
fn nested_router_factories_follow_the_local_import() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"
        mod a { pub fn router() -> axum::Router { axum::Router::new().route("/one", axum::routing::get(one)) } async fn one() {} }
        mod b { pub fn router() -> axum::Router { axum::Router::new().route("/two", axum::routing::get(two)) } async fn two() {} }
        use a::router;
        fn app() -> axum::Router {
            use crate::b::router;
            axum::Router::new().nest("/n", router())
        }"#;
    let (_temp, options) = project(&[("src/lib.rs", source)])?;
    let (snapshot, _) = build_project_snapshot(&options)?;
    let nested = snapshot
        .route_index
        .routes
        .iter()
        .filter(|route| route.path.starts_with("/n/"))
        .map(|route| route.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(nested, ["/n/two"]);
    Ok(())
}

#[test]
fn local_globs_types_and_parameters_respect_value_bindings(
) -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        ("", "mod api { pub async fn list() {} } use api::*;", None),
        ("", "use axum::routing::*;", Some("users::list")),
        (
            "",
            "type Handler = (); use Handler as list;",
            Some("users::list"),
        ),
        ("list: fn()", "", None),
        (
            "list: fn()",
            "use crate::admins::list;",
            Some("admins::list"),
        ),
    ]
    .map(|(params, items, expected)| {
        let source = format!(
            "{HANDLERS}
            use users::list;
            fn app({params}) -> axum::Router {{
                {items}
                axum::Router::new().route(\"/\", axum::routing::get(list))
            }}"
        );
        (source, expected)
    });
    assert_crate_handlers(&cases)
}
