"""Select the CI jobs that a change can affect.

Pull requests run only those jobs. Other events run every job.
"""

import json
import os
import subprocess
from fnmatch import fnmatch

JOBS = [
    "fmt",
    "clippy",
    "feature-check",
    "msrv",
    "test",
    "test-windows",
    "package",
]
WINDOWS_CRATES = {"web-doctor", "axum-doctor", "web-doctor-core", "web-doctor-engine"}

# The first matching pattern wins. `*` also matches `/`.
# Root files that match no pattern run every job.
ROOT_FILES = [
    (".github/dependabot.yml", set()),
    (".github/labeler.yml", set()),
    (".github/workflows/audit.yml", set()),
    (".github/workflows/auto-label.yml", set()),
    (".github/workflows/release-plz.yml", set()),
    (".github/workflows/zizmor.yml", set()),
    (".gitignore", {"package"}),
    (".worktreeinclude", set()),
    ("LICENSE", set()),
    ("benchmarks/*", set()),
    ("clippy.toml", {"clippy"}),
    ("deny.toml", set()),
    ("docs/*.md", set()),
    ("lefthook.yml", set()),
    ("plans/*.md", set()),
    ("release-plz.toml", set()),
    ("rustfmt.toml", {"fmt"}),
]


def load_crates():
    metadata = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--no-deps", "--format-version", "1"]
        )
    )
    return {
        package["name"]: {
            "dependencies": {
                dependency["name"]
                for dependency in package["dependencies"]
                if dependency.get("path")
            },
            "has_features": bool(package["features"]),
        }
        for package in metadata["packages"]
    }


def with_dependents(names, crates):
    affected = set(names)
    while True:
        dependents = {
            name
            for name, crate in crates.items()
            if crate["dependencies"] & affected
        }
        if dependents <= affected:
            return affected
        affected |= dependents


def root_file_jobs(path):
    for pattern, jobs in ROOT_FILES:
        if fnmatch(path, pattern):
            return jobs
    if "/" not in path and path.endswith(".md"):
        return set()
    return None


def select(paths, crates):
    """Return the jobs to run and the crates to test."""
    jobs = set()
    changed = set()
    tested = set()

    for path in paths:
        if not path.startswith("crates/"):
            root_jobs = root_file_jobs(path)
            if root_jobs is None:
                return set(JOBS), set(crates)
            jobs |= root_jobs
            continue

        _, crate, file = path.split("/", 2)
        if crate not in crates:
            return set(JOBS), set(crates)

        if crate == "axum-doctor" and file == "fixtures/README.md":
            continue
        if crate == "axum-doctor" and fnmatch(file, "docs/*.md"):
            jobs.add("package")
            if file.startswith("docs/rules/") and not os.path.exists(path):
                tested.add(crate)
        elif file == "LICENSE":
            jobs.add("package")
        elif file == "README.md":
            jobs.add("package")
            if crate not in {"web-doctor", "web-doctor-core"}:
                jobs.add("clippy")
                tested.add(crate)
        elif file.startswith("fixtures/"):
            tested.add(crate)
        elif file.startswith("tests/"):
            jobs |= {"fmt", "clippy"}
            tested.add(crate)
            if crate == "web-doctor-core":
                jobs.add("feature-check")
        else:
            jobs |= {"fmt", "clippy", "msrv", "package"}
            changed.add(crate)

    affected = with_dependents(changed, crates)
    if any(crates[name]["has_features"] for name in affected):
        jobs.add("feature-check")

    tested |= affected
    if tested:
        jobs.add("test")
    if tested & WINDOWS_CRATES:
        jobs.add("test-windows")
    return jobs, tested


def changed_paths(base, head):
    output = subprocess.check_output(
        ["git", "diff", "--no-renames", "--name-only", "-z", f"{base}...{head}"],
        text=True,
    )
    return [path for path in output.split("\0") if path]


def main():
    crates = load_crates()
    if os.environ["GITHUB_EVENT_NAME"] == "pull_request":
        paths = changed_paths(os.environ["BASE"], os.environ["HEAD"])
        jobs, tested = select(paths, crates)
    else:
        jobs, tested = set(JOBS), set(crates)

    outputs = [
        f"skip={json.dumps([job for job in JOBS if job not in jobs])}",
        f"test={json.dumps([name for name in crates if name in tested])}",
        "windows="
        + " ".join(f"-p {name}" for name in crates if name in tested & WINDOWS_CRATES),
    ]
    print("\n".join(outputs))
    with open(os.environ["GITHUB_OUTPUT"], "a") as file:
        file.write("\n".join(outputs) + "\n")


if __name__ == "__main__":
    main()
