# Technical Design

The package is currently a single crate named `axum-doctor` with a
`cargo-axum-doctor` binary. Internally it is split along the future crate
boundaries described in the product prompt:

- `model`: serializable diagnostics, routes, source, workspace, baseline models
- `config`: TOML config, profiles, rule overrides
- `workspace`: Cargo metadata discovery and dependency indexing
- `source_index`: `.rs` file walking, `syn` parsing, function indexing, suppressions
- `route_index`: Axum router-chain extraction, route topology, and route
  canonicalization
- `rule`: rule metadata, registry, execution, deduplication
- `rules`: built-in production-readiness checks
- `baseline`: baseline read/write/filtering
- `output`: human, JSON, SARIF renderers
- `cli`: clap commands and exit codes

This keeps the public package name simple while preserving a clean path to
future workspace crates:

```txt
crates/axum-doctor-core
crates/axum-doctor-rules
crates/cargo-axum-doctor
```

## Pipeline

`check` follows this static pipeline:

1. Resolve Cargo workspace/project by reading Cargo metadata.
2. Select packages and build the dependency index.
3. Load and merge configuration.
4. Scan Rust source files.
5. Build Axum route topology and flattened effective route index.
6. Execute built-in rules.
7. Apply inline suppressions.
8. Apply baseline.
9. Deduplicate diagnostics.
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
