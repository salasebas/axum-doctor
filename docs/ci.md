# CI

Recommended CI command:

```bash
cargo axum-doctor check --profile ci --format json
```

To fail on warnings but allow a fixed warning budget:

```bash
cargo axum-doctor check --profile ci --fail-on warn --max-warnings 3 --format json
```

To opt into low-confidence diagnostics in CI:

```bash
cargo axum-doctor check --profile ci --include-low-confidence --format json
```

To emit inline GitHub Actions annotations without changing machine-readable
stdout:

```bash
cargo axum-doctor check --profile ci --format json --github-annotations
```

To fail only on diagnostics introduced since a saved base report, provide a
local v1 JSON report from an earlier `check --format json` run:

```bash
cargo axum-doctor check --profile ci --format json \
  --introduced-only --base-report axum-doctor-base.json
```

Introduced-only mode compares diagnostics by stable fingerprint first. Optional
API-supplied changed-file or changed-range filters are secondary and do not hide
route diagnostics whose route identity is new. The tool reads the local base
report file; it does not fetch remote refs or execute project code to compute a
diff.

For GitHub Code Scanning, emit SARIF:

```bash
cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif
```

SARIF upload remains the recommended GitHub Code Scanning integration because it
preserves the richer rule metadata and stable fingerprints. GitHub annotations
are a lightweight inline review aid.

Example GitHub Actions job:

```yaml
name: axum-doctor

on:
  pull_request:
  push:
    branches: [main]

jobs:
  doctor:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install axum-doctor --locked
      - id: axum-doctor
        continue-on-error: true
        run: cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif --github-annotations
      - if: always() && hashFiles('axum-doctor.sarif') != ''
        uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: axum-doctor.sarif
      - if: steps.axum-doctor.outcome == 'failure'
        run: exit 1
```

`check` is static by default and only accepts flags that affect the static scan.
Introduced-only CI uses the same scanner APIs as `check`; the only additional
input is the local base JSON report.
