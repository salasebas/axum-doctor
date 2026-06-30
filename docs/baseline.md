# Baseline

Create a baseline for an existing project:

```bash
cargo axum-doctor baseline --write
```

Run with a baseline:

```bash
cargo axum-doctor check --baseline axum-doctor-baseline.json
```

Relative `--baseline` paths resolve from the workspace root. When a baseline is
enabled in `axum-doctor.toml`, `[baseline].file` resolves from that config file's
directory. A requested baseline file that does not exist is reported as an error
instead of being ignored.

Baseline entries are matched by stable diagnostic fingerprint. Findings in the
baseline do not affect the exit code; new findings still do.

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
