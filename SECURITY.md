# Security policy

Web Doctor is experimental. Do not rely on it for production security scans
until the documentation marks the relevant diagnostics as stable.

## Reporting a vulnerability

Report suspected vulnerabilities privately through GitHub Security Advisories
when available. If no private channel exists, open a public issue asking only
for a private channel. Omit exploit details.

## Scope

Security concerns include route exposure, middleware order, shared state,
extractors, CORS, sessions, request body limits, authentication boundaries,
and dependency and configuration checks.

## Scanner trust boundaries

The default scanner runs `cargo metadata` to discover workspaces and
dependencies. Use `--locked` to keep `Cargo.lock` unchanged and `--offline`
to block Cargo network access during discovery. The scanner runs neither
application code nor build scripts. It skips `cargo check` and `cargo clippy`.

Before reading a Rust file, Web Doctor resolves symlinks and skips targets
outside the workspace. It scans each file once per package and reports its
real path, even if you selected only a symlink.

In-memory overlays must stay inside both the package and workspace roots.
Relative paths start at the package root for one selected package and at the
workspace root otherwise.

Web Doctor collects and sends no telemetry. Source text, diagnostics, and
reports stay local unless you redirect, upload, or share the output.
