use rocket_doctor::check_route;
use web_doctor_core::{Category, Confidence, Severity};

#[test]
fn warns_about_the_first_braced_parameter() -> Result<(), Box<dyn std::error::Error>> {
    let finding = check_route("/orgs/<org>/{_user2}/{post}").ok_or("missing warning")?;
    assert_eq!(finding.id, "RKT2001");
    assert_eq!(finding.category, Category::Router);
    assert_eq!(finding.severity, Severity::Warn);
    assert_eq!(finding.confidence, Confidence::Medium);
    assert!(finding.help.iter().any(|help| help.contains("<_user2>")));
    assert_eq!(finding.fingerprint, "RKT2001:/orgs/<org>/{_user2}/{post}");
    Ok(())
}

#[test]
fn excludes_the_query_from_detection_and_diagnostics() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(check_route("/users?next=/{id}"), None);
    let finding = check_route("/users/{id}").ok_or("missing warning")?;
    assert_eq!(check_route("/users/{id}?<page>"), Some(finding));
    Ok(())
}

#[test]
fn ignores_native_captures_and_partial_or_invalid_identifiers() {
    for path in [
        "/users/<id>",
        "/files/<path..>",
        "/users/prefix{id}",
        "/users/{id}.json",
        "/users/{}",
        "/users/{1id}",
        "/users/{user-id}",
        "/users/{café}",
    ] {
        assert_eq!(check_route(path), None, "{path}");
    }
}
