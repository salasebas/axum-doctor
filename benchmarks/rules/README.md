# Rules from real fixes

The [study of unfinished code](../unfinished/README.md) showed that the default rules
find little. This one looks for better rules in mistakes that Axum projects fixed, then
measures the new and changed rules on projects nobody used to design them.

We committed the projects and the decision rule below before scanning those projects.

## Method

- **Finding patterns.** We took the fix commits that touch Axum code in the 27
  repositories of the [earlier study](../unfinished/sources.json): 713 commits whose
  message mentions a fix. AI agents read them and recorded each mistake that another
  project could repeat, with its commit.
- **Judging the current rules.** Every rule, including those off by default, ran on the
  latest version of that study's 45 projects. AI agents labeled a sample of the findings.
- **Building.** The same 45 projects served to design and narrow the rules.
- **Measuring.** [`holdout.json`](holdout.json) lists 24 projects that the agents who
  wrote the rules did not see. The `ai_assisted` set continues the search of the earlier
  study with at most one project per family of copies. The `popular` set continues the
  selection of the [precision study](../precision/README.md). Each project is scanned
  once, at its pinned commit, with every rule on and the `prod` profile.
- **Labels.** Two AI reviewers from different vendors label each finding against the
  source, without seeing each other's labels. Rules with more than 20 findings get a
  sample of 20 spread across projects. A finding is confirmed only when both reviewers
  chose `true_positive`. No person has checked the labels.

## Decision rule

For each new or changed rule:

- **On by default** if at least 70% of five or more findings are confirmed, in at least
  two projects.
- With fewer than five findings, on by default only if the code it reports always panics
  or never works, and a small program shows it.
- **Checklist** rules ask what is missing before a deployment. They never run by default,
  and stay in the checklist if they reach 70%.
- **Opt-in** otherwise. A rule with five or more findings and under 50% confirmed is dropped.
