mod blocking_calls;
mod body;
mod deadline;
mod early_response;
mod evaluate;
mod exports;
mod functions;
mod known_calls;
mod order;
mod outside_binaries;
mod production_code;
mod rebuilt_forms;
mod remote_calls;
mod request_functions;
mod served;
mod upload;
mod upload_sizes;
mod value;

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{ProjectSnapshot, SourceSpan};

pub(super) use blocking_calls::blocking_calls;
pub(super) use functions::FunctionIndex;
pub(super) use order::{Placement, Rejection};
pub(super) use rebuilt_forms::{rebuilt_forms, RebuiltForm};
pub(super) use remote_calls::RemoteCalls;
pub(super) use request_functions::request_functions;
pub(super) use served::Application;
pub(super) use value::{Route, Service};

pub(super) struct Inbound {
    pub(super) services: Vec<Service>,
    pub(super) applications: Vec<Application>,
    request_handlers: BTreeSet<usize>,
}

pub(super) fn inbound(
    project: &ProjectSnapshot,
    index: &FunctionIndex<'_>,
    internal_listeners: &[String],
) -> Inbound {
    let exposed = evaluate::exposed_services(index);
    let request_handlers = exposed
        .services
        .iter()
        .flat_map(|service| &service.routes)
        .filter_map(|route| route.handler)
        .chain(index.handlers(&project.handlers))
        .collect();
    let applications = served::applications(
        &project.workspace,
        index,
        &exposed.calls,
        &exposed.serve_calls,
        internal_listeners,
    );
    let mut services = BTreeMap::<(String, String, usize, usize), Service>::new();
    for service in exposed.services {
        let SourceSpan { file, line, column } = &service.span;
        let key = (service.package.clone(), file.to_string(), *line, *column);
        if let Some(known) = services.get_mut(&key) {
            value::join_routes(&mut known.routes, service.routes, value::Join::Exposures);
        } else {
            services.insert(key, service);
        }
    }
    Inbound {
        services: services.into_values().collect(),
        applications,
        request_handlers,
    }
}
