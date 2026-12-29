use laravel_rust_doctor::check_route;
use web_doctor_core::{Category, Confidence, Severity};

#[test]
fn reports_a_literal_after_optional_parameters() -> Result<(), Box<dyn std::error::Error>> {
    let finding = check_route("/archive/{year?}/{month?}/summary/").ok_or("missing error")?;
    assert_eq!(finding.id, "LRV2001");
    assert_eq!(finding.category, Category::Router);
    assert_eq!(finding.severity, Severity::Error);
    assert_eq!(finding.confidence, Confidence::High);
    assert_eq!(
        finding.fingerprint,
        "LRV2001:/archive/{year?}/{month?}/summary/"
    );
    assert_eq!(
        finding.docs_url.as_deref(),
        Some("https://laravel.com/rust/docs/main/routing")
    );
    assert!(finding.help.iter().any(|help| help.contains("before")));
    Ok(())
}

#[test]
fn reports_a_required_capture_after_an_optional_parameter() {
    assert!(check_route("/archive/{year?}/{month}").is_some());
}

#[test]
fn allows_trailing_optional_parameters() {
    for path in [
        "/",
        "/archive/{year}",
        "/archive/{year}/{month?}/",
        "/archive/{year?}/{month?}",
    ] {
        assert_eq!(check_route(path), None, "{path}");
    }
}

#[test]
fn ignores_partial_and_malformed_optional_parameters() {
    for path in [
        "/pre{year?}/summary",
        "/{year?}.json/summary",
        "/{?}/summary",
        "/{*year?}/summary",
        "/{year}{month?}/summary",
    ] {
        assert_eq!(check_route(path), None, "{path}");
    }
}
