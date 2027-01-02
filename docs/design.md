# Web Doctor architecture

`cargo web-doctor` and `cargo axum-doctor` run the same analyzer in process.
Each command supplies its name, its version and the frameworks it checks.
Dependencies point one way:

```text
web-doctor -> axum-doctor -> web-doctor-engine -> web-doctor-core
```

[web-doctor-core](../crates/web-doctor-core) owns the rule registry, diagnostic
filters, and report formats. Its optional `rust-rules` feature provides checks
that work on Cargo metadata, Dockerfiles, Rust syntax, and suppression directives.
It reads no files.

[web-doctor-engine](../crates/web-doctor-engine) reads the workspace, its
configuration and its sources. It resolves modules and calls, runs the rules that
apply to every framework, and owns the command line. It learns about frameworks
only from the `Framework` values that a command passes in.

[axum-doctor](../crates/axum-doctor) finds Axum routes and handlers and runs the
Axum rules. Some of those rules call a check from the engine with an Axum rule ID,
the Axum handlers and advice for Axum users.

The Actix Web, Rocket, Salvo, Warp, and Laravel Rust libraries check individual
route patterns or path segments. They depend directly on the core and return
`Option<Diagnostic>`. `laravel-doctor` re-exports the Laravel Rust check and
provides a Cargo command.

## How a check runs

1. The engine discovers packages with `cargo metadata --no-deps`, loads
   configuration, and selects the packages that depend on a framework. It reads
   framework versions from `Cargo.lock` when possible. Otherwise, Cargo resolves
   dependencies.
2. The engine parses Rust files and indexes their modules, imports and functions.
   The index is read-only after this step.
3. Each framework that the workspace uses derives its routes and handlers from the
   index and runs its enabled rules. For Axum, this combines static prefixes with
   nested paths and tracks merged routers, layers, fallbacks, and state.
   `inspect routes` keeps unresolved router references visible. The scanner cannot
   evaluate runtime expressions.
4. The engine runs the shared rules once for the workspace. The core applies
   severity and confidence settings, then removes duplicates with the same
   fingerprint and source span. Low-confidence findings are hidden by default.
5. The core matches inline suppressions and checks for unused directives.
   It numbers repeated fingerprints before applying the baseline. Findings
   outside changed ranges get the first numbers so new occurrences in changed
   lines remain visible.
6. The CLI renders the report and sets the exit code from the failure thresholds.

## Trust boundaries

The scanner never runs application code or build scripts. Cargo can download
crates and update the lockfile. Use `--locked --offline` to prevent both.
The `ci` command enables `--locked` by default. See the
[Cargo metadata policy](../crates/axum-doctor/docs/configuration.md#cargo-metadata-policy)
for lockfile verification and fallback commands.

The scanner skips symlinks that point outside the package or workspace. It
parses each file once, resolves modules through every scanned path, and reports
the real path. Relative editor overlays start at the package root for one
selected package and at the workspace root otherwise.

## Adding a framework

Implement `Framework` from the engine. Its
[README](../crates/web-doctor-engine/README.md) has an example, and the
[fake frameworks](../crates/web-doctor-engine/tests/engine/framework.rs) in its
tests are complete ones.

1. Return the crate that selects the framework and the metadata of its rules. Give
   its rule IDs a prefix of their own.
2. In `analyze`, find the handlers in the source index and collect them in
   `Handlers`. Run the rules that `context.settings()` enables. Use the engine's
   `checks` where one fits. In a check without handlers, look only at the packages
   that `context.owns` accepts, so that two frameworks do not report the same line.
3. Pass the framework to `run_cli` in each command that supports it, as
   [`cargo web-doctor`](../crates/web-doctor/src/main.rs) does. A new command also
   implements `Tool`.

An analyzer that does not read Cargo workspaces can use `web-doctor-core` alone.
See its [example analyzer](../crates/web-doctor-core/tests/framework/main.rs).
