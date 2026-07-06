# Editor And Introduced-Only Roadmap

The scanner core now exposes the prerequisites for editor diagnostics and
introduced-only CI:

- diagnostics carry both legacy `span` and precise `range` data,
- `ScanOptions` accepts `FileOverlay` values for unsaved editor buffers,
- `ProjectSnapshot.cache_key` records file content, config, Cargo metadata, and
  route/module graph inputs,
- processed diagnostics are sorted deterministically by file, position, id, and
  fingerprint.

## Editor Mode

The first editor integration should call the library core with overlays. A
minimal LSP can be added after that API is exercised by tests:

- `initialize`,
- `textDocument/didOpen`,
- `textDocument/didChange`,
- `textDocument/publishDiagnostics`,
- workspace config reload.

Shelling out to `cargo axum-doctor` is acceptable only as a transitional MVP.
Long-term editor integrations should use the same library core or the LSP.

## Introduced-Only CI

Introduced-only reporting runs the same static scanner as `check`, then compares
the current processed diagnostics to a base JSON report. The base input is a
prior `cargo axum-doctor check --format json` report, or another v1 JSON report
with the same diagnostic fields. The comparison key is the stable diagnostic
`fingerprint`; source line numbers are not primary identity.

The mode keeps these semantics:

- normal `check` JSON reports use `mode = "check"` and `diff = null`,
- introduced-only JSON reports use `mode = "introduced-only"` and populate
  `diff`,
- a current diagnostic is introduced when its fingerprint is absent from the
  base report,
- optional changed files and changed line ranges are secondary filters applied
  only after the fingerprint comparison,
- if no changed files or ranges are supplied, every fingerprint-introduced
  diagnostic is reported,
- changed-file/range filters must not hide a route diagnostic whose stable
  fingerprint contains a new route identity.

Route diagnostics continue to anchor on route identity rather than source line
numbers. This matters when a new route produces a diagnostic in a file outside a
line-based patch range: the route fingerprint is still new and must remain
visible.

The JSON schema remains v1 because introduced-only uses additive fields:
existing normal reports keep their shape, while introduced-only fills the
existing `diff` object with base metadata and any supplied changed files/ranges.
No introduced-only mode shells out to project code, runs build scripts, or
fetches remote Git refs; it uses the same scanner APIs as `check` and a local
base report file.

## Non-Goals

- No rust-analyzer plugin dependency for the first implementation.
- No macro expansion in editor mode.
- No background execution of user code.
- No separate diagnostic engine for editor, LSP, or introduced-only mode.
