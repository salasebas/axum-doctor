# Public Rust API

The stable library entry point is the crate-root facade, mirrored by the
`api` module:

- `ScanOptions`
- `ScanReport`
- `run_cli`
- `run_check`
- `run_editor_check`
- `EditorWorkspace`
- `FileOverlay`
- `SourceRange`
- `SourcePosition`
- `ScanCacheKey`
- `VERSION`
- `version`
- `DoctorResult`
- `public_api_symbols`
- `DoctorConfig`
- `DoctorError`
- JSON report DTOs such as `JsonReport` and `JsonDiffMetadata`
- diagnostic value types such as `Diagnostic`, `Severity`, and `SourceSpan`

`run_cli` is intentionally stable because the package binary delegates through
the library crate entry point.

Internal scanner modules are private. A hidden `unstable` module exists behind
the non-default `unstable-api` feature only for temporary maintainer tooling and
tests; it is not part of the compatibility promise and must not be used by
downstream integrations.

Review the facade before releases:

```bash
cargo axum-doctor inspect public-api
```

Before `1.0`, breaking Rust API changes are allowed when they are documented in
release notes. The facade and JSON report DTOs should still be reviewed before
every release so downstream tools have a deliberate entry point. JSON output
compatibility is governed separately by `docs/output.md`.
