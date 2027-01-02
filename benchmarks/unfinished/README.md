# Default rules on unfinished code

[#119](https://github.com/salasebas/web-doctor/issues/119) asks whether the 13
default rules catch real problems while code is being written.

**Rarely.** In 2,396 snapshots of 45 projects they reported 33 findings. Two AI
reviewers confirmed 14, and 13 of those count as [useful](#decision-rule): five
reports of one startup panic and eight leftover `dbg!` calls, in three projects.
The decision rule says to narrow the project to AXD4004. We
[recommend stopping](#recommendation-for-2), because Clippy already has that check.

We committed the sources, method and decision rule below
[before scanning anything](https://github.com/salasebas/web-doctor/commit/f6e5ec9a53252ea697bfd1948bd4d7d8fb53feee).

## Sources

[`sources.json`](sources.json) lists three sets.

- **History.** Older commits of the 15 applications in the
  [precision study](../precision/README.md).
- **Agent history.** Commits of 12 public applications with commits co-authored by
  Claude. They are the first 12 that qualified, in order, among the 60 most recent
  repositories from a GitHub commit search for `axum "noreply@anthropic.com"` on
  2027-01-01. A repository qualified with a recognized license, at least 30
  commits, under 150 MB, and an application that depends directly on Axum.
  Libraries, templates and examples did not.
- **Agent sessions.** Six small applications written from scratch by each of three
  models. A watcher records every distinct state of the Rust and Cargo files,
  polling once per second, so these snapshots include half-finished edits.

## Method

- The analyzer is frozen at the commit in `sources.json`. Scans use the default
  rules, the `prod` profile and [`paths.toml`](../paths.toml).
- From each repository we scan up to 100 evenly spaced commits. They come from the
  non-merge commits reachable from the pinned one that change a `.rs` file or
  `Cargo.toml` and already have Axum in a manifest. Every agent session state is scanned.
- The manifest is the pinned one. If it does not exist in a commit, it is the
  shallowest `Cargo.toml` that names Axum.
- A finding is one fingerprint in one project, however many snapshots repeat it.
- Two AI reviewers from different vendors label each finding against the earliest
  snapshot that has it, without seeing each other's labels. The labels are those of
  the precision study. `true_positive` means the snapshot has the defect and
  shipping it would cause harm, even if the author planned to finish it.
- A finding is confirmed only when both reviewers chose `true_positive`.
- For each confirmed finding we record whether the compiler, default Clippy or the
  project's own tests would catch it, and whether the author had already marked
  the code as unfinished.

## Decision rule

A confirmed finding is **useful** when none of those three checks would catch it
and the author had not marked the code as unfinished.

- **Keep** the project as it is if at least 70% of findings are confirmed and
  useful findings appear in at least six projects, from two or more sets.
- **Narrow** it to the rules that reach 70% with a useful finding in at least two
  projects, if any rule does.
- **Stop** otherwise.

## Results

| Set | Projects | Snapshots scanned | Failed |
| --- | ---: | ---: | ---: |
| History | 15 | 1,245 | 37 |
| Agent history | 12 | 971 | 2 |
| Agent sessions | 18 | 180 | 5 |

Below, cells show confirmed findings out of all findings.

| Rule | History | Agent history | Agent sessions | All | Useful | Projects with a useful finding |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AXD0001 | 0 of 0 | 0 of 0 | 0 of 7 | 0 of 7 (0%) | 0 | 0 |
| AXD0003 | 0 of 1 | 0 of 0 | 0 of 10 | 0 of 11 (0%) | 0 | 0 |
| AXD2009 | 0 of 0 | 5 of 5 | 0 of 0 | 5 of 5 (100%) | 5 | 1 |
| AXD4004 | 8 of 9 | 0 of 0 | 0 of 0 | 8 of 9 (89%) | 8 | 2 |
| AXD8003 | 1 of 1 | 0 of 0 | 0 of 0 | 1 of 1 (100%) | 0 | 0 |
| Total | 9 of 11 | 5 of 5 | 0 of 17 | 14 of 33 (42%) | 13 | 3 |

AXD0006, AXD0007, AXD0008, AXD2003, AXD2011, AXD3006, AXD5002 and AXD8004 found
nothing.

- **AXD2009** found the one defect that needs knowledge of Axum. Renovate moved
  echo-multiroom-rs to Axum 0.8 and left five routes in the old syntax, so the
  server would panic at startup. The same upgrade broke the build elsewhere, and the
  compiler says nothing about the routes. The author fixed the build, then the routes
  13 minutes later.
- **AXD4004** found eight leftover `dbg!` calls in docs.rs and rustical, which both
  projects later removed. The ninth, in kanidm, is in debug-only code. Default Clippy
  is silent, but its optional `dbg_macro` lint covers the same code. docs.rs
  [turned it on](https://github.com/rust-lang/docs.rs/commit/91dcccd90f28d20566f56899d77852a9f543f9b5)
  when it removed the calls.
- **AXD8003** found a `todo!()` at the end of a handler. It does not count as useful
  because the commit is titled "This is temporal".
- **AXD0001** and **AXD0003** fired in the agent sessions before the agent had added
  Axum or built the project for the first time.

The compiler, default Clippy and the projects' tests would have caught none of the 14
confirmed findings. [`findings.json`](findings.json) has each label and reason.

## Recommendation for #2

**The decision rule says to narrow the project to AXD4004.** With 42% of findings
confirmed and useful ones in three projects instead of six, it does not qualify to
continue as it is. AXD4004 is the only rule that reaches 70% with a useful finding
in two projects. AXD2009 has one in a single project.

**We recommend stopping instead**, which in #2 means archiving the repository. This is
our judgment, not the result of the rule. We did not foresee that the surviving
check could be one that Clippy already offers:

```toml
[lints.clippy]
dbg_macro = "warn"
```

If the work continues anyway, keep AXD2009 too, though its evidence is one defect in
one project. #2 also asks for a comparison against agents, which this study did not run.

The work did continue. A later study tested [rules based on real fixes](../rules/README.md).

## Limits

- No person has checked the labels.
- The result depends on two AXD4004 labels in rustical. One reviewer first called them
  noisy, then confirmed the same code in a later commit. Both reviewers also marked it
  as unfinished in the first commit, titled "Checkpoint: Migration to axum", but not
  in the later one. With both noisy, no rule would qualify and the decision would be to stop.
- We scanned twice. The first scan sampled commits before checking for Axum, skipped
  agent snapshots without it and missed some merged commits, which did not follow the
  plan. The second scan fixed that and replaced the results. It added the seven AXD0001
  findings and moved five in rustical to other commits, three earlier
  and two later. Both reviewers then labeled those 12.
- In the first round, one reviewer looked at later commits.
- Agent snapshots record only Rust and Cargo files. Some reasons for AXD0003 there
  rely on files the reviewers could not see, such as `.gitignore`, CI, HTML and
  migrations. We checked the finished apps. None ignores `Cargo.lock` or has CI.
- Commits hide what authors fix before committing. The agent sessions cover that
  gap only in part. The apps are small, and the agents mostly wrote whole files at
  once, which left between 1 and 29 states per app.
- Sampling skips commits, so short-lived defects are undercounted.
- This measures what the rules report, not what they miss.
- Cargo could not load 44 snapshots. In 35 of them, all from DropBridge, it could not
  fetch a Git dependency.

## Check the numbers

```sh
uv run benchmarks/unfinished/report.py
```

To repeat the scan of the 27 public repositories, build `cargo-web-doctor` at the
pinned commit. The work directory needs about 12 GB.

```sh
uv run benchmarks/unfinished/scan.py <cargo-web-doctor> <work-dir>
```

Compare `<work-dir>/out/<project>.json` with `findings.json`. If a snapshot timed out
waiting for Cargo's cache, scan that project again by adding its name.

The agent session histories are not published, so their 17 findings can be checked
only through the reasons in `findings.json`. To record new sessions, run
[`watch.py`](watch.py) while agents work on the tasks in `sources.json`, with its
histories in `<work-dir>/hist`.
