use std::path::Path;
use std::sync::Once;

/// Gives this test binary its own `CARGO_HOME`.
///
/// Cargo holds a lock there while it resolves, so a shared one makes these tests wait for
/// every other Cargo process on the machine.
pub fn use_private_cargo_home() {
    static SET: Once = Once::new();
    SET.call_once(|| {
        let homes = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cargo-home");
        std::env::set_var("CARGO_HOME", homes.join(env!("CARGO_CRATE_NAME")));
    });
}
