//! Reusable Rust checks. Each module exposes a `spec` factory for the
//! analyzer's rule ID and a `check` function over borrowed project facts.
//! Callers select packages and supply source text, including editor overlays.
//! Checks that read syntax borrow a [`syn::File`] parsed from that text, so
//! an analyzer can parse each file once and share the tree between checks.
//! No check reads the filesystem or loads a framework.
//!
//! ```
//! use web_doctor_core::rust_rules::missing_lockfile::{self, Lockfile};
//! use web_doctor_core::RuleMetadata;
//!
//! let spec = missing_lockfile::spec("APP01");
//! let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
//! let findings = missing_lockfile::check(&rule, Lockfile::Missing, ["api"]);
//! assert_eq!(findings[0].id, "APP01");
//! ```

use camino::Utf8Path;

pub mod dbg_macro;
pub mod env_secret_fallback;
mod handler;
mod macro_calls;
pub mod missing_lockfile;
mod names;
pub mod remote_call_in_transaction;
pub mod suppression_missing_reason;
mod test_context;
pub mod unparsed_source;
pub mod unused_suppression;

pub use handler::HandlerRule;
pub use macro_calls::visit_arguments as visit_macro_arguments;
pub use test_context::{
    is_conditional, is_conditional_expr, is_conditional_statement, is_test_only, is_test_only_expr,
    TestCode,
};

/// Evidence key for source identities shared with the diagnostic pipeline.
pub const IDENTIFIER: &str = "identifier";

/// Source text and its workspace-relative path.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub package: &'a str,
    pub path: &'a Utf8Path,
    pub text: &'a str,
}
