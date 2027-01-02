use semver::Version;

use crate::model::{BuildPanicCause, Diagnostic};
use crate::rule::{RuleContext, RuleMetadata};
use crate::rules::helpers::{base, package};

pub(super) fn check_router_build_panics(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    context
        .project
        .route_index
        .build_panics
        .iter()
        .filter_map(|panic| {
            let version = package(context.project, &panic.package)?
                .axum_version
                .as_ref()?;
            let (message, help) = panic_advice(&panic.cause, version)?;
            Some(
                base(metadata)
                    .package(panic.package.clone())
                    .span(panic.span.clone())
                    .message(message)
                    .evidence("axum_version", version.to_string())
                    .help(help)
                    .fingerprint(format!(
                        "AXD2012:{}:{}:{}:{}",
                        panic.package, panic.span.file, panic.span.line, panic.span.column
                    ))
                    .build(),
            )
        })
        .collect()
}

fn panic_advice(cause: &BuildPanicCause, version: &Version) -> Option<(String, &'static str)> {
    if *version < Version::new(0, 5, 0) {
        return None;
    }
    let rejects_prefix = *version >= Version::new(0, 8, 0);
    match cause {
        BuildPanicCause::NestAtRoot { prefix } => rejects_prefix.then(|| {
            (
                format!(
                    "Nesting at {} panics in Axum 0.8 and later.",
                    quoted(prefix)
                ),
                "Use `merge` for a router or `fallback_service` for a service.",
            )
        }),
        BuildPanicCause::NestWithoutSlash {
            prefix,
            registers_routes,
        } => (rejects_prefix || *registers_routes).then(|| {
            (
                format!(
                    "Nesting at {} panics because the prefix has no leading slash.",
                    quoted(prefix)
                ),
                "Start the prefix with `/`.",
            )
        }),
        BuildPanicCause::RouteWithoutSlash { path } => Some((
            format!(
                "Registering {} panics because the path has no leading slash.",
                quoted(path)
            ),
            "Start the path with `/`. Use `/` for the root route.",
        )),
        BuildPanicCause::MergedFallbacks => Some((
            "This merge panics because both routers have a fallback.".to_owned(),
            "Keep one fallback and set it on the merged router.",
        )),
    }
}

fn quoted(path: &str) -> String {
    if path.is_empty() {
        "an empty path".to_owned()
    } else {
        format!("`{path}`")
    }
}
