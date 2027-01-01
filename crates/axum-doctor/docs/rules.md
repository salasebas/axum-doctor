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
cargo axum-doctor explain AXD3005 --format json
```

Both commands show whether a rule is on by default. In JSON the field is
`enabled_by_default`. The `rules` command returns an array. The `explain`
command returns the matching object for an active rule. For a
[retired ID](#retired-ids), it returns `id`, `retired: true`, and the
historical `explanation`.

The Axum catalog has 31 active rules across project setup, runtime, routing,
middleware, observability, databases, HTTP clients, configuration, error
handling, security, and deployment. Every diagnostic includes:

- rule id
- severity
- confidence
- category
- evidence
- help text
- stable fingerprint

## Rules that are off by default

These 18 rules run only when you turn them on. Their findings are often
intentional, depend on facts the analyzer cannot see, or were too rarely useful
in [our measurements](https://github.com/salasebas/web-doctor/blob/main/benchmarks/precision/README.md).
This config turns them all on at their default severity:

```toml
[rules]
AXD1003 = { enabled = true }
AXD2001 = { enabled = true }
AXD2006 = { enabled = true }
AXD2007 = { enabled = true }
AXD2010 = { enabled = true }
AXD3001 = { enabled = true }
AXD3002 = { enabled = true }
AXD3003 = { enabled = true }
AXD3004 = { enabled = true }
AXD3005 = { enabled = true }
AXD4003 = { enabled = true }
AXD6001 = { enabled = true }
AXD6002 = { enabled = true }
AXD7002 = { enabled = true }
AXD7003 = { enabled = true }
AXD8002 = { enabled = true }
AXD9001 = { enabled = true }
AXD11003 = { enabled = true }
```

## Configure a rule

A severity turns a rule on, and `off` turns it off:

```toml
[rules]
AXD4004 = "off"
AXD9001 = "error"
```

Unknown IDs in the configuration cause an error. AXD0007 reports unused
inline suppressions.

Use a table to set the confidence, or to turn a rule on at its default severity:

```toml
[rules.AXD9001]
enabled = true
confidence = "high"
```

The table form follows these rules, in order:

| Table contains | Result |
| --- | --- |
| `severity = "off"` | Off, even with `enabled = true` |
| `enabled = true` or `enabled = false` | On or off |
| any other `severity` | On, like the short form |
| only `confidence` | On |
| no settings | The default of the rule |

Low-confidence findings still require `include_low_confidence = true` or
`--include-low-confidence`. Run `cargo axum-doctor inspect config` to see
whether each configured rule is on.

A rule that is off does not run. Its [suppressions](suppressions.md) are not
reported as unused, and its [baseline](baseline.md) entries are not stale.

## Retired IDs

Both Cargo commands reserve these IDs. Use `explain <id>` to read why each
rule was retired. The rules no longer run in any profile.

- [AXD0002](rules/AXD0002.md) counted Axum packages as applications.
- [AXD0005](rules/AXD0005.md) recommended resolver 2 regardless of the edition.
- [AXD1001](rules/AXD1001.md) inferred a missing runtime from source text.
- [AXD1004](rules/AXD1004.md) flagged literal bind addresses and ports.
- [AXD4001](rules/AXD4001.md) looked for tracing setup in the router package.
- [AXD11002](rules/AXD11002.md) checked Docker image tags.
- [AXD12001](rules/AXD12001.md) reported multiple major versions of runtime crates.

Inline ignores for retired IDs have no effect, including on AXD0006 and
AXD0007. After a complete scan, old baseline entries for these IDs count
as stale. `baseline --check` exits 1 for stale entries. Use
`baseline --prune` to remove them.

## Rule ID Allocation

Rule IDs are automation keys. Before assigning a new ID, check
`src/rules/registry.rs` and `docs/rules/` in the target branch.

`AXD0007` is assigned to `Unused suppression`, which reports inline suppression
directives for enabled rules that did not match a diagnostic. Do not reuse it
for config-file validation or other future project checks.

Future config-file validation diagnostics should allocate from an unassigned
config-range ID, with `AXD7004+` reserved as the current direction unless a
later registry/docs check chooses a more specific non-colliding ID.
