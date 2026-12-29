mod deadline;
mod evaluate;
mod functions;
mod known_calls;
mod value;

use std::collections::BTreeMap;

use crate::model::{ProjectSnapshot, SourceSpan};

pub(super) use value::{Coverage, Service};

pub(super) fn inbound_services(project: &ProjectSnapshot) -> Vec<Service> {
    let files = functions::parse_production_files(project);
    let index = functions::FunctionIndex::new(project, &files);
    let mut services = BTreeMap::<(String, String, usize, usize), Service>::new();
    for service in evaluate::exposed_services(&index) {
        let SourceSpan { file, line, column } = &service.span;
        let key = (service.package.clone(), file.to_string(), *line, *column);
        if let Some(known) = services.get_mut(&key) {
            known.join_routes(service, Coverage::min);
        } else {
            services.insert(key, service);
        }
    }
    services.into_values().collect()
}
