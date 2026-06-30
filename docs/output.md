# Output Contract

`cargo axum-doctor check --format json` emits a versioned JSON report built from
explicit public DTOs in `report_schema`.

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
- `diagnostics`

SARIF output follows the SARIF 2.1.0 format and uses the same processed
diagnostic stream and rule metadata as JSON output.
