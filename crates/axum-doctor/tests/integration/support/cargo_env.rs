use std::path::Path;
use std::sync::Once;
use std::{env, thread};

/// Cargo keeps its `rustc` probes here, so only the first command runs them.
///
/// Commands that overlap can share it. Cargo probes again when it cannot parse the probes
/// that another command is still writing.
pub const SHARED_TARGET_DIR: &str = env!("CARGO_TARGET_TMPDIR");

/// Keeps Cargo offline, with the shared target directory and a `CARGO_HOME` of its own, named
/// after the first test that asks for it.
///
/// Cargo holds a lock in its home while it resolves, so a shared one makes these tests wait
/// for every other Cargo process on the machine. Nextest runs each test in its own process, so
/// one home for the whole test binary would also make them wait for each other.
pub fn set_cargo_env() {
    static SET: Once = Once::new();
    SET.call_once(|| {
        let homes = Path::new(SHARED_TARGET_DIR).join("cargo-home");
        let current = thread::current();
        let test = current.name().unwrap_or("worker").replace("::", "-");
        env::set_var("CARGO_HOME", homes.join(test));
        env::set_var("CARGO_TARGET_DIR", SHARED_TARGET_DIR);
        env::set_var("CARGO_NET_OFFLINE", "true");
    });
}
