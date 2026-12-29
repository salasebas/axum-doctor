# Security Policy

This project is experimental. Do not treat Web Doctor as a production
security scanner until the relevant diagnostics are explicitly documented as
stable.

## Reporting a Vulnerability

Please report suspected vulnerabilities privately through GitHub Security
Advisories when available. If a private channel is not available, open a minimal
public issue that does not include exploit details and ask for a private
disclosure channel.

## Scope

Security-sensitive behavior may include route exposure analysis, middleware
ordering, state sharing, extractor usage, CORS/session configuration, request
body limits, authentication boundaries, and dependency/configuration checks.

## Scanner Trust Boundaries

The default scanner is static. It does not run user application code, build
scripts, `cargo check`, or `cargo clippy`. It does run `cargo metadata` for
workspace and dependency discovery. Use `--locked` to require `Cargo.lock` to
remain unchanged and `--offline` to prevent Cargo network access during metadata
discovery.

Rust source reads are workspace-bounded. Candidate `.rs` files are canonicalized
before reading; files whose canonical target is outside the discovered workspace
root are skipped. A file reached through a symlink is scanned once per package and
reported under its real path, even when only the symlink is in the scanned paths.

In-memory file overlays are accepted only for package/workspace-contained
paths. Relative overlay paths are package-root relative. Absolute overlay paths
must remain inside the package root and workspace root.

Web Doctor does not collect or send telemetry. Source text, diagnostics, and
rendered reports stay local unless the user redirects, uploads, or otherwise
shares the output.
