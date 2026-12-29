# Web Doctor architecture

The workspace builds two Cargo commands and a shared library.

- `web-doctor` provides `cargo web-doctor`. It currently runs the Axum
  analyzer in process and supplies its own identity for reports.
- `axum-doctor` provides the Axum scanner, its Rust API, and the specialized
  `cargo axum-doctor` command. Both commands share the parser and rule catalog.
- `web-doctor-core` defines the rule registry, filtering, and output formats.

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
`AXD` checks, configuration discovery, and inline directive syntax. It also
decides when a new route matters outside the changed lines of a diff.

## Axum pipeline

`check` follows this static pipeline:

1. Resolve Cargo workspace/project by reading Cargo metadata.
2. Select packages and build the dependency index.
3. Load and merge configuration.
4. Scan Rust source files.
5. Build Axum route topology and flattened effective route index.
6. Execute built-in rules.
7. Apply rule overrides and confidence filters, compute fingerprints, and
   deduplicate findings by fingerprint and span.
8. Match inline suppressions and report unused directives.
9. Apply the baseline, sort findings, and compute the summary.
10. Render output.
11. Return a threshold-based exit code.

The default mode does not run user code, build scripts, `cargo check`, or
`cargo clippy`.

## Trust Boundaries

The static scanner treats the target workspace as untrusted input. Cargo
metadata discovery is the only default external command; `--locked` and
`--offline` thread directly into `cargo metadata` for callers that need lockfile
or network constraints. The `ci` subcommand enables `--locked` by default.

Source scanning is bounded by canonical filesystem paths. Candidate Rust files
are read only after their canonical target remains inside the discovered
workspace root. A symlinked file that resolves inside the workspace is scanned;
a symlinked file that resolves outside the workspace is skipped. In-memory file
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
