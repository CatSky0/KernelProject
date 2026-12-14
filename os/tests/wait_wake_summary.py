"""Host tests for missing first-wave measurements and independent outcome counts."""

import csv
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from benchmark_common import load_neighbor

tool = load_neighbor("compare-wait-wake")
WAIT = tool.FIRST_WAVE_WAIT


def run(pair, mode, wait=None, *, boot=1, status="success", consumed=0):
    result = dict(pair=pair, mode=mode, order="AB", position=1 if mode == "A" else 2,
                  status=status, boot_success=boot)
    if status == "success":
        result.update(first_wave_q0_hits=int(wait is not None), first_wave_q0_consumed=consumed,
                      wake_consumed=consumed, elapsed_ms=100 if mode == "A" else 105)
        if wait is not None:
            result[WAIT] = wait
    return result


class SummaryTests(unittest.TestCase):
    def summarize(self, records):
        with TemporaryDirectory() as directory:
            dest = Path(directory)
            tool.summarize(dest, records)
            tables = {}
            for name in ("runs", "summary", "paired-deltas-B-minus-A", "counts"):
                with (dest / f"{name}.csv").open(encoding="utf-8", newline="") as stream:
                    tables[name] = list(csv.DictReader(stream))
            return tables

    def test_missing_wait_on_b(self):
        data = self.summarize([run(1, "A", 180), run(1, "B")])
        self.assertEqual([row[WAIT] for row in data["runs"]], ["180", ""])
        self.check_null_delta(data, a="180", b="")

    def test_missing_wait_on_a(self):
        data = self.summarize([run(1, "A"), run(1, "B", 3, consumed=1)])
        self.assertEqual([row[WAIT] for row in data["runs"]], ["", "3"])
        self.check_null_delta(data, a="", b="3")

    def test_missing_wait_on_both(self):
        data = self.summarize([run(1, "A"), run(1, "B")])
        self.check_null_delta(data, a="", b="")

    def check_null_delta(self, data, a, b):
        [pair] = data["paired-deltas-B-minus-A"]
        self.assertEqual((pair["status"], pair[WAIT], pair["elapsed_ms"]), ("success", "", "5"))
        rows = {r["group"]: r for r in data["summary"] if r["metric"] == WAIT}
        self.assertEqual((rows["A"]["n"], rows["A"]["median"]), (str(int(bool(a))), a))
        self.assertEqual((rows["B"]["n"], rows["B"]["median"]), (str(int(bool(b))), b))
        self.assertEqual([rows["B-A"][key] for key in ("n", "median", "min", "max")], ["0", "", "", ""])

    def test_only_complete_metric_pairs_contribute_and_zero_is_a_measurement(self):
        data = self.summarize([
            run(1, "A", None), run(1, "B", None),
            run(2, "A", 12), run(2, "B", 0, consumed=1),
            run(3, "A", 90), run(3, "B", None),
            run(4, "A", None), run(4, "B", 8),
        ])
        self.assertEqual([r[WAIT] for r in data["paired-deltas-B-minus-A"]], ["", "-12", "", ""])
        summary = {(r["group"], r["metric"]): r for r in data["summary"]}
        self.assertEqual(summary["A", WAIT]["n"], "2")
        self.assertEqual(summary["B", WAIT]["n"], "2")
        self.assertEqual(summary["B-A", WAIT]["n"], "1")
        self.assertEqual(summary["B-A", WAIT]["median"], "-12")
        self.assertEqual(summary["B-A", "elapsed_ms"]["n"], "4")

    def test_separate_boot_hit_and_trigger_counts(self):
        data = self.summarize([
            run(1, "A", 180), run(1, "B", 3, consumed=1),
            run(2, "A", status="failed"), run(2, "B"),
            run(3, "A", boot=0, status="not_run"), run(3, "B", 11),
        ])
        a, b = data["counts"]
        keys = ("planned_runs", "boot_success_runs", "validated_runs",
                "first_wave_chain_hit_runs", "first_wave_priority_triggered_runs",
                "priority_triggered_runs", "priority_consumption_events")
        self.assertEqual([a[k] for k in keys], ["3", "2", "1", "1", "0", "0", "0"])
        self.assertEqual([b[k] for k in keys], ["3", "3", "3", "2", "1", "1", "1"])
        self.assertEqual([r["status"] for r in data["paired-deltas-B-minus-A"]],
                         ["success", "incomplete", "incomplete"])


if __name__ == "__main__":
    unittest.main()
