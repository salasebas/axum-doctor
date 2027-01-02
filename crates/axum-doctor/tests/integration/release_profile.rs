use std::error::Error;

use crate::support::cases::check_cases;
use crate::support::findings;

const LIBRARY: &str = "pub async fn run(l: tokio::net::TcpListener, app: axum::Router) {
    axum::serve(l, app).await;
}";

#[test]
fn a_library_that_serves_counts_only_for_binaries_that_link_it() -> Result<(), Box<dyn Error>> {
    let cases = [
        ("library only", "", None, 0),
        ("unrelated binary", "", Some("src/main.rs"), 0),
        (
            "dependent binary",
            "app = { path = '..' }",
            Some("src/main.rs"),
            1,
        ),
        (
            "unrelated library",
            "app = { path = '..' }",
            Some("src/lib.rs"),
            0,
        ),
    ];
    check_cases(
        &cases,
        |(name, _, _, _)| (*name).to_owned(),
        |(_, dependency, target, expected), _| {
            let root = format!(
                "[package]\nname = 'app'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n\
                [profile.release]\npanic = 'abort'\n[workspace]\nmembers = [{}]\n",
                if target.is_some() { "'tool'" } else { "" }
            );
            let tool = format!(
                "[package]\nname = 'tool'\nversion = '0.1.0'\n[dependencies]\n{dependency}\n"
            );
            let mut files = vec![("Cargo.toml", root.as_str()), ("src/lib.rs", LIBRARY)];
            let path = target.map(|target| format!("tool/{target}"));
            if let Some(path) = &path {
                files.push(("tool/Cargo.toml", &tool));
                files.push((path, "fn main() {}"));
            }
            let found = findings(&files, "AXD11004", "")?;
            assert_eq!(found.len(), *expected, "{found:?}");
            Ok(())
        },
    )
}

#[test]
fn a_library_counts_for_the_binary_of_its_own_package() -> Result<(), Box<dyn Error>> {
    let manifest = "[package]\nname = 'app'\nversion = '0.1.0'\n[dependencies]\naxum = '0.8'\n\
        [profile.release]\npanic = 'abort'\n[workspace]\n";
    let files = [
        ("Cargo.toml", manifest),
        ("src/lib.rs", LIBRARY),
        ("src/main.rs", "fn main() { start(app::run) }"),
    ];
    assert_eq!(findings(&files, "AXD11004", "")?.len(), 1);
    Ok(())
}
