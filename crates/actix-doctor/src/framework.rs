use web_doctor_engine::{Analysis, AnalysisContext, Framework, RuleMetadata};

use crate::route_index::{RouteIndex, Sources};

pub(crate) const ACTIX_WEB: &str = "actix-web";

/// The Actix Web 4 checks for a `web-doctor-engine` analyzer.
#[derive(Debug, Clone, Copy)]
pub struct ActixWeb;

impl Framework for ActixWeb {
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
        Analysis {
            diagnostics: Vec::new(),
            routes: RouteIndex::new(&sources).count_routes(),
        }
    }

    fn describe_routes(&self, context: AnalysisContext<'_>) -> String {
        let sources = Sources::new(context.project(), context.functions());
        RouteIndex::new(&sources).describe(&sources)
    }
}
