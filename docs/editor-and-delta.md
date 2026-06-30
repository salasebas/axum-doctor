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

Introduced-only reporting should compare current diagnostics to base diagnostics
by stable fingerprint, then use changed files and changed line ranges only as a
secondary filter. Route diagnostics should continue to anchor on route identity
rather than source line numbers.

Future JSON reports can fill the top-level `diff` field with base/head metadata
and changed files without changing the normal `check` report shape.

## Non-Goals

- No rust-analyzer plugin dependency for the first implementation.
- No macro expansion in editor mode.
- No background execution of user code.
- No separate diagnostic engine for editor, LSP, or introduced-only mode.
