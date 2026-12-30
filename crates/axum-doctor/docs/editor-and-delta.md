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

The first editor integration is the library function `run_editor_check`. It
accepts normal scan options plus `FileOverlay` values for unsaved buffers,
copies those overlays into `CheckOptions.overlays`, and then uses the same
workspace discovery, source index, route index, rule registry, and diagnostic
pipeline as `run_check`.

Each `run_check`, `run_editor_check` or `EditorWorkspace::check` call scans on
its own thread and blocks until the report is ready. A long-lived process can
call them repeatedly without accumulating parsed source.

When you select one package, relative overlay paths start at its package root.
When you select several packages, they start at the workspace root. Use an
absolute path to target the same file across selections. For example, an
overlay for `services/api/src/lib.rs` in a multi-package scan affects only
the package at `services/api`.

### Reuse a loaded workspace

For a single check, call `run_editor_check`. It asks Cargo for the workspace
on every call.

```rust,ignore
let report = run_editor_check(&options, overlays)?;
```

For repeated checks, load the workspace once and call `check` for each edit.

```rust,ignore
let mut workspace = EditorWorkspace::load(&options)?;
let report = workspace.check(overlays)?;
```

Both APIs return the same report while the loaded inputs are current.

| Input | Read by |
| --- | --- |
| Overlays, Rust sources, ignore files, `Dockerfile`, baseline | every `check` |
| `Cargo.toml`, `Cargo.lock`, Cargo configuration and targets | `load` |
| Doctor configuration, `ScanOptions`, `AXUM_DOCTOR_*` and `WEB_DOCTOR_*` | `load` |

A loaded workspace does not watch files. When an input of `load` changes,
replace the workspace:

```rust,ignore
workspace = EditorWorkspace::load(&options)?;
```

Watch these events:

- a `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml` or doctor configuration
  file changes,
- a target file appears or disappears, such as `src/main.rs`, `src/lib.rs` or a
  file in `src/bin`, `tests`, `examples` or `benches`,
- the Rust toolchain or the environment changes.

If `load` fails, for example while someone edits `Cargo.toml`, you can keep the
previous workspace. Its reports describe the Cargo state it was loaded with.

With `locked`, `load` fails when `Cargo.lock` is outdated. `check` does not
verify the lockfile again, so a report does not prove that the lockfile is still
current. For that guarantee, load again or use `run_editor_check`.

Without `locked`, `load` can create a missing `Cargo.lock`. Load again when the
file appears. Until then, checks can still report `AXD0003` for selected Axum
packages with binary targets.

### Report format

Editor reports set JSON `mode = "editor"` and keep `diff = null`. The entry
point is intentionally report-oriented rather than LSP-oriented: callers can
convert the returned report through `JsonReport` and publish diagnostics in the
editor protocol they already own.

A minimal LSP can be added after the report API remains thin and tested:

- `initialize`,
- `textDocument/didOpen`,
- `textDocument/didChange`,
- `textDocument/publishDiagnostics`,
- workspace config reload.

Shelling out to `cargo axum-doctor` is acceptable only as a transitional MVP.
Long-term editor integrations should use the same library core or a thin LSP
adapter over that core.

Editor mode has the same current limitations as the static scanner: it does not
expand macros, run rust-analyzer, execute build scripts, or run application
code. A file that cannot be parsed, whether an overlay or saved on disk, is
reported as [`AXD0008`](rules/AXD0008.md) with `info` severity. A severity you
configure for that rule takes precedence.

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
- optional changed files and changed line ranges filter the findings left after
  the fingerprint comparison,
- among identical findings, those outside the changed line ranges match the base
  report first. Ranges use line numbers from the scanned source,
- if no changed files or ranges are supplied, every fingerprint-introduced
  diagnostic is reported,
- changed-file/range filters must not hide AXD0008, or a route diagnostic whose
  stable fingerprint contains a new route identity.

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

- No rust-analyzer plugin dependency for the first editor report API.
- No macro expansion in editor mode.
- No background execution of user code.
- No separate diagnostic engine for editor, LSP, or introduced-only mode.
