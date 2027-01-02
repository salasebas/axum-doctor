# Rules from real fixes

The [study of unfinished code](../unfinished/README.md) showed that the default rules
find little. This one looks for better rules in mistakes that Axum projects fixed, then
measures the new and changed rules on projects nobody used to design them.

**No rule reached the bar.** Both reviewers confirmed 15 of 93 labeled findings (16%).
We removed eight rules and the checklist. Three new rules run by default. AXD2012 reports
routers that always panic, AXD3008 uploads that fail above 2 MiB although the code accepts
more, and AXD8006 a 204 or 304 whose body never arrives. The rest are [opt-in](#decision).

We committed the projects and the decision rule below
[before scanning those projects](https://github.com/salasebas/web-doctor/commit/64ebd993cf3929bf06fbd1bff65488a1f9417c2f).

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

## Results

The scan used the analyzer at [`8fec197`](https://github.com/salasebas/web-doctor/commit/8fec197911632f5e3181912e221a79c5c72190e6). It reported 212 findings in 21 of the 24
projects. [`labels.json`](labels.json) has the counts and labels.

| Rule | Reported | Labeled | Confirmed |
| --- | ---: | ---: | ---: |
| AXD1003 | 8 | 8 | 2 (25%) |
| AXD1005 | 5 | 5 | 3 (60%) |
| AXD2006 | 3 | 3 | 0 (0%) |
| AXD3001 | 11 | 11 | 0 (0%) |
| AXD3003 | 13 | 13 | 2 (15%) |
| AXD3004 | 2 | 2 | 0 (0%) |
| AXD3005 | 5 | 5 | 2 (40%) |
| AXD3007 | 1 | 1 | 0 (0%) |
| AXD3008 | 1 | 1 | 1 (100%) |
| AXD3010 | 1 | 1 | 0 (0%) |
| AXD5003 | 6 | 6 | 1 (17%) |
| AXD6001 | 2 | 2 | 0 (0%) |
| AXD6002 | 7 | 7 | 0 (0%) |
| AXD6003 | 1 | 1 | 0 (0%) |
| AXD8005 | 137 | 20 | 2 (10%) |
| AXD9001 | 3 | 3 | 0 (0%) |
| AXD11004 | 4 | 4 | 2 (50%) |
| Total | 210 | 93 | 15 (16%) |

AXD0008 reported the other two findings, files in one project that the analyzer could
not parse. We did not label them. AXD2003, AXD2009, AXD2012, AXD3006, AXD3009, AXD5004,
AXD8002, AXD8006 and AXD9002 found nothing.

AXD5003 checked for related writes without a transaction and AXD8005 for internal error
text in a 5xx response. Neither was released.

## Decision

| Rules | Decision | Reason |
| --- | --- | --- |
| AXD1003, AXD3001, AXD3003, AXD3005, AXD5003, AXD6002, AXD8005 | Removed | Five or more findings, under 50% confirmed |
| AXD3004 | Removed | Stricter than the rule: none of its three findings in 69 projects was worth fixing |
| [AXD2012](../../crates/axum-doctor/docs/rules/AXD2012.md), [AXD3008](../../crates/axum-doctor/docs/rules/AXD3008.md), [AXD8006](../../crates/axum-doctor/docs/rules/AXD8006.md) | On by default | AXD2012: the router always panics. AXD3008: uploads above 2 MiB fail although the code accepts more. AXD8006: the body never arrives, and strict clients reject the 204 |
| [AXD2003](../../crates/axum-doctor/docs/rules/AXD2003.md), [AXD2009](../../crates/axum-doctor/docs/rules/AXD2009.md), [AXD3006](../../crates/axum-doctor/docs/rules/AXD3006.md) | Still on, with changed checks | The code always panics or never works |
| AXD1005, AXD2006, AXD3007, AXD3009, AXD3010, AXD5004, AXD6001, AXD6003, AXD8002, AXD9001, AXD9002, AXD11004 | Opt-in | Too few findings, or between 50% and 70% |

We did not keep the small programs that showed each failure. The repository has
[fixtures](../../crates/axum-doctor/fixtures/README.md) instead, which show what each rule
reports but not the failure itself.

Only AXD2006 and AXD9001 were left in the checklist. Neither had a confirmed finding, so
we removed the checklist and made both opt-in. We had already
removed AXD2001, AXD2007, AXD2010,
AXD3002, AXD4003, AXD7002, AXD7003 and AXD11003 after the design projects.

## What it means

- **Rules looked better on the projects used to build them.** On the design projects, the
  agents who wrote the rules judged 179 of 217 findings (82%) worth fixing. On unseen
  projects, both reviewers confirmed 16%. Each author judged only their own rules, and we
  did not keep those labels.
- **Most claims were correct but not worth acting on.** Only 11 of 93 findings have a
  `false_positive` label from either reviewer. The usual objection was that the problem
  does not matter in that project, such as a missing timeout in a local desktop app.
- **Asking for something missing worked badly.** The rules for shutdown, health checks,
  request logs, timeouts and authentication (AXD1003, AXD2006, AXD3001, AXD3003, AXD6002
  and AXD9001) had 4 of 45 findings confirmed.

[`patterns.json`](patterns.json) keeps the 203 mistakes found in the fix commits, as
material for future rules. `covered_by` describes the rules before this study.

## Limits

- No person checked any label.
- Reviewer A was Claude Opus 5.6 and reviewer B was GPT-6.3 Astra. Astra declined 32
  findings about possible security problems, so Claude Opus 5.5 labeled those. It comes
  from the same vendor as reviewer A, which makes those labels less independent than the
  method promised.
- Most rules had few findings. All three confirmed for AXD1005 are in one project.
- Many of the unseen projects are small or local tools, where production advice matters
  less. Larger services could give different results.
- We changed some rules after the scan, so the current code is not exactly what we measured.
  On these projects the final build reports 7 AXD1005 findings instead of 5. Three of them
  were not in the measured scan and nobody labeled them. With default settings it reports
  AXD3008 once, the confirmed finding, and AXD0008 for two test files in one project that
  do not parse.
- This measures what the rules report, not what they miss.

## Check the numbers

```sh
uv run benchmarks/rules/report.py
```

The command prints the results table. To repeat the scan, build `cargo-web-doctor` at
`8fec197` and pass it with a new work directory:

```sh
uv run benchmarks/rules/scan.py <cargo-web-doctor> <work-dir>
```

It clones the 24 projects, compares the counts with `labels.json` and writes every
finding to `<work-dir>/findings.json`.

The `withheld` list in `labels.json` has only the rule and labels of 39 findings: the 32
that Astra declined, and seven labeled by Astra that show how a client could exhaust or
stop a named server. `patterns.json` omits the project and commit of mistakes that
could help an attacker.
