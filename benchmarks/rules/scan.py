# /// script
# requires-python = ">=3.14"
# ///
"""Scan every project in holdout.json with all rules on.

Usage: scan.py <cargo-web-doctor> <work dir>

Clones go to <work dir>/repos and findings to <work dir>/findings.json. The terminal
shows only counts, because some findings may describe security problems.
"""

import json
import os
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
binary, work = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
CONFIG = work / "config.toml"
ENV = {
    key: value
    for key, value in os.environ.items()
    if not key.startswith(("WEB_DOCTOR_", "AXUM_DOCTOR_", "GIT_")) and key != "CARGO"
} | {"CARGO_HOME": str(work / "cargo-home"), "RUSTUP_TOOLCHAIN": "stable", "GIT_TERMINAL_PROMPT": "0"}


def run(*command: str | Path, cwd: Path = work) -> str:
    done = subprocess.run(command, cwd=cwd, env=ENV, capture_output=True, text=True)
    if done.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}: {done.stderr[-600:]}")
    return done.stdout


def scan(project: dict) -> list[dict]:
    repo = work / "repos" / project["name"]
    if not repo.exists():
        run("git", "clone", "--quiet", "--no-checkout", project["url"], repo)
        run("git", "checkout", "--quiet", "--detach", project["sha"], cwd=repo)
    if run("git", "rev-parse", "HEAD", cwd=repo).strip() != project["sha"]:
        raise RuntimeError(f"{repo} is not at {project['sha']}")
    command = [binary, "check", "--profile", "prod", "--fail-on", "off", "--format", "json"]
    command += ["--config", CONFIG, "--manifest-path", repo / project["manifest"]]
    return [
        {
            "app": project["name"],
            "rule": item["id"],
            "file": (item["span"] or {}).get("file"),
            "line": (item["span"] or {}).get("line"),
            "message": item["message"],
            "evidence": [entry["value"] for entry in item["evidence"]],
        }
        for item in json.loads(run(*command, cwd=repo))["diagnostics"]
    ]


def main() -> None:
    (work / "repos").mkdir(parents=True, exist_ok=True)
    rules = [rule["id"] for rule in json.loads(run(binary, "rules", "--format", "json"))]
    enabled = "".join(f"\n[rules.{rule}]\nenabled = true\n" for rule in rules)
    CONFIG.write_text((HERE.parent / "paths.toml").read_text() + enabled)
    sources = json.loads((HERE / "holdout.json").read_bytes())
    with ThreadPoolExecutor(8) as pool:
        scans = list(pool.map(scan, sources["ai_assisted"] + sources["popular"]))
    findings = [row for rows in scans for row in rows]
    (work / "findings.json").write_text(json.dumps(findings, indent=1))
    published = json.loads((HERE / "labels.json").read_bytes())["reported"]
    found = Counter(row["rule"] for row in findings)
    for rule in sorted(found.keys() | published.keys(), key=lambda rule: int(rule[3:])):
        print(f"{rule}: {found[rule]} found, {published.get(rule, 0)} published")
    print(f"{len(findings)} findings in {len(scans)} projects")


main()
