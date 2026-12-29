# Extensions

Axum checks compile into `axum-doctor`. The [shared core](https://github.com/salasebas/web-doctor/blob/main/docs/design.md#adding-a-framework)
provides the rule registry, filtering, and report formats. Other analyzers can
use `web-doctor-core` with their own project facts, configuration, and checks.

Future extension options should prefer:

1. compiled rule packs behind feature flags
2. external process plugins that exchange JSON over stdin/stdout

Dynamic loading of Rust `.so` / `.dll` plugins is intentionally avoided because
Rust does not have a stable plugin ABI.
