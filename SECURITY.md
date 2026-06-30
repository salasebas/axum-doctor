# Security Policy

This project is experimental. Do not treat `axum-doctor` as a production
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
