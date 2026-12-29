use warp_doctor::check_path_segment;
use web_doctor_core::{Category, Confidence, Severity};

#[test]
fn reports_invalid_exact_segments() -> Result<(), Box<dyn std::error::Error>> {
    for (segment, suggestion) in [
        ("", "warp::path::end()"),
        ("/", "warp::path::end()"),
        ("//", "warp::path::end()"),
        ("/users", "Remove surrounding slashes"),
        ("users/", "Remove surrounding slashes"),
        ("users/active", ".and("),
    ] {
        let finding = check_path_segment(segment).ok_or("missing error")?;
        assert_eq!(finding.id, "WRP2001");
        assert_eq!(finding.category, Category::Router);
        assert_eq!(finding.severity, Severity::Error);
        assert_eq!(finding.confidence, Confidence::High);
        assert_eq!(finding.fingerprint, format!("WRP2001:{segment}"));
        assert!(
            finding.help.iter().any(|help| help.contains(suggestion)),
            "{segment:?}"
        );
    }
    Ok(())
}

#[test]
fn accepts_nonempty_segments_without_slashes() {
    for segment in ["users", " ", "café", "a%2Fb", ":id", "{id}"] {
        assert_eq!(check_path_segment(segment), None, "{segment}");
    }
}
