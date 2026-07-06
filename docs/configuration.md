# Configuration

`axum-doctor` looks for config in this order:

1. `--config <path>`
2. `<workspace_root>/axum-doctor.toml`
3. `<workspace_root>/.axum-doctor.toml`

No global user config is loaded in the MVP, so CI is reproducible.

```toml
version = 1
profile = "prod"
fail_on = "error"
respect_gitignore = true
include_low_confidence = false

[project]
app_type = "public_api"
runtime = "container"
behind_proxy = true
uses_browser_clients = false

[detect]
auth_extractors = ["Auth", "CurrentUser", "SessionUser"]
auth_middleware = ["auth_layer", "RequireAuthorizationLayer"]
public_paths = ["/health", "/ready", "/metrics", "/login", "/signup"]
health_paths = ["/health", "/healthz"]
readiness_paths = ["/ready", "/readyz"]

[paths]
include = ["src/**/*.rs", "crates/**/src/**/*.rs"]
exclude = ["target/**", ".git/**", "node_modules/**", "generated/**", ".migrated/**"]

[output]
format = "human"
show_confidence = true
show_rule_docs = true

[baseline]
file = "axum-doctor-baseline.json"
enabled = false

[rules]
AXD3005 = "error"
AXD11002 = "off"

[rules.AXD9001]
severity = "warn"
confidence = "medium"
```

Profiles currently tune default exit strictness:

- `dev`: local development defaults
- `ci`: fails on warnings by default
- `prod`: production API defaults
- `public-api`: production-like public API
- `internal-api`: production-like internal API
- `saas`: production-like SaaS API

Precedence is defaults, config file, environment, then CLI flags. `profile`
selects the profile, and `fail_on` is derived from that profile only when no
explicit gate is set in the config file, `AXUM_DOCTOR_FAIL_ON`, or `--fail-on`.
For example, `profile = "ci"` defaults to `fail_on = "warn"`, but
`profile = "ci"` with `fail_on = "error"` keeps the explicit error threshold.
`--profile` can change the effective profile, but it does not erase an explicit
config or environment failure gate unless `--fail-on` is also supplied.

`max_warnings` is an optional numeric exit gate. When set, the check exits
non-zero only when the number of warning diagnostics is greater than the
configured value. Exactly the configured number of warnings is allowed. The
`--max-warnings` CLI flag overrides the configured value for one run.

## Path Resolution

Relative `--config` paths are resolved from the current process directory before
the config file is loaded. Auto-discovered config files are loaded from the
workspace root.

`paths.include` and `paths.exclude` are gitignore-style glob patterns matched
against workspace-relative UTF-8 paths. A Rust source file is scanned only when
it matches an include pattern, then exclude patterns are applied. Excludes are
glob matches, not substring checks, so `generated/**` skips `generated/secret.rs`
without skipping `src/generated_secret.rs`.

Default ignore handling still comes from `ignore::WalkBuilder` when
`respect_gitignore = true`; the configured include/exclude patterns are applied
after the walker yields candidate Rust files.

File paths declared inside config, such as `[baseline].file`, resolve relative
to the directory containing the loaded config file. If no config file is loaded,
config-declared file paths resolve relative to the workspace root.

Baseline CLI file overrides are workspace-relative when they are not absolute.
For example, `--baseline axum-doctor-baseline.json` resolves to
`<workspace_root>/axum-doctor-baseline.json` even when the command is run from a
subdirectory.
