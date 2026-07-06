# Roadmap

This roadmap is backlog context. The reviewer-maintained numbered plan index in
`plans/README.md` is the execution source of truth for approved implementation
slices. This reconciliation treats plans 001-012 plus 014 as done and preserves
the current single-crate package stance unless later API pressure justifies a
workspace split.

## Current State

- The scanner is static by default. It reads Cargo metadata, config, Rust source
  syntax, route/module facts, dependency facts, and local files without running
  user code, build scripts, `cargo check`, or `cargo clippy`.
- The CLI includes `check`, `ci`, `init`, `rules`, `explain`, `baseline`, and
  `inspect` surfaces. Current inspect commands cover routes, modules,
  dependency versions, and the public Rust API facade.
- Baselines support write, stale check, prune, filtering, relative path
  resolution, ignored/stale summary counts, and generated baseline reasons.
- Output and failure gates are configurable through CLI flags, config,
  environment, `fail_on`, `max_warnings`, and output settings. Human, JSON,
  SARIF, file output, and the generated GitHub Code Scanning workflow are
  current behavior.
- Built-in rule metadata, rule docs, stable fingerprints, inline suppressions,
  unused suppression diagnostics, and the rule inventory guard are part of the
  shipped diagnostic pipeline.
- Introduced-only mode compares against a local base JSON report by diagnostic
  fingerprint first. Changed-file and changed-range filters are secondary and
  must not hide route diagnostics with new route identities.
- The public Rust API is the crate-root facade mirrored by `api`. It includes
  check/editor entry points, `FileOverlay`, ranges, cache keys, JSON DTOs, and
  diagnostic/config value types while scanner internals remain private.
- Fixture coverage is maintained through focused matrix scenarios and inventory
  guards. Prefer current-state guarantees over exact fixture counts in status
  docs.

## Rule ID Allocation

`AXD0007` is already shipped as `Unused suppression`, emitted from
suppression/diagnostic-pipeline metadata. It is not available for future config
validation.

Future config-file validation diagnostics should use unassigned config-range
IDs, with `AXD7004+` reserved as the current direction, only after checking
`src/rules/registry.rs` and `docs/rules/` in the target branch. If a diagnostic
crosses categories, reserve the ID in docs before implementation rather than
reusing a project-pipeline ID.

## Backlog Themes

- Continue hardening route extraction and scanner trust boundaries around
  syntax-only limits, unresolved references, nested routers, and range quality.
- Grow high-confidence rule coverage for testing, observability, authz,
  idempotency, webhooks, email, and deployment without treating fixture counts
  as a release metric.
- Keep JSON schema and public facade review-gated before stabilization.
  Document any pre-1.0 breaking API changes in release notes.
- Add config validation diagnostics and any future `inspect config` command only
  after allocating non-colliding rule IDs and defining the report shape.
- Consider native GitHub workflow-command annotations as integration polish.
  SARIF and GitHub Code Scanning are the current CI annotation path.
- Consider a thin LSP adapter after the report-oriented editor API and range
  contract stay small and tested.
- Keep the package single-crate. Split internals into workspace crates only when
  maintainership, compile times, or downstream API stability justify it.

## Next Execution Slices

Select next work from the numbered plan index in `plans/README.md`. This broad
roadmap should summarize current state and backlog direction only; do not copy
full plan bodies here. Each slice should reconcile against shipped behavior,
preserve the single-crate stance by default, and check existing rule IDs before
assigning new diagnostics.
