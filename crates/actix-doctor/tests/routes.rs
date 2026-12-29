use actix_doctor::check_route;
use web_doctor_core::{Category, Confidence, Severity};

#[test]
fn warns_about_the_first_colon_parameter() -> Result<(), Box<dyn std::error::Error>> {
    let finding = check_route("/orgs/{org}/:_user2/:post").ok_or("missing warning")?;
    assert_eq!(finding.id, "ACT2001");
    assert_eq!(finding.category, Category::Router);
    assert_eq!(finding.severity, Severity::Warn);
    assert_eq!(finding.confidence, Confidence::Medium);
    assert!(finding.help.iter().any(|help| help.contains("{_user2}")));
    assert_eq!(finding.fingerprint, "ACT2001:/orgs/{org}/:_user2/:post");
    Ok(())
}

#[test]
fn ignores_native_captures_and_literals() {
    for path in [
        "/users/{id}",
        "/files/{tail:.*}",
        "/users/id:edit",
        "/users/:",
        "/users/:1id",
        "/users/:user-id",
        "/users/:café",
    ] {
        assert_eq!(check_route(path), None, "{path}");
    }
}

#[test]
fn skips_custom_regex_even_when_it_spans_slashes() {
    assert_eq!(check_route("/{tail:foo/:id/bar}"), None);
    assert_eq!(check_route(r"/:id/{year:\d{4}}"), None);
}
