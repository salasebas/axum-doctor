# Output Contract

`cargo axum-doctor check --format json` emits a versioned JSON report built from
explicit public DTOs in `report_schema`.

`[output].format` and `AXUM_DOCTOR_FORMAT` use the same formats as `--format`;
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
`routes detected`, and diagnostic filter counts. Tests assert labels, not exact
durations.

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
- Diagnostic ids are stable automation keys. Deprecate a rule id explicitly
  before replacing it.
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

`diff` is currently `null` for normal check runs. It is reserved for future
introduced-only reports that compare base and head diagnostics by stable
fingerprint.

SARIF output follows the SARIF 2.1.0 format and uses the same processed
diagnostic stream and rule metadata as JSON output.
