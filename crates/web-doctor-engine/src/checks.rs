//! Checks that need handlers, for any framework.
//!
//! A framework registers each one under its own rule ID and passes the facts that differ,
//! such as its handlers and the advice for its users.

pub mod blocking_work;
pub mod handlers;
pub mod panic_abort;
pub mod response_status;
