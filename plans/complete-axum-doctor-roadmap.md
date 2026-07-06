# Complete axum-doctor Roadmap

This document reconciles the broad roadmap after plans 001-012 plus plan 014.
It is backlog context, not the execution queue. The numbered plan index in
`plans/README.md` is the source of truth for approved execution order and
should stay maintained separately.

## Shipped Surface

- Static scanner: Cargo metadata, typed config/profile loading, path filters,
  source syntax indexing, route/module indexing, dependency facts, suppressions,
  baselines, and rule execution without running user code or build scripts.
- CLI: `check`, `ci`, `init`, `rules`, `explain`, `baseline --write`,
  `baseline --check`, `baseline --prune`, `inspect routes`,
  `inspect modules`, `inspect deps`, and `inspect public-api`.
- Output and gates: human, JSON, SARIF, `--output`, `[output]` settings,
  `AXUM_DOCTOR_FORMAT`, profile-derived `fail_on`, `AXUM_DOCTOR_FAIL_ON`,
  `max_warnings`, and generated GitHub Code Scanning workflow support.
- Baseline lifecycle: write, check for stale entries, prune stale entries,
  workspace/config-relative path handling, ignored/stale summary metadata, and
  filtering during normal checks.
- Rule metadata: built-in rule catalog, docs links, explanations,
  remediations, stable fingerprints, inventory completeness tests, and focused
  fixture expectations.
- Editor and delta APIs: `run_editor_check`, `FileOverlay`, range-bearing
  diagnostics, scan cache keys, JSON `mode`, and introduced-only reports based
  on a local base report.
- Public API seal: the crate-root facade mirrored by `api` is the compatibility
  surface; scanner internals stay private except for the non-default
  `unstable-api` maintainer feature.

## Current Boundaries

- Scanner trust boundaries remain syntax-first. Unresolved route references are
  kept as facts for inspect output and future rules instead of being treated as
  evaluated runtime builders.
- Config loading, merge precedence, path resolution, output selection, and
  failure gates are shipped. Dedicated config-file validation diagnostics and an
  `inspect config` command remain backlog items and need their own report shape.
- SARIF and GitHub Code Scanning are the current CI annotation path. Native
  GitHub workflow-command annotations are possible integration polish, not a
  replacement for SARIF.
- Fixture and rule counts should not be hardcoded in roadmap status. Use rule
  metadata tests and fixture inventory behavior as the current-state signal.
- Release work should keep README/docs/output/public API claims aligned with
  implemented behavior and document any pre-1.0 breaking facade or JSON changes
  in release notes.

## Rule ID Allocation

`AXD0007` is shipped as `Unused suppression` from the
suppression/diagnostic-pipeline metadata flow. It must not be reused for config
validation.

Future config-file validation diagnostics should allocate from unassigned
config-range IDs, with `AXD7004+` reserved as the current direction. Before any
implementation, check `src/rules/registry.rs` and `docs/rules/` in the target
branch and update docs with the selected ID.

## Backlog Themes

- Harden route extraction, module resolution, and range quality while preserving
  clear static-analysis trust boundaries.
- Add high-confidence rule packs for testing, observability, authz,
  idempotency, webhooks, email, and deployment.
- Add config validation and any config inspection surface after non-colliding
  rule IDs and JSON/human output expectations are defined.
- Consider a thin LSP adapter after the report-oriented editor API remains
  stable and tested.
- Continue release-readiness work around JSON schema compatibility, public API
  facade review, docs, examples, and CI guidance.
- Preserve the single-crate package by default. Split into workspace crates only
  when maintainership, compile times, or downstream API stability justify the
  extra package surface.

## Next Execution Slices

Use `plans/README.md` for numbered execution order. This file should only give
the current state, boundaries, and backlog themes. Future slices should be small
enough to review independently, reconcile against shipped behavior first, and
check rule ID allocation before adding diagnostics.
