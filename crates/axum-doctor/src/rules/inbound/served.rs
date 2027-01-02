use std::collections::{BTreeMap, BTreeSet};

use web_doctor_core::SourceSpan;
use web_doctor_engine::functions::FunctionIndex;
use web_doctor_engine::model::{SourceTarget, WorkspaceInfo};

use super::outside_binaries::outside_binaries;
use super::value::{join_routes, Join, Service};

pub(super) struct ServeCall {
    pub(super) functions: Vec<usize>,
    pub(super) span: SourceSpan,
    pub(super) polled: bool,
    pub(super) unix_socket: bool,
    pub(super) service: Option<Service>,
}
pub(in crate::rules) struct Application {
    pub(in crate::rules) package: String,
    pub(in crate::rules) binary: String,
    pub(in crate::rules) target: SourceTarget,
    pub(in crate::rules) listeners: Vec<Listener>,
}

pub(in crate::rules) struct Listener {
    pub(in crate::rules) unix_socket: bool,
    pub(in crate::rules) service: Option<Service>,
}

impl Application {
    pub(in crate::rules) fn network_services(&self) -> Option<Vec<&Service>> {
        self.listeners
            .iter()
            .filter(|listener| !listener.unix_socket)
            .map(|listener| listener.service.as_ref())
            .collect()
    }

    pub(in crate::rules) fn fingerprint(&self, rule: &str) -> String {
        format!("{rule}:{}:{}", self.package, self.binary)
    }
}

pub(super) fn applications(
    workspace: &WorkspaceInfo,
    index: &FunctionIndex<'_>,
    calls: &BTreeMap<usize, BTreeSet<usize>>,
    serve_calls: &[ServeCall],
    internal: &[String],
) -> Vec<Application> {
    let servers = Servers {
        index,
        calls,
        serve_calls,
        internal,
    };
    let mut applications = Vec::new();
    for (main, function) in index.functions.iter().enumerate() {
        let SourceTarget::Binary(root) = &function.file.target else {
            continue;
        };
        let is_entry_point = function.signature.ident == "main"
            && function.owner.is_none()
            && function.module.is_empty();
        if is_entry_point {
            applications.push(Application {
                package: function.file.package.clone(),
                binary: binary_name(&function.file.package, root),
                target: function.file.target.clone(),
                listeners: servers.awaited_by(vec![main]),
            });
        }
    }
    for binary in outside_binaries(workspace, index) {
        let Some(first) = binary.runs.first() else {
            continue;
        };
        applications.push(Application {
            package: index.functions[*first].file.package.clone(),
            binary: binary_name(&binary.package.name, binary.path),
            target: SourceTarget::Binary(binary.path.to_owned()),
            listeners: servers.awaited_by(binary.runs),
        });
    }
    applications.retain(|application| !application.listeners.is_empty());
    applications
}

struct Servers<'a> {
    index: &'a FunctionIndex<'a>,
    calls: &'a BTreeMap<usize, BTreeSet<usize>>,
    serve_calls: &'a [ServeCall],
    internal: &'a [String],
}

impl Servers<'_> {
    fn is_internal(&self, id: usize) -> bool {
        let name = &self.index.functions[id].signature.ident;
        self.internal.iter().any(|internal| name == internal)
    }

    fn reachable(&self, mut pending: Vec<usize>) -> BTreeSet<usize> {
        let mut reached = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if self.is_internal(id) || !reached.insert(id) {
                continue;
            }
            pending.extend(self.calls.get(&id).into_iter().flatten());
        }
        reached
    }

    fn awaited_by(&self, entry_points: Vec<usize>) -> Vec<Listener> {
        let reached = self.reachable(entry_points);
        let mut listeners = BTreeMap::<_, Listener>::new();
        for call in self.serve_calls {
            let is_reached = call
                .functions
                .first()
                .is_some_and(|id| reached.contains(id));
            if !call.polled || !is_reached || call.functions.iter().any(|id| self.is_internal(*id))
            {
                continue;
            }
            let SourceSpan { file, line, column } = &call.span;
            let listener = listeners
                .entry((file, *line, *column))
                .or_insert_with(|| Listener {
                    unix_socket: false,
                    service: None,
                });
            listener.unix_socket |= call.unix_socket;
            match (&mut listener.service, &call.service) {
                (Some(known), Some(service)) => {
                    known.all_routes_known &= service.all_routes_known;
                    join_routes(&mut known.routes, service.routes.clone(), Join::Exposures);
                }
                (known @ None, service) => known.clone_from(service),
                (Some(_), None) => {}
            }
        }
        listeners.into_values().collect()
    }
}

fn binary_name(package: &str, root: &camino::Utf8Path) -> String {
    match (
        root.file_stem(),
        root.parent().and_then(|parent| parent.file_name()),
    ) {
        (Some("main"), Some("src")) | (None, _) => package.to_owned(),
        (Some("main"), Some(directory)) => directory.to_owned(),
        (Some(stem), _) => stem.to_owned(),
    }
}
