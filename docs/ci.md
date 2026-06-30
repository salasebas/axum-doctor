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
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install axum-doctor --locked
      - run: cargo axum-doctor check --profile ci --format sarif --output axum-doctor.sarif
      - uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: axum-doctor.sarif
```

`check` is static by default. The reserved `--deep` flag does not run external
checks yet.
