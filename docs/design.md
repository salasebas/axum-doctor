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

1. Resolve Cargo workspace/project.
2. Load and merge configuration.
3. Read Cargo metadata.
4. Detect selected Axum packages.
5. Build dependency index.
6. Scan Rust source files.
7. Build Axum route topology and flattened effective route index.
8. Execute built-in rules.
9. Apply inline suppressions.
10. Apply baseline.
11. Deduplicate diagnostics.
12. Render output.
13. Return a threshold-based exit code.

The default mode does not run user code, build scripts, `cargo check`, or
`cargo clippy`.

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
