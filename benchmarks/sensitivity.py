import argparse
import json
from itertools import permutations
from pathlib import Path

from run import FLOORS, compare, judge


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Check repeatability and simulate shorter timings."
    )
    parser.add_argument("summaries", nargs="+", type=Path)
    args = parser.parse_args()
    runs = [json.loads(path.read_bytes()) for path in args.summaries]
    if len(runs) < 2 or len({s["started_at"] for s in runs}) != len(runs):
        parser.error("Supply at least two separate runs")
    for other in runs[1:]:
        if any(runs[0][key] != other[key] for key in ("binary_sha256", "tool_commit")):
            parser.error("A/A requires the same binary and commit")
        compare(runs[0], other)

    failed = False
    for metric, floor in FLOORS.items():
        print(
            f"{metric}: {len(runs)} runs, {len(runs) * (len(runs) - 1)} ordered pairs per project"
        )
        for rows in zip(*(s["projects"] for s in runs), strict=True):
            name = rows[0]["work"]["name"]
            samples = [row[metric]["timings_ms"] for row in rows]
            pairs = list(permutations(samples, 2))
            alarms = sum(judge(a, b, floor)[0] != "noise" for a, b in pairs) // 2
            failed |= alarms > 0
            for pct in range(1, 100):
                hits = sum(
                    judge(a, [v * (1 - pct / 100) for v in b], floor)[0] == "improvement"
                    for a, b in pairs
                )
                if hits >= 0.9 * len(pairs):
                    print(
                        f"{name}: {alarms} false alarms in {len(pairs) // 2} pairs, {hits} detections at -{pct}%"
                    )
                    break
            else:
                print(
                    f"{name}: {alarms} false alarms in {len(pairs) // 2} pairs, below 90% detection through -99%"
                )

    if failed:
        raise SystemExit("False alarms detected in A/A comparisons")


if __name__ == "__main__":
    main()
