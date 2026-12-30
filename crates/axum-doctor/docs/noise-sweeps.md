# Benchmark Axum applications

Run this command from the Web Doctor workspace root in a clean checkout
with Git, stable Rust, Python 3.11 or later, and network access.

```sh
python3 benchmarks/run.py
```

[The manifest](https://github.com/salasebas/web-doctor/blob/main/benchmarks/projects.json) pins the repository, commit,
license, Cargo manifest, and profile for each application. All five projects
are public, unarchived, and active in December 2026. The Rust project
maintains the first two services.

| Application | Why include it | Production example | Tracked Rust files |
| --- | --- | --- | ---: |
| crates.io | Package publishing and downloads | [Rust registry](https://crates.io/) | 546 |
| docs.rs | Documentation delivery behind a CDN | [Rust infrastructure report](https://blog.rust-lang.org/inside-rust/2026/01/13/infrastructure-team-q4-2025-recap-and-q1-2026-plan/#crates-io-index-and-docs-rs-served-via-fastly) | 303 |
| Atuin | History sync across devices | [Hosted sync API](https://docs.atuin.sh/latest/reference/sync/) | 1,145 |
| Chroma | Database with multiple Axum packages | [Mintlify search](https://www.trychroma.com/customers/mintlify-case-study) | 762 |
| Kanidm | Identity server with a large route set | [Hackeriet member sign-in](https://wiki.hackeriet.no/infra/services/hacker-id) | 469 |

The benchmark scans source code locally. It sends no traffic to these services.
The CLI selects packages with a direct Axum dependency.
The default scan includes Chroma's `rust/frontend/src` and Kanidm's `server/core/src`.
The [benchmark configuration](https://github.com/salasebas/web-doctor/blob/main/benchmarks/paths.toml)
includes nested `src` directories and disables Git exclusions so local settings
cannot hide tracked sources. The benchmark uses the analyzer's default rules.

## Read the results

The script builds `cargo-web-doctor` in release mode once. For each temporary checkout outside
this repository, it runs [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)
with `--locked` and warms up the CLI once. It then times five sequential
`check --profile prod --locked --offline --fail-on off` runs. Each time
includes the CLI's offline Cargo metadata calls and JSON output.
Build time, downloads, warmup, and report comparison are excluded.

Open the printed `.tmp/benchmark-*/` directory. Each project has five JSON
reports. A failed command, zero scanned files, or any difference in the
diagnostics stops the benchmark with a nonzero exit. Only a complete run
writes `summary.json` with the tool commit, environment, pins, file counts,
individual times, medians, and counts by observed rule and severity. Its `elapsed_ms`
includes setup and all projects.

## Baseline

These measurements used `cargo-axum-doctor` before the workspace rename and
the [package ownership fix](https://github.com/salasebas/web-doctor/issues/5).
The crates.io counts include files from nested members that the parent package
no longer scans.

On 2026-12-29 UTC, we ran `cb3a02c76e23bbf2b628bbc479c15014719284b7`
twice on an 18-core Apple M5 Pro with macOS 26.7.3 and Cargo 1.100.1.
With cached dependencies, the script took 79.37 s from a clean checkout
and 61.40 s with the binary already built. Initial one-minute load averages
were 5.99 and 15.48. Cargo reported cache lock waits during the second run.
Use the times as local observations only.

Each median covers five scans. The range covers all ten. Both runs produced
identical diagnostics for each application. Counts represent one scan.

| Application | Files scanned | Median 1 (ms) | Median 2 (ms) | Range (ms) | Errors | Warnings | Info | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| crates.io | 503 | 2,102 | 1,634 | 1,294 to 2,292 | 14 | 15 | 83 | 112 |
| docs.rs | 47 | 705 | 831 | 641 to 920 | 3 | 6 | 4 | 13 |
| Atuin | 36 | 573 | 935 | 536 to 1,175 | 0 | 6 | 3 | 9 |
| Chroma | 102 | 2,851 | 852 | 805 to 3,316 | 4 | 35 | 8 | 47 |
| Kanidm | 60 | 1,551 | 1,299 | 1,286 to 2,151 | 2 | 91 | 41 | 134 |

No critical findings appeared. Two rules account for 224 of 315 diagnostics.
`AXD4003` produced 138 and `AXD9001` produced 86, including 83 in Kanidm.
`AXD7003` accounts for 16 of 23 errors. These findings still need review.

`AXD4003` has since moved from text matching to macro calls in server code,
and `dbg!` moved to `AXD4004`. On the same pinned commits, `AXD4003` went from
123 findings just before that change to 2, both in Atuin's shutdown handler.
`AXD4004` reports nothing there because the scanned files contain no `dbg!`.

`AXD9001` now reads only the markers that apply to each route. On the same pinned
commits, it went from 103 findings just before that change to 107. The four new
ones are Kanidm routes that an earlier `/scim/v1/OAuth2Service` path in the same
chain had hidden. Their handlers use `VerifiedClientInformation`, which is not a
default marker.

`AXD9001` then moved from substrings to exact names. On the same pinned commits,
it went from 106 findings just before that change to 135. No finding disappeared.

| Application | Before | After | Reason |
| --- | ---: | ---: | --- |
| crates.io | 1 | 1 | |
| docs.rs | 0 | 0 | |
| Atuin | 1 | 1 | `UserAuth` is a default marker |
| Chroma | 1 | 3 | `AuthzAction` contains `Auth`. Both handlers call `authorize_scope` |
| Kanidm | 103 | 130 | Names such as `OAuth2ResourceServer`, comments and strings contain `Auth` |

After adding `VerifiedClientInformation` and `authorize_scope` to
`detect.auth_extractors`, Kanidm reports 9 routes and Chroma 1.

## Opt-in rules

[Issue #55](https://github.com/salasebas/web-doctor/issues/55) makes 14 rules opt-in.
With the same pinned applications and `prod` profile, the scan at `20931f9` reported
17 errors and warnings. The previous defaults at `b8fde1b` reported 176.

| Application | Files scanned | Previous errors | Previous warnings | Errors | Warnings | Info |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| crates.io | 363 | 0 | 10 | 0 | 4 | 1 |
| docs.rs | 47 | 2 | 4 | 0 | 0 | 0 |
| Atuin | 36 | 0 | 8 | 0 | 2 | 2 |
| Chroma | 102 | 3 | 35 | 1 | 5 | 0 |
| Kanidm | 60 | 3 | 111 | 3 | 2 | 0 |
| Total | 608 | 8 | 168 | 4 | 13 | 3 |

Each column reports one scan. Counts matched across five runs per application
with the release binary and the benchmark flags above. File counts and the three
informational findings stayed the same. No run reported critical findings.

The remaining errors and warnings came from `AXD3003` (7), `AXD6002` (5),
`AXD2003` (3), `AXD2011` (1), and `AXD8002` (1). The change affects which rules
run. It can hide valid findings too.

## Route registrations

After the [route registration fix](https://github.com/salasebas/web-doctor/issues/56),
the five pinned projects produced 14 diagnostics per scan, down from 18
on `14d7149`. Each project produced identical diagnostics across five runs
on each revision. Both revisions scanned the same number of files per project.

- Chroma went from 5 to 4. Counting `route_service` removed its only
  `AXD2011` error.
- Kanidm went from 5 to 2. Distinguishing paths by their trailing slash
  removed all three `AXD2003` errors.
- The reports for crates.io, docs.rs, and Atuin stayed at 5, 0, and 3
  diagnostics respectively.

With `AXD9001` enabled, the fingerprint for `POST /v1/service_account/` now
includes the trailing slash. Previously, the report counted it as a second
occurrence of the path without the slash.

## Test-only routes and binds

For [#57](https://github.com/salasebas/web-doctor/issues/57), we compared
`db5ecf3` with the fix on the same 608 files. Five runs of each application
produced identical diagnostics per version and configuration.

With the default rules, `python3 benchmarks/run.py` reported the same 13
diagnostics on both versions. We repeated the benchmark with `AXD1004`,
`AXD2006` and `AXD9001` set to `"warn"` under `[rules]` in
`benchmarks/paths.toml`. The total fell from 126 to 123. Only crates.io
changed, from 8 to 5. One test route triggered `AXD9001` and two test
listeners triggered `AXD1004`.

## Request timeouts and reqwest clients

For [#59](https://github.com/salasebas/web-doctor/issues/59), we compared
`6e8d29c` with the fix on the same five pinned projects. [AXD6002](rules/AXD6002.md)
went from five warnings to four warnings and one informational finding.
Only the crates.io session handler changed. It awaits the OAuth exchange
under a request timeout, but its client lacks a total timeout of its own.

The crates.io worker and both Kanidm login helpers still warn. The crates.io
startup client also warns because the analyzer cannot follow it through shared
application state. The other three projects have no AXD6002 findings.

## Review the diagnostics

Classify each finding as `true_positive`, `false_positive`, or
`technically_true_but_noisy`. Counts alone cannot establish rule quality.
Keep raw reports, clones, and triage notes out of Git. Share only sanitized
counts and fixture-derived lessons. For suspected credentials, record only
the file, line, and credential type. Recommend rotation for confirmed leaks.

Keep useful rules enabled. Fix false positives and add strict fixtures.
For noisy findings, consider adjusting severity, configuration, or guidance.
Every rule change needs a fixture with `allow_extra_diagnostics: false`
unless the maintainer records why a fixture is impossible.

## Decisions on ten noisy rules

Keep seven checks as opt-in policies and retire three. None of the ten
justifies a separate refinement project. At [b8fde1b](https://github.com/salasebas/web-doctor/blob/b8fde1b03a4c22dba33fb89b45951503919b3761/crates/axum-doctor/src/config.rs#L187-L190),
all ten are enabled unless configured otherwise. [#55](https://github.com/salasebas/web-doctor/issues/55)
proposes switching them off. This review changes no defaults.

Across the five pinned applications, the [review summarized in #61](https://github.com/salasebas/web-doctor/issues/61)
found no diagnostic from these rules that both reviewers considered useful.
One reviewer accepted one AXD2007 finding. The examples describe when a
team would want a finding, including what it would lose on retirement.
Current checks can miss these distinctions.

| Rule | Decision and reason | Report under the stated policy | Skip |
| --- | --- | --- | --- |
| AXD1004 | Retire. A literal address can be a configurable default. Even a fixed listener can be intentional. | A deployment requires a configurable port but the server always binds to `0.0.0.0:3000`. | [Chroma's overridable default](https://github.com/chroma-core/chroma/blob/de23e66316caa9edbc571427c9d9e617a8abf458/rust/mdac-service/src/lib.rs#L56-L70) or a test listener on port zero. |
| AXD2001 | Keep off. [Axum returns 404](https://docs.rs/axum/0.8.9/axum/struct.Router.html#method.new) for unmatched paths. | A JSON API requires a custom error body but serves only `GET /items` with the default fallback. | A nested router inherits the parent's JSON fallback. |
| AXD2006 | Keep off. Health paths vary by deployment. | A service must expose `/healthz` but its complete router only serves `/items`. | [Chroma's `/api/v2/healthcheck`](https://github.com/chroma-core/chroma/blob/de23e66316caa9edbc571427c9d9e617a8abf458/rust/frontend-core/src/routes.rs#L207-L209) when listed in `detect.health_paths`. |
| AXD2007 | Keep off. Readiness can use another protocol. | A production HTTP probe targets `/readyz` but the service only exposes `/healthz`. | [Atuin checks readiness over TCP](https://github.com/atuinsh/atuin/blob/aa65fb1f58a079ca7f5f22d400b18f676f9b8117/k8s/atuin.yaml#L49-L57) and uses HTTP for liveness. |
| AXD2010 | Keep off. [Layer order](https://docs.rs/axum/0.8.9/axum/struct.Router.html#method.layer) determines coverage. Intent varies. | A shared layer must cover every order route, but the router adds `/orders/{id}` after the layer. | The router deliberately adds a public health route after an authentication layer. |
| AXD3001 | Keep off. Teams can choose their tracing middleware. | A standalone service requires `TraceLayer` on every request but serves a bare router. | A shared crate adds the layer before serving the router. |
| AXD3002 | Keep off. Correlation can happen upstream. | A service must generate IDs locally but serves requests directly without ID middleware. | A proxy supplies IDs or custom middleware propagates trace context. |
| AXD3005 | Keep off. Wildcard origins can be intentional. | An API requires named origins but installs `CorsLayer::permissive()`. | [The public docs.rs status endpoint](https://github.com/rust-lang/docs.rs/blob/a1c8ecc45c11d4f261c999c5cee0432ab4c13269/crates/bin/docs_rs_web/src/routes.rs#L357-L367) allows every origin for GET. |
| AXD4001 | Retire. An unrelated `pool.init()` silences the rule, while `tracing_subscriber::fmt().try_init()` alone does not. | A binary relies on tracing for request logs but drops its subscriber without installing it. | A launcher installs the subscriber before calling the router crate. |
| AXD12001 | Retire. [`cargo tree -d`](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#option-cargo-tree---duplicates) identifies duplicate versions and their parents. Comparing majors misses differences within `0.x`. | A team forbids direct use of both `http` 0.2 and 1 in one service. | An older version appears only inside the AWS SDK or `kube`. |

### How far the service model reaches

[AXD3003](rules/AXD3003.md) follows routers through calls in selected workspace
packages. It can also see a library router returned to an unknown caller.
Its [route records](https://github.com/salasebas/web-doctor/blob/b8fde1b03a4c22dba33fb89b45951503919b3761/crates/axum-doctor/src/rules/request_timeout/value.rs#L10-L22)
describe timeout coverage. A returned router alone cannot establish what a
binary serves.

- **AXD2001, AXD2006, AXD2007.** Following the router could locate the outer
  fallback and probes in other packages. The evaluator drops fallback details
  and [joins nested routes without the mount prefix](https://github.com/salasebas/web-doctor/blob/b8fde1b03a4c22dba33fb89b45951503919b3761/crates/axum-doctor/src/rules/request_timeout/evaluate/calls.rs#L252-L265).
  A reliable check needs the effective fallback or full paths for the intended
  listener. The [route index](https://github.com/salasebas/web-doctor/blob/b8fde1b03a4c22dba33fb89b45951503919b3761/crates/axum-doctor/src/model.rs#L398-L411)
  skips packages with unresolved registrations for both probe checks.
  AXD2001 lacks that safeguard.
- **AXD3001, AXD3002.** Following layers could reveal shared middleware.
  [Atuin](https://github.com/atuinsh/atuin/blob/aa65fb1f58a079ca7f5f22d400b18f676f9b8117/crates/atuin-server/src/router.rs#L146-L156)
  keeps `/healthz` outside its tracing layer.
  [Kanidm](https://github.com/kanidm/kanidm/blob/41018fad2b2d2c00177d61dda3280fae23e5055f/server/core/src/https/mod.rs#L378-L396)
  traces `/status` and uses [custom correlation IDs](https://github.com/kanidm/kanidm/blob/41018fad2b2d2c00177d61dda3280fae23e5055f/server/core/src/https/middleware/mod.rs#L57-L89).
  Router structure cannot tell us which requests a team wants to trace
  or what a proxy supplies.
- **AXD4001.** Subscriber setup belongs to process startup.
  [Kanidm's daemon](https://github.com/kanidm/kanidm/blob/41018fad2b2d2c00177d61dda3280fae23e5055f/server/daemon/src/main.rs#L499-L523)
  installs the subscriber outside the router crate.

Keep the timeout evaluator focused on deadlines. Better attribution alone
would still leave each of these checks without evidence of a broken requirement.

### What remains for the implementation issues

- Once AXD1004 retires, drop its bind cases from [#47](https://github.com/salasebas/web-doctor/issues/47)
  and its test and port-zero cases from [#57](https://github.com/salasebas/web-doctor/issues/57).
  The [line matcher](https://github.com/salasebas/web-doctor/blob/b8fde1b03a4c22dba33fb89b45951503919b3761/crates/web-doctor-core/src/rust_rules/hardcoded_bind.rs#L18-L34)
  catches [a mock client address in crates.io](https://github.com/rust-lang/crates.io/blob/18ce7c5c148b2719a4818378d3dc9ae680a829c0/src/tests/util.rs#L129-L132)
  and misses `TcpListener::bind(("0.0.0.0", 3000))`. Even after counting
  expressions, the analyzer would need to trace configuration values to
  the listener the server uses. None of the reviewed findings justified that work.
- Keep AXD1003 and AXD3005 in #47. Opt-in baselines still need one finding per
  offending CORS policy regardless of line breaks. For a named-origin policy,
  check the [final origin](https://docs.rs/tower-http/0.6.11/tower_http/cors/struct.CorsLayer.html#method.allow_origin)
  on each builder. A later `allow_origin(trusted)` replaces the wildcard.
  Wildcard methods or headers alone say nothing about the origin. AXD3006
  owns the separate check for credentials with wildcard origins.

These decisions cover only the ten rules in [#11](https://github.com/salasebas/web-doctor/issues/11)
selected by #61. [#62](https://github.com/salasebas/web-doctor/issues/62) evaluates
default rules on new applications.
