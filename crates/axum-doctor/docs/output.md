# Reading scan reports

`check` and `ci` write the report to stdout. Use `--output PATH` to save it
to a file or `--quiet` to suppress stdout. `--format human|json|sarif`
overrides the environment and [configuration](configuration.md).

If a selected package has no eligible Rust files, the CLI warns on stderr
without changing the report or exit status. A file that fails to parse
produces [AXD0008](rules/AXD0008.md), which counts toward the summary
and exit threshold.

## Exit codes

For `check` and `ci`, 0 means the scan passed and 1 means it hit a
[failure threshold](configuration.md#failure-thresholds). Invalid arguments or
configuration return 2, Cargo discovery failures return 3, and I/O or
internal errors return 4.

If the program reading the output exits early, as with `| head`, the command
finishes without an error and returns the same code as a complete read.

## Human output

The summary counts findings by severity. The filtered counts show inline
suppressions, baseline matches and stale baseline entries. Add `--verbose`
for scan time, selected packages, file and route counts, and filter counts.

In `[output]`, `show_confidence` and `show_rule_docs` affect only human
output. The scanner accepts `color` but ignores it.

## JSON

`cargo axum-doctor check --format json` emits a single object. Rust callers
can read it as `axum_doctor::JsonReport`.

| Field | Meaning |
| --- | --- |
| `version` | Schema version, currently the string `"1"` |
| `tool` | Command name and version |
| `workspace_root` | Base directory for Rust source paths |
| `profile`, `fail_on` | Effective profile and failure threshold |
| `summary` | Counts by severity, suppressed findings, baseline matches and stale entries |
| `diagnostics` | Findings after filtering |
| `mode`, `diff` | `check` and `editor` have a null diff. `introduced-only` includes comparison details. |

Use `id` to identify a rule and `fingerprint` to match a finding across
scans. [Retired IDs](rules.md#retired-ids) stay reserved. Readers should
accept new fields within a schema version. Removing or renaming fields
or changing their types requires a new version. Reports exclude full
source files and internal indexes.

For editor highlights, use `range` when present. It contains a file, start
and end positions and an optional source fact. It may mark a single point
when only the older `span` location is available. Both locations, SARIF
locations and fingerprints use workspace-relative Rust source paths,
even when you select a single package.

## Introduced-only comparisons

[Introduced-only CI](configuration.md#ci) keeps findings whose fingerprints are absent
from a local base report. Identical findings get suffixes in source order
starting with `occurrence-2`. Visible suppressed findings include
`suppressed` and have their own numbering.

In the [Rust API](public-api.md), `ScanOptions.changed_files` and
`changed_ranges` accept absolute or workspace-relative paths. Use line
numbers from the current source. Identical findings outside the changed
ranges get numbered first so they match the base report first.

After comparison, either a matching file or an overlapping line range
keeps a new finding. With no filters, all new findings remain. New
AXD0008 findings and findings with a route identity in the fingerprint
always survive these filters.

The `diff` object records the resolved `base` path, a null `head`, the
supplied `changed_files` and `changed_ranges`, and five counts.

| Count | Findings |
| --- | --- |
| `base_diagnostic_count` | Read from the base report |
| `current_diagnostic_count` | Found before comparison |
| `unchanged_diagnostic_count` | Matched a base fingerprint |
| `scoped_out_diagnostic_count` | New but outside the requested files and ranges |
| `introduced_diagnostic_count` | New and included in the report |

## GitHub Actions

Use [SARIF 2.1.0](configuration.md#ci) for code scanning. It carries the same findings
as JSON. Each rule's `defaultConfiguration.enabled` reflects the catalog
default even when you override it locally.

`--github-annotations` also writes one annotation per fingerprint to
stderr. Critical and error findings become errors, warnings become
warnings and informational findings become notices.
