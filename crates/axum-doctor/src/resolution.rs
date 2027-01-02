//! Resolves modules, imports and functions across the scanned crates.

mod names;
mod paths;
mod scope;
mod symbols;

pub(crate) use self::paths::{
    candidate_paths, last_segment, path_segments, rooted_segments, rooted_target, segments,
    ABSOLUTE,
};
pub use self::scope::Handlers;
pub(crate) use self::scope::{BlockScope, FunctionReference, FunctionSymbolKey, Scope, TypeName};
pub(crate) use self::symbols::{Caller, FunctionResolution, FunctionSymbolIndex};
