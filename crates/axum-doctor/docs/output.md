# Output Contract

`cargo axum-doctor check --format json` emits a versioned JSON report built from
explicit public DTOs in `report_schema`.

`[output].format` and `WEB_DOCTOR_FORMAT` (or `AXUM_DOCTOR_FORMAT`) use the same formats as `--format`;
the CLI flag has the highest precedence. Human output honors
`[output].show_confidence` and `[output].show_rule_docs`. These controls do not
change JSON or SARIF output. `[output].color` is parsed and reserved for future
terminal color handling.

Human output ends with a structured summary section:

```txt
summary:
  critical: 0
  error: 1
  warning: 0
  info: 0
```

When suppressions or baselines hide findings, a `filtered` section is shown with
suppressed, baseline ignored, and stale baseline counts. Stale baseline counts
also include a `baseline --prune` hint. `--verbose` appends human-only scan
labels such as `scan time`, `packages selected`, `source files scanned`,
`routes detected`, and diagnostic filter counts. It also lists the names of
the selected packages.

For each selected package with zero eligible Rust files, `check` and `ci` print
the package name and file count to stderr. This warning leaves diagnostic
counts, exit thresholds, and JSON and SARIF output unchanged.

A file that cannot be parsed is an [`AXD0008`](rules/AXD0008.md) finding in
every format. It counts toward the summary and the exit threshold.

`--github-annotations` emits GitHub Actions workflow commands to stderr as an
additional side channel. It does not replace normal human, JSON, or SARIF output;
use `--quiet` to suppress normal stdout output when only annotations are needed.
Annotation records are deduplicated by diagnostic fingerprint, map `critical`
and `error` to `::error`, `warn` to `::warning`, and `info` to `::notice`, and
escape `%`, carriage return, line feed, comma, and colon.

## Compatibility

- `version` is the JSON schema version, not the crate version.
- Additive fields may be added within the same schema version.
- Renaming, removing, or changing the type of an existing public field requires
  a schema version bump.
- Diagnostic IDs are stable automation keys. Deprecate a rule explicitly
  before replacing it. [Retired IDs](rules.md#retired-ids) remain reserved.
  The analyzer retired AXD0002, AXD0005, AXD1001, and AXD11002 immediately,
  without a deprecation period or replacement IDs.
- Full source text and internal scanner indexes must not appear in JSON output.

## Current Top-Level Shape

- `version`
- `mode`
- `tool`
- `workspace_root`
- `profile`
- `fail_on`
- `summary`
- `diff`
- `diagnostics`

Each diagnostic includes both `span` and `range`. `span` is the compatibility
location used by existing consumers. `range` adds start/end positions and the
source fact that produced the location so editors can draw deterministic
squiggles.

For Rust source files, `span.file`, `range.file`, and SARIF locations use the
real file path relative to `workspace_root`. A finding in `api/src/lib.rs`
keeps that path even when you select only the `api` package. The fingerprint
includes the same workspace-relative path.

For normal check runs, `mode` is `check` and `diff` is `null`.

Editor integrations call the library `run_editor_check` entry point with
`FileOverlay` values for unsaved buffers. Editor JSON reports use
`mode = "editor"` and keep `diff = null`; they otherwise use the same
diagnostic fields, fingerprints, summaries, and range contract as normal check
reports. Current editor ranges are best-effort static ranges. Diagnostics with
only a compatibility `span` still serialize a point-like `range`; diagnostics
with known source facts can emit wider ranges, for example the
`allow_credentials(true)` token for AXD3006.

Introduced-only reports are emitted by:

```bash
cargo axum-doctor check --introduced-only --base-report base-report.json --format json
```

Introduced-only JSON uses `mode = "introduced-only"` and fills `diff` with:

- `base`: the resolved local base report path,
- `head`: reserved for future local head metadata and currently `null`,
- `changed_files`: optional API-supplied secondary changed-file filters,
- `changed_ranges`: optional API-supplied secondary changed-range filters,
- `base_diagnostic_count`: diagnostics read from the base report,
- `current_diagnostic_count`: diagnostics found before introduced-only filtering,
- `introduced_diagnostic_count`: diagnostics emitted after filtering,
- `unchanged_diagnostic_count`: current diagnostics with fingerprints already in
  the base report,
- `scoped_out_diagnostic_count`: fingerprint-new non-route diagnostics removed
  by optional changed-file/range filters.

The primary comparison key is each diagnostic `fingerprint`. The first of
several identical findings keeps the plain fingerprint. Later ones end in
`occurrence-2`, `occurrence-3` and so on, in source order. Suppressed findings
shown by `show_suppressions` add `suppressed` before any occurrence suffix and
are numbered separately.

In `ScanOptions`, `changed_files` and `changed_ranges` accept absolute paths
or paths relative to `workspace_root`.

When an introduced-only run sets `changed_ranges`, findings outside the ranges
are numbered first, so unchanged code keeps matching the base report. After that
comparison, changed files and ranges only filter the result. They do not hide
AXD0008, or route diagnostics whose stable fingerprint contains a new route
identity.

SARIF output follows the SARIF 2.1.0 format and uses the same processed
diagnostic stream and rule metadata as JSON output.
The SARIF rule descriptor records the catalog default in
`defaultConfiguration.enabled`, even when a local override enables the rule.
