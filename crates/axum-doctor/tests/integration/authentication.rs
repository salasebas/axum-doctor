use crate::support::findings;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const RULE: &str = "AXD9001";
const ROUTES: &str = "use axum::{routing::{post, delete}, Router};
pub fn app() -> Router { Router::new().route(\"/items\", post(add)).route(\"/items/{id}\", delete(add)) }";
const APP: &str = "use axum::{routing::{post, delete}, Router};
async fn main() { axum::serve(listener, app()).await; }
pub fn app() -> Router { Router::new().route(\"/items\", post(add)).route(\"/items/{id}\", delete(add)) }";

fn reports(code: &str, settings: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let source = format!("{APP}\n{code}");
    Ok(findings(&[("src/main.rs", &source)], RULE, settings)?.len())
}

#[test]
fn authentication_anywhere_in_the_application_is_evidence() -> TestResult {
    for code in [
        "impl<S> FromRequestParts<S> for Caller { fn from_request_parts(parts: &mut Parts) { parts.headers.get(AUTHORIZATION) } }",
        "async fn add(headers: HeaderMap) { headers.get(\"x-publish-token\"); }",
        "fn key(headers: &HeaderMap) { header_text(headers, \"X-Api-Key\") }",
        "fn key(headers: &HeaderMap) { &headers[header::COOKIE] }",
        "async fn add(jar: CookieJar) {}",
        "async fn add(caller: Extension<AuthContext>) {}",
        "async fn guard(request: Request, next: Next) -> StatusCode { StatusCode::UNAUTHORIZED }",
        "fn status(error: Error) -> StatusCode { match error { Error::Denied => StatusCode::FORBIDDEN } }",
        "fn protect(router: Router) -> Router { router.layer(vendor::AuthenticationLayer::new()) }",
        "fn protect(router: Router) -> Router { router.layer(from_fn(vendor::require_login)) }",
        "use tower_sessions::Session;",
    ] {
        assert_eq!(reports(code, "")?, 0, "{code}");
    }
    Ok(())
}

#[test]
fn unrelated_code_is_not_evidence() -> TestResult {
    for code in [
        "async fn add() {}",
        "impl<S> FromRequestParts<S> for Locale { fn from_request_parts(parts: &mut Parts) { parts.headers.get(\"accept-language\") } }",
        "async fn call(client: Client) { client.post(URL).header(AUTHORIZATION, key()).send().await }",
        "fn denied(response: Response) -> bool { response.status() == StatusCode::UNAUTHORIZED }",
        "fn denied(status: StatusCode) -> u8 { match status { StatusCode::FORBIDDEN => 1, _ => 0 } }",
        "fn denied(status: StatusCode) -> bool { matches!(status, StatusCode::FORBIDDEN) }",
        "fn check(headers: &HeaderMap) { headers.get(\"x-csrf-token\"); }",
        "async fn add(author: Json<AuthorInput>) {}",
        "fn open(router: Router) -> Router { router.layer(CorsLayer::new().allow_headers([AUTHORIZATION])) }",
        "// StatusCode::UNAUTHORIZED\n#[cfg(test)] mod tests { fn guard() -> StatusCode { StatusCode::UNAUTHORIZED } }",
    ] {
        assert_eq!(reports(code, "")?, 1, "{code}");
    }
    Ok(())
}

#[test]
fn detection_settings_apply_to_the_application() -> TestResult {
    let member = "async fn add(member: Member) {}";
    let gate = "async fn add() {} fn protect(router: Router) -> Router { router.layer(gate()) }";
    for (code, settings, expected) in [
        (member, "", 1),
        (member, "[detect]\nauth_extractors = ['Member']", 0),
        (gate, "", 1),
        (gate, "[detect]\nauth_middleware = ['gate']", 0),
        (member, "[detect]\npublic_paths = ['/items']", 1),
        (member, "[detect]\npublic_paths = ['/items*']", 0),
    ] {
        assert_eq!(reports(code, settings)?, expected, "{code} {settings}");
    }
    Ok(())
}

#[test]
fn each_application_of_a_workspace_is_reported_once() -> TestResult {
    let manifest = |name: &str, dependencies: &str| {
        format!("[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n[dependencies]\naxum = '0.8'\n{dependencies}")
    };
    let routes = manifest("routes", "");
    let guard = manifest("guard", "");
    let open = manifest("open", "routes = { path = '../routes' }\n");
    let closed = manifest(
        "closed",
        "routes = { path = '../routes' }\nguard = { path = '../guard' }\n",
    );
    let found = findings(
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = ['routes', 'guard', 'open', 'closed']\nresolver = '2'\n",
            ),
            ("routes/Cargo.toml", &routes),
            ("routes/src/lib.rs", &format!("{ROUTES}\nasync fn add() {{}}")),
            ("guard/Cargo.toml", &guard),
            (
                "guard/src/lib.rs",
                "pub async fn guard() -> StatusCode { StatusCode::UNAUTHORIZED }",
            ),
            ("open/Cargo.toml", &open),
            ("open/src/main.rs", "async fn main() { axum::serve(l, routes::app()).await; }"),
            ("closed/Cargo.toml", &closed),
            (
                "closed/src/main.rs",
                "async fn main() { axum::serve(l, routes::app().layer(from_fn(guard::guard))).await; }",
            ),
        ],
        RULE,
        "",
    )?;
    let messages = found.iter().map(|f| f.message.as_str()).collect::<Vec<_>>();
    assert_eq!(
        messages,
        ["No authentication found in `open`. It has 2 routes that change data, such as `POST /items`."]
    );
    Ok(())
}

#[test]
fn only_served_routes_are_reported() -> TestResult {
    for (name, files) in [
        ("library", vec![("src/lib.rs", ROUTES)]),
        (
            "router that no server uses",
            vec![
                ("src/lib.rs", ROUTES),
                (
                    "src/main.rs",
                    "async fn main() { axum::serve(l, axum::Router::new()).await; }",
                ),
            ],
        ),
    ] {
        let found = findings(&files, RULE, "")?;
        assert!(found.is_empty(), "{name}: {found:?}");
    }
    Ok(())
}

#[test]
fn each_binary_needs_its_own_authentication() -> TestResult {
    let closed = format!("{APP}\nasync fn add(jar: CookieJar) {{}}");
    let found = findings(
        &[("src/bin/open.rs", APP), ("src/bin/closed.rs", &closed)],
        RULE,
        "",
    )?;
    let messages = found.iter().map(|f| f.message.as_str()).collect::<Vec<_>>();
    assert_eq!(
        messages,
        ["No authentication found in `open`. It has 2 routes that change data, such as `POST /items`."]
    );
    Ok(())
}

#[cfg(feature = "unstable-api")]
#[test]
fn configured_markers_cover_only_their_routes() -> TestResult {
    use crate::support::{fixture::copy_fixture, stubs::stub_dependencies};

    for (fixture, expected) in [
        (
            "mutating_route_auth_scope",
            &[
                "POST /first/unprotected",
                "POST /last/unprotected",
                "POST /layer/unprotected",
                "POST /route-layer/unprotected",
                "DELETE /method-layer/post-protected",
                "DELETE /method-route-layer/post-protected",
                "POST /sibling/post-unprotected",
                "POST /helper/unprotected",
                "POST /auth_layer",
            ][..],
        ),
        (
            "mutating_route_marker_names",
            &[
                "POST /author",
                "POST /comment",
                "POST /doc-comment",
                "POST /string",
                "POST /error-type",
                "POST /test-only",
                "POST /plain",
                "POST /logging-layer",
            ],
        ),
        ("mutating_route_marker_attributes", &["POST /argument"]),
        (
            "mutating_route_same_name_handlers",
            &[
                "POST /marked-in-other-package",
                "POST /marked-in-test-module",
                "POST /unresolved-import",
            ],
        ),
        (
            "mutating_route_router_composition",
            &["POST /open/new", "DELETE /branches"],
        ),
    ] {
        let temp = copy_fixture(fixture)?;
        stub_dependencies(temp.path())?;
        let root = camino::Utf8PathBuf::try_from(temp.path().to_path_buf())?;
        let (snapshot, _) =
            axum_doctor::unstable::build_project_snapshot(&axum_doctor::ScanOptions {
                manifest_path: Some(root.join("Cargo.toml")),
                workspace: true,
                ..Default::default()
            })?;
        let mut unmarked = snapshot
            .route_index
            .routes
            .iter()
            .filter(|route| route.method.is_mutating() && route.auth_markers.is_empty())
            .map(|route| format!("{} {}", route.method.as_str(), route.path))
            .collect::<Vec<_>>();
        let mut expected = expected.to_vec();
        unmarked.sort();
        expected.sort_unstable();
        assert_eq!(unmarked, expected, "{fixture}");
    }
    Ok(())
}
