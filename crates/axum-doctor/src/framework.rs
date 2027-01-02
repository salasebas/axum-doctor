use std::fmt;

use web_doctor_core::RuleSettings;
use web_doctor_engine::config::DoctorConfig;
use web_doctor_engine::model::{Project, WorkspaceInfo};
use web_doctor_engine::{Analysis, Framework, RuleMetadata};

use crate::route_index::build_route_index;
use crate::routes::RouteIndex;
use crate::rule::RuleContext;
use crate::rules::{
    build_registry, built_in_rules, RuleProject, AXUM, MISSING_AUTHENTICATION, PANIC_IN_HANDLER,
};

/// The Axum checks for a `web-doctor-engine` analyzer.
#[derive(Debug, Clone, Copy)]
pub struct Axum;

impl Framework for Axum {
    fn name(&self) -> &'static str {
        "Axum"
    }

    fn dependency(&self) -> &'static str {
        AXUM
    }

    fn rules(&self) -> &[RuleMetadata] {
        built_in_rules().rules()
    }

    fn analyze(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> Analysis {
        let (route_index, handlers) =
            build_route_index(project, &config.detect, auth_extractors(config, settings));
        let routes = route_index.routes.len();
        let project = RuleProject::new(
            project,
            route_index,
            handlers,
            &config.detect.internal_listeners,
        );
        let context = RuleContext {
            project: &project,
            config,
        };
        Analysis {
            diagnostics: build_registry().run(&context, settings),
            routes,
        }
    }

    fn describe_routes(
        &self,
        project: &Project,
        config: &DoctorConfig,
        settings: &RuleSettings<'_>,
    ) -> String {
        let (routes, _) =
            build_route_index(project, &config.detect, auth_extractors(config, settings));
        RouteList {
            workspace: &project.workspace,
            routes: &routes,
        }
        .to_string()
    }

    fn fingerprint_title(&self, rule_id: &str) -> Option<&'static str> {
        (rule_id == PANIC_IN_HANDLER).then_some("panic-in-handler-or-service")
    }

    fn public_api(&self) -> &'static [&'static str] {
        crate::public_api_symbols()
    }
}

fn auth_extractors<'a>(config: &'a DoctorConfig, settings: &RuleSettings<'_>) -> &'a [String] {
    if cfg!(feature = "unstable-api") || settings.is_enabled(MISSING_AUTHENTICATION) {
        &config.detect.auth_extractors
    } else {
        &[]
    }
}

struct RouteList<'a> {
    workspace: &'a WorkspaceInfo,
    routes: &'a RouteIndex,
}

impl fmt::Display for RouteList<'_> {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { workspace, routes } = self;
        for package in workspace.selected() {
            if routes.package_has_unresolved_routes(&package.name) {
                writeln!(
                    text,
                    "Route coverage is partial for package `{}`.",
                    package.name
                )?;
            }
        }
        for route in &routes.routes {
            writeln!(
 text,
"{:<7} {:<32} {:<24} route_layers={} router_layers={} state={} confidence={:?} source={}:{}",
            route.method.as_str(),
            route.path,
            route
                .handler_qualified_path
                .as_deref()
                .or(route.handler_name.as_deref())
                .unwrap_or("-"),
            format_list(&route.route_layers),
            format_list(&route.router_layers),
            format_list(&route.state),
            route.confidence,
            route.span.file,
            route.span.line
        )?;
        }
        for router in &routes.routers {
            for fallback in &router.fallbacks {
                writeln!(
                    text,
                    "{:<7} {:<32} {:<24} router={} confidence={:?} source={}:{}",
                    "FALLBACK",
                    "-",
                    fallback
                        .handler_qualified_path
                        .as_deref()
                        .or(fallback.handler.as_deref())
                        .unwrap_or("-"),
                    router.label.as_deref().unwrap_or(router.id.as_str()),
                    fallback.confidence,
                    fallback.span.file,
                    fallback.span.line
                )?;
            }
        }
        for unresolved in &routes.unresolved_references {
            writeln!(
                text,
                "{:<7} {:<32} {:<24} router={} confidence={:?} source={}:{}",
                "UNRESOLVED",
                format!("{:?}", unresolved.kind),
                unresolved.reference,
                unresolved.router_id,
                unresolved.confidence,
                unresolved.span.file,
                unresolved.span.line
            )?;
        }

        Ok(())
    }
}

fn format_list(values: &[String]) -> String {
    format!("[{}]", values.join(", "))
}
