# Rule precision

These labels decide which Axum rules run by default, as proposed in
[#62](https://github.com/salasebas/web-doctor/issues/62). **No rule reached the
70% bar.** Nine rules that had been on by default became opt-in. AXD1003, AXD3003,
AXD4003, AXD6002, AXD7002, AXD7003 and AXD11003 have since been removed.

## Method

- We froze the analyzer at `ba7c0cc`, after the fixes that #62 listed.
- The original set is the five applications in [`projects.json`](../projects.json).
- The new set is the ten applications in [`precision/projects.json`](projects.json).
  We picked them before scanning any: the most starred licensed, deployable
  projects that depend on Axum, were created since 2023 and had a push since
  September 2026. Libraries, frameworks and templates did not qualify.
  `synctv` ranked first but needs nightly Cargo, so the next one, `sculptor`,
  took its place.
- Every scan used the `prod` profile and [`paths.toml`](../paths.toml).
- Two AI reviewers from different vendors labeled each `error` and `warn` finding
  against the source, without seeing each other's labels. They also labeled
  `AXD4003`, which reports only at `info`. No person has checked the labels.
- A finding counts as true only when both reviewers chose `true_positive`.
- A rule stays on when at least 70% of its findings are true across both sets,
  with at least one in a new application.
- With too few findings to judge, a rule stays on only if its fixtures show a clear
  problem that has no common valid use. Every other rule is off.
- Fewer than five findings is too few to judge. #62 set no number, so we chose
  this one after the scan and before comparing the two sets of labels.

## Results

Both reviewers confirmed 11 of 134 findings.

| Rule | Original | New | Both sets |
| --- | ---: | ---: | ---: |
| AXD1003 | 0 of 0 | 0 of 2 | 0 of 2 (0%) |
| AXD3003 | 2 of 4 | 3 of 7 | 5 of 11 (45%) |
| AXD4003 | 0 of 2 | 0 of 19 | 0 of 21 (0%) |
| AXD6001 | 0 of 0 | 0 of 1 | 0 of 1 (0%) |
| AXD6002 | 1 of 4 | 2 of 3 | 3 of 7 (43%) |
| AXD7002 | 0 of 0 | 0 of 1 | 0 of 1 (0%) |
| AXD7003 | 0 of 0 | 0 of 53 | 0 of 53 (0%) |
| AXD8002 | 0 of 1 | 3 of 37 | 3 of 38 (8%) |

- `AXD7003` found no secret. 48 findings are translated interface text in one
  application. The rest are setting keys, header names, a token prefix and CSS.
- `AXD8002` mostly flagged calls that cannot fail. Reviewer B accepted 15 of its
  38 findings and reviewer A accepted 3. The gap is mainly database errors in
  rustical, where `CatchPanicLayer` already returns a 500.
- `AXD6002` is the closest call. Reviewer A accepted 5 of 7, which would pass, but
  missed that Kanidm stops requests after 300 seconds. The labels keep that mistake.
- `AXD3003` missed the bar for both reviewers, with 5 and 7 of 11.

## Decision

| Rules | Default | Reason |
| --- | --- | --- |
| AXD3003, AXD4003, AXD6002, AXD7003, AXD8002 | Off | Measured below 70% |
| AXD1003, AXD6001, AXD7002 | Off | Too few findings, and the ones we saw include valid uses |
| AXD11003 | Off | No findings, and debug builds are normal in Docker test stages |
| AXD2003, AXD2009, AXD2011, AXD3006 | On, unmeasured | Axum or tower-http panics on this code |
| AXD4004, AXD5002, AXD8003, AXD8004 | On, unmeasured | The fixtures show code that should not reach production |
| AXD0001, AXD0003, AXD0006, AXD0007, AXD0008 | On, unmeasured | They report on the scan, the lockfile and suppressions |

With the new defaults, the 15 applications report no findings at all.

The results come from 15 applications and cannot show what the rules miss. They do
show that the previous default rules found little to fix in them, and that the
remaining ones found nothing. A later study measured those on
[unfinished code](../unfinished/README.md), and another tested
[new and changed rules](../rules/README.md) on 24 more projects. Whether the results justify the
project is still open in [#2](https://github.com/salasebas/web-doctor/issues/2).

## Check the numbers

```sh
uv run benchmarks/precision/report.py
```

The command prints the table above from [`labels.json`](labels.json). To reproduce
the findings, build `cargo-web-doctor` at `ba7c0cc` and run it on each pinned commit:

```sh
cargo-web-doctor check --profile prod --locked --fail-on off --format json \
  --config benchmarks/paths.toml --manifest-path <application>/Cargo.toml
```

The `withheld` list covers groups of findings where at least one may have a security
impact. It omits the application and the location.
