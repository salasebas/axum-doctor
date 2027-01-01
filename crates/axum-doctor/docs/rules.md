# Axum rules

List active rules or look up a diagnostic by ID. Both commands work offline.

```bash
cargo axum-doctor rules
cargo axum-doctor rules --category Security
cargo axum-doctor explain AXD3005
```

With `--format json`, `rules` returns an array and `explain` returns one object.
Active rules include `enabled_by_default`. For a [retired ID](#retired-ids),
`explain` returns `id`, `retired: true`, and the historical `explanation`.

Handler checks (AXD5002, AXD6001, AXD7002 and AXD8002–AXD8004) inspect
named handlers and fallbacks. They skip inline closures.

## Rules that are on by default

| Area | Checks |
| --- | --- |
| Project | [AXD0001 No Axum app](rules/AXD0001.md), [AXD0003 Missing lockfile](rules/AXD0003.md) |
| Scan | [AXD0006 Missing suppression reason](rules/AXD0006.md), [AXD0007 Unused suppression](rules/AXD0007.md), [AXD0008 Unparsed file](rules/AXD0008.md) |
| Routing | [AXD2003 Duplicate route](rules/AXD2003.md), [AXD2009 Legacy capture syntax](rules/AXD2009.md), [AXD2011 Route layer on an empty router](rules/AXD2011.md) |
| Middleware | [AXD3006 CORS credentials with wildcard origin](rules/AXD3006.md) |
| Logging | [AXD4004 Debug output](rules/AXD4004.md) |
| Connections | [AXD5002 Pool created in handler](rules/AXD5002.md) |
| Handlers | [AXD8003 Unimplemented code](rules/AXD8003.md), [AXD8004 Panic](rules/AXD8004.md) |

## Rules that are off by default

Enable these checks when they match your application’s requirements. See the
[precision study](../../../benchmarks/precision/README.md) for how we chose defaults.

| Area | Checks |
| --- | --- |
| Runtime | [AXD1003 Missing graceful shutdown](rules/AXD1003.md) |
| Routing | [AXD2001 Missing fallback](rules/AXD2001.md), [AXD2010 Layer applied before later routes](rules/AXD2010.md) |
| Middleware | [AXD3001 Missing TraceLayer](rules/AXD3001.md), [AXD3002 Missing request ID](rules/AXD3002.md), [AXD3003 Missing request timeout](rules/AXD3003.md), [AXD3004 Missing request body limit](rules/AXD3004.md) |
| Logging | [AXD4003 Console output](rules/AXD4003.md) |
| Connections | [AXD6001 HTTP client created in handler](rules/AXD6001.md), [AXD6002 Missing client timeout](rules/AXD6002.md) |
| Configuration | [AXD7002 Environment variable read in handler](rules/AXD7002.md), [AXD7003 Possible hardcoded secret](rules/AXD7003.md) |
| Handlers | [AXD8002 Unwrap or expect](rules/AXD8002.md) |
| Deployment | [AXD11003 Dockerfile runs a debug build](rules/AXD11003.md) |
| Probes | [AXD2006 Missing health endpoint](rules/AXD2006.md), [AXD2007 Missing readiness endpoint](rules/AXD2007.md) |
| Security | [AXD3005 Permissive CORS](rules/AXD3005.md), [AXD9001 Mutating route without an auth marker](rules/AXD9001.md) |

## Configure a rule

In your [configuration file](configuration.md), set a severity to enable a
rule or use `off` to disable it. Use `enabled = true` to keep the default severity.

```toml
[rules]
AXD4004 = "off"
AXD3005 = "error"
AXD9001 = { enabled = true, confidence = "high" }
```

For a table override, the first matching row determines whether the rule runs.

| Setting | Result |
| --- | --- |
| `severity = "off"` | Off, even with `enabled = true` |
| `enabled = true` or `enabled = false` | On or off |
| Any other `severity` | On |
| Only `confidence` | On |
| No settings | Rule default |

Low-confidence findings require `include_low_confidence = true` or
`--include-low-confidence`. Run `cargo axum-doctor inspect config` to verify
overrides. Unknown IDs cause a configuration error.

For disabled rules, AXD0007 skips [inline suppressions](configuration.md#suppressions).
Their [baseline entries](configuration.md#baseline) never count as stale while the rules are disabled.

## Retired IDs

`cargo axum-doctor` and `cargo web-doctor` reserve these IDs. Both commands
warn about overrides for retired rules and ignore them in every profile.

- [AXD0002](rules/AXD0002.md) counted Axum packages as applications.
- [AXD0005](rules/AXD0005.md) recommended resolver 2 regardless of the edition.
- [AXD1001](rules/AXD1001.md) inferred a missing runtime from source text.
- [AXD1004](rules/AXD1004.md) flagged literal bind addresses and ports.
- [AXD4001](rules/AXD4001.md) looked for tracing setup in the router package.
- [AXD11002](rules/AXD11002.md) checked Docker image tags.
- [AXD12001](rules/AXD12001.md) reported multiple major versions of runtime crates.

Inline ignores for retired IDs have no effect, including on AXD0006 and
AXD0007. After a complete scan, baseline entries for retired IDs count as
stale. `baseline --check` exits 1 for stale entries. Use `baseline --prune`
to remove them.
