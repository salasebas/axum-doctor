# Changelog

All notable changes to this project will be documented in this file.

This project uses `release-plz` and Conventional Commits to prepare release
notes. Version sections are added during release preparation.

## Unreleased

### Rules that are now off by default

These nine rules no longer run unless you turn them on:

- AXD9001 does not know the project's own auth extractors.
- AXD3001, AXD3002 and AXD3004 infer a missing feature from text in one package.
- AXD2001, AXD2006 and AXD2007 depend on deployment policy or on the path that
  serves an endpoint.
- AXD2010 and AXD3005 often report intentional code.

To restore the previous behavior, add the rules you want to the config file:

```toml
[rules]
AXD2001 = { enabled = true }
AXD2006 = { enabled = true }
AXD2007 = { enabled = true }
AXD2010 = { enabled = true }
AXD3001 = { enabled = true }
AXD3002 = { enabled = true }
AXD3004 = { enabled = true }
AXD3005 = { enabled = true }
AXD9001 = { enabled = true }
```

Rule IDs and fingerprints are unchanged. Existing baselines still load.
Setting a severity or confidence enables the rule unless you specify
`enabled = false` or `severity = "off"`. Empty tables keep the catalog default.

### Other changes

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

Both Cargo commands retire AXD0002, AXD0005, AXD1001, and AXD11002
immediately. `check --verbose` lists selected packages. Scans no longer
recommend a Cargo resolver, infer a missing Tokio runtime, or warn about
floating Docker `:latest` tags.

Both commands also retire three opt-in rules. The Axum catalog now has 31
active rules. Default scans are unchanged by these three retirements.

- AXD1004 flagged fixed bind addresses, including configurable defaults.
- AXD4001 missed tracing subscribers installed outside the router package.
- AXD12001 reported duplicate major versions. Use `cargo tree -d` to see
  duplicate versions and their parents.

`explain` still describes each retired ID. Remove old overrides to stop
warnings on stderr. Inline ignores for retired IDs have no effect. After a
complete scan, `baseline --check` reports retired entries as stale. Use
`baseline --prune` to remove them.
