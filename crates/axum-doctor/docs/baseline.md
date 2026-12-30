# Baseline

Create a baseline for an existing project:

```bash
cargo axum-doctor baseline --write
```

Use `--output` to choose the baseline file used by any baseline operation:

```bash
cargo axum-doctor baseline --write --output config/baselines/current.json
```

Run with a baseline:

```bash
cargo axum-doctor check --baseline axum-doctor-baseline.json
```

Check whether a baseline contains stale entries:

```bash
cargo axum-doctor baseline --check --output axum-doctor-baseline.json
```

`baseline --check` exits `0` if there are no stale entries and `1` if any are
stale. Entries for [retired IDs](rules.md#retired-ids) are stale, as are
entries for enabled rules that no longer match a diagnostic fingerprint.
Current unbaselined diagnostics do not make `baseline --check` fail.

Prune stale entries:

```bash
cargo axum-doctor baseline --prune --output axum-doctor-baseline.json
```

`baseline --prune` removes entries whose fingerprints no longer match current
diagnostics. Matching entries are kept as-is, including their `reason` values.

For disabled rules, `--check` skips their entries and `--prune` keeps them.
They apply again when you turn the rule on. `--write` replaces the
whole file and records only rules that are on.

An unused suppression warning belongs to `AXD0007`. If you disable the
suppressed rule, the warning disappears and its `AXD0007` entry can go stale.

All three operations exit `2` without changing the file when a scanned source
file cannot be parsed, because its findings are unknown. Fix or exclude the
files that the error lists. See [`AXD0008`](rules/AXD0008.md).

Relative `--baseline` paths for `check` resolve from the workspace root. When a
baseline is enabled in `axum-doctor.toml`, `[baseline].file` resolves from that
config file's directory. Relative `baseline --output` paths also resolve from the
workspace root. A requested baseline file that does not exist is reported as an
error instead of being ignored.

Baseline entries are matched by stable diagnostic fingerprint. Findings in the
baseline do not affect the exit code; new findings still do.

Run summaries include `baseline_ignored`, the number of current diagnostics
hidden by the baseline, and `baseline_stale`, the number of stale entries.
`baseline_stale` is `0` when a scanned file cannot be parsed.

The baseline format is JSON:

```json
{
  "version": 1,
  "created_at": "unix:1780000000",
  "tool_version": "0.0.1",
  "items": [
    {
      "fingerprint": "AXD3005:api:src/main.rs:symbol-app:permissive-cors-in-production",
      "rule_id": "AXD3005",
      "reason": "generated baseline"
    }
  ]
}
```
