use std::error::Error;

use crate::support::cases::check_cases;
use crate::support::findings;

type TestResult = Result<(), Box<dyn Error>>;

const AXUM_07: &str = "axum = '0.7'";
const AXUM_08: &str = "axum = '0.8'";
const BOTH: &str = "axum = '0.8'\nold = { package = 'axum', version = '0.7' }";

struct Case {
    name: &'static str,
    axum: &'static str,
    rule: &'static str,
    source: &'static str,
    expected: &'static [usize],
}

fn check(cases: &[Case]) -> TestResult {
    check_cases(
        cases,
        |case| case.name.to_owned(),
        |case, name| {
            let manifest = format!(
                "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
                 [dependencies]\n{}\n[workspace]\n",
                case.axum
            );
            let files = [
                ("Cargo.toml", manifest.as_str()),
                ("src/lib.rs", case.source),
            ];
            let lines = findings(&files, case.rule, "")?
                .iter()
                .filter_map(|finding| Some(finding.span.as_ref()?.line))
                .collect::<Vec<_>>();
            assert_eq!(lines, case.expected, "{name}");
            Ok(())
        },
    )
}

#[test]
fn repeated_methods_need_the_same_path_on_every_build() -> TestResult {
    check(&[
        Case {
            name: "cfg alternatives",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                let app = Router::new();
                #[cfg(feature = "a")]
                let app = app.route("/items", get(a));
                #[cfg(not(feature = "a"))]
                let app = app.route("/items", get(b));
                app
            }"#,
            expected: &[],
        },
        Case {
            name: "routers bound under cfg",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                #[cfg(feature = "a")]
                let left = Router::new();
                #[cfg(not(feature = "a"))]
                let left = items();
                #[cfg(not(feature = "a"))]
                let right = Router::new();
                #[cfg(feature = "a")]
                let right = items();
                left.merge(right)
            }
            fn items() -> Router { Router::new().route("/items", get(a)) }"#,
            expected: &[],
        },
        Case {
            name: "factories that return under cfg",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router { left().merge(right()) }
            fn left() -> Router {
                #[cfg(feature = "a")]
                { Router::new() }
                #[cfg(not(feature = "a"))]
                { items() }
            }
            fn right() -> Router {
                #[cfg(not(feature = "a"))]
                return Router::new();
                items()
            }
            fn items() -> Router { Router::new().route("/items", get(a)) }"#,
            expected: &[],
        },
        Case {
            name: "factories that return early",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app(v2: bool) -> Router { left(v2).merge(right(v2)) }
            fn left(v2: bool) -> Router {
                if v2 { return Router::new(); }
                Router::new().route("/items", get(a))
            }
            fn right(v2: bool) -> Router {
                if !v2 { return Router::new(); }
                Router::new().route("/items", get(b))
            }"#,
            expected: &[],
        },
        Case {
            name: "literal braces",
            axum: AXUM_07,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                Router::new()
                    .route("/users/{id}", get(a))
                    .route("/users/{name}", get(a))
                    .route("/users/{id}", get(b))
            }"#,
            expected: &[3],
        },
        Case {
            name: "escaped braces",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                Router::new().route("/{{id}}", get(a)).route("/{id}", get(a))
            }"#,
            expected: &[],
        },
        Case {
            name: "literal colons",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                Router::new()
                    .without_v07_checks()
                    .route("/:id", get(a))
                    .route("/:name", get(a))
            }"#,
            expected: &[],
        },
        Case {
            name: "a cfg route next to a real duplicate",
            axum: AXUM_08,
            rule: "AXD2003",
            source: r#"fn app() -> Router {
                let app = Router::new().route("/items", get(a));
                #[cfg(feature = "a")]
                let app = app.route("/a", get(a));
                app.route("/items", get(b))
            }"#,
            expected: &[2],
        },
    ])
}

#[test]
fn nested_services_are_expanded_before_outer_prefixes() -> TestResult {
    let cases = [
        ("/api", "/", "/api/", &[][..]),
        ("/api", "/", "/api", &[5]),
        ("/api", "/files", "/api/files/", &[5]),
        ("/api", "/files/", "/api/files", &[]),
        ("/api/", "/", "/api/", &[5]),
    ];
    for (prefix, service, route, expected) in cases {
        let source = format!(
            "fn app() -> Router {{\n\
             let api = Router::new().nest_service({service:?}, files);\n\
             Router::new()\n.nest({prefix:?}, api)\n.route({route:?}, get(index))\n}}"
        );
        let manifest = "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n\
                        [dependencies]\naxum = '0.7'\n[workspace]\n";
        let files = [("Cargo.toml", manifest), ("src/lib.rs", source.as_str())];
        let lines = findings(&files, "AXD2003", "")?
            .iter()
            .filter_map(|finding| Some(finding.span.as_ref()?.line))
            .collect::<Vec<_>>();
        assert_eq!(lines, expected, "{prefix} {service} {route}");
    }
    Ok(())
}

#[test]
fn version_checks_need_one_axum_version() -> TestResult {
    const ROOT: &str = r#"fn app() -> Router { Router::new().nest("/", api()) }"#;
    const COLON: &str = r#"fn app() -> Router { Router::new().route("/:id", get(a)) }"#;
    const CAPTURES: &str = r#"fn app() -> Router {
        Router::new().route("/{id}", get(a)).route("/{name}", get(a))
    }"#;
    const REPEATED: &str = r#"fn app() -> Router {
        Router::new().route("/{id}", get(a)).route("/{id}", get(a))
    }"#;
    const DEV: &str = "axum = '0.8'\n[dev-dependencies]\n\
         old = { package = 'axum', version = '0.7' }";
    const NEWER_DEV: &str = "axum = '0.7'\n[dev-dependencies]\n\
         next = { package = 'axum', version = '0.8' }";
    let case = |name, axum, rule, source, expected| Case {
        name,
        axum,
        rule,
        source,
        expected,
    };
    check(&[
        case("root, one version", AXUM_08, "AXD2012", ROOT, &[1]),
        case("root, two versions", BOTH, "AXD2012", ROOT, &[]),
        case("root, older dev version", DEV, "AXD2012", ROOT, &[1]),
        case("root, newer dev version", NEWER_DEV, "AXD2012", ROOT, &[]),
        case("colon, one version", AXUM_08, "AXD2009", COLON, &[1]),
        case("colon, two versions", BOTH, "AXD2009", COLON, &[]),
        case("captures, one version", AXUM_08, "AXD2003", CAPTURES, &[2]),
        case("captures, two versions", BOTH, "AXD2003", CAPTURES, &[]),
        case("repeated, two versions", BOTH, "AXD2003", REPEATED, &[2]),
    ])
}

#[test]
fn a_prefix_without_a_slash_needs_a_route_on_every_build() -> TestResult {
    const CONDITIONAL: &str = r#"fn app() -> Router { Router::new().nest("api", child()) }
        fn child() -> Router {
            let app = Router::new();
            #[cfg(feature = "a")]
            let app = app.route("/a", get(a));
            app
        }"#;
    let case = |name, axum, source, expected| Case {
        name,
        axum,
        rule: "AXD2012",
        source,
        expected,
    };
    check(&[
        case("conditional child on 0.7", AXUM_07, CONDITIONAL, &[]),
        case("conditional child on 0.8", AXUM_08, CONDITIONAL, &[1]),
        case(
            "unconditional child on 0.7",
            AXUM_07,
            r#"fn app() -> Router { Router::new().nest("api", child()) }
            fn child() -> Router { Router::new().merge(Router::new().route("/a", get(a))) }"#,
            &[1],
        ),
        case(
            "child without routes on some calls",
            AXUM_07,
            r#"fn app(on: bool) -> Router { Router::new().nest("api", child(on)) }
            fn child(on: bool) -> Router {
                if !on { return Router::new(); }
                Router::new().route("/a", get(a))
            }"#,
            &[],
        ),
    ])
}

#[test]
fn cors_policies_are_judged_by_their_final_settings() -> TestResult {
    const BASE: &str = "let cors = CorsLayer::new().allow_origin(Any).allow_credentials(true);";
    let cases = [
        ("used as is", "let app = Router::new().layer(cors);", true),
        (
            "block shadows",
            "{ let cors = cors.allow_origin(o); let app = Router::new().layer(cors); }",
            false,
        ),
        (
            "block moves",
            "let app = Router::new().layer({ let fixed = cors.allow_origin(o); fixed });",
            false,
        ),
        (
            "block assigns",
            "{ cors = cors.allow_origin(o); } let app = Router::new().layer(cors);",
            false,
        ),
        (
            "branch assigns",
            "if dev { cors = cors.allow_origin(o); } let app = Router::new().layer(cors);",
            false,
        ),
        (
            "branches correct",
            "if dev { let app = Router::new().layer(cors.allow_origin(o)); } else { let app = Router::new().layer(cors.allow_credentials(false)); }",
            false,
        ),
        (
            "closure corrects",
            "serve(move || Router::new().layer(cors.allow_origin(o)));",
            false,
        ),
        (
            "cfg corrects",
            "#[cfg(feature = \"a\")] let cors = cors.allow_origin(o); let app = Router::new().layer(cors);",
            false,
        ),
        ("replaced", "cors = CorsLayer::new(); let app = Router::new().layer(cors);", false),
        (
            "closure parameter",
            "serve(|cors| cors.allow_origin(o)); let app = Router::new().layer(cors);",
            true,
        ),
        (
            "pattern",
            "if let Some(cors) = other { let app = Router::new().layer(cors.allow_origin(o)); } let app = Router::new().layer(cors);",
            true,
        ),
        (
            "nested function",
            "fn other(cors: CorsLayer) { let app = Router::new().layer(cors.allow_origin(o)); } let app = Router::new().layer(cors);",
            true,
        ),
        ("never applied", "", false),
        ("returned", "cors", false),
        ("cloned", "let app = Router::new().layer(cors.clone());", true),
        ("only the clone is corrected", "let app = Router::new().layer(cors.clone().allow_origin(o)); let app = Router::new().layer(cors);", true),
        ("route layer", "let app = Router::new().route(\"/\", get(h)).route_layer(cors);", true),
        ("service builder", "let app = Router::new().layer(ServiceBuilder::new().layer(trace).layer(cors));", true),
        ("unused service builder", "let stack = ServiceBuilder::new().layer(cors);", false),
        ("tuple", "let app = Router::new().layer((trace, cors));", true),
        ("other receiver", "client.layer(cors);", false),
        ("bound router", "let app = Router::new().route(\"/\", get(h)); let app = app.layer(cors); serve(app);", true),
        ("caller corrects", "fn policy() -> CorsLayer { CorsLayer::permissive().allow_credentials(true) } let app = Router::new().layer(policy().allow_credentials(false));", false),
    ]
    .map(|(name, rest, expected)| (name, format!("{BASE}\n{rest}"), expected));
    let values = [
        ("choice corrected", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nlet app = Router::new().layer(cors.allow_credentials(false));", false),
        ("choice kept", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nlet app = Router::new().layer(cors);", true),
        ("choice completed", "let cors = match dev { true => CorsLayer::permissive(), false => CorsLayer::new() };\nlet app = Router::new().layer(cors.allow_credentials(true));", true),
        ("branch breaks", "let cors = CorsLayer::new().allow_credentials(true);\nif dev { let app = Router::new().layer(cors.allow_origin(Any)); } else { let app = Router::new().layer(cors); }", true),
        ("later branch breaks", "let cors = CorsLayer::new().allow_credentials(true);\nif dev { let app = Router::new().layer(cors.allow_origin(o)); } else { let app = Router::new().layer(cors.allow_origin(Any)); }", true),
        ("exclusive assignments", "let mut cors = CorsLayer::new();\nif dev { cors = cors.allow_origin(Any); } else { cors = cors.allow_credentials(true); }\nlet app = Router::new().layer(cors);", false),
        ("exclusive cfg", "let cors = CorsLayer::new();\n#[cfg(feature = \"a\")]\nlet cors = cors.allow_origin(Any);\n#[cfg(not(feature = \"a\"))]\nlet cors = cors.allow_credentials(true);\nlet app = Router::new().layer(cors);", false),
        ("exclusive choices", "let cors = if dev { CorsLayer::new().allow_origin(Any) } else { CorsLayer::new() };\nif !dev { let app = Router::new().layer(cors.clone().allow_credentials(true)); }", false),
        ("replaced through a reference", "let mut cors = CorsLayer::permissive().allow_credentials(true);\nstd::mem::replace(&mut cors, CorsLayer::new());\nlet app = Router::new().layer(cors);", false),
        ("replaced in place", "let mut cors = CorsLayer::permissive().allow_credentials(true);\ncors.clone_from(&CorsLayer::new());\nlet app = Router::new().layer(cors);", false),
        ("changed by an unknown method", "let app = Router::new().layer(CorsLayer::permissive().allow_credentials(true).restricted());", false),
        ("choice kept on the safe path", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif !dev { let app = Router::new().layer(cors); }", false),
        ("choice copied on the safe path", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nlet cors = if dev { CorsLayer::new() } else { cors };\nlet app = Router::new().layer(cors);", false),
        ("choice left after an early return", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { return; }\nlet app = Router::new().layer(cors);", false),
        ("choice left after a bail", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { anyhow::bail!(\"disabled\"); }\nlet app = Router::new().layer(cors);", false),
        ("choice left after a panic", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { panic!(\"disabled\") }\nlet app = Router::new().layer(cors);", false),
        ("choice left after an assertion", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nassert!(!dev);\nlet app = Router::new().layer(cors);", false),
        ("choice left after a process exit", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { std::process::exit(1); }\nlet app = Router::new().layer(cors);", false),
        ("choice left after an error", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { Err(Disabled)?; }\nlet app = Router::new().layer(cors);", false),
        ("choice kept after other calls", "let cors = if dev { CorsLayer::permissive().allow_credentials(true) } else { CorsLayer::new() };\nif dev { warn!(\"open\"); } let listener = bind()?;\nlet app = Router::new().layer(cors);", true),
        ("branch of a base", "let base = CorsLayer::new().allow_credentials(true);\nlet cors = if dev { base.allow_origin(Any) } else { base };\nlet app = Router::new().layer(cors.allow_origin(o));", false),
    ]
    .map(|(name, body, expected)| (name, body.to_owned(), expected));
    let doubling = "let cors = if dev { cors.clone() } else { cors };\n".repeat(40);
    let doubling = [(
        "choices that double on every line",
        format!("{BASE}\n{doubling}let app = Router::new().layer(cors);"),
        false,
    )];
    let cases = cases
        .into_iter()
        .chain(values)
        .chain(doubling)
        .collect::<Vec<_>>();
    check_cases(
        &cases,
        |(name, ..)| (*name).to_owned(),
        |(_, body, expected), name| {
            let source = format!("fn app() {{\n{body}\n}}");
            let found = findings(&[("src/lib.rs", &source)], "AXD3006", "")?;
            assert_eq!(!found.is_empty(), *expected, "{name}");
            Ok(())
        },
    )
}

#[test]
fn empty_responses_ignore_conditional_code() -> TestResult {
    const BAD: &str = "(StatusCode::NO_CONTENT, \"fixture\")";
    let cases = [
        ("return", format!("return {BAD};"), true),
        ("tail", BAD.to_owned(), true),
        (
            "test return",
            format!("#[cfg(test)] return {BAD}; ok()"),
            false,
        ),
        (
            "test block",
            format!("#[cfg(test)] {{ return {BAD}; }} ok()"),
            false,
        ),
        (
            "test tail",
            format!("#[cfg(not(test))] return ok(); #[cfg(test)] {BAD}"),
            false,
        ),
        (
            "tail only in tests",
            format!("#[cfg(not(test))] return ok(); {BAD}"),
            false,
        ),
        (
            "converted tail only in tests",
            format!("#[cfg(not(test))] return ok(); {BAD}.into_response()"),
            false,
        ),
        (
            "return only in tests",
            format!("#[cfg(not(test))] return ok(); return {BAD};"),
            false,
        ),
        (
            "after a block that returns",
            format!("{{ #[cfg(not(test))] return ok(); }} {BAD}"),
            false,
        ),
        (
            "after a conditional panic",
            format!("#[cfg(not(test))] panic!(); {BAD}.into_response()"),
            false,
        ),
        (
            "after a conditional call",
            format!("#[cfg(feature = \"a\")] count(); return {BAD};"),
            true,
        ),
        (
            "after a conditional closure",
            format!("#[cfg(feature = \"a\")] spawn(|| return); return {BAD};"),
            true,
        ),
        (
            "test arm",
            format!("match x {{ #[cfg(test)] 0 => {BAD}, _ => ok() }}"),
            false,
        ),
        (
            "test value",
            format!("#[cfg(test)] let x = {BAD}.into_response(); ok()"),
            false,
        ),
        (
            "test argument",
            format!("keep(#[cfg(test)] {BAD}.into_response()); ok()"),
            false,
        ),
        (
            "feature return",
            format!("#[cfg(feature = \"a\")] return {BAD}; ok()"),
            false,
        ),
        (
            "feature arm",
            format!("match x {{ #[cfg(feature = \"a\")] 0 => {BAD}, _ => ok() }}"),
            false,
        ),
    ];
    check_cases(
        &cases,
        |(name, ..)| (*name).to_owned(),
        |(_, body, expected), name| {
            let source = format!("fn handler() -> impl IntoResponse {{ {body} }}");
            let found = findings(&[("src/lib.rs", &source)], "AXD8006", "")?;
            assert_eq!(!found.is_empty(), *expected, "{name}");
            Ok(())
        },
    )
}
