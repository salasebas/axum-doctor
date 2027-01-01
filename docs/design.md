# Web Doctor architecture

`cargo web-doctor` and `cargo axum-doctor` run the same
[Axum analyzer](../crates/axum-doctor) in process. Each command supplies its
own name and version for reports.

[web-doctor-core](../crates/web-doctor-core) owns the rule registry, diagnostic
filters, and report formats. Its optional `rust-rules` feature provides checks
that work on Cargo metadata, Dockerfiles, Rust syntax, and suppression directives.
The analyzer chooses the inputs, identifies handlers, and assigns rule IDs.
For example, Axum checks production files for missing HTTP timeouts with
`AXD6002` and checks handlers for client construction with `AXD6001`.

The Actix Web, Rocket, Salvo, Warp, and Laravel Rust libraries check individual
route patterns or path segments. They depend directly on the core and return
`Option<Diagnostic>`. `laravel-doctor` re-exports the Laravel Rust check and
provides a Cargo command.

## How Axum checks a workspace

1. The analyzer discovers packages with `cargo metadata --no-deps`, loads
   configuration, and selects packages by Axum version. It reads versions
   from `Cargo.lock` when possible. Otherwise, Cargo resolves dependencies.
2. The scanner parses Rust files and indexes handlers and routes. It combines
   static prefixes with nested paths and tracks merged routers, layers,
   fallbacks, and state. `inspect routes` keeps unresolved router references
   visible. The scanner cannot evaluate runtime expressions.
3. The registry runs enabled rules. The core applies severity and confidence
   settings, then removes duplicates with the same fingerprint and source span.
   Low-confidence findings are hidden by default.
4. The core matches inline suppressions and checks for unused directives.
   It numbers repeated fingerprints before applying the baseline. Findings
   outside changed ranges get the first numbers so new occurrences in changed
   lines remain visible.
5. The CLI renders the report and sets the exit code from the failure thresholds.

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

Start with the [example analyzer](../crates/web-doctor-core/tests/framework/main.rs).
It depends on `web-doctor-core` and runs without Axum.

1. Implement `Tool` for the analyzer's report identity, links, fingerprint
   key, and baseline command.
2. Register checks with `RuleRegistry::extend`. Use `extend_catalog_only` for
   diagnostics produced later, such as unused suppressions.
3. Resolve overrides with `registry.settings`. Pass the same settings to
   `registry.run` and `DiagnosticPolicy` so both respect disabled rules.
4. Call `DiagnosticPolicy::process` with a stable fingerprint function and a
   callback for unused directives. Build the report with
   `DoctorReport::from_processed` to preserve filter counts.
