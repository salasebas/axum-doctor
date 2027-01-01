# Default rules on unfinished code

[#119](https://github.com/salasebas/web-doctor/issues/119) asks whether the 13
default rules catch real problems while code is being written. We committed the
sources, method and decision rule below before scanning anything.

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
