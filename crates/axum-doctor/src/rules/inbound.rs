mod body;
mod bounded_clients;
mod covered_handlers;
mod deadline;
mod evaluate;
mod exports;
mod functions;
mod known_calls;
mod production_code;
mod value;
mod wait;

use std::collections::BTreeMap;

use crate::model::{ProjectSnapshot, SourceSpan};

pub(super) use bounded_clients::classify_clients;
pub(super) use value::{Coverage, Service};
pub(super) use wait::Wait;

pub(super) fn inbound_services(project: &ProjectSnapshot) -> Vec<Service> {
    let index = functions::FunctionIndex::new(project);
    let mut services = BTreeMap::<(String, String, usize, usize), Service>::new();
    for service in evaluate::exposed_services(&index, evaluate::Exposure::Inbound) {
        let SourceSpan { file, line, column } = &service.span;
        let key = (service.package.clone(), file.to_string(), *line, *column);
        if let Some(known) = services.get_mut(&key) {
            value::join_routes(&mut known.routes, service.routes, value::Join::Exposures);
        } else {
            services.insert(key, service);
        }
    }
    services.into_values().collect()
}
