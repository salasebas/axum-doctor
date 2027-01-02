use std::fmt;

use web_doctor_engine::model::WorkspaceInfo;
use web_doctor_engine::resolution::Handlers;
use web_doctor_engine::{Analysis, AnalysisContext, Framework, RuleMetadata};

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

    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis {
        let (route_index, handlers) = route_index(context);
        let routes = route_index.routes.len();
        let project = RuleProject::new(context, route_index, handlers);
        let rules = RuleContext {
            project: &project,
            config: context.config(),
        };
        Analysis {
            diagnostics: build_registry().run(&rules, context.settings()),
            routes,
        }
    }

    fn describe_routes(&self, context: AnalysisContext<'_>) -> String {
        let (routes, _) = route_index(context);
        RouteList {
            workspace: &context.project().workspace,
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

fn route_index(context: AnalysisContext<'_>) -> (RouteIndex, Handlers) {
    let detect = &context.config().detect;
    let uses_auth_extractors =
        cfg!(feature = "unstable-api") || context.settings().is_enabled(MISSING_AUTHENTICATION);
    let auth_extractors = if uses_auth_extractors {
        detect.auth_extractors.as_slice()
    } else {
        &[]
    };
    build_route_index(
        context.project(),
        context.symbols(),
        detect,
        auth_extractors,
    )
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
