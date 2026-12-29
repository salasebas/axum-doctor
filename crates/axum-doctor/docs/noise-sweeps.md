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
