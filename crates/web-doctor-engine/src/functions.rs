//! Indexes the functions of a project and resolves the calls between them.

mod blocking_calls;
mod exports;
mod index;
mod production_code;
mod remote_calls;
mod request_functions;

use std::collections::BTreeSet;

pub(crate) use self::blocking_calls::{blocking_calls, BlockingWork};
pub use self::index::{CallTarget, Function, FunctionIndex};
pub use self::production_code::{is_test_statement, production_arms, production_statements};
pub(crate) use self::remote_calls::RemoteCalls;
pub(crate) use self::request_functions::request_functions;

/// The functions of a project and the ones that receive its requests.
#[derive(Clone, Copy)]
pub struct RequestCode<'a, 'p> {
    pub index: &'a FunctionIndex<'p>,
    /// Positions of the handlers in [`FunctionIndex::functions`].
    pub handlers: &'a BTreeSet<usize>,
}
