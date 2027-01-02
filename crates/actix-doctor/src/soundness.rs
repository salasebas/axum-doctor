use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::fs;
use std::sync::Mutex;

use actix_router::ResourceDef;
use camino::Utf8PathBuf;
use serde_json::{json, Value};
use web_doctor_core::{DoctorReport, Tool};
use web_doctor_engine::{
    Analysis, AnalysisContext, Analyzer, CheckOptions, Framework, RuleMetadata,
};

use crate::framework::ACTIX_WEB;
use crate::route_index::{RouteIndex, Sources};
use crate::routing::guards::{Guards, Method};
use crate::routing::services::{
    always_taken, Answer, App, DefaultService, DefaultServices, Presence, Resolved, Resource,
    RouteEntry, Service,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Handler(String),
    Nobody,
    Anything,
}

type Outcomes = BTreeSet<Outcome>;

type Patterns = RefCell<HashMap<(String, bool), ResourceDef>>;

struct Walk<'t> {
    patterns: &'t Patterns,
    method: Method<'t>,
    app_default: Outcomes,
}

impl<'t> Walk<'t> {
    fn of_app(patterns: &'t Patterns, app: &App<'_>, method: &'t str, path: &str) -> Outcomes {
        let mut app_default = with_defaults(&app.default_services, &nobody());
        let is_unresolved = |service: &Service<'_>| matches!(service, Service::Unresolved(_));
        if app.services.iter().any(is_unresolved) {
            app_default.insert(Outcome::Anything);
        }
        let walk = Walk {
            patterns,
            method: Method::Named(method),
            app_default,
        };
        walk.list(&app.services, path, &walk.app_default)
    }

    fn list(&self, services: &[Service<'_>], path: &str, default: &Outcomes) -> Outcomes {
        let mut found = Outcomes::new();
        for service in services {
            let (answers, is_final) = match service {
                Service::Unresolved(_) | Service::Files(_) => {
                    (Outcomes::from([Outcome::Anything]), false)
                }
                Service::Scope(scope) => {
                    let (rests, is_known) = self.rests(&scope.prefix, path);
                    let default = with_defaults(&scope.default_services, &self.app_default);
                    let answers = rests
                        .iter()
                        .flat_map(|rest| self.list(&scope.services, rest, &default))
                        .collect();
                    self.taken(is_known, scope.presence, &scope.guards, answers)
                }
                Service::Resource(resource) => {
                    let (is_match, is_known) = match &resource.paths {
                        Resolved::Known(paths) => {
                            (paths.iter().any(|it| self.matches(it, path)), true)
                        }
                        Resolved::Unknown => (true, false),
                    };
                    let answers = match is_match {
                        true => self.resource(resource),
                        false => Outcomes::new(),
                    };
                    self.taken(is_known, resource.presence, &resource.guards, answers)
                }
            };
            found.extend(answers);
            if is_final {
                return found;
            }
        }
        found.extend(default.iter().cloned());
        found
    }

    fn taken(
        &self,
        is_known: bool,
        presence: Presence,
        guards: &Guards,
        answers: Outcomes,
    ) -> (Outcomes, bool) {
        if answers.is_empty() || !guards.methods_that_may_pass().contains(self.method) {
            return (Outcomes::new(), false);
        }
        let is_final = is_known && always_taken(presence, guards).contains(self.method);
        (answers, is_final)
    }

    fn resource(&self, resource: &Resource<'_>) -> Outcomes {
        let Answer::Routes {
            routes,
            default_services,
        } = &resource.answer
        else {
            return Outcomes::from([Outcome::Anything]);
        };
        let mut found = Outcomes::new();
        for entry in routes {
            match entry {
                RouteEntry::Unresolved(_) => {
                    found.insert(Outcome::Anything);
                }
                RouteEntry::Route(route) => {
                    if route.guards.methods_that_may_pass().contains(self.method) {
                        let handler = route.handler.as_ref();
                        found.insert(handler.map_or(Outcome::Nobody, |handler| {
                            Outcome::Handler(handler.name.clone())
                        }));
                    }
                    if route.methods_always_taken().contains(self.method) {
                        return found;
                    }
                }
            }
        }
        found.extend(with_defaults(default_services, &nobody()));
        found
    }

    fn match_length(&self, pattern: &str, is_prefix: bool, path: &str) -> Option<usize> {
        let mut patterns = self.patterns.borrow_mut();
        let parsed = patterns
            .entry((pattern.to_owned(), is_prefix))
            .or_insert_with(|| {
                let needs_slash = !pattern.is_empty() && !pattern.starts_with('/');
                let pattern = format!("{}{pattern}", if needs_slash { "/" } else { "" });
                if is_prefix {
                    ResourceDef::prefix(pattern)
                } else {
                    ResourceDef::new(pattern)
                }
            });
        parsed.find_match(path)
    }

    fn matches(&self, pattern: &str, path: &str) -> bool {
        self.match_length(pattern, false, path).is_some()
    }

    fn rests<'p>(&self, prefix: &Resolved<String>, path: &'p str) -> (Vec<&'p str>, bool) {
        match prefix {
            Resolved::Known(prefix) => {
                let length = self.match_length(prefix, true, path);
                let rest = length.map(|length| &path[length..]);
                (rest.into_iter().collect(), true)
            }
            Resolved::Unknown => {
                let ends = path.match_indices('/').map(|(start, _)| &path[start..]);
                (ends.chain([""]).collect(), false)
            }
        }
    }
}

fn nobody() -> Outcomes {
    Outcomes::from([Outcome::Nobody])
}

fn with_defaults(defaults: &DefaultServices, otherwise: &Outcomes) -> Outcomes {
    let mut found: Outcomes = defaults
        .iter()
        .map(|default| Outcome::Handler(default.handler.name.clone()))
        .collect();
    let is_certain = |default: &DefaultService| default.presence == Presence::Always;
    if !defaults.iter().any(is_certain) {
        found.extend(otherwise.iter().cloned());
    }
    found
}

fn handlers<'t>(services: &'t [Service<'t>], defaults: &'t DefaultServices) -> Vec<&'t str> {
    let names = |defaults: &'t DefaultServices| {
        defaults.iter().map(|default| default.handler.name.as_str())
    };
    let mut found: Vec<&str> = names(defaults).collect();
    for service in services {
        match service {
            Service::Scope(scope) => {
                found.extend(handlers(&scope.services, &scope.default_services));
            }
            Service::Resource(resource) => {
                if let Answer::Routes {
                    default_services, ..
                } = &resource.answer
                {
                    found.extend(names(default_services));
                }
                found.extend(resource.routes().iter().filter_map(|entry| match entry {
                    RouteEntry::Route(route) => Some(route.handler.as_ref()?.name.as_str()),
                    RouteEntry::Unresolved(_) => None,
                }));
            }
            Service::Files(_) | Service::Unresolved(_) => {}
        }
    }
    found
}

struct Comparison {
    answers: Value,
    result: Mutex<Option<Value>>,
}

#[derive(Default)]
struct Totals {
    exact: usize,
    open: usize,
    unresolved: usize,
}

impl Comparison {
    fn compare(&self, apps: &BTreeMap<String, Vec<&App<'_>>>) -> Option<Value> {
        let requests = self.answers["requests"].as_array()?;
        let mut failures = Vec::new();
        let mut totals = Totals::default();
        let patterns = Patterns::default();
        let cases = self.answers["cases"].as_object()?;
        for (case, settings) in cases {
            let number: usize = case.strip_prefix("case_")?.parse().ok()?;
            let mut kinds = BTreeSet::new();
            let mut fail = |kind: &str, detail: String| {
                if kinds.insert(kind.to_owned()) {
                    failures.push(json!({ "case": number, "kind": kind, "detail": detail }));
                }
            };
            let Some(apps) = apps.get(case) else {
                fail("the app is missing", String::new());
                continue;
            };
            let known: BTreeSet<&str> = apps
                .iter()
                .flat_map(|app| handlers(&app.services, &app.default_services))
                .collect();
            for (index, request) in requests.iter().enumerate() {
                let [method, path] = [request[0].as_str()?, request[1].as_str()?];
                let allowed: Outcomes = apps
                    .iter()
                    .flat_map(|app| Walk::of_app(&patterns, app, method, path))
                    .collect();
                let is_open = allowed.contains(&Outcome::Anything);
                match allowed.len() {
                    _ if is_open => totals.unresolved += 1,
                    1 => totals.exact += 1,
                    _ => totals.open += 1,
                }
                for (bits, answers) in settings.as_array()?.iter().enumerate() {
                    let answered = answers[index].as_str();
                    let outcome =
                        answered.map_or(Outcome::Nobody, |name| Outcome::Handler(name.to_owned()));
                    let detail = |claim: &str| {
                        let [a, b, c] = [1, 2, 4].map(|bit| bits & bit != 0);
                        let answered = answered.unwrap_or("nobody");
                        format!(
                            "{method} {path} with a={a} b={b} c={c}: {answered} answered, {claim}"
                        )
                    };
                    if is_open || allowed.contains(&outcome) {
                        continue;
                    }
                    let kind = match answered {
                        Some(name) if !known.contains(name) => "a route is missing",
                        _ => "another route is certain",
                    };
                    fail(
                        kind,
                        detail(&format!("but the analyzer allows only {allowed:?}")),
                    );
                }
            }
        }
        let Totals {
            exact,
            open,
            unresolved,
        } = totals;
        Some(json!({
            "summary": format!(
                "{} programs, {} requests: {exact} with one possible answer, {open} with several, \
                 {unresolved} unresolved. {} failures.",
                cases.len(), cases.len() * requests.len(), failures.len()
            ),
            "failures": failures,
        }))
    }
}

impl Framework for Comparison {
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
        let index = RouteIndex::new(&sources);
        let mut apps: BTreeMap<String, Vec<&App<'_>>> = BTreeMap::new();
        for app in &index.apps {
            let module = &context.functions().functions[app.function].module;
            if let [_, case, ..] = module.as_slice() {
                apps.entry(case.clone()).or_default().push(app);
            }
        }
        if let Ok(mut result) = self.result.lock() {
            *result = self.compare(&apps);
        }
        Analysis::default()
    }

    fn describe_routes(&self, _: AnalysisContext<'_>) -> String {
        String::new()
    }
}

struct SoundnessCheck;

impl Tool for SoundnessCheck {
    const NAME: &'static str = "soundness";
    const VERSION: &'static str = "0.0.0";
    const DISPLAY_NAME: &'static str = "soundness";
    const INFORMATION_URI: &'static str = "https://example.org";
    const FINGERPRINT_KEY: &'static str = "soundnessFingerprint";
    const PRUNE_COMMAND: &'static str = "soundness";
}

#[test]
#[ignore = "benchmarks/actix/soundness/soundness.py generates the programs and runs it"]
fn the_tree_allows_every_answer_of_the_generated_apps() -> Result<(), Box<dyn Error>> {
    let project = Utf8PathBuf::from(std::env::var("ACTIX_SOUNDNESS")?);
    let answers = serde_json::from_slice(&fs::read(project.join("answers.json"))?)?;
    let comparison: &Comparison = Box::leak(Box::new(Comparison {
        answers,
        result: Mutex::new(None),
    }));
    let _: DoctorReport<SoundnessCheck> = Analyzer::new(&[comparison]).check(&CheckOptions {
        manifest_path: Some(project.join("Cargo.toml")),
        offline: true,
        ..CheckOptions::default()
    })?;
    let result = comparison
        .result
        .lock()
        .map_err(|error| error.to_string())?;
    let result = result
        .as_ref()
        .ok_or("the analyzer did not compare the answers")?;
    fs::write(
        project.join("result.json"),
        serde_json::to_vec_pretty(result)?,
    )?;
    assert_eq!(result["failures"], json!([]), "{}", result["summary"]);
    Ok(())
}
