# /// script
# requires-python = ">=3.14"
# ///
"""Scan sampled commits of every source and list each finding once.

Usage: scan.py <cargo-web-doctor> <work dir> [project ...]

Clones go to <work dir>/repos. Agent session histories, written by watch.py, are
read from <work dir>/hist. Each project gets <work dir>/out/<project>.json.
"""

import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
from concurrent.futures import ThreadPoolExecutor
from io import BytesIO
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
SAMPLES = 100
AXUM = r"^ *axum *(=|\.)|dependencies\.axum\]"
SOURCE = re.compile(r"(\.rs|(^|/)Cargo\.(toml|lock))$")

binary, work = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
ENV = {
    key: value
    for key, value in os.environ.items()
    if not key.startswith(("WEB_DOCTOR_", "AXUM_DOCTOR_", "GIT_")) and key != "CARGO"
} | {"CARGO_HOME": str(work / "cargo-home"), "RUSTUP_TOOLCHAIN": "stable", "GIT_TERMINAL_PROMPT": "0"}


def git(repo: Path, *args: str, ok: tuple[int, ...] = (0,)) -> bytes:
    done = subprocess.run(["git", "-C", repo, *args], env=ENV, capture_output=True)
    if done.returncode not in ok:
        raise RuntimeError(f"{repo.name}: git {args[0]}: {done.stderr.decode()}")
    return done.stdout


def with_axum(repo: Path, commits: list[str]) -> dict[str, list[str]]:
    """Map each commit that names Axum in a manifest to those manifests."""
    found: dict[str, list[str]] = {}
    for start in range(0, len(commits), 200):
        batch = commits[start : start + 200]
        for line in git(repo, "grep", "-lE", AXUM, *batch, "--", "*Cargo.toml", ok=(0, 1)).decode().splitlines():
            sha, _, path = line.partition(":")
            found.setdefault(sha, []).append(path)
    return found


def sample(repo: Path, sha: str) -> list[str]:
    log = ["log", "--no-merges", "--full-history", "--topo-order", "--reverse", "--format=%H"]
    commits = git(repo, *log, sha, "--", "*.rs", "*Cargo.toml").decode().split()
    axum = with_axum(repo, commits)
    commits = [commit for commit in commits if commit in axum]
    if len(commits) <= SAMPLES:
        return commits
    step = (len(commits) - 1) / (SAMPLES - 1)
    return [commits[round(i * step)] for i in range(SAMPLES)]


def scan(repo: Path, sha: str, pinned: str) -> dict:
    paths = git(repo, "ls-tree", "-r", "-z", "--name-only", sha).decode().split("\0")
    paths = [path for path in paths if SOURCE.search(path)]
    manifest = pinned
    if pinned not in paths:
        axum = with_axum(repo, [sha]).get(sha)
        if not axum:
            return {"commit": sha, "manifest": pinned, "failed": "no manifest"}
        manifest = min(axum, key=lambda p: (len(PurePosixPath(p).parts), p))
    with tempfile.TemporaryDirectory(dir=work / "tmp") as temp:
        with tarfile.open(fileobj=BytesIO(git(repo, "archive", sha, "--", *paths))) as archive:
            archive.extractall(temp, filter="data")
        command = [binary, "check", "--profile", "prod", "--fail-on", "off", "--format", "json"]
        command += ["--config", HERE.parent / "paths.toml", "--manifest-path", Path(temp, manifest)]
        try:
            done = subprocess.run(command, cwd=temp, env=ENV, capture_output=True, timeout=300)
            report = json.loads(done.stdout)
        except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
            reason = done.stderr.decode() if isinstance(error, json.JSONDecodeError) else str(error)
            return {"commit": sha, "manifest": manifest, "failed": reason.replace(temp, "")[-600:]}
    return {"commit": sha, "manifest": manifest, "diagnostics": report["diagnostics"]}


def merge(name: str, kind: str, scans: list[dict]) -> dict:
    findings: dict[str, dict] = {}
    for index, result in enumerate(scans):
        for item in result.get("diagnostics", []):
            row = findings.setdefault(
                item["fingerprint"],
                {
                    "set": kind,
                    "app": name,
                    "rule": item["id"],
                    "severity": item["severity"],
                    "manifest": result["manifest"],
                    "commit": result["commit"],
                    "file": (item["span"] or {}).get("file"),
                    "line": (item["span"] or {}).get("line"),
                    "message": item["message"],
                    "evidence": [entry["value"] for entry in item["evidence"]],
                    "fingerprint": item["fingerprint"],
                    "seen": [],
                },
            )
            if index not in row["seen"]:
                row["seen"].append(index)
    for row in findings.values():
        last = row.pop("seen")
        row |= {"snapshots": len(last), "in_last": last[-1] == len(scans) - 1}
    return {
        "app": name,
        "set": kind,
        "scanned": sum("diagnostics" in result for result in scans),
        "failed": [result for result in scans if "failed" in result],
        "findings": list(findings.values()),
    }


def main() -> None:
    sources = json.loads((HERE / "sources.json").read_bytes())
    for folder in ("repos", "tmp", "out"):
        (work / folder).mkdir(parents=True, exist_ok=True)
    projects = []
    for kind in ("history", "agent_history"):
        for item in sources[kind]:
            projects.append((kind, item["name"], work / "repos" / item["name"], item["url"], item["sha"], item["manifest"]))
    for repo in sorted((work / "hist").glob("*.git")):
        projects.append(("agent_sessions", repo.stem, repo, None, "HEAD", "Cargo.toml"))
    wanted = set(sys.argv[3:])
    with ThreadPoolExecutor(8) as pool:
        for kind, name, repo, url, sha, manifest in projects:
            if wanted and name not in wanted:
                continue
            if url and not repo.exists():
                subprocess.run(["git", "clone", "--quiet", "--no-checkout", url, repo], env=ENV, check=True)
            log = ["rev-list", "--reverse", "HEAD"]
            commits = sample(repo, sha) if url else git(repo, *log).decode().split()
            result = merge(name, kind, list(pool.map(lambda c: scan(repo, c, manifest), commits)))
            (work / "out" / f"{name}.json").write_text(json.dumps(result, indent=1))
            counts = {key: len(result[key]) for key in ("failed", "findings")}
            print(name, result["scanned"], counts, flush=True)


main()
