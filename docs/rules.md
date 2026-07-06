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

## Rule ID Allocation

Rule IDs are automation keys. Before assigning a new ID, check
`src/rules/registry.rs` and `docs/rules/` in the target branch.

`AXD0007` is assigned to `Unused suppression`, which reports inline suppression
directives that did not match any diagnostic in the current run. Do not reuse it
for config-file validation or other future project checks.

Future config-file validation diagnostics should allocate from an unassigned
config-range ID, with `AXD7004+` reserved as the current direction unless a
later registry/docs check chooses a more specific non-colliding ID.
