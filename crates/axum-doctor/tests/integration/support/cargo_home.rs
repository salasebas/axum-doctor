use std::path::Path;
use std::sync::Once;
use std::{env, thread};

/// Gives this process its own `CARGO_HOME`, named after the first test that asks for it.
///
/// Cargo holds a lock there while it resolves, so a shared one makes these tests wait for
/// every other Cargo process on the machine. Nextest runs each test in its own process, so
/// one home for the whole test binary would also make them wait for each other.
pub fn use_private_cargo_home() {
    static SET: Once = Once::new();
    SET.call_once(|| {
        let homes = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cargo-home");
        let current = thread::current();
        let test = current.name().unwrap_or("worker").replace("::", "-");
        env::set_var("CARGO_HOME", homes.join(test));
    });
}
