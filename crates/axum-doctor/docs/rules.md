# Axum rules

List the rules or look up a diagnostic by ID. Both commands work offline.

```bash
cargo axum-doctor rules
cargo axum-doctor rules --category Security
cargo axum-doctor explain AXD3006
```

With `--format json`, `rules` returns an array and `explain` returns one object.
`runs_when` is `always`, `before-release` or `opt-in`, and
`enabled_by_default` is `true` for the first two.

Handler checks (AXD1005, AXD5002, AXD6001 and AXD8002–AXD8004) inspect
named handlers and fallbacks. They skip inline closures. AXD1005 and AXD6001
also follow the functions that handlers call.

## Rules that are on by default

These rules always run, in every profile.

| Area | Checks |
| --- | --- |
| Project | [AXD0001 No Axum app](rules/AXD0001.md) |
| Scan | [AXD0006 Missing suppression reason](rules/AXD0006.md), [AXD0007 Unused suppression](rules/AXD0007.md), [AXD0008 Unparsed file](rules/AXD0008.md) |
| Routing | [AXD2003 Conflicting routes](rules/AXD2003.md), [AXD2009 Capture syntax from another Axum version](rules/AXD2009.md), [AXD2011 Route layer on an empty router](rules/AXD2011.md), [AXD2012 Router panics while it is built](rules/AXD2012.md) |
| Middleware | [AXD3006 CORS credentials with a wildcard](rules/AXD3006.md), [AXD3008 Upload limit above the default](rules/AXD3008.md) |
| Connections | [AXD5002 Pool created in handler](rules/AXD5002.md) |
| Handlers | [AXD8004 Panic](rules/AXD8004.md), [AXD8006 Body in a 204 or 304 response](rules/AXD8006.md) |

### Before release

These rules find leftovers that are normal while you work. Every profile
except `dev` runs them.

| Area | Checks |
| --- | --- |
| Project | [AXD0003 Missing lockfile](rules/AXD0003.md) |
| Logging | [AXD4004 Debug output](rules/AXD4004.md) |
| Handlers | [AXD8003 Unimplemented code](rules/AXD8003.md) |

## Rules that are off by default

These rules run only when you [configure them](#configure-a-rule). Enable the
ones that match your application's requirements. See the
[precision study](../../../benchmarks/precision/README.md) for how we chose defaults.

| Area | Checks |
| --- | --- |
| Runtime | [AXD1005 Blocking work on an async worker](rules/AXD1005.md) |
| Routing | [AXD2006 Missing health endpoint](rules/AXD2006.md) |
| Middleware | [AXD3007 Rejecting layer outside CORS](rules/AXD3007.md), [AXD3009 Oversized upload reported as 400](rules/AXD3009.md), [AXD3010 Router call without effect](rules/AXD3010.md) |
| Connections | [AXD6001 HTTP client created in handler](rules/AXD6001.md), [AXD6003 Response status not checked](rules/AXD6003.md) |
| Database | [AXD5004 Remote call inside a transaction](rules/AXD5004.md) |
| Handlers | [AXD8002 Awaited call unwrapped](rules/AXD8002.md) |
| Deployment | [AXD11004 Release profile aborts on panic](rules/AXD11004.md) |
| Security | [AXD9001 Mutating routes without authentication](rules/AXD9001.md), [AXD9002 Secret with a fallback in the source](rules/AXD9002.md) |

## Configure a rule

In your [configuration file](configuration.md), set a severity to enable a
rule or use `off` to disable it. Use `enabled = true` to keep the default severity.

```toml
[rules]
AXD4004 = "off"
AXD6001 = "warn"
AXD9001 = { enabled = true, confidence = "high" }
```

A rule's own setting always wins over the profile.
For a table override, the first matching row determines whether the rule runs.

| Setting | Result |
| --- | --- |
| `severity = "off"` | Off, even with `enabled = true` |
| `enabled = true` or `enabled = false` | On or off |
| Any other `severity` | On |
| Only `confidence` | On |
| No settings | Depends on the profile |

Low-confidence findings require `include_low_confidence = true` or
`--include-low-confidence`. Run `cargo axum-doctor inspect config` to verify
overrides. Unknown IDs cause a configuration error.

For disabled rules, AXD0007 skips [inline suppressions](configuration.md#suppressions).
Their [baseline entries](configuration.md#baseline) never count as stale while the rules are disabled.
