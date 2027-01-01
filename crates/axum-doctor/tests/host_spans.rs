#[path = "support/lockfile.rs"]
mod lockfile;

use std::fs;

use axum_doctor::{
    run_check, run_editor_check, DoctorResult, EditorWorkspace, ScanOptions, ScanReport,
};
use lockfile::lock_dependencies;
use proc_macro2::{extra::invalidate_current_thread_spans, Ident, Span};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn parse_ident() -> syn::Result<Span> {
    Ok(syn::parse_str::<Ident>("host")?.span())
}

fn assert_host_spans_untouched(check: fn(&ScanOptions) -> DoctorResult<ScanReport>) -> TestResult {
    let project = tempfile::tempdir()?;
    let manifest = project.path().join("Cargo.toml");
    fs::write(
        &manifest,
        "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n[workspace]\n",
    )?;
    fs::create_dir(project.path().join("src"))?;
    fs::write(project.path().join("src/main.rs"), "fn main() {}\n")?;
    lock_dependencies(project.path())?;
    let options = ScanOptions {
        manifest_path: Some(manifest.try_into()?),
        workspace: true,
        offline: true,
        ..ScanOptions::default()
    };

    invalidate_current_thread_spans();
    parse_ident()?;
    let next_without_check = format!("{:?}", parse_ident()?);

    invalidate_current_thread_spans();
    let earlier = parse_ident()?;
    check(&options)?;

    assert_eq!(earlier.source_text().as_deref(), Some("host"));
    assert_eq!(format!("{:?}", parse_ident()?), next_without_check);
    Ok(())
}

#[test]
fn run_check_leaves_the_host_source_map_untouched() -> TestResult {
    assert_host_spans_untouched(run_check)
}

#[test]
fn run_editor_check_leaves_the_host_source_map_untouched() -> TestResult {
    assert_host_spans_untouched(|options| run_editor_check(options, Vec::new()))
}

#[test]
fn editor_workspace_leaves_the_host_source_map_untouched() -> TestResult {
    assert_host_spans_untouched(|options| EditorWorkspace::load(options)?.check(Vec::new()))
}
