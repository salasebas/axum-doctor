# Rules

List built-in rules:

```bash
cargo axum-doctor rules
cargo axum-doctor rules --format json
cargo axum-doctor rules --category Security
```

Explain a rule offline:

```bash
cargo axum-doctor explain AXD3005
```

The MVP includes project, runtime, router, middleware, observability, database,
HTTP client, config, error handling, security, deployment, and dependency
hygiene rules. Every diagnostic includes:

- rule id
- severity
- confidence
- category
- evidence
- help text
- stable fingerprint

Rule shortcuts are supported:

```toml
[rules]
AXD3005 = "off"
AXD1003 = "warn"
AXD9001 = "error"
```

Configured rule IDs are validated against the built-in registry. Unknown IDs
fail as configuration errors instead of using AXD0007, which remains the unused
suppression rule.

Detailed rule overrides are also supported:

```toml
[rules.AXD9001]
enabled = true
severity = "warn"
confidence = "medium"
```
