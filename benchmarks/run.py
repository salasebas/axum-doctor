import json
import os
import platform
import re
import subprocess
import tempfile
from collections import Counter
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from pathlib import Path
from statistics import median
from time import perf_counter_ns

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
RUNS = 5
ENV = {
    key: value
    for key, value in os.environ.items()
    if not key.startswith(("WEB_DOCTOR_", "AXUM_DOCTOR_"))
    and key not in {"GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"}
} | {"GIT_TERMINAL_PROMPT": "0"}


@dataclass(frozen=True)
class Project:
    name: str
    url: str
    sha: str
    manifest: str
    profile: str
    license: str

    def __post_init__(self) -> None:
        if not all(isinstance(value, str) and value.strip() for value in asdict(self).values()):
            raise ValueError("Project fields must be nonempty strings")
        if not re.fullmatch(r"[A-Za-z0-9][\w.-]*", self.name):
            raise ValueError(f"Invalid project name {self.name!r}")
        if not re.fullmatch(r"[0-9a-f]{40}", self.sha):
            raise ValueError(f"{self.name} needs a full commit SHA")


def run(*command: str | Path) -> bytes:
    return subprocess.check_output(command, cwd=ROOT, env=ENV, stdin=subprocess.DEVNULL)


def build_doctor() -> Path:
    binary = "cargo-web-doctor"
    messages = run(
        "cargo",
        "build",
        "--release",
        "--locked",
        "--bin",
        binary,
        "--message-format=json-render-diagnostics",
    )
    for line in messages.splitlines():
        artifact = json.loads(line)
        if artifact.get("executable") and artifact["target"]["name"] == binary:
            return Path(artifact["executable"])
    raise ValueError(f"Cargo did not produce {binary}")


def fetch(project: Project, repo: Path) -> Path:
    if repo.is_relative_to(ROOT):
        raise ValueError("Set TMPDIR outside the Web Doctor checkout")
    git = ["git", "-C", repo]
    run(*git, "init", "--quiet")
    run(*git, "fetch", "--quiet", "--no-tags", "--depth=1", "--", project.url, project.sha)
    run(*git, "checkout", "--quiet", "--detach", project.sha)
    manifest = (repo / project.manifest).resolve()
    if not manifest.is_relative_to(repo) or manifest.name != "Cargo.toml":
        raise ValueError(f"Expected a Cargo.toml inside {project.name}")
    run("cargo", "metadata", "--locked", "--format-version=1", "--manifest-path", manifest)
    return manifest


def benchmark(project: Project, doctor: Path, reports: Path) -> dict[str, object]:
    reports.mkdir()
    with tempfile.TemporaryDirectory(prefix="web-doctor-") as tmp:
        manifest = fetch(project, Path(tmp).resolve())
        command = [
            doctor,
            "check",
            "--manifest-path",
            manifest,
            "--profile",
            project.profile,
            "--config",
            HERE / "paths.toml",
            "--fail-on",
            "off",
            "--locked",
            "--offline",
        ]
        warmup = run(*command, "--format", "human", "--verbose")
        files = re.search(rb"^  source files scanned: (\d+)$", warmup, re.MULTILINE)
        if not files or not int(files[1]):
            raise ValueError(f"{project.name} reported no scanned source files")

        timings = []
        diagnostics = []
        for number in range(1, RUNS + 1):
            report = reports / f"run-{number}.json"
            start = perf_counter_ns()
            run(*command, "--format", "json", "--output", report)
            timings.append((perf_counter_ns() - start) / 1_000_000)
            current = json.loads(report.read_bytes())["diagnostics"]
            if not isinstance(current, list):
                raise TypeError(f"Invalid diagnostics in {report}")
            if number == 1:
                diagnostics = current
            elif current != diagnostics:
                raise ValueError(f"Diagnostics in {report} differ from run 1")

    print(
        f"{project.name}: {len(diagnostics)} diagnostics, median {median(timings):.1f} ms "
        f"({min(timings):.1f} to {max(timings):.1f} ms)"
    )
    return {
        **asdict(project),
        "source_files": int(files[1]),
        "timings_ms": timings,
        "median_ms": median(timings),
        "diagnostics": len(diagnostics),
        "by_rule": Counter(d["id"] for d in diagnostics),
        "by_severity": Counter(d["severity"] for d in diagnostics),
    }


def main() -> None:
    started_at = datetime.now(UTC)
    start = perf_counter_ns()
    records = json.loads((HERE / "projects.json").read_bytes())
    projects = [Project(**record) for record in records]
    if (
        len(projects) != 5
        or len({p.name for p in projects}) != 5
        or len({p.url for p in projects}) != 5
    ):
        raise ValueError("Expected five distinct projects in projects.json")

    doctor = build_doctor()
    scratch = ROOT / ".tmp"
    scratch.mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="benchmark-", dir=scratch))
    print(f"Results in {output}", flush=True)
    summary: dict[str, object] = {
        "started_at": started_at.isoformat(),
        "tool_commit": run("git", "rev-parse", "HEAD").decode().strip(),
        "dirty": bool(run("git", "status", "--porcelain")),
        "platform": platform.platform(),
        "cargo": run("cargo", "--version").decode().strip(),
    }
    results = []
    for project in projects:
        print(f"Scanning {project.name} at {project.sha}", flush=True)
        results.append(benchmark(project, doctor, output / project.name))
    summary["projects"] = results
    summary["elapsed_ms"] = (perf_counter_ns() - start) / 1_000_000
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(
            f"Benchmark failed: {Path(error.cmd[0]).name} exited with {error.returncode}"
        ) from error
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise SystemExit(f"Benchmark failed: {error}") from error
