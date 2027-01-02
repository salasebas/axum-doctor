# /// script
# requires-python = ">=3.14"
# ///
import json
from collections import Counter
from pathlib import Path

data = json.loads((Path(__file__).parent / "labels.json").read_bytes())
labeled, confirmed = Counter(), Counter()
for row in data["findings"] + data["withheld"]:
    labeled[row["rule"]] += 1
    confirmed[row["rule"]] += row["label_a"] == row["label_b"] == "true_positive"

print("| Rule | Reported | Labeled | Confirmed |\n| --- | ---: | ---: | ---: |")
for rule in sorted(labeled, key=lambda rule: int(rule[3:])):
    share = confirmed[rule] / labeled[rule]
    print(f"| {rule} | {data['reported'][rule]} | {labeled[rule]} | {confirmed[rule]} ({share:.0%}) |")
reported = sum(data["reported"][rule] for rule in labeled)
total, good = labeled.total(), confirmed.total()
print(f"| Total | {reported} | {total} | {good} ({good / total:.0%}) |")
