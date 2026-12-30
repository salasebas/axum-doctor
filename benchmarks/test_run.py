import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from copy import deepcopy
from pathlib import Path
from typing import Any
from unittest.mock import patch

import run


class BenchmarkTests(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.home = self.root / ".tmp" / "cargo-home"

    def simulate(self, change: str = "") -> dict[str, Any]:
        binary = self.root / "cargo-web-doctor"
        binary.write_bytes(b"test binary")
        prepared = set()
        checks = 0

        def command(*args: str | Path, env: dict[str, str] = run.ENV) -> bytes:
            nonlocal checks
            if args[:2] == ("cargo", "build"):
                self.assertIn("--release", args)
                return json.dumps(
                    {"executable": str(binary), "target": {"name": binary.name}}
                ).encode()
            if args[:2] == ("cargo", "metadata"):
                self.assertEqual(env["CARGO_HOME"], str(self.home))
                prepared.add(args[-1])
            if args[1] != "check":
                return b"a" * 40
            self.assertNotEqual(args[0], binary)
            self.assertEqual(Path(args[0]).read_bytes(), b"test binary")
            self.assertEqual(len(prepared), 5)
            self.assertIn(args[args.index("--manifest-path") + 1], prepared)
            self.assertEqual(env["CARGO_HOME"], str(self.home))
            self.assertIn("--offline", args)
            self.assertIn("--benchmark", args)
            checks += 1
            files = [
                {
                    "package": "app",
                    "path": p,
                    "real_path": p,
                    "content_hash": "abc",
                    "overlay_version": None,
                }
                for p in ("src/main.rs", "src/lib.rs")
            ]
            diagnostic: dict[str, Any] = {"id": "AXD1", "severity": "warn", "span": {"line": 1}}
            if checks == 6:
                if change == "content":
                    files[0]["content_hash"] = "def"
                if change == "path":
                    files[0]["path"] = "src/other.rs"
                if change == "empty":
                    files.clear()
            if checks == 5 * (run.WARMUPS + run.SAMPLES) and change == "diagnostic":
                diagnostic["span"] = {"line": 2}
            report = Path(args[args.index("--output") + 1])
            report.write_text(json.dumps({"diagnostics": [diagnostic]}))
            return json.dumps(
                {"analysis_ns": checks, "files": files if checks % 2 else files[::-1]}
            ).encode()

        with (
            patch.multiple(
                run, ROOT=self.root, CARGO_ENV={"CARGO_HOME": str(self.home)}, run=command
            ),
            redirect_stdout(io.StringIO()),
        ):
            run.run_benchmarks()
        result = next(self.home.parent.glob("benchmark-*/summary.json"))
        return json.loads(result.read_bytes())

    def test_changed_work_stops_the_run_even_with_equal_counts(self) -> None:
        for change in ("empty", "path", "content", "diagnostic"):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.simulate(change)
            self.assertFalse(list(self.home.parent.glob("benchmark-*/summary.json")))

    def test_rejects_incompatible_or_invalid_summaries(self) -> None:
        base = self.simulate()
        for section, key, value in (
            ("summary", "version", 0),
            ("summary", "method", {}),
            ("summary", "environment", {"cpu": "other"}),
            ("summary", "config_sha256", "f" * 64),
            ("summary", "projects", base["projects"][:-1]),
            ("work", "sha", "b" * 40),
            ("work", "files_sha256", "b" * 64),
            ("work", "diagnostics_sha256", "b" * 64),
            ("analysis", "warmups_ms", []),
            ("analysis", "timings_ms", [float("nan")] * run.SAMPLES),
            ("analysis", "timings_ms", [0] * run.SAMPLES),
            ("cli", "timings_ms", []),
            ("cli", "median_ms", -1),
        ):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                new = deepcopy(base)
                target = new if section == "summary" else new["projects"][-1][section]
                target[key] = value
                run.compare(base, new)

    def test_reports_both_clocks_and_allows_another_build(self) -> None:
        base = self.simulate()
        row = base["projects"][0]
        self.assertEqual(row["work"]["source_files"], 2)
        self.assertEqual(row["work"]["by_rule"], {"AXD1": 1})
        self.assertEqual(row["analysis"]["median_ms"], 0.000026)
        self.assertAlmostEqual(row["analysis"]["mad_ms"], 0.000010)
        row["analysis"].update(timings_ms=[10] * 7, median_ms=10, mad_ms=0)
        row["cli"].update(timings_ms=[100] * 7, median_ms=100, mad_ms=0)
        new = deepcopy(base)
        new.update(tool_commit="b" * 40, binary_sha256="b" * 64)
        new["projects"][0]["analysis"].update(timings_ms=[5] * 7, median_ms=5)
        new["projects"][0]["cli"].update(timings_ms=[200] * 7, median_ms=200)
        lines = run.compare(base, new)
        self.assertIn("(-50.0%) improvement", lines[0])
        self.assertIn("(+100.0%) regression", lines[1])
        self.assertTrue(all("noise" in line for line in lines[2:]))

    def test_sustained_drift_with_low_mad_is_not_a_regression(self) -> None:
        slow: list[float] = [2738, 2750, 2833, 2821, 2523, 1840, 1060]
        self.assertEqual(run.judge([788.0] * 7, slow, 0.35)[0], "noise")

    def test_floor_and_dispersion_both_gate_the_verdict(self) -> None:
        steady = [100.0] * 7
        self.assertEqual(run.judge(steady, [90] * 7, 0.1)[0], "noise")
        self.assertEqual(run.judge(steady, [50, 55, 60, 70, 80, 85, 90], 0.1)[0], "noise")
        self.assertEqual(run.judge(steady, [89] * 6 + [900], 0.1)[0], "improvement")


if __name__ == "__main__":
    unittest.main()
