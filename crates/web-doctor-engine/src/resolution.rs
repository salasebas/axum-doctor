//! Resolves modules, imports and functions across the scanned crates.

mod names;
mod paths;
mod scope;
mod symbols;

pub(crate) use self::paths::{candidate_paths, rooted_target};
pub use self::paths::{last_segment, path_segments, rooted_segments, segments, ABSOLUTE};
pub use self::scope::{
    pattern_names, FunctionReference, FunctionSymbolKey, Handlers, Scope, TypeName,
};
pub(crate) use self::symbols::Caller;
pub use self::symbols::{FunctionResolution, FunctionSymbolIndex};
