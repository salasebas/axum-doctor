"""Temporary: summarises the processes of one nextest run.

Usage: processes.py <events> [<command lines>]

Events are the TSV of processes.bt, or the XML events of Microsoft-Windows-Kernel-Process, one
per line. Command lines are the `tracerpt` CSV of the NT kernel logger.
"""

import re
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from datetime import datetime


@dataclass
class Process:
    pid: int
    parent_pid: int
    name: str
    start: float
    end: float
    cpu: float
    command: str = ""
    parent: "Process | None" = None
    children: list["Process"] = field(default_factory=list)

    @property
    def wall(self) -> float:
        return self.end - self.start

    @property
    def family(self) -> str:
        """Drops the hash that Cargo adds to test binaries."""
        return re.sub(r"-[0-9a-f]{4,16}$", "", self.name)


def read_linux(path: str) -> list[Process]:
    processes = []
    for line in open(path, errors="replace"):
        values = line.rstrip("\n").split("\t")
        if len(values) == 6 and values[3] != "0":
            pid, parent, name, start, end, cpu = values
            processes.append(
                Process(int(pid), int(parent), name, int(start) / 1e9, int(end) / 1e9, int(cpu) / 1e9)
            )
    return processes


def read_windows(path: str) -> list[Process]:
    cycles_per_second = float(open(path + ".hz").read().strip().lstrip("\ufeff")) * 1e6
    started, processes = {}, []
    for line in open(path, encoding="utf-8-sig", errors="replace"):
        event = re.search(r"<EventID[^>]*>(\d+)<", line)
        data = dict(re.findall(r"<Data Name='([^']+)'>([^<]*)<", line.replace('"', "'")))
        if not event or "ProcessID" not in data:
            continue
        pid = int(data["ProcessID"], 0)
        if event[1] == "1":
            started[pid] = int(data["ParentProcessID"], 0), data["ImageName"]
        elif event[1] == "2" and pid in started:
            parent, image = started.pop(pid)
            name = image.rsplit("\\", 1)[-1].lower().removesuffix(".exe")
            start, end = seconds(data["CreateTime"]), seconds(data["ExitTime"])
            cpu = int(data.get("CPUCycleCount", "0"), 0) / cycles_per_second
            processes.append(Process(pid, parent, name, start, end, cpu))
    return processes


def seconds(text: str) -> float:
    whole, _, fraction = text.rstrip("Z").partition(".")
    return datetime.fromisoformat(whole + "+00:00").timestamp() + float("0." + (fraction or "0"))


def link(processes: list[Process]) -> None:
    by_pid = defaultdict(list)
    for process in processes:
        by_pid[process.pid].append(process)
    for process in processes:
        # A pid can be reused, so the parent is the last process that started before the child.
        candidates = [
            other
            for other in by_pid[process.parent_pid]
            if other is not process and other.start <= process.start <= other.end + 0.01
        ]
        if candidates:
            process.parent = max(candidates, key=lambda other: other.start)
            process.parent.children.append(process)


def add_command_lines(processes: list[Process], path: str) -> None:
    """Matches the process starts of the kernel logger by pid, in order."""
    commands = defaultdict(list)
    for line in open(path, encoding="utf-8-sig", errors="replace"):
        fields = [value.strip() for value in line.split(",", 19)]
        if len(fields) < 20 or fields[0] != "Process" or fields[1] != "Start":
            continue
        ids = re.match(r"0x[0-9A-Fa-f]+,\s*(0x[0-9A-Fa-f]+),", fields[19])
        text = re.search(r'\.exe",\s*(.*)', fields[19], re.IGNORECASE)
        if ids and text:
            commands[int(ids[1], 16)].append(text[1])
    matched = 0
    for process in sorted(processes, key=lambda process: process.start):
        if commands[process.pid]:
            process.command = commands[process.pid].pop(0)
            matched += 1
    print(f"command lines: {matched} of {len(processes)} processes")


def covered(process: Process) -> float:
    """Returns the time in which at least one child ran."""
    total, end = 0.0, process.start
    for child in sorted(process.children, key=lambda child: child.start):
        total += max(0.0, child.end - max(end, child.start))
        end = max(end, child.end)
    return total


def table(title: str, header: str, rows: list[tuple]) -> None:
    print(f"\n== {title}")
    widths = [max(len(str(value)) for value in column) for column in zip(header.split("|"), *rows)]
    for row in [tuple(header.split("|")), *rows]:
        print("  ".join(str(value).ljust(width) for value, width in zip(row, widths)).rstrip())


def milliseconds(values: list[float]) -> str:
    return f"{sum(values) / len(values) * 1e3:.1f}"


def main() -> None:
    windows = sys.argv[1].endswith(".xml")
    processes = (read_windows if windows else read_linux)(sys.argv[1])
    link(processes)
    print(f"{len(processes)} processes ended during the trace")
    if len(sys.argv) > 2:
        add_command_lines(processes, sys.argv[2])

    groups = defaultdict(list)
    for process in processes:
        groups[process.family].append(process)
    table(
        "Processes by executable",
        "executable|count|CPU s|CPU ms each|wall ms each",
        [
            (
                name,
                len(group),
                f"{sum(p.cpu for p in group):.2f}",
                milliseconds([p.cpu for p in group]),
                milliseconds([p.wall for p in group]),
            )
            for name, group in sorted(groups.items(), key=lambda item: -sum(p.cpu for p in item[1]))[:25]
        ],
    )
    pairs = Counter((p.parent.family if p.parent else "?", p.family) for p in processes)
    table(
        "Parent and child",
        "parent|child|count",
        [(parent, child, count) for (parent, child), count in pairs.most_common(30)],
    )

    tests = [
        p
        for p in processes
        if p.parent and "nextest" in p.parent.name and p.wall > 0 and p.family != "cargo"
    ]
    by_children = defaultdict(list)
    for test in tests:
        by_children[sum(child.family == "cargo" for child in test.children)].append(test)
    table(
        "Test processes by the Cargo processes that they start directly",
        "Cargo|tests|wall ms|waiting for children ms|rest ms|own CPU ms",
        [
            (
                count,
                len(group),
                milliseconds([p.wall for p in group]),
                milliseconds([covered(p) for p in group]),
                milliseconds([p.wall - covered(p) for p in group]),
                milliseconds([p.cpu for p in group]),
            )
            for count, group in sorted(by_children.items())
        ],
    )
    table(
        "Slowest tests",
        "wall ms|rest ms|children|command",
        [
            (
                f"{p.wall * 1e3:.0f}",
                f"{(p.wall - covered(p)) * 1e3:.0f}",
                ", ".join(f"{name} {count}" for name, count in Counter(descendants(p)).most_common(6)),
                p.command[-90:],
            )
            for p in sorted(tests, key=lambda p: -p.wall)[:20]
        ],
    )


def descendants(process: Process) -> list[str]:
    names = []
    for child in process.children:
        names += [child.family, *descendants(child)]
    return names


main()
