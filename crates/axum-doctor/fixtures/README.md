# Fixtures

Small project shapes used as reference cases for rule tests and regression
coverage. Each matrix fixture is a minimal Cargo project in its own directory.

## Layout

Use one directory per scenario:

```text
fixtures/<scenario>/
  Cargo.toml
  src/main.rs or src/lib.rs
  axum-doctor.toml          # optional scenario config
  expected-diagnostics.json
```

Keep fixtures static and minimal. They must not rely on running project code,
build scripts, network services, databases, or generated vendor trees.

## Expectations

`expected-diagnostics.json` uses a narrow JSON format instead of snapshotting
the full report:

```json
{
  "version": 1,
  "expect": [
    {
      "id": "AXD3005",
      "severity": "error",
      "file_suffix": "src/main.rs",
      "line": 7,
      "message_contains": "permissive CORS"
    }
  ],
  "absent": [
    {
      "id": "AXD7003"
    }
  ],
  "allow_extra_diagnostics": true,
  "summary": {
    "suppressed": 0
  }
}
```

Fields:

- `id`: required rule id.
- `severity`: optional expected severity.
- `file_suffix`: optional suffix matched after absolute path normalization.
- `line`: optional line number when the location is stable.
- `message_contains`: optional message substring.
- `absent`: diagnostics that must not appear.
- `allow_extra_diagnostics`: set to `false` for clean fixtures.
- `summary.suppressed`: optional count for suppression regression cases.

Add a positive fixture when a rule should fire and a negative fixture for likely
false positives. The matrix turns on every rule that is off by default, unless the
fixture's `axum-doctor.toml` configures it. Clean fixtures should set `allow_extra_diagnostics` to `false`
so any unexpected diagnostic fails the matrix.

The fixture test suite includes an inventory guard for built-in rule ids. Add a
positive `expect` entry when registering a new rule, or document why
non-fixture coverage is intentional.
