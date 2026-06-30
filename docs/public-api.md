# Public Rust API

The stable library entry point is the `api` facade:

- `ScanOptions`
- `ScanReport`
- `run_check`
- `FileOverlay`
- `SourceRange`
- `SourcePosition`
- `ScanCacheKey`
- `DoctorConfig`
- `DoctorError`
- JSON report DTOs from `report_schema`, including `JsonDiffMetadata`
- diagnostic value types such as `Diagnostic`, `Severity`, and `SourceSpan`

Internal scanner modules remain public for compatibility during the `0.0.x`
phase, but they are hidden from generated docs and should not be treated as a
stable integration surface.

Review the facade before releases:

```bash
cargo axum-doctor inspect public-api
```

Before `1.0`, breaking Rust API changes are allowed when they are documented in
release notes. JSON output compatibility is governed separately by
`docs/output.md`.
