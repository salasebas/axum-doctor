use std::collections::BTreeSet;

use web_doctor_core::Diagnostic;

use crate::routes::{PathRegistration, RegistrationTarget};
use crate::rule::{RuleContext, RuleMetadata};
use crate::rules::helpers::base;

use super::path_patterns::{CaptureSyntax, Registration};

pub(super) fn conflicting_paths(
    context: &RuleContext<'_, '_>,
    metadata: &RuleMetadata,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for router in &context.project.route_index.registrations {
        let registrations = router
            .iter()
            .filter_map(|source| {
                Registration::new(source, CaptureSyntax::of(context, &source.package)?)
            })
            .collect::<Vec<_>>();
        for (index, later) in registrations.iter().enumerate() {
            let conflict = registrations[..index]
                .iter()
                .find(|earlier| later.conflicts_with(earlier));
            let PathRegistration { package, span, .. } = later.source;
            if let Some(earlier) = conflict
                .filter(|earlier| !later.repeats_method_of(earlier))
                .filter(|_| seen.insert((package, &span.file, span.line, span.column)))
            {
                diagnostics.push(conflict_diagnostic(metadata, later.source, earlier.source));
            }
        }
    }
    diagnostics
}

fn conflict_diagnostic(
    metadata: &RuleMetadata,
    later: &PathRegistration,
    earlier: &PathRegistration,
) -> Diagnostic {
    let PathRegistration {
        package,
        path,
        span,
        ..
    } = later;
    base(metadata)
        .package(package.clone())
        .span(span.clone())
        .message(format!(
            "Registering {} panics because it conflicts with {} on the same router.",
            description(later),
            description(earlier)
        ))
        .evidence(
            "route",
            format!(
                "{} at {}:{}",
                earlier.path, earlier.span.file, earlier.span.line
            ),
        )
        .help(metadata.remediation)
        .fingerprint(format!(
            "AXD2003:{package}:{}:{}:{}:{path}",
            span.file, span.line, span.column
        ))
        .build()
}

fn description(registration: &PathRegistration) -> String {
    let path = &registration.path;
    match registration.target {
        RegistrationTarget::Methods(_) => format!("route `{path}`"),
        RegistrationTarget::Service => format!("service `{path}`"),
        RegistrationTarget::NestedService { .. } => format!("the service nested at `{path}`"),
    }
}
