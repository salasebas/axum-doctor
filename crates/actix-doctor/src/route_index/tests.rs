mod changes;
mod names;
mod presence;
mod unmodelled;
mod unread;

use std::error::Error;
use std::fs;
use std::panic::RefUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};

use camino::Utf8PathBuf;
use web_doctor_core::{DoctorReport, Tool};
use web_doctor_engine::{
    Analysis, AnalysisContext, Analyzer, CheckOptions, Framework, RuleMetadata,
};

use super::*;
use crate::framework::ACTIX_WEB;
use crate::routing::services::{Cause, Expression, Presence, RouteEntry, Service};

const PRELUDE: &str =
    "use actix_web::{get, web, App, HttpResponse, HttpServer, Resource, Scope};\n\
    async fn ok() -> HttpResponse { HttpResponse::Ok().finish() }\n";

type TestResult = Result<(), Box<dyn Error>>;

struct TestDoctor;

impl Tool for TestDoctor {
    const NAME: &'static str = "test-doctor";
    const VERSION: &'static str = "0.0.0";
    const DISPLAY_NAME: &'static str = "test-doctor";
    const INFORMATION_URI: &'static str = "https://example.org";
    const FINGERPRINT_KEY: &'static str = "testDoctorFingerprint";
    const PRUNE_COMMAND: &'static str = "test-doctor baseline --prune";
}

struct Probe<F> {
    check: F,
    has_run: AtomicBool,
}

impl<F> Framework for Probe<F>
where
    F: Fn(&RouteIndex<'_>, &Sources<'_>) + Sync + RefUnwindSafe,
{
    fn name(&self) -> &'static str {
        "Actix Web"
    }

    fn dependency(&self) -> &'static str {
        ACTIX_WEB
    }

    fn rules(&self) -> &[RuleMetadata] {
        &[]
    }

    fn analyze(&self, context: AnalysisContext<'_>) -> Analysis {
        let sources = Sources::new(context.project(), context.functions());
        (self.check)(&RouteIndex::new(&sources), &sources);
        self.has_run.store(true, Ordering::Relaxed);
        Analysis::default()
    }

    fn describe_routes(&self, _: AnalysisContext<'_>) -> String {
        String::new()
    }
}

fn with_routes<F>(source: &str, check: F) -> TestResult
where
    F: Fn(&RouteIndex<'_>, &Sources<'_>) + Sync + RefUnwindSafe + 'static,
{
    with_files(&[("main.rs", source)], check)
}

fn with_files<F>(files: &[(&str, &str)], check: F) -> TestResult
where
    F: Fn(&RouteIndex<'_>, &Sources<'_>) + Sync + RefUnwindSafe + 'static,
{
    let directory = tempfile::tempdir()?;
    let root = Utf8PathBuf::try_from(directory.path().canonicalize()?)?;
    fs::create_dir(root.join("src"))?;
    for (name, source) in files {
        fs::write(root.join("src").join(name), format!("{PRELUDE}{source}"))?;
    }
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/branches/");
    for name in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(format!("{fixture}{name}"), root.join(name))?;
    }
    let probe = Box::leak(Box::new(Probe {
        check,
        has_run: AtomicBool::new(false),
    }));
    let _: DoctorReport<TestDoctor> = Analyzer::new(&[probe]).check(&CheckOptions {
        manifest_path: Some(root.join("Cargo.toml")),
        offline: true,
        ..CheckOptions::default()
    })?;
    assert!(probe.has_run.load(Ordering::Relaxed));
    Ok(())
}

fn summary(app: &App<'_>) -> Vec<String> {
    describe::registrations(app)
        .lines()
        .map(|line| {
            let end = line
                .find(" presence=")
                .or(line.find(" in="))
                .unwrap_or(line.len());
            line[..end].split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

fn causes(services: &[Service<'_>]) -> Vec<Cause> {
    let mut found = Vec::new();
    for service in services {
        match service {
            Service::Unresolved(unresolved) => found.push(unresolved.cause),
            Service::Scope(scope) => found.extend(causes(&scope.services)),
            Service::Files(_) | Service::Resource(_) => {}
        }
    }
    found
}

fn certainty(app: &App<'_>) -> Vec<String> {
    let lines = describe::registrations(app);
    summary(app)
        .into_iter()
        .zip(lines.lines())
        .map(|(summary, line)| {
            if line.contains(" presence=conditional ") {
                format!("? {summary}")
            } else {
                summary
            }
        })
        .collect()
}

fn assert_routes<const LINES: usize>(source: &str, expected: [&'static str; LINES]) -> TestResult {
    with_routes(source, move |index, _| {
        let found: Vec<_> = index
            .apps
            .iter()
            .chain(&index.detached)
            .flat_map(certainty)
            .collect();
        assert_eq!(found, expected);
    })
}

fn registering(body: &str) -> String {
    format!(
        "struct Settings {{ admin: bool, read_only: bool, names: Vec<String> }}
        fn register(cfg: &mut web::ServiceConfig, s: &Settings) {{ {body} }}
        fn serve(s: &'static Settings) {{ HttpServer::new(move || App::new().configure(|cfg| register(cfg, s))); }}"
    )
}

fn texts(expressions: &[Expression<'_>]) -> Vec<(String, Presence)> {
    expressions
        .iter()
        .map(|expression| {
            let text = super::sources::source_text(expression.syntax);
            (text, expression.presence)
        })
        .collect()
}

#[test]
fn a_caller_gives_the_values_that_a_function_receives() -> TestResult {
    with_routes(
        "fn serve(prefix: &str, api: Scope, extra: fn(&mut web::ServiceConfig)) {
            HttpServer::new(move || App::new().service(web::scope(prefix).service(api)).configure(extra));
        }
        fn extra(cfg: &mut web::ServiceConfig) { cfg.route(\"/extra\", web::get().to(ok)); }
        fn start(prefix: &str) { serve(prefix, web::scope(\"/api\").route(\"/x\", web::get().to(ok)), extra); }
        fn main() { start(\"/v1\"); }",
        |index, _| {
            let apps: Vec<_> = index.apps.iter().map(summary).collect();
            assert_eq!(apps, [["GET /v1/api/x ok", "GET /extra ok"]]);
        },
    )
}

#[test]
fn a_caller_adds_to_the_app_that_a_function_returns() -> TestResult {
    with_routes(
        "fn base() -> App<impl actix_web::dev::ServiceFactory<actix_web::dev::ServiceRequest>> {
            App::new().route(\"/base\", web::get().to(ok))
        }
        fn first() { HttpServer::new(|| base().route(\"/first\", web::get().to(ok))); }
        fn second() { HttpServer::new(|| base().route(\"/second\", web::get().to(ok))); }",
        |index, _| {
            let apps: Vec<_> = index.apps.iter().map(summary).collect();
            assert_eq!(
                apps,
                [
                    ["GET /base ok", "GET /first ok"],
                    ["GET /base ok", "GET /second ok"],
                ]
            );
        },
    )
}

#[test]
fn a_path_that_changes_in_place_is_unknown() -> TestResult {
    with_routes(
        "fn routes_under(cfg: &mut web::ServiceConfig, prefix: &'static str) {
            let mut path = prefix.to_owned();
            let mut route = move |suffix: &str| {
                path.truncate(prefix.len());
                path.push_str(suffix);
                cfg.route(&path, web::get().to(ok));
            };
            route(\"/a\");
            route(\"/b\");
        }
        fn reassigned(cfg: &mut web::ServiceConfig) {
            let mut path = String::new();
            path = String::from(\"/c\");
            path += \"/d\";
            cfg.route(&path, web::get().to(ok));
        }
        fn several(cfg: &mut web::ServiceConfig) {
            let mut paths = vec![\"/e\"];
            paths.push(\"/f\");
            cfg.service(web::resource(paths).to(ok));
        }
        fn main() {
            HttpServer::new(|| App::new()
                .configure(|cfg| routes_under(cfg, \"/x\"))
                .configure(reassigned)
                .configure(several));
        }",
        |index, _| {
            let apps: Vec<_> = index.apps.iter().map(summary).collect();
            assert_eq!(
                apps,
                [[
                    "GET <unknown> ok",
                    "GET <unknown> ok",
                    "GET <unknown> ok",
                    "ANY /e ok",
                    "ANY /f ok",
                ]]
            );
        },
    )
}

#[test]
fn a_server_whose_app_cannot_be_read_is_still_listed() -> TestResult {
    with_routes(
        "macro_rules! app { () => { App::new() } }
        fn main() { HttpServer::new(|| app!()); }",
        |index, _| {
            assert_eq!(index.apps.len(), 1);
            assert_eq!(causes(&index.apps[0].services), [Cause::Macro]);
        },
    )
}

#[test]
fn nodes_keep_their_data_and_layers_in_order() -> TestResult {
    with_routes(
        "fn limits() -> usize { 1 }
        fn config(cfg: &mut web::ServiceConfig) { cfg.app_data(from_config()); }
        fn main() {
            let json = web::JsonConfig::default().limit(limits());
            let strict = true;
            HttpServer::new(move || {
                let mut app = App::new().wrap(cors()).app_data(json.clone()).wrap_fn(next);
                if strict { app = app.app_data(strict_limit()); }
                app.service(
                    web::scope(\"/s\").configure(config).app_data(own()).service(
                        web::resource(\"/r\").app_data(on_resource()).wrap(auth()).route(
                            web::post().app_data(on_route()).to(ok)))).service(upload)
            });
        }
        #[get(\"/upload\", app_data = on_macro(), wrap = \"layer()\")]
        async fn upload() -> HttpResponse { HttpResponse::Ok().finish() }",
        |index, sources| {
            use Presence::{Always, Conditional};
            let always = |text: &str| (text.to_owned(), Always);
            let app = &index.apps[0];
            assert_eq!(texts(&app.setup.layers), [always("cors()"), always("next")]);
            assert_eq!(
                texts(&app.setup.app_data),
                [
                    always("web::JsonConfig::default().limit(limits())"),
                    ("strict_limit()".to_owned(), Conditional),
                ]
            );
            let [Service::Scope(scope), Service::Resource(upload)] = app.services.as_slice() else {
                unreachable!("{:?}", app.services);
            };
            assert_eq!(
                texts(&scope.setup.app_data),
                [always("from_config()"), always("own()")]
            );
            let function = scope.setup.app_data[0].function;
            assert_eq!(sources.function_name(function), "config");
            let Service::Resource(resource) = &scope.services[0] else {
                unreachable!("{:?}", scope.services);
            };
            assert_eq!(texts(&resource.setup.app_data), [always("on_resource()")]);
            assert_eq!(texts(&resource.setup.layers), [always("auth()")]);
            let [RouteEntry::Route(route)] = resource.routes() else {
                unreachable!("{resource:?}");
            };
            assert_eq!(texts(&route.setup.app_data), [always("on_route()")]);
            assert_eq!(texts(&upload.setup.app_data), [always("on_macro()")]);
            assert!(matches!(
                upload.setup.layers.as_slice(),
                [Expression {
                    syntax: syn::Expr::Call(_),
                    ..
                }]
            ));
        },
    )
}

#[test]
fn handlers_include_methods_and_what_closures_call() -> TestResult {
    with_routes(
        "struct Api;
        impl Api { async fn show() -> HttpResponse { ok().await } }
        async fn called() -> HttpResponse { ok().await }
        #[get(\"/unregistered\")] async fn unregistered() -> HttpResponse { ok().await }
        async fn unused() -> HttpResponse { ok().await }
        fn main() {
            HttpServer::new(|| App::new()
                .route(\"/a\", web::get().to(Api::show))
                .route(\"/b\", web::get().to(|| async { called().await })));
        }",
        |index, sources| {
            let names: Vec<_> = index
                .handlers
                .iter()
                .map(|function| sources.function_name(*function))
                .collect();
            assert_eq!(names, ["Api::show", "called", "unregistered"]);
            let free = index.free_handlers(sources.functions);
            let free: Vec<_> = sources
                .functions
                .handlers(&free)
                .map(|function| sources.function_name(function))
                .collect();
            assert_eq!(free, ["called", "unregistered"]);
        },
    )
}

#[test]
fn calls_that_are_nested_too_deeply_are_marked() -> TestResult {
    let levels = (0..200)
        .map(|level| {
            format!(
                "fn level{level}(cfg: &mut web::ServiceConfig) {{ level{}(cfg); }}\n",
                level + 1
            )
        })
        .collect::<String>();
    let source = format!(
        "{levels}fn level200(cfg: &mut web::ServiceConfig) {{ cfg.route(\"/x\", web::get().to(ok)); }}
        fn main() {{ HttpServer::new(|| App::new().configure(level0).route(\"/y\", web::get().to(ok))); }}"
    );
    with_routes(&source, |index, _| {
        assert_eq!(causes(&index.apps[0].services), [Cause::TooLarge]);
        assert_eq!(index.apps[0].services.len(), 2);
    })
}

#[test]
fn calls_that_double_at_each_level_end() -> TestResult {
    let levels = (0..30)
        .map(|level| {
            let next = level + 1;
            format!("fn level{level}(cfg: &mut web::ServiceConfig) {{ level{next}(cfg); level{next}(cfg); }}\n")
        })
        .collect::<String>();
    let source = format!(
        "{levels}fn level30(cfg: &mut web::ServiceConfig) {{ cfg.route(\"/x\", web::get().to(ok)); }}
        fn main() {{ HttpServer::new(|| App::new().configure(level0)); }}"
    );
    with_routes(&source, |index, _| {
        assert!(causes(&index.apps[0].services).contains(&Cause::TooLarge));
    })
}

#[test]
fn a_long_chain_of_calls_fits_in_the_stack() -> TestResult {
    let routes = ".route(\"/x\", web::get().to(ok))".repeat(3000);
    let source = format!("fn main() {{ HttpServer::new(|| App::new(){routes}); }}");
    with_routes(&source, |index, _| {
        assert_eq!(index.count_routes(), 3000);
    })
}
