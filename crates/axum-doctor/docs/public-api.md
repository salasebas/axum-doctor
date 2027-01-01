# Rust API

Call `run_check` to scan a project. A successful scan returns a `ScanReport`
even when it finds errors. Use `JsonReport::from(&report)` for the
[CLI JSON format](output.md).

```rust
use axum_doctor::{run_check, DoctorResult, ScanOptions};

fn main() -> DoctorResult<()> {
    let report = run_check(&ScanOptions::default())?;
    for diagnostic in report.diagnostics {
        println!("{} {}", diagnostic.id, diagnostic.message);
    }
    Ok(())
}
```

## Check unsaved files

For one check, call `run_editor_check(&options, overlays)`. For repeated
checks, load the workspace once to avoid querying Cargo on every edit.

```rust
use axum_doctor::{DoctorResult, EditorWorkspace, FileOverlay, ScanOptions};

fn main() -> DoctorResult<()> {
    let workspace = EditorWorkspace::load(&ScanOptions::default())?;
    let edit = FileOverlay::new("src/main.rs", "fn main() {}", "2");
    let report = workspace.check(vec![edit])?;
    println!("{} findings", report.diagnostics.len());
    Ok(())
}
```

Pass each unsaved file's path, full text and version on every check.
Relative paths start at the selected package root for one package and at
the workspace root for several. Absolute paths work across selections.

Both editor APIs block until the scan finishes and ignore introduced-only
filters. An unparseable buffer produces [AXD0008](rules/AXD0008.md).

## When to reload

| Changed input | Action |
| --- | --- |
| Unsaved buffers | Pass all current overlays to `check` |
| Rust sources, ignore files, workspace Dockerfile or baseline | Call `check` again |
| Manifests, lockfile, Cargo configuration, toolchain or targets | Reload with `EditorWorkspace::load` |
| Doctor configuration, scan options or environment | Reload with `EditorWorkspace::load` |

If reloading fails, the previous workspace still uses its old Cargo metadata
and configuration. Use `run_editor_check` if you can't track these changes.

With `locked`, only `load` verifies the lockfile. Without it, Cargo can
create a missing lockfile during loading. Reload to clear a stale
[AXD0003](rules/AXD0003.md) finding.

## Compatibility

Import public items from `axum_doctor` or `axum_doctor::api`. Run
`cargo axum-doctor inspect public-api` to list them. Before 1.0, check the
release notes for breaking changes. The `unstable-api` feature exposes
maintainer tools with no compatibility guarantee.
