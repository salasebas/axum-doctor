# Changelog

`release-plz` prepares version sections from Conventional Commits.

## Unreleased

### Nine rules now off by default

- AXD9001 misses custom authentication extractors.
- AXD3001, AXD3002 and AXD3004 infer a missing feature from text in one package.
- AXD2001, AXD2006 and AXD2007 depend on deployment policy or on the path that
  serves an endpoint.
- AXD2010 and AXD3005 often report intentional code.

To restore a check, add its ID under `[rules]`, for example
`AXD3001 = { enabled = true }`.

Rule IDs and fingerprints are unchanged. Existing baselines still load.
Setting a severity or confidence enables the rule unless you specify
`enabled = false` or `severity = "off"`. Empty tables keep the catalog default.

### Rule settings in reports and baselines

- `rules` and `explain` show whether a rule is on by default. JSON output has the
  new `enabled_by_default` field.
- For active rules, `explain --format json` returns one object from `rules --format json`.
- SARIF rule descriptors expose the same default in `defaultConfiguration.enabled`.
- `inspect config` shows whether each configured rule is on, instead of `default`.
- A suppression for a rule that is off no longer produces AXD0007.
- Baseline entries for a rule that is off no longer count as stale, and
  `baseline --prune` keeps them.

### Breaking Rust API changes

- Replace `rule_config.is_enabled()` with `settings.is_enabled(id)` or
  `DoctorConfig::rule_enabled(id)` to include the rule default.
- In `web-doctor-core`, `registry.settings(&overrides)` resolves
  overrides against defaults. `RuleRegistry::run`, `Baseline::stale_count` and
  `Baseline::prune` take it as an argument, and `DiagnosticPolicy::rules` holds it.

### Retired rules

Both Cargo commands immediately retire AXD0002, AXD0005, AXD1001, and AXD11002.
`check --verbose` lists selected packages. Scans no longer
recommend a Cargo resolver, infer a missing Tokio runtime, or warn about
floating Docker `:latest` tags.

Both commands also retire three opt-in rules without affecting default scans.
The Axum catalog now has 31 active rules.

- AXD1004 flagged fixed bind addresses, including configurable defaults.
- AXD4001 missed tracing subscribers installed outside the router package.
- AXD12001 reported duplicate major versions. Use `cargo tree -d` to see
  duplicate versions and their parents.

`explain` still describes each retired ID. Remove old overrides to stop
warnings on stderr. Inline ignores for retired IDs have no effect. After a
complete scan, `baseline --check` reports retired entries as stale. Use
`baseline --prune` to remove them.
