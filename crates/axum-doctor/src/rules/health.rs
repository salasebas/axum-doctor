use web_doctor_core::Diagnostic;

use crate::rule::{RuleContext, RuleMetadata};

use super::container_files::container_files;
use super::helpers::{base, one_per_location};

pub(super) fn check_missing_health(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let health_paths = &context.config.detect.health_paths;
    let without_health = context
        .project
        .applications()
        .iter()
        .filter_map(|application| {
            let services = application.network_services()?;
            let mut routes = services
                .iter()
                .flat_map(|service| &service.routes)
                .peekable();
            routes.peek()?;
            let has_health = routes.any(|route| {
                route
                    .path
                    .as_ref()
                    .is_some_and(|path| health_paths.contains(path) || is_health_path(path))
            });
            let resolved = services.iter().all(|service| service.all_routes_known);
            (resolved && !has_health).then_some((application, services))
        })
        .collect::<Vec<_>>();
    if without_health.is_empty() {
        return Vec::new();
    }
    let files = container_files(
        &context.project.workspace.root,
        context.config.respect_gitignore,
    );
    one_per_location(
        without_health
            .into_iter()
            .filter_map(|(application, services)| {
                let names = [application.package.as_str(), application.binary.as_str()];
                let mut deployments = files
                    .iter()
                    .filter(|file| file.builds_with_cargo() || file.mentions(&names))
                    .peekable();
                let deployment = *deployments.peek()?;
                if deployments.any(|file| file.has_probe) {
                    return None;
                }
                Some(
                    base(metadata)
                        .package(application.package.clone())
                        .span(services.first()?.span.clone())
                        .message(format!(
                            "`{}` runs in a container but serves no health endpoint.",
                            application.binary
                        ))
                        .evidence("container", deployment.path.as_str())
                        .help(metadata.remediation)
                        .fingerprint(application.fingerprint(metadata.id))
                        .build(),
                )
            }),
    )
}

fn is_health_path(path: &str) -> bool {
    let is_probe = |name: &str| {
        matches!(
            name.trim_start_matches('_').to_ascii_lowercase().as_str(),
            "health" | "healthz" | "healthcheck" | "health-check" | "health_check"
        )
    };
    let last = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path);
    path.split('/').any(is_probe)
        || matches!(
            last,
            "alive"
                | "heartbeat"
                | "live"
                | "liveness"
                | "livez"
                | "ping"
                | "readiness"
                | "ready"
                | "readyz"
                | "up"
        )
        || (last == "status" && !path.contains(['{', ':']))
}
