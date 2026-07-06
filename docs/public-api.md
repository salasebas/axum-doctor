# Public Rust API

The stable library entry point is the crate-root facade, mirrored by the
`api` module:

- `ScanOptions`
- `ScanReport`
- `run_check`
- `FileOverlay`
- `SourceRange`
- `SourcePosition`
- `ScanCacheKey`
- `DoctorConfig`
- `DoctorError`
- JSON report DTOs such as `JsonReport` and `JsonDiffMetadata`
- diagnostic value types such as `Diagnostic`, `Severity`, and `SourceSpan`

Internal scanner modules are private. A hidden `unstable` module exists only
for temporary maintainer tooling and tests; it is not part of the compatibility
promise.

Review the facade before releases:

```bash
cargo axum-doctor inspect public-api
```

Before `1.0`, breaking Rust API changes are allowed when they are documented in
release notes. The facade and JSON report DTOs should still be reviewed before
every release so downstream tools have a deliberate entry point. JSON output
compatibility is governed separately by `docs/output.md`.
