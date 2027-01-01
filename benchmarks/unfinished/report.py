# /// script
# requires-python = ">=3.14"
# ///
import json
from collections import defaultdict
from pathlib import Path

DEFAULT = "AXD0001 AXD0003 AXD0006 AXD0007 AXD0008 AXD2003 AXD2009 AXD2011 AXD3006 AXD4004 AXD5002 AXD8003 AXD8004"
SETS = ["history", "agent_history", "agent_sessions"]

data = json.loads((Path(__file__).parent / "findings.json").read_bytes())
print("| Set | Projects | Scanned | Failed |\n| --- | ---: | ---: | ---: |")
for kind in SETS:
    rows = [row for row in data["projects"] if row["set"] == kind]
    totals = [sum(row[key] for row in rows) for key in ("scanned", "failed")]
    print(f"| {kind} | {len(rows)} | {' | '.join(map(str, totals))} |")

found = defaultdict(list)
for row in data["findings"]:
    row["confirmed"] = row["label_a"] == row["label_b"] == "true_positive"
    row["useful"] = row["confirmed"] and not row["caught_by"] and not row["marked_unfinished"]
    found[row["rule"]].append(row)
found["Total"] = data["findings"]

print("\n| Rule | History | Agent history | Agent sessions | All | Useful | Projects with a useful finding |")
print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
for rule in [*DEFAULT.split(), "Total"]:
    rows = found[rule]
    cells = []
    for group in [*([row for row in rows if row["set"] == kind] for kind in SETS), rows]:
        cells.append(f"{sum(row['confirmed'] for row in group)} of {len(group)}")
    if rows:
        cells[-1] += f" ({sum(row['confirmed'] for row in rows) / len(rows):.0%})"
    useful = [row["app"] for row in rows if row["useful"]]
    print(f"| {rule} | {' | '.join(cells)} | {len(useful)} | {len(set(useful))} |")
