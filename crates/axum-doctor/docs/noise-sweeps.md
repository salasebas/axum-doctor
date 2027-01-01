# Review Axum findings on real projects

Run this review before raising a rule's severity or confidence, introducing a
broad default check, or releasing changes to default rules. Follow the
[release checklist](https://github.com/salasebas/web-doctor/blob/main/RELEASE.md#noise-sweep)
for release criteria.

From a clean workspace root with Git, stable Rust, uv and network access, run

```sh
uv run benchmarks/run.py
```

The [benchmark](https://github.com/salasebas/web-doctor/tree/main/benchmarks)
scans five pinned projects locally with the production profile. To review an
opt-in rule, enable it under `[rules]` in `benchmarks/paths.toml` for both
revisions. Keep the same projects and settings when comparing findings.

1. Open the printed results directory. Each project's `work` entry in
   `summary.json` groups findings by rule and severity. Check `run-1.files.json`
   for changes in scan coverage.
2. Read each project's `run-1.json` against the revisions in
   [projects.json](../../../benchmarks/projects.json). Review added and
   removed findings even when totals match. The benchmark's timing comparison
   rejects runs with different diagnostics.
3. Classify each finding as `true_positive`, `false_positive` or
   `technically_true_but_noisy`. Fix false positives. For intentional patterns,
   consider lower severity, clearer guidance or an opt-in rule.
4. Capture each rule change in a [strict fixture](https://github.com/salasebas/web-doctor/tree/main/crates/axum-doctor/fixtures)
   with `"allow_extra_diagnostics": false`. Document any case a fixture cannot reproduce.

Keep clones, reports and triage notes out of Git. Share only sanitized counts
and lessons from fixtures. For suspected credentials, record only the file,
line and credential type. Recommend rotation for confirmed leaks.

## Measured defaults

In a [precision study](../../../benchmarks/precision/README.md) of 15 applications,
five rules fell below 70% precision. Four had too few findings to judge.
All nine became opt-in.

## Effect of changing rule defaults

On the same five pinned projects, errors and warnings fell from 176
(`b8fde1b`) to 17 (`20931f9`) when 14 rules became opt-in. These historical
counts measure what the default `prod` scan reported. Disabled rules can
also hide valid findings.

| Application | Files scanned | Previous errors | Previous warnings | New errors | New warnings | Info |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| crates.io | 363 | 0 | 10 | 0 | 4 | 1 |
| docs.rs | 47 | 2 | 4 | 0 | 0 | 0 |
| Atuin | 36 | 0 | 8 | 0 | 2 | 2 |
| Chroma | 102 | 3 | 35 | 1 | 5 | 0 |
| Kanidm | 60 | 3 | 111 | 3 | 2 | 0 |
| Total | 608 | 8 | 168 | 4 | 13 | 3 |

Counts matched across five runs per application. Informational findings
stayed the same, and neither version reported critical findings.
