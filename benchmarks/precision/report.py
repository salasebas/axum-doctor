# /// script
# requires-python = ">=3.14"
# ///
import json
from collections import Counter
from pathlib import Path

TRUE = "true_positive"

found, confirmed = Counter(), Counter()
labels = json.loads((Path(__file__).parent / "labels.json").read_bytes())
for row in labels["findings"] + labels["withheld"]:
    key = row["rule"], row["set"]
    found[key] += 1
    confirmed[key] += row["label_a"] == row["label_b"] == TRUE

print("| Rule | Original | New | Both sets |\n| --- | ---: | ---: | ---: |")
for rule in sorted({rule for rule, _ in found}):
    keys = [(rule, "original"), (rule, "new")]
    good, total = sum(confirmed[k] for k in keys), sum(found[k] for k in keys)
    cells = [f"{confirmed[k]} of {found[k]}" for k in keys]
    print(f"| {rule} | {' | '.join(cells)} | {good} of {total} ({good / total:.0%}) |")
