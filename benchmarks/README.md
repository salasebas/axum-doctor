# Benchmark Web Doctor

Run the benchmark from a clean repository root with Git, stable Rust, uv,
and network access. The first run needs several GB for the Cargo cache in
`.tmp/cargo-home`.

```sh
uv run benchmarks/run.py
```

Save `summary.json` from the results directory printed by the runner. Commit
your change locally and run the benchmark again. Keep the machine, power
source, and toolchain the same. Avoid other CPU-intensive jobs.

Compare the two summaries with the baseline first. Replace these example
paths with your own. The example compares two runs of the same binary.

```sh
uv run benchmarks/run.py compare benchmarks/baseline/01.json benchmarks/baseline/02.json
```

A negative percentage means less time. Check both measurements for each project.

- `analysis` measures source indexing through diagnostic processing. It
  excludes workspace discovery, configuration, and rendering.
- `cli` measures the whole command, including Cargo and report output.
  It excludes the build, project setup, validation, and cleanup.

**Repeat the comparison before claiming a speedup.** Run the changed commit
again, then the baseline commit. Pass the baseline summary first each time.
The [saved runs](baseline/) produced two false alarms for Atuin analysis
even though all six runs used the same binary.

## Interpret the verdict

The [runner](run.py) builds a locked release binary and scans each
[pinned project](projects.json) once per round with the [same filters](paths.toml).
It discards two warmup rounds and compares the medians of seven measured rounds.

A result is `noise` unless the median difference exceeds all three limits.

- 15% of the slower median for analysis or 35% for the CLI.
- Three times the larger median absolute deviation.
- Three times the larger drift. Drift is the absolute difference between
  the medians of the first three and last three measured times.

A valid comparison exits zero even for a `regression`. If the comparison
fails, check the environment, settings, and project revisions. Compare
`*.files.json` and the JSON reports in each results directory. The scanned
files and ordered diagnostics must match across runs and warmups.

## Check repeatability

Run the benchmark six times on the same commit and binary. Pass the summaries
to the sensitivity check. This example reproduces the two Atuin false alarms
and exits with status 1.

```sh
uv run --python 3.14 benchmarks/sensitivity.py benchmarks/baseline/*.json
```

The script flags any pair that produces an `improvement` or `regression`.
It also simulates shorter times and reports the smallest reduction detected
in at least 90% of ordered comparisons. The pairs reuse runs, so this rate
does not estimate statistical confidence.

For the data behind the thresholds and sampling order, see the
[calibration measurements](evidence/calibration.jsonl),
[consecutive scans](evidence/blocked.jsonl), and
[alternating scans](evidence/prior-rounds.jsonl). Those experiments included
configuration in analysis time, so their timings are incompatible with the
saved runs.

Run `uv run --python 3.14 benchmarks/test_run.py` to test the runner without
downloading the projects.
