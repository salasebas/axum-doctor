# Evidence for the Actix Web rules

This study looks for mistakes that Actix Web projects made and fixed, and for what Actix
really does in each case. It comes before the rules of
[#154](https://github.com/salasebas/web-doctor/issues/154).

**Six of the planned rules have fixes in at least three projects:** ACT1005, ACT2003,
ACT3008, ACT6001, ACT6003 and ACT9002. So does ACT3007, which the issue left open. ACT3006
has fixes in four projects, but for a different mistake than the planned one. Route order
(ACT2003) has the most fixes, with 33 commits in 26 projects.

Three mistakes outside the planned rules also have many fixes: any origin allowed with
credentials (10 projects), a `web::Data` type that the app never registers (9) and GET
routes that reject HEAD (9).

Five planned rules have no fix here. Programs show the failure for all of them except
ACT8002, which has no evidence here.

[Small programs](#behavior) confirm the ten route cases and the body limits in the issue.
They also show [where Actix differs from it](#where-actix-differs-from-the-issue).

## Method

- **Searching.** We ran 129 commit searches on GitHub, two of which failed on the rate
  limit, and searched the messages of 126 cloned repositories. In 63 of them a script also
  read every diff, to find moved route lines, new body limits and removed `todo!()` calls
  that the message does not mention.
- **Reading.** An AI agent read the diff of each candidate, and the earlier code when the
  diff did not show the mistake.
- **Checking.** A second AI agent, from another vendor, read the code before each commit in
  `patterns.json`. We removed one entry, moved one to another pattern and reworded 13. The
  second agent did not check the withheld commits below. No person checked any of them.
- **Counting.** [`patterns.json`](patterns.json) has one entry per commit, 94 commits in 65
  projects. A commit counts only if the code before it had the mistake and the project used
  Actix Web 4, betas included. Forks with the same commit count once. Example programs and
  unfinished features do not count.
- **Withholding.** Another 17 commits are only counts, because they would help an attacker
  against a named service: secrets with a fallback, any origin with credentials, and routes
  without authentication.

## Patterns

| Pattern | Rule | Commits | Projects |
| --- | --- | ---: | ---: |
| An empty scope hides later routes | ACT2003 | 11 | 10 |
| A literal route after a parameter, same method | ACT2003 | 8 | 7 |
| The same scope registered twice | ACT2003 | 4 | 4 |
| A nested prefix after its parent scope | ACT2003 | 4 | 4 |
| A literal `web::resource` after a parameter | ACT2003 | 3 | 3 |
| The same resource registered twice | ACT2003 | 2 | 2 |
| A catch-all before a specific scope | ACT2003 | 1 | 1 |
| Body limit left at the default | ACT3008 | 7 | 6 |
| Intended body limit not applied | ACT3008 | 4 | 4 |
| Multipart field limit above the memory limit | ACT3008 | 1 | 1 |
| `*` passed to `Cors::allowed_origin` | ACT3006 | 4 | 4 |
| Middleware outside CORS | ACT3007 | 4 | 4 |
| Blocking work on a worker thread | ACT1005 | 5 | 5 |
| HTTP client built per request | ACT6001 | 4 | 4 |
| Upstream status not checked | ACT6003 | 3 | 3 |
| Secret with a fallback | ACT9002 | 3 | 3 |
| Remote call inside a transaction | ACT5004 | 1 | 1 |
| `todo!()` on a request path | ACT8003 | 1 | 1 |
| `panic = "abort"` in a server | ACT11004 | 1 | 1 |
| `web::Data` type never registered | none | 11 | 9 |
| Any origin allowed with credentials | none | 10 | 10 |
| GET route rejects HEAD | none | 9 | 9 |
| Some routes left without authentication | none | 4 | 4 |
| Nested Tokio runtime in a handler | none | 3 | 3 |
| `send_wildcard()` without `allow_any_origin()` | none | 1 | 1 |
| Middleware error skips CORS | none | 1 | 1 |
| Health server bound but never run | none | 1 | 1 |

We found no fix for ACT2009 (wrong path syntax), ACT2012 (path pattern panics), ACT5002
(pool created in a handler), ACT8002 (awaited `unwrap`) or ACT8004 (`panic!`).

None of the four ACT3006 fixes has the combination in the issue. All of them pass `*` from
the configuration to `allowed_origin`. Two fixes, one of the four for ACT3007 and the one
for middleware errors, were needed only before actix-cors 0.7.2, which also adds headers to
error responses.

### Ideas that needed evidence

The issue allows four more ideas only with evidence from real projects. The last 29 of the
129 searches were for `Cors::permissive()`, AXD2006 and AXD9001.

| Idea | Result |
| --- | --- |
| ACT3007, layer outside CORS | Four projects. In three of them the actix-cors version makes no difference |
| `Cors::permissive()` | Ten projects allowed any origin with credentials. Five fixed it as a security problem and one gave no reason. Four only removed the credentials, because they believed that the combination is invalid. Actix accepts it |
| AXD2006, missing health endpoint | None. Health checks did fail in other ways: a GET health route that rejects HEAD, a health server that never runs, a `web::Data` type that is not registered, and a route hidden by another |
| AXD9001, missing authentication | None that the rule would report. Four projects left some routes open, but they authenticate others, and AXD9001 is silent when it finds any authentication |

## Projects

[`design.json`](design.json) lists 95 projects whose code we read and that still use Actix
Web, each at a pinned commit. Design and tune the rules with the first 30, which are ordered
by how much they help. The rest are listed so that nobody measures on them. Do not measure
on any project in `patterns.json` either. Projects that we read only for a withheld fix are
in neither file. None of them is among the unseen projects.

### Unseen projects

[`holdout.json`](holdout.json) lists 36 projects that will measure the rules at the end.
Nobody may read their code while writing a rule. We chose them on 2027-01-01, before any
Actix rule was written, from repository metadata, READMEs and Cargo manifests. We did not
open a Rust file, and searched their sources only for the word `HttpServer`.

Every project needs:

- a public repository that is not archived or a fork, with a license that GitHub
  recognizes. If GitHub reports "Other", the license in the application's `Cargo.toml`
  counts;
- a package with a binary that has `actix-web` 4 as a normal dependency and `HttpServer` in
  its sources;
- a manifest that stable Cargo reads at the pinned commit. With several Actix workspaces,
  we took the one with the most lines of Rust.

A family of copies has at most one project. We took 20 projects for each set, then removed
four that are also in `design.json`, without replacing them.

- **`popular`, 17 projects.** The most starred projects with a push since 2026-01-01. We
  removed meilisearch, hyperswitch and martin.
- **`ai_assisted`, 19 projects.** The first 20 that qualified, newest commit first, in a
  commit search for `actix "noreply@anthropic.com"`, with at least 30 commits and under
  150 MB. We examined 117 repositories and removed bunyip.

## Behavior

[`behavior/`](behavior/) is a separate crate with 105 tests. They run small apps on
actix-web 4.25.2, actix-cors 0.7.5 and actix-multipart 0.8.12, all pinned.

```sh
cargo test --locked --manifest-path benchmarks/actix/behavior/Cargo.toml
```

**CI does not run this crate.** Run it after you change it or update a version.

| Tests | What they show |
| --- | --- |
| [ACT1005](behavior/tests/act1005_blocked_handler_stalls_its_worker.rs) | A blocked handler stalls the other requests of its worker. `web::block` does not |
| [ACT2003](behavior/tests/act2003_earlier_registration_takes_the_request.rs) | The first registration that matches answers, even with 404 or 405. A `web::resource` also hides a later `App::route` with the same path and another method |
| [ACT2009](behavior/tests/act2009_other_frameworks_path_syntax_is_literal.rs) | `/users/:id` matches only that text. `/files/*` on the app matches nothing. Inside `web::scope("/api")` it answers exactly `/api` |
| [ACT2012](behavior/tests/act2012_malformed_pattern_stops_the_server.rs) | A malformed pattern panics when the workers start, and the process exits with code 1 |
| [ACT3006](behavior/tests/act3006_wildcard_with_credentials_stops_the_server.rs) | Any origin, credentials and `send_wildcard` stop the server in every order. Any two of them start. `Cors::default().send_wildcard()` starts and allows no origin |
| [ACT3007](behavior/tests/act3007_middleware_outside_cors_answers_without_its_headers.rs) | An outer middleware that answers by itself sends no CORS headers and can reject the preflight. An outer logger changes nothing |
| [ACT3008](behavior/tests/act3008_body_limits_reject_larger_uploads.rs) | Each default limit accepts its last byte and rejects the next with 413. A second `JsonConfig` on the same app replaces the first |
| [ACT5002](behavior/tests/act5002_pool_per_request_opens_a_connection_per_request.rs) | A pool created in a handler opens a connection for every request |
| [ACT8003, ACT8004](behavior/tests/act8003_act8004_handler_panic_closes_the_connection.rs) | The client gets no response, not a 500. The worker keeps serving |
| [ACT11004](behavior/tests/act11004_abort_ends_the_process.rs) | With `panic = "abort"`, a panic in a handler ends the process |

### Where Actix differs from the issue

- **ACT2009:** the issue says that `/files/*` matches literally. Registered on the app,
  `/files/*` matches no path at all, not even `/files/*`; inside `web::scope("/api")` it
  answers exactly `/api`, because the router drops the text before a trailing `*`. As a
  scope prefix it takes every request.
- **ACT2012:** only paths passed to builders can panic at run time. A malformed path in a
  macro, such as `#[get("/u/{id")]`, does not compile.
- **ACT3006:** `allowed_origin("*")` also stops the server, and it is the case that projects
  fixed. An explicit origin after `allow_any_origin()` removes the conflict.
- **`#[scope]`:** the macro only joins paths. It creates no scope, so two modules with the
  same prefix hide nothing.

The issue left ACT3007 open because nobody had run it. The problem is real, but it depends
on who answers. `Cors` adds its headers to an error from a handler or from a middleware
inside it. The headers are lost when a middleware outside it answers, fails, or replaces
that error.

## Soundness

[`soundness/`](soundness/) checks that the route tree of `actix-doctor` agrees with real Actix
Web. It writes random functions that build an `App` with branches, loops, early returns,
imports, macros and helpers. Most of them also have one or two unusual shapes from
[`unusual.py`](soundness/unusual.py), which the analyzer may not be able to read. It compiles them once, sends 54 requests to each one under every
combination of its three settings, and compares the answers with the tree that the analyzer
builds from the same source. It takes under a minute, and needs the crates in Cargo's cache.

```sh
uv run benchmarks/actix/soundness/soundness.py --seed 1 --reduce 20
```

A program fails when a handler answers that the tree does not have, or when the tree leaves no
way for the answer that Actix gave. Where the tree has an unresolved entry, every answer is
allowed. The report groups the failures by the shapes in the program, and `--reduce` makes the
programs small first. Runs at the same time need a different `--directory` each, and a second
run in a directory that is in use stops with an error. `--without "cfg import"` skips a shape
whose failure is already known, and `--with` keeps only the programs that have one.

The comparison is the ignored test in
[`soundness.rs`](../../crates/actix-doctor/src/soundness.rs), because it reads the private route
tree. **CI does not run it.** The programs have no `Files`, handlers in closures
or custom regular expressions.

## Limits

- The search favors projects that explain the mistake in the commit message. The counts show
  that a mistake is real, not how common it is.
- We searched for `Cors::permissive()`, AXD2006 and AXD9001 only in commit messages,
  almost always with the word `actix`. Finding no fix does not show that nobody makes the
  mistake.
- The programs cover only the pinned versions. Older versions can behave differently, as
  actix-cors did before 0.7.2.
- A popular project can be missing if its main language is not one of the 22 we searched,
  or if GitHub cut short the file list of a very large repository.
- Two unseen projects, escrow and solid-pod-rs, have the same owner as a design project.

## Check the numbers

```sh
uv run benchmarks/actix/report.py
```

The command prints the table of patterns and the number of projects. It fails if an unseen
project is also in `design.json` or `patterns.json`.
