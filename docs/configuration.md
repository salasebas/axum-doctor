# Configuration

`axum-doctor` looks for config in this order:

1. `--config <path>`
2. `./axum-doctor.toml`
3. `./.axum-doctor.toml`
4. `<workspace_root>/axum-doctor.toml`
5. `<workspace_root>/.axum-doctor.toml`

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
