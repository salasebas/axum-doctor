# /// script
# requires-python = ">=3.14"
# ///
import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import tempfile
from collections import Counter
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from hashlib import sha256
from math import isfinite
from pathlib import Path
from statistics import median
from time import perf_counter_ns
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
VERSION = 1
WARMUPS = 2
SAMPLES = 7
FLOORS = {"analysis": 0.15, "cli": 0.35}
CHECK = [
    "check",
    "--fail-on",
    "off",
    "--locked",
    "--offline",
    "--benchmark",
    "--format",
    "json",
]
BUILD = ["--release", "--locked"]
METHOD = {
    "analysis_start": "source-index",
    "order": "round-robin",
    "build": BUILD,
    "check": CHECK,
    "warmups": WARMUPS,
    "samples": SAMPLES,
}
ENV = {
    key: value
    for key, value in os.environ.items()
    if not key.startswith(("WEB_DOCTOR_", "AXUM_DOCTOR_"))
    and key not in {"GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "CARGO"}
} | {"GIT_TERMINAL_PROMPT": "0"}
CARGO_ENV = ENV | {"CARGO_HOME": str(ROOT / ".tmp" / "cargo-home")}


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


def run(*command: str | Path, env: dict[str, str] = ENV) -> bytes:
    return subprocess.check_output(command, cwd=ROOT, env=env, stdin=subprocess.DEVNULL)


def build_doctor() -> Path:
    binary = "cargo-web-doctor"
    messages = run(
        "cargo",
        "build",
        *BUILD,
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
    repo.mkdir()
    git = ["git", "-C", repo]
    run(*git, "init", "--quiet")
    run(*git, "fetch", "--quiet", "--no-tags", "--depth=1", "--", project.url, project.sha)
    run(*git, "checkout", "--quiet", "--detach", project.sha)
    manifest = (repo / project.manifest).resolve()
    if not manifest.is_relative_to(repo) or manifest.name != "Cargo.toml":
        raise ValueError(f"Expected a Cargo.toml inside {project.name}")
    run(
        "cargo",
        "metadata",
        "--locked",
        "--format-version=1",
        "--manifest-path",
        manifest,
        env=CARGO_ENV,
    )
    return manifest


def digest(value: object) -> str:
    return sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def stats(values: list[float]) -> dict[str, float]:
    center = median(values)
    return {"median_ms": center, "mad_ms": median(abs(value - center) for value in values)}


def scan(command: list[str | Path], report: Path) -> tuple[float, float, dict[str, Any]]:
    start = perf_counter_ns()
    output = run(*command, "--output", report, env=CARGO_ENV)
    elapsed_ms = (perf_counter_ns() - start) / 1_000_000

    measurement = json.loads(output)
    analysis_ns = measurement["analysis_ns"]
    if type(analysis_ns) is not int or not 0 < analysis_ns <= elapsed_ms * 1_000_000:
        raise ValueError(f"Invalid analysis time for {report}")
    files = measurement["files"]
    if (
        not isinstance(files, list)
        or not files
        or any(
            not isinstance(file, dict)
            or not all(file.get(k) for k in ("package", "path", "real_path", "content_hash"))
            for file in files
        )
    ):
        raise ValueError(f"Invalid or empty scan file list for {report}")
    diagnostics = json.loads(report.read_bytes())["diagnostics"]
    if not isinstance(diagnostics, list):
        raise TypeError(f"Invalid diagnostics in {report}")
    files.sort(key=lambda file: (file["package"], file["path"]))
    report.with_suffix(".files.json").write_text(json.dumps(files, indent=2) + "\n")
    return (
        elapsed_ms,
        analysis_ns / 1_000_000,
        {
            "source_files": len({(file["package"], file["real_path"]) for file in files}),
            "files_sha256": digest(files),
            "diagnostics": len(diagnostics),
            "diagnostics_sha256": digest(diagnostics),
            "by_rule": Counter(d["id"] for d in diagnostics),
            "by_severity": Counter(d["severity"] for d in diagnostics),
        },
    )


def measure(projects: dict[Project, Path], doctor: Path, output: Path) -> list[dict[str, Any]]:
    commands = {}
    for project, manifest in projects.items():
        (output / project.name).mkdir()
        commands[project] = [
            doctor,
            *CHECK,
            "--manifest-path",
            manifest,
            "--profile",
            project.profile,
            "--config",
            HERE / "paths.toml",
        ]

    samples: dict[Project, dict[str, list[float]]] = {
        p: {"cli": [], "analysis": []} for p in projects
    }
    references = {}
    for label, count in (("warmup", WARMUPS), ("run", SAMPLES)):
        for number in range(1, count + 1):
            print(f"{label} {number}/{count}", flush=True)
            for project, command in commands.items():
                report = output / project.name / f"{label}-{number}.json"
                wall, analysis, work = scan(command, report)
                if work != references.setdefault(project, work):
                    raise ValueError(f"{report}: files or diagnostics differ from warmup 1")
                samples[project]["cli"].append(wall)
                samples[project]["analysis"].append(analysis)

    results = []
    for project, metrics in samples.items():
        result = {"work": asdict(project) | references[project]}
        for metric, times in metrics.items():
            measured = times[WARMUPS:]
            data = stats(measured)
            result[metric] = {"warmups_ms": times[:WARMUPS], "timings_ms": measured, **data}
            print(
                f"{project.name} {metric}: {data['median_ms']:.2f} ms (MAD {data['mad_ms']:.2f} ms)"
            )
        results.append(result)
    return results


def cpu_model() -> str:
    if platform.system() == "Darwin":
        return run("sysctl", "-n", "machdep.cpu.brand_string").decode().strip()
    cpuinfo = Path("/proc/cpuinfo")
    models = (
        re.search(r"^model name\s*: (.+)$", cpuinfo.read_text(), re.MULTILINE)
        if cpuinfo.exists()
        else None
    )
    return models[1] if models else platform.processor()


def environment() -> dict[str, Any]:
    return {
        "platform": platform.platform(),
        "python": platform.python_version(),
        "cpu": cpu_model(),
        "cpus": os.cpu_count(),
        "memory_bytes": os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
        if "SC_PHYS_PAGES" in getattr(os, "sysconf_names", {})
        else None,
        "cargo": run("cargo", "-vV").decode().strip(),
        "rustc": run("rustc", "-vV").decode().strip(),
        "build_env": {
            key: value
            for key, value in ENV.items()
            if "RUSTFLAGS" in key or key.startswith("CARGO_PROFILE_RELEASE")
        },
    }


def validate(summary: dict[str, Any]) -> None:
    if summary["version"] != VERSION or summary["method"] != METHOD:
        raise ValueError("Unsupported summary version or measurement method")
    projects = summary["projects"]
    if len(projects) != 5 or len({p["work"]["name"] for p in projects}) != 5:
        raise ValueError("Expected five distinct projects")
    for row in projects:
        work = row["work"]
        name = work["name"]
        if work["source_files"] <= 0 or not all(
            re.fullmatch("[0-9a-f]{64}", work[key])
            for key in ("files_sha256", "diagnostics_sha256")
        ):
            raise ValueError(f"Invalid work identity for {name}")
        for key, count in (("warmups_ms", WARMUPS), ("timings_ms", SAMPLES)):
            analysis, cli = row["analysis"][key], row["cli"][key]
            if (
                len(analysis) != count
                or len(cli) != count
                or not all(0 < a <= c and isfinite(c) for a, c in zip(analysis, cli, strict=True))
            ):
                raise ValueError(f"Invalid {key} for {name}")
        for metric in FLOORS:
            data = row[metric]
            if any(data[k] != v for k, v in stats(data["timings_ms"]).items()):
                raise ValueError(f"Inconsistent {metric} statistics for {name}")


def spread(values: list[float]) -> float:
    drift = abs(median(values[:3]) - median(values[-3:]))
    return max(stats(values)["mad_ms"], drift)


def judge(base: list[float], new: list[float], floor: float) -> tuple[str, float]:
    old, current = median(base), median(new)
    threshold = max(floor * max(old, current), 3 * spread(base), 3 * spread(new))
    if abs(current - old) <= threshold:
        return "noise", threshold
    return ("improvement" if current < old else "regression"), threshold


def compare(base: dict[str, Any], new: dict[str, Any]) -> list[str]:
    validate(base)
    validate(new)
    for key in ("environment", "config_sha256"):
        if base[key] != new[key]:
            raise ValueError(f"Incompatible {key}")
    lines = []
    for before, after in zip(base["projects"], new["projects"], strict=True):
        name = before["work"]["name"]
        if before["work"] != after["work"]:
            raise ValueError(f"{name}: project, files or diagnostics differ")
        for metric, floor in FLOORS.items():
            a, b = before[metric], after[metric]
            verdict, threshold = judge(a["timings_ms"], b["timings_ms"], floor)
            old, current = a["median_ms"], b["median_ms"]
            lines.append(
                f"{name} {metric}: {old:.2f} to {current:.2f} ms ({current / old - 1:+.1%}) {verdict} (threshold {threshold:.2f} ms)"
            )
    return lines


def run_benchmarks() -> None:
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

    binary = build_doctor()
    scratch = ROOT / ".tmp"
    scratch.mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="benchmark-", dir=scratch))
    doctor = output / binary.name
    shutil.copy2(binary, doctor)
    print(f"Results in {output}", flush=True)
    summary: dict[str, Any] = {
        "version": VERSION,
        "started_at": started_at.isoformat(),
        "tool_commit": run("git", "rev-parse", "HEAD").decode().strip(),
        "dirty": bool(run("git", "status", "--porcelain")),
        "binary_sha256": sha256(doctor.read_bytes()).hexdigest(),
        "method": METHOD,
        "config_sha256": sha256((HERE / "paths.toml").read_bytes()).hexdigest(),
        "environment": environment(),
    }
    with tempfile.TemporaryDirectory(prefix="web-doctor-") as tmp:
        manifests = {}
        for project in projects:
            print(f"Preparing {project.name} at {project.sha}", flush=True)
            manifests[project] = fetch(project, Path(tmp).resolve() / project.name)
        summary["load_before"] = os.getloadavg() if hasattr(os, "getloadavg") else None
        summary["projects"] = measure(manifests, doctor, output)
        summary["load_after"] = os.getloadavg() if hasattr(os, "getloadavg") else None
    summary["elapsed_ms"] = (perf_counter_ns() - start) / 1_000_000
    validate(summary)
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser()
    comparison = parser.add_subparsers(dest="command").add_parser("compare")
    comparison.add_argument("base", type=Path)
    comparison.add_argument("new", type=Path)
    args = parser.parse_args()
    if args.command is None:
        run_benchmarks()
        return
    summaries = [json.loads(path.read_bytes()) for path in (args.base, args.new)]
    print(*compare(*summaries), sep="\n")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(
            f"Benchmark failed: {Path(error.cmd[0]).name} exited with {error.returncode}"
        ) from error
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise SystemExit(f"Benchmark failed: {error}") from error
