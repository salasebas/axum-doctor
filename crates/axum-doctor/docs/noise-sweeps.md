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
