# Benchmark Web Doctor

From a clean workspace root, run the following command with Git, stable Rust, uv and network access.

```sh
uv run benchmarks/run.py
```

Keep the same machine, power source and toolchain for both builds. Close CPU-intensive jobs and run one benchmark at a time. The first invocation needs several GB for a separate [Cargo cache](https://doc.rust-lang.org/cargo/guide/cargo-home.html) in `.tmp/cargo-home`.

Keep `summary.json` from the printed directory. Commit your change locally and run the command again so each summary identifies the build by commit. Replace the two paths below with your summary files, baseline first. The example compares two runs of the same build.

```sh
uv run benchmarks/run.py compare benchmarks/baseline/01.json benchmarks/baseline/02.json
```

A negative percentage means less time. Read `analysis` for work inside the scanner and `cli` for what a user waits for. Each line shows the two medians, change, verdict and decision threshold in milliseconds. `noise` means the difference is inconclusive. Before claiming a speedup, run the changed commit again, then check out the baseline commit and rerun it. Pass the baseline summary first in both comparisons.

Both commands exit nonzero on invalid data or a failed check. A valid comparison prints `improvement`, `regression` or `noise` for each clock and project and exits zero. Different projects, file records, diagnostics, settings or recorded environments invalidate the comparison. Inspect the project's `*.files.json` and report files in the printed directories to locate a difference. Commit and binary hashes may differ between builds.

## Baseline on 2026-12-30 UTC

Six consecutive [runs](baseline/) of `b4297009c46138d7291cb4cbbbc2743f6a873cdf` used the same release binary on an 18-core Apple M5 Pro with 48 GiB RAM, macOS 26.7.3, Cargo and rustc 1.100.1 and Python 3.14.10. Each scan covered the same inputs for its project. One pass over the suite covered 608 files and produced 13 diagnostics.

Times show the median of six run medians with their minimum and maximum in brackets. Reductions are simulated decreases in elapsed time detected in at least 90% of ordered comparisons.

| Project | Files | Diagnostics | Analysis ms | CLI ms | Analysis reduction | CLI reduction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| crates.io | 363 | 4 | 340.59 [331.41, 436.75] | 825.79 [774.35, 991.35] | 68% | 69% |
| docs.rs | 47 | 0 | 86.66 [80.21, 100.53] | 528.80 [494.75, 589.76] | Not reached | 72% |
| atuin | 36 | 3 | 28.07 [25.92, 33.17] | 485.23 [426.62, 608.54] | 42% | 54% |
| chroma | 102 | 4 | 160.91 [147.93, 194.41] | 682.09 [613.46, 861.05] | 83% | 68% |
| kanidm | 60 | 2 | 134.58 [124.85, 141.39] | 542.45 [500.45, 634.46] | 80% | 64% |

**The same-build check failed for Atuin.** Across 75 pairs per clock, analysis produced two false alarms and the CLI produced none. Atuin's median rose from 26.24 ms to 32.75 ms in run 2 and fell to 25.92 ms in run 3. Every project's analysis median rose in run 2. The docs.rs analysis did not reach 90% detection even at a simulated 99% reduction.

Take a fresh local baseline. Treat a single verdict as provisional. For every four runs in chronological order, we compared the first to the second, then the fourth to the third. Neither false alarm repeated in the same direction across those two comparisons. The 15 groups overlap, so this check cannot establish a false alarm probability.

## Measurement

The script copies the locked release build into a new results directory. It checks out the [five pinned revisions](projects.json) in a temporary directory and resolves all Cargo metadata before sampling. Each of nine rounds scans every project once in manifest order. The first two rounds warm caches. The remaining seven supply the median and median absolute deviation (MAD). No sample is trimmed.

Each process runs `cargo-web-doctor check --profile prod --locked --offline --fail-on off --format json` with [the same source filter](paths.toml).

- **Analysis** starts with source indexing, after configuration and workspace discovery. It includes route indexing, rule evaluation and diagnostic processing. It stops before rendering.
- **CLI** covers the whole process, including Cargo, configuration, analysis, JSON report output and benchmark output. Python validation, downloads, builds and cleanup are outside this clock. The summary's `elapsed_ms` includes setup and cleanup.

The internal `--benchmark` flag requires `--output`. The same check returns analysis nanoseconds and its file records on stdout. Each record identifies the package, scanned path, resolved relative path and content hash. The runner hashes the sorted file records and the complete ordered diagnostics separately with SHA-256. Every warmup and sample must match the first warmup. Only successful runs produce `summary.json`.

## Check repeatability

Run the same command six times without changing the checkout. Pass the six summary files to the sensitivity check. The saved summaries reproduce the two Atuin alarms. Expect exit code 1 after the sensitivity table.

```sh
uv run --python 3.14 benchmarks/sensitivity.py benchmarks/baseline/*.json
```

The script requires the same commit, binary hash and comparison inputs. It exits nonzero if any unmodified pair produces an improvement or a regression. For sensitivity it shortens one set of measured times by 1% through 99%, one percentage point at a time, and reruns the decision in both orders. Each clock is tested separately. The reported reduction is the first with at least 27 detections in 30 ordered comparisons. The pairs reuse six runs, so these are observed hit rates, not confidence levels or measurements of a faster build.

Run `uv run --python 3.14 benchmarks/test_run.py` to exercise the script without downloads of project sources.

## How we chose the method

[pyperf](https://pyperf.readthedocs.io/en/latest/run_benchmark.html) separates warmups and runs workers sequentially. We follow that approach with one CLI invocation per sample. [Criterion.rs](https://bheisler.github.io/criterion.rs/book/analysis.html) combines statistical tests with a practical noise threshold. We use an empirical threshold because nearby processes share cache and load conditions.

We chose the method before the workspace discovery changes in [#88](https://github.com/salasebas/web-doctor/pull/88) and [#89](https://github.com/salasebas/web-doctor/pull/89). The earlier analysis clock included configuration. We kept the thresholds and repeated the validation on the current build with the clock starting at source indexing.

On 2026-12-30 UTC, a [pilot](evidence/pilot.jsonl) alternated the usual Cargo home and a private copy of the registry and Git cache. We ran five blocks of nine checks per project and home on `6302d68`. We compared the first check in each block with the median of the next eight. The median first-check penalty was 25% with the usual home and 42% with the private home. The table shows median gaps across 50 same-project block pairs per column, relative to each pair's faster median. Rows reuse samples from the same blocks.

| Warmups | Samples | Usual home | Private home |
| ---: | ---: | ---: | ---: |
| 0 | 5 | 21.41% | 24.38% |
| 1 | 3 | 25.65% | 23.18% |
| 1 | 5 | 20.36% | 17.08% |
| 1 | 7 | 21.30% | 14.74% |
| 2 | 7 | 21.12% | 13.51% |

Cargo reported package cache lock waits during setup. The private home also changes user configuration, so this comparison cannot attribute the entire gap to locks. In a [separate experiment](evidence/profile.jsonl) we compared normal execution with replay of both offline metadata responses. For docs.rs, after one warmup the five-check median fell from 686 ms to 146 ms with replay. We kept Cargo in the CLI measurement and added the analysis clock to separate its cost.

[Five calibration blocks](evidence/calibration.jsonl) used the instrumented release binary on the same five prepared checkouts. Among pairs whose medians differed by more than three times the larger MAD, the largest gaps were 14.73% for analysis and 34.11% for CLI, relative to the slower median. We rounded up to 15% and 35%.

[Six consecutive runs](evidence/blocked.jsonl) with the same instrumented binary then exposed a failure. Timing one project at a time produced 22 false analysis alarms and 14 false CLI alarms across 75 project pairs. In run 2 the seven crates.io CLI times fell from 2738 to 1060 ms, yet MAD was only 95 ms. Adding the drift limit still left 8 analysis and 9 CLI false alarms. Even excluding the first two runs that prompted the change, 4 analysis and 5 CLI alarms remained. We spread each project's measurements across the whole suite. [Six runs on that binary](evidence/prior-rounds.jsonl) yielded no alarms. The newer results above show why validation needs to be repeated. Earlier evidence uses the old timing boundary and cannot be compared directly with the current baseline.

The current rule requires a median difference greater than all three limits.

- 15% of the slower median for analysis or 35% for CLI.
- Three times the larger MAD.
- Three times the larger drift. Drift is the absolute difference between the medians of the first three and last three measured times.

Swapping results preserves the decision threshold. Relative to the baseline these floors require over 15% or 35% less time for an improvement, or over 17.6% or 53.8% more time for a regression. Dispersion can raise the threshold.
