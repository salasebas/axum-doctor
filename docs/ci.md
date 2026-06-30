# CI

Recommended CI command:

```bash
cargo axum-doctor check --profile ci --format json
```

For GitHub Code Scanning, emit SARIF:

```bash
cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif
```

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
        run: cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif
      - if: always() && hashFiles('axum-doctor.sarif') != ''
        uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: axum-doctor.sarif
      - if: steps.axum-doctor.outcome == 'failure'
        run: exit 1
```

`check` is static by default and only accepts flags that affect the static scan.
