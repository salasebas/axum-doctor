# Web Doctor architecture

The workspace separates project scanning from checks on individual route patterns.

- `web-doctor` provides `cargo web-doctor`. It currently runs the Axum
  analyzer in process and supplies its own identity for reports.
- `axum-doctor` provides the Axum scanner, its Rust API, and the specialized
  `cargo axum-doctor` command. Both commands share the parser and rule catalog.
- `web-doctor-core` defines the rule registry, filtering, and output formats.
- The Actix Web, Rocket, Salvo, Warp, and Laravel Rust libraries accept
  route patterns or path segments and return an optional `Diagnostic`.
  They depend directly on `web-doctor-core` and run without Axum.
- `laravel-doctor` exposes `laravel-rust-doctor` through a Cargo command
  and re-exports its `check_route` function.

## Shared Rust checks

`web-doctor-core` works on its own for rule registration, diagnostics,
severity overrides, suppression matching, baselines and reports. Enable
its `rust-rules` feature to reuse 18 checks without linking an analyzer.

- Twelve checks consume Cargo facts, Dockerfile text, source files, functions
  or suppression directives. They cover the lockfile, resolver, duplicate
  runtime dependencies, floating image tags, debug builds, debug prints,
  tracing initialization, hardcoded binds and secrets, HTTP timeouts, missing
  suppression reasons and unused suppressions.
- Six checks consume functions that an analyzer has classified as handlers.
  They detect pool or HTTP client construction, environment reads, unwraps,
  placeholders and panics. The analyzer supplies guidance for its framework.

The caller reads files and supplies in-memory text, including editor overlays.
It assigns IDs and documentation URLs, selects packages and dependencies,
and decides which checks to register. For example, the Axum adapter assigns
`AXD6002` to the shared client timeout check and runs it on production source
files. It runs `AXD6001` only on handlers.

## Adding a framework

Depend on `web-doctor-core` directly. The [example framework test](https://github.com/salasebas/web-doctor/blob/main/crates/web-doctor-core/tests/framework/main.rs)
runs a rule and renders reports without linking the Axum scanner.

- Implement `Tool` for the analyzer's name, version, links, fingerprint key,
  and baseline command.
- Supply project facts, config, and an execution mode to `RuleRegistry`.
  Register executable checks with `extend`. Use `extend_catalog_only` for
  diagnostics produced after rule execution, such as unused suppressions.
- Let `DiagnosticPolicy::process` apply overrides and filters. Supply a
  stable fingerprint function and decide how to report unused directives.
- Use `DoctorReport::from_processed` to retain filter counts. Pass the report
  and catalog to the shared renderers. The CLI controls file I/O and exit codes.

Axum owns package selection, source indexing, route and handler detection,
the `AXD` catalog, router and middleware checks, configuration discovery, and inline directive syntax. It also
decides when a new route matters outside the changed lines of a diff.

## Axum pipeline

`check` follows this static pipeline:

1. List workspace packages with `cargo metadata --no-deps`.
2. Load and merge configuration.
3. Read the Axum version of each package from `Cargo.lock` and select packages.
   Cargo resolves the dependencies instead when an enabled rule reads the
   dependency graph or the lockfile
   [cannot answer](../crates/axum-doctor/docs/configuration.md#cargo-metadata-policy).
4. Scan Rust source files.
5. Build Axum route topology and flattened effective route index.
6. Execute the built-in rules that are on.
7. Apply rule overrides and confidence filters, compute fingerprints, and
   deduplicate findings by fingerprint and span.
8. Match inline suppressions and report unused directives for rules that are on.
9. Number findings that share a fingerprint. Start with those outside the
   changed ranges.
10. Apply the baseline, sort findings, and compute the summary.
11. Render output.
12. Return a threshold-based exit code.

The default mode does not run user code, build scripts, `cargo check`, or
`cargo clippy`.

## Trust Boundaries

The static scanner treats the target workspace as untrusted input. Cargo is the
only default external command. The scanner runs `cargo metadata` and, to verify the
lockfile with `--locked`, `cargo update --workspace --locked`. `--locked` and
`--offline` thread directly into both for callers that need lockfile or network
constraints. The `ci` subcommand enables `--locked` by default.

`Cargo.lock` replaces dependency resolution only when Cargo would pin every
workspace package to the same versions. Cargo always decides whether `--locked`
holds. See the
[Cargo metadata policy](../crates/axum-doctor/docs/configuration.md#cargo-metadata-policy).

Source scanning is bounded by canonical filesystem paths. Candidate Rust files
are read only after their canonical target remains inside the discovered
workspace root. A symlinked file that resolves inside its package is scanned;
a symlinked file that resolves to another package or outside the workspace is
skipped. All paths that lead to one file share a single read and parse. Findings
use the real path, which stays the same when links are added or removed, and
module resolution uses every scanned path. In-memory file
overlays are package-root relative unless absolute, and absolute overlays are
accepted only when they remain inside the package and workspace boundaries.

## Limits

The MVP uses AST-assisted heuristics rather than full rustc type resolution.
Each diagnostic carries a confidence value, and low-confidence findings are
excluded by default unless configured otherwise.

The route index is a reusable fact layer. It models common static
`Router::new()` chains, direct builder assignments, simple reassignment,
function return expressions, nested routers, merged routers, fallbacks,
route-layer calls, router-layer calls, and state attachments. Static string
prefixes are folded into flattened effective paths. Router references that
cannot be resolved from syntax are retained as low-confidence unresolved facts
so inspect output and future rules can explain what was skipped without
pretending runtime builder variables were evaluated.
