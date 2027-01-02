use std::error::Error;
use std::fs;
use std::sync::Mutex;

use actix_doctor::ActixWeb;
use camino::Utf8Path;
use web_doctor_core::{DoctorReport, Tool};
use web_doctor_engine::{
    Analysis, AnalysisContext, Analyzer, CheckOptions, Framework, RuleMetadata,
};

struct TestDoctor;

impl Tool for TestDoctor {
    const NAME: &'static str = "test-doctor";
    const VERSION: &'static str = "0.0.0";
    const DISPLAY_NAME: &'static str = "test-doctor";
    const INFORMATION_URI: &'static str = "https://example.org";
    const FINGERPRINT_KEY: &'static str = "testDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "test-doctor baseline --prune";
}

/// Runs [`ActixWeb`] and keeps the routes it lists and counts.
#[derive(Default)]
struct Listed(Mutex<(String, usize)>);

impl Framework for Listed {
    fn name(&self) -> &'static str {
        ActixWeb.name()
    }

    fn dependency(&self) -> &'static str {
        ActixWeb.dependency()
    }

    fn rules(&self) -> &[RuleMetadata] {
        &[]
    }

    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis {
        let analysis = ActixWeb.analyze(context);
        if let Ok(mut listed) = self.0.lock() {
            *listed = (ActixWeb.describe_routes(context), analysis.routes);
        }
        analysis
    }

    fn describe_routes(&self, context: AnalysisContext<'_>) -> String {
        ActixWeb.describe_routes(context)
    }
}

fn check(fixture: &str) -> Result<(), Box<dyn Error>> {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(fixture);
    let framework: &Listed = Box::leak(Box::default());
    let _: DoctorReport<TestDoctor> = Analyzer::new(&[framework]).check(&CheckOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        workspace: true,
        offline: true,
        ..CheckOptions::default()
    })?;
    let (routes, count) = framework
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let expected = fs::read_to_string(root.join("expected-routes.txt"))?.replace("\r\n", "\n");
    assert_eq!(routes, expected);

    let listed = expected
        .lines()
        .filter(|line| line.contains(" presence=") && !line.starts_with("FALLBACK"))
        .count();
    assert_eq!(count, listed);
    Ok(())
}

#[test]
fn builders() -> Result<(), Box<dyn Error>> {
    check("builders")
}

#[test]
fn macros() -> Result<(), Box<dyn Error>> {
    check("macros")
}

#[test]
fn configure() -> Result<(), Box<dyn Error>> {
    check("configure")
}

#[test]
fn branches() -> Result<(), Box<dyn Error>> {
    check("branches")
}

#[test]
fn unresolved() -> Result<(), Box<dyn Error>> {
    check("unresolved")
}

#[test]
fn utoipa() -> Result<(), Box<dyn Error>> {
    check("utoipa")
}
