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
