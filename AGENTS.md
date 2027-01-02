# Repo shape

- `web-doctor-core` owns shared rules, diagnostics, filtering, and reporting. Test it without framework dependencies.
- `web-doctor-engine` reads workspaces and sources, runs the shared rules, and owns configuration, baselines, and the CLI. Keep framework knowledge out of it. Test it with the fake frameworks in `tests/engine`, and run the `axum-doctor` tests too, which cover the shared checks.
- `web-doctor` provides `cargo web-doctor` for Axum projects.
- `axum-doctor` owns the Axum routes, rules, Rust API, `cargo axum-doctor`, fixtures, and rule docs.
- `actix-doctor`, `rocket-doctor`, `salvo-doctor`, `warp-doctor`, and `laravel-rust-doctor` check route patterns or path segments.
- `laravel-doctor` re-exports `laravel-rust-doctor`’s route check and provides `cargo laravel-doctor`.

# Conventions

- Before adding or changing Axum rules, rule pages, or public diagnostics, read [Writing rules](crates/axum-doctor/docs/writing-rules.md).
- Prefer parsed syntax and route metadata when available.
- Split large modules by responsibility.
- Use Conventional Commits for `release-plz`.
- Do not edit `CHANGELOG.md` by hand. `release-plz` updates it.
