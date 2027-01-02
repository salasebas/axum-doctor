use std::{env, panic, thread};

use crate::{DoctorError, DoctorResult};

const MIN_STACK_SIZE: usize = 16 * 1024 * 1024;

// proc-macro2 keeps every parsed source in a thread-local map until the thread exits.
pub(crate) fn on_scan_thread<T: Send>(
    scan: impl FnOnce() -> DoctorResult<T> + Send,
) -> DoctorResult<T> {
    thread::scope(|scope| {
        thread::Builder::new()
            .name("web-doctor-scan".to_string())
            .stack_size(stack_size())
            .spawn_scoped(scope, scan)
            .map_err(|source| DoctorError::Internal {
                message: "failed to start the scan thread".to_string(),
                source: Some(source.to_string()),
            })?
            .join()
            .unwrap_or_else(|payload| panic::resume_unwind(payload))
    })
}

// An explicit stack size overrides `RUST_MIN_STACK`, and the 2 MiB default is too small for syn.
fn stack_size() -> usize {
    env::var("RUST_MIN_STACK")
        .ok()
        .and_then(|size| size.parse().ok())
        .map_or(MIN_STACK_SIZE, |size: usize| size.max(MIN_STACK_SIZE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_panic_reaches_the_caller_with_its_payload() {
        let caught =
            panic::catch_unwind(|| on_scan_thread::<()>(|| panic::resume_unwind(Box::new("boom"))));

        assert_eq!(
            caught
                .err()
                .and_then(|payload| payload.downcast_ref().copied()),
            Some("boom")
        );
    }
}
