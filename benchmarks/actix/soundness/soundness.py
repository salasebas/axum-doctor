# /// script
# requires-python = ">=3.14"
# ///
"""Compares the Actix route analyzer with the answers of generated apps."""

import argparse
import fcntl
import json
import os
import re
import shutil
import subprocess
import sys
from bisect import bisect_right
from collections import defaultdict
from itertools import islice
from pathlib import Path
from random import Random
from typing import TextIO

from programs import HANDLERS, Program, program

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[2]
KINDS = ["another route is certain", "a route is missing", "the app is missing"]
ERROR = re.compile(r"^src/cases\.rs:(\d+):\d+: error", re.MULTILINE)


def lock(directory: Path) -> TextIO:
    """Keeps other runs out of the directory until the returned file closes."""
    directory.mkdir(parents=True, exist_ok=True)
    file = (directory / "lock").open("w")
    try:
        fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        sys.exit(f"Another run uses {directory}. Wait for it, or pass a different --directory.")
    return file


def write_cases(project: Path, programs: list[Program]) -> list[int]:
    """Writes one module for each program and returns the line where each one starts."""
    lines, text = [], "#![allow(warnings)]\n"
    for index, case in enumerate(programs):
        lines.append(text.count("\n") + 1)
        text += f"pub mod case_{index} {{\n{case.source()}}}\n"
    calls = "".join(f"$recorder.record(\"case_{i}\", case_{i}::app);\n" for i in range(len(programs)))
    text += f"macro_rules! record_each {{ ($recorder:ident) => {{\n{calls}}} }}\n"
    text += "pub fn record_all(recorder: &mut crate::Recorder) { record_each!(recorder); }\n"
    (project / "src/cases.rs").write_text(text)
    return lines


def compile_cases(project: Path, programs: list[Program], *, drop_invalid: bool) -> list[Program]:
    environment = {**os.environ, "CARGO_TARGET_DIR": str(project.parent / "build")}
    command = ["cargo", "build", "--locked", "--quiet", "--message-format=short"]
    while True:
        lines = write_cases(project, programs)
        build = subprocess.run(command, cwd=project, env=environment, capture_output=True, text=True)
        if build.returncode == 0:
            return programs
        invalid = {bisect_right(lines, int(line)) - 1 for line in ERROR.findall(build.stderr)}
        if not drop_invalid or not invalid:
            sys.exit(build.stderr)
        programs = [case for index, case in enumerate(programs) if index not in invalid]


def compare(project: Path, programs: list[Program], *, drop_invalid: bool = False) -> tuple[list[Program], dict]:
    """Runs the programs, then the analyzer over their source."""
    programs = compile_cases(project, programs, drop_invalid=drop_invalid)
    binary = project.parent / "build/debug/actix-soundness"
    answers = subprocess.run([binary], stdout=subprocess.PIPE, check=True).stdout
    (project / "answers.json").write_bytes(answers)
    result = project / "result.json"
    result.unlink(missing_ok=True)
    check = subprocess.run(
        ["cargo", "test", "--locked", "--quiet", "--package", "actix-doctor", "--lib", "soundness", "--", "--ignored"],
        cwd=REPOSITORY, env={**os.environ, "ACTIX_SOUNDNESS": str(project)}, capture_output=True, text=True)
    if not result.exists():
        sys.exit(check.stdout + check.stderr)
    return programs, json.loads(result.read_text())


def smaller_programs(case: Program, random: Random) -> list[Program]:
    """Every program with one part less, and a few with many parts less to get there sooner."""
    found = list(case.smaller())
    for _ in range(8 if len(found) > 4 else 0):
        smaller = case
        for _ in range(len(found) // 2):
            smaller = random.choice(list(smaller.smaller()) or [smaller])
        found.append(smaller)
    return found


def reduce(project: Path, pending: list[tuple[Program, dict]], random: Random) -> list[tuple[Program, dict]]:
    """Removes parts while the same kind of failure stays."""
    done = []
    while pending:
        owners, candidates = [], []
        for owner, (case, _) in enumerate(pending):
            distinct = {smaller.source(): smaller for smaller in smaller_programs(case, random)}
            distinct.pop(case.source(), None)
            owners += [owner] * len(distinct)
            candidates += distinct.values()
        owner_of = {id(case): owner for case, owner in zip(candidates, owners)}
        programs, result = compare(project, candidates, drop_invalid=True) if candidates else ([], {"failures": []})
        best: dict[int, tuple[Program, dict]] = {}
        for failure in result["failures"]:
            case = programs[failure["case"]]
            owner = owner_of[id(case)]
            is_same = failure["kind"] == pending[owner][1]["kind"]
            if is_same and (owner not in best or len(case.source()) < len(best[owner][0].source())):
                best[owner] = (case, failure)
        print(f"reducing: {len(pending)} programs, {len(candidates)} smaller ones", file=sys.stderr)
        done += [failure for owner, failure in enumerate(pending) if owner not in best]
        pending = list(best.values())
    return done


def report(failures: list[tuple[Program, dict]]) -> None:
    groups = defaultdict(list)
    for case, failure in failures:
        groups[failure["kind"], ", ".join(sorted(case.shapes())) or "plain calls"].append((case, failure))
    for (kind, shapes), members in sorted(groups.items(), key=lambda group: -len(group[1])):
        case, failure = min(members, key=lambda member: len(member[0].source()))
        print(f"\n## {kind}: {shapes} ({len(members)} programs)\n")
        print(failure["detail"])
        source = case.source().split("\n", 3)[3]
        formatted = subprocess.run(
            ["rustfmt", "--edition", "2021"], input=source, capture_output=True, text=True)
        print(f"```rust\n{(formatted.stdout or source).strip()}\n```")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, default=154)
    parser.add_argument("--cases", type=int, default=400)
    parser.add_argument("--reduce", type=int, default=0, metavar="N", help="make N failures smaller, wrong claims and short programs first")
    parser.add_argument("--with", dest="wanted", action="append", default=[], metavar="SHAPE",
                        help="use only programs that have this shape")
    parser.add_argument("--without", dest="unwanted", action="append", default=[], metavar="SHAPE",
                        help="leave out programs that have this shape")
    parser.add_argument("--directory", type=Path, default=REPOSITORY / "target/actix-soundness")
    options = parser.parse_args()

    directory = options.directory.resolve()
    with lock(directory):
        check(directory, options)


def check(directory: Path, options: argparse.Namespace) -> None:
    project = directory / "project"
    shutil.copytree(HERE / "project", project, dirs_exist_ok=True)
    handler = 'pub async fn h{0}() -> &\'static str {{ concat!(module_path!(), "::h{0}") }}\n'
    (project / "src/handlers.rs").write_text("".join(map(handler.format, range(HANDLERS))))

    random = Random(options.seed)
    wanted, unwanted = set(options.wanted), set(options.unwanted)
    generated = (program(random) for _ in range(options.cases * 50))
    chosen = (case for case in generated if wanted <= case.shapes() and not unwanted & case.shapes())
    programs, result = compare(project, list(islice(chosen, options.cases)))
    print(result["summary"])
    rank = lambda failure: KINDS.index(failure["kind"])
    worst_last = sorted(result["failures"], key=rank, reverse=True)
    worst_of_case = {failure["case"]: failure for failure in worst_last}
    failures = [(programs[index], failure) for index, failure in worst_of_case.items()]
    failures.sort(key=lambda failure: (rank(failure[1]), len(failure[0].source())))
    if options.reduce:
        print(f"Reduced the {min(options.reduce, len(failures))} worst of {len(failures)} failing programs.")
        failures = reduce(project, failures[:options.reduce], random)
    report(failures)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
