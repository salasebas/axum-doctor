# /// script
# requires-python = ">=3.14"
# ///
import json
from collections import defaultdict
from pathlib import Path

TITLES = {
    "empty-scope-hides-later-routes": "An empty scope hides later routes",
    "literal-route-after-parameter": "A literal route after a parameter, same method",
    "scope-registered-twice": "The same scope registered twice",
    "nested-prefix-after-parent-scope": "A nested prefix after its parent scope",
    "literal-resource-after-parameter": "A literal `web::resource` after a parameter",
    "resource-registered-twice": "The same resource registered twice",
    "catch-all-before-specific-scope": "A catch-all before a specific scope",
    "body-limit-left-at-default": "Body limit left at the default",
    "intended-body-limit-not-applied": "Intended body limit not applied",
    "multipart-field-limit-above-memory-limit": "Multipart field limit above the memory limit",
    "wildcard-passed-to-allowed-origin": "`*` passed to `Cors::allowed_origin`",
    "middleware-outside-cors": "Middleware outside CORS",
    "blocking-work-on-worker": "Blocking work on a worker thread",
    "http-client-built-per-request": "HTTP client built per request",
    "upstream-status-not-checked": "Upstream status not checked",
    "secret-with-fallback": "Secret with a fallback",
    "remote-call-inside-transaction": "Remote call inside a transaction",
    "todo-on-request-path": "`todo!()` on a request path",
    "panic-abort-in-server": '`panic = "abort"` in a server',
    "app-data-type-not-registered": "`web::Data` type never registered",
    "any-origin-with-credentials": "Any origin allowed with credentials",
    "get-route-rejects-head": "GET route rejects HEAD",
    "route-without-authentication": "Some routes left without authentication",
    "nested-runtime-in-handler": "Nested Tokio runtime in a handler",
    "send-wildcard-without-any-origin": "`send_wildcard()` without `allow_any_origin()`",
    "middleware-error-skips-cors": "Middleware error skips CORS",
    "health-server-never-run": "Health server bound but never run",
}

folder = Path(__file__).parent
patterns = json.loads((folder / "patterns.json").read_bytes())
design = json.loads((folder / "design.json").read_bytes())
holdout = json.loads((folder / "holdout.json").read_bytes())


def repository(row):
    return row["url"].lower().removesuffix(".git")


rules = {}
commits = defaultdict(int)
projects = defaultdict(set)
rule_projects = defaultdict(set)
withheld = {}
for row in patterns:
    pattern = row["pattern"]
    rules[pattern] = row["rule"]
    if "count" in row:
        withheld[pattern] = (row["count"], row["projects"])
    else:
        commits[pattern] += 1
        projects[pattern].add(repository(row))
        rule_projects[row["rule"]].add(repository(row))

if rules.keys() != TITLES.keys():
    raise SystemExit(f"patterns without a title, or the reverse: {rules.keys() ^ TITLES.keys()}")

print("| Pattern | Rule | Commits | Projects |\n| --- | --- | ---: | ---: |")
for pattern, title in TITLES.items():
    count, size = withheld.get(pattern) or (commits[pattern], len(projects[pattern]))
    print(f"| {title} | {rules[pattern]} | {count} | {size} |")

named = set().union(*projects.values())
print(f"\nNamed: {sum(commits.values())} commits in {len(named)} projects")
print(f"Withheld: {sum(count for count, _ in withheld.values())} commits")
ranking = {rule: len(names) for rule, names in rule_projects.items() if rule != "none"}
ranking |= {rules[pattern]: size for pattern, (_, size) in withheld.items() if rules[pattern] != "none"}
print("Projects per rule:", ", ".join(f"{rule} {size}" for rule, size in sorted(ranking.items(), key=lambda item: -item[1])))
print(f"Design: {len(design)} projects")
print("Unseen:", ", ".join(f"{name} {len(rows)}" for name, rows in holdout.items()))
unseen = {repository(row) for rows in holdout.values() for row in rows}
seen = named | {repository(row) for row in design}
if unseen & seen:
    raise SystemExit(f"unseen projects that were used for design: {sorted(unseen & seen)}")
