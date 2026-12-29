//! Reusable Rust checks. Each module exposes a `spec` factory for the
//! analyzer's rule ID and a `check` function over borrowed project facts.
//! Callers select packages and supply source text, including editor overlays.
//! Checks that read syntax borrow a [`syn::File`] parsed from that text, so
//! an analyzer can parse each file once and share the tree between checks.
//! No check reads the filesystem or loads a framework.
//!
//! ```
//! use web_doctor_core::{rust_rules::docker_latest, RuleMetadata};
//!
//! let spec = docker_latest::spec("APP01");
//! let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
//! let findings = docker_latest::check(&rule, "api/Dockerfile".as_ref(), "FROM rust:latest");
//! assert_eq!(findings[0].id, "APP01");
//! ```

use camino::Utf8Path;

pub mod dbg_macro;
pub mod debug_prints;
pub mod docker_debug_build;
pub mod docker_latest;
pub mod duplicate_runtime_crates;
mod handler;
pub mod hardcoded_bind;
pub mod hardcoded_secret;
mod macro_calls;
pub mod missing_lockfile;
pub mod missing_tracing_subscriber;
mod names;
pub mod reqwest_client_without_timeout;
pub mod suppression_missing_reason;
mod test_context;
pub mod unparsed_source;
pub mod unused_suppression;
pub mod workspace_resolver;

pub use handler::HandlerRule;
pub use test_context::{is_test_only, is_test_only_expr};

/// Evidence keys for source identities shared with the diagnostic pipeline.
pub const IDENTIFIER: &str = "identifier";
/// The name of the constructor that created a resource.
pub const CONSTRUCTOR: &str = "constructor";

/// Source text and its workspace-relative path.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub package: &'a str,
    pub path: &'a Utf8Path,
    pub text: &'a str,
}

/// A function indexed by the analyzer, with a one-based source line.
#[derive(Debug, Clone, Copy)]
pub struct Function<'a> {
    pub package: &'a str,
    pub path: &'a Utf8Path,
    pub name: &'a str,
    pub start_line: usize,
    pub body: &'a str,
}
