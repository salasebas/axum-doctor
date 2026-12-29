# Benchmark Axum applications

Run this command from a clean checkout with Git, stable Rust, Python 3.11 or
later, and network access.

```sh
python3 benchmarks/run.py
```

[The manifest](../benchmarks/projects.json) pins the repository, commit,
license, Cargo manifest, and profile for each application. All five projects
are public, unarchived, and active in December 2026. The Rust project
maintains the first two services.

| Application | Production use | Tracked Rust files |
| --- | --- | ---: |
| crates.io | [Rust package registry](https://crates.io/) | 546 |
| docs.rs | [Rust documentation traffic](https://blog.rust-lang.org/inside-rust/2026/01/13/infrastructure-team-q4-2025-recap-and-q1-2026-plan/#crates-io-index-and-docs-rs-served-via-fastly) | 303 |
| Atuin | [Hosted shell history sync](https://docs.atuin.sh/latest/reference/sync/) | 1,145 |
| Chroma | [Mintlify documentation search](https://www.trychroma.com/customers/mintlify-case-study) | 762 |
| Kanidm | [Hackeriet member sign-in](https://wiki.hackeriet.no/infra/services/hacker-id) | 469 |

The benchmark scans source code locally. It sends no traffic to these services.
The CLI selects packages with a direct Axum dependency.
The [path filter](../benchmarks/paths.toml)
includes nested source directories such as Chroma's `rust/frontend/src` and
Kanidm's `server/core/src`. The default rules stay unchanged.

## Read the results

The script builds the release binary once. For each temporary checkout outside
this repository, it runs [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)
with `--locked` and warms up the CLI once. It then times five sequential
`check --profile prod --locked --offline --fail-on off` runs, including JSON
output. Build time, downloads, warmup, and report comparison are excluded.

Open the printed `.tmp/benchmark-*/` directory. Each project has five JSON
reports. A failed command, zero scanned files, or any difference in the
diagnostics stops the benchmark with a nonzero exit. Only a complete run
writes `summary.json` with the tool commit, environment, pins, file counts,
individual times, medians, and counts by rule and severity.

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
