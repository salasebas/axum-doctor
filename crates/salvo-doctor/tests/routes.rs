use salvo_doctor::check_route;
use web_doctor_core::{Category, Confidence, Severity};

#[test]
fn reports_a_wildcard_before_a_capture() -> Result<(), Box<dyn std::error::Error>> {
    let finding = check_route("files/{*?rest}/{id}").ok_or("missing error")?;
    assert_eq!(finding.id, "SLV2001");
    assert_eq!(finding.category, Category::Router);
    assert_eq!(finding.severity, Severity::Error);
    assert_eq!(finding.confidence, Confidence::High);
    assert_eq!(finding.fingerprint, "SLV2001:files/{*?rest}/{id}");
    assert_eq!(
        finding.docs_url.as_deref(),
        Some("https://salvo.rs/guide/concepts/router.html")
    );
    assert!(finding.help.iter().any(|help| help.contains("{*?rest}")));
    Ok(())
}

#[test]
fn requires_named_and_unnamed_wildcards_to_be_last() {
    for wildcard in ["{**rest}", "{*+rest}", "{*?rest}", "{**}", "{*+}", "{*?}"] {
        assert!(
            check_route(&format!("/files/{wildcard}//edit/")).is_some(),
            "{wildcard}"
        );
        assert_eq!(
            check_route(&format!("/files/{wildcard}//")),
            None,
            "{wildcard}"
        );
    }
}

#[test]
fn ignores_normal_captures_and_partial_wildcards() {
    for path in [
        "/",
        "/files/{id}/edit",
        "/files/{*rest}/edit",
        "/files/prefix{**rest}/edit",
        "/files/{**rest}.json/edit",
        "/files/{**rest}{id}/edit",
    ] {
        assert_eq!(check_route(path), None, "{path}");
    }
}

#[test]
fn skips_routes_with_custom_regular_expressions() {
    assert_eq!(check_route("/files/{path|a/{**rest}/b}"), None);
    assert_eq!(check_route(r"/{**rest}/{id|\d+}"), None);
    assert!(check_route("/a|b/{**rest}/edit").is_some());
}
