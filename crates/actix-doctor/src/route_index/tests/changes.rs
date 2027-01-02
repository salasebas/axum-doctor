use super::*;

const PARTS: &str = "fn part(path: &str) -> Resource { web::resource(path).get(ok) }\n";

fn list_of_services(body: &str) -> String {
    format!("{PARTS}fn main() {{ HttpServer::new(|| {{ {body} App::new().service(all).route(\"/a\", web::get().to(ok)) }}); }}")
}

#[test]
fn a_list_keeps_what_push_adds() -> TestResult {
    assert_routes(
        &list_of_services(
            "let mut all = Vec::new();
            all.push(part(\"/a\"));
            if admin() { all.push(part(\"/b\")); }
            for _ in names() { all.push(part(\"/c\")); }
            all.push(part(\"/d\"));",
        ),
        [
            "GET /a ok",
            "? GET /b ok",
            "? GET /c ok",
            "GET /d ok",
            "GET /a ok",
        ],
    )
}

#[test]
fn a_list_that_changes_in_another_way_is_unknown() -> TestResult {
    for change in [
        "let all: Vec<_> = all.into_iter().rev().collect();",
        "let all: Vec<_> = all.into_iter().filter(|_| admin()).collect();",
        "all.clear();",
        "all.insert(0, part(\"/b\"));",
        "add(&mut all);",
        "all[0] = part(\"/b\");",
        "let mut more = |path| all.push(part(path)); more(\"/b\");",
        "change!(all);",
    ] {
        let binding = if change.starts_with("let all") {
            "let all"
        } else {
            "let mut all"
        };
        let source = list_of_services(&format!("{binding} = vec![part(\"/a\")]; {change}"));
        with_routes(&source, move |index, _| {
            let services = &index.apps[0].services;
            assert_eq!(causes(services).len(), 1, "{change}: {services:?}");
            let lines = certainty(&index.apps[0]);
            let certain: Vec<_> = lines
                .iter()
                .filter(|line| line.starts_with("GET"))
                .collect();
            assert_eq!(certain, ["GET /a ok"], "{change}: {lines:?}");
        })?;
    }
    Ok(())
}

#[test]
fn a_path_in_a_list_or_a_parameter_changes_in_place() -> TestResult {
    assert_routes(
        "fn add(cfg: &mut web::ServiceConfig, path: &mut String) {
            path.push_str(\"/x\");
            cfg.route(path, web::get().to(ok));
        }
        fn main() { HttpServer::new(|| App::new().configure(|cfg| {
            add(cfg, &mut String::from(\"/a\"));
            let mut paths = (\"/b\", 1);
            paths.0 = \"/c\";
            cfg.route(paths.0, web::get().to(ok));
        })); }",
        ["GET <unknown> ok", "GET <unknown> ok"],
    )
}

#[test]
fn a_builder_passed_by_mutable_reference_may_have_more() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let mut scope = web::scope(\"/s\").route(\"/a\", web::get().to(ok));
            extend(&mut scope);
            App::new().service(scope.route(\"/b\", web::get().to(ok)))
        }); }",
        [
            "? GET /s/a ok",
            "? GET /s/b ok",
            "UNRESOLVED UnknownMethod scope.route(\"/b\", web::get().to(ok))",
        ],
    )
}

#[test]
fn a_variable_that_a_loop_changes_is_unknown_inside() -> TestResult {
    assert_routes(
        &registering(
            "fn a(cfg: &mut web::ServiceConfig) { cfg.route(\"/a\", web::get().to(ok)); }
            fn b(cfg: &mut web::ServiceConfig) { cfg.route(\"/b\", web::get().to(ok)); }
            let mut add: fn(&mut web::ServiceConfig) = a;
            for _ in &s.names { cfg.configure(add); add = b; }
            cfg.route(\"/b\", web::get().to(ok));",
        ),
        [
            "UNRESOLVED Value add",
            "GET /b ok",
            "GET /a ok",
            "GET /b ok",
        ],
    )
}

#[test]
fn a_builder_can_change_places_with_another() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let mut outer = web::scope(\"/inner\").route(\"/x\", web::get().to(ok));
            let inner = std::mem::replace(&mut outer, web::scope(\"/outer\"));
            let mut all = vec![web::scope(\"/list\").route(\"/x\", web::get().to(ok))];
            let taken = std::mem::take(&mut all);
            App::new().service(outer.service(inner)).service(all).service(taken)
        }); }",
        ["GET /outer/inner/x ok", "GET /list/x ok"],
    )
}
