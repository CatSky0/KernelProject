"""Deterministic checks of experiment planning and statistical validation."""

import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from benchmark_common import POLICIES, SCENARIOS, checksum, load_neighbor, workload, write_json

runner = load_neighbor("run-benchmarks")
analysis = load_neighbor("analyze-benchmarks")


class BenchmarkTests(unittest.TestCase):
    def test_serial_accepts_legacy_and_kernelproject_shell(self):
        for prompt in (b">> ", b"kp[/] >> "):
            for newline in (b"\r\n", b"\n"):
                with self.subTest(prompt=prompt, newline=newline):
                    raw = newline.join((b"[benchmark] ALL PASSED",
                                        b"Shell: Process 13 exited with code 0", prompt))
                    self.assertEqual(analysis.checked_serial(raw, hashlib.sha256(raw).hexdigest()),
                                     raw.decode())

    def test_serial_rejects_partial_failed_or_corrupt_runs(self):
        start = b"kp[/] >> benchmark_tests\r\n[benchmark] ALL PASSED\r\n"
        done = b"Shell: Process 3 exited with code 0\r\n"
        for tail in (b"", done, done + b"kp[/] >>", done + b"unrelated >> ",
                     done + b"kp[/] >> echo test", b"kp[/] >> ",
                     b"Shell: Process 3 exited with code -1\nkp[/] >> ",
                     b"Shell: Process 3 exited with code 1\n>> "):
            raw = start + tail
            with self.subTest(tail=tail), self.assertRaises(ValueError):
                analysis.checked_serial(raw, hashlib.sha256(raw).hexdigest())
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            analysis.checked_serial(start + done + b"kp[/] >> ", "0" * 64)

    def test_seeded_matrix_is_reproducible_and_seed_changes_order(self):
        make = lambda seed: list(runner.matrix(POLICIES, SCENARIOS, 2, seed, None))
        self.assertEqual(make(14), make(14))
        self.assertNotEqual(make(14), make(15))
        self.assertEqual(len(make(14)), 60)
        self.assertEqual({entry["repeat"] for entry in make(14)[:30]}, {1})

    def test_parameters_identical_within_scenario(self):
        cases = list(runner.matrix(POLICIES, SCENARIOS, 1, 2, 17000))
        for name in SCENARIOS:
            self.assertTrue(all(case["workload"] == workload(name, 17000)
                                for case in cases if case["scene"] == name))
        self.assertEqual({case["policy"] for case in cases if case["scene"] == "pressure"}, set(POLICIES[2:]))

    def test_reference_checksum(self):
        self.assertEqual(checksum(32768), 0x2C40E449)

    def test_variance_and_quantiles_use_boot_count(self):
        result = analysis.describe([1, 2, 3, 4])
        self.assertEqual((result["n"], result["median"], result["p25"], result["p75"]), (4, 2.5, 1.75, 3.25))
        self.assertAlmostEqual(result["sd"], 1.2909944487)
        self.assertIsNone(result["p95"])
        self.assertIsNone(analysis.describe([3])["sd"])

    def test_windowed_jain_excludes_post_window_work(self):
        intervals = [(0, 4, 1, 1, "RUN"), (4, 8, 2, 2, "RUN"), (8, 99, 2, 2, "RUN")]
        cpu = analysis.within_window(intervals, (1, 2), 0, 8)
        self.assertEqual(cpu, {1: 4, 2: 4})
        self.assertEqual(analysis.jain(cpu.values()), 1)
        self.assertEqual(analysis.jain([10, 0]), 0.5)
        self.assertIsNone(analysis.jain([0, 0]))

    def test_task_aggregation_is_nested_by_boot(self):
        def one(boot, response):
            return {"run": boot, "scenario": "equal", "policy": "rr", "mode": "trace-on", "role": "worker",
                    **{f"{metric}_ms": response for metric in analysis.TASK_TIMES}}
        grouped = analysis.task_groups([one("a", 1), one("a", 3), one("b", 10)])
        response = next(row for row in grouped if row["metric"] == "response_ms")
        self.assertEqual((response["n"], response["median"]), (2, 6))

    def test_contrast_skips_unpaired_runs_and_zero_relative_base(self):
        base = {"scene": "pressure", "repeat": 1, "mode": "statistics", "status": "success"}
        result = analysis.contrasts([
            {**base, "policy": "mlfq-runtime", "bg_progress": 0},
            {**base, "policy": "mlfq-aging", "bg_progress": 30},
            {**base, "repeat": 2, "policy": "mlfq-aging", "bg_progress": 40},
        ])
        self.assertEqual(len(result), 1)
        self.assertEqual(result[0]["delta"], 30)
        self.assertIsNone(result[0]["relative_pct"])

    def test_manifest_rejects_different_settings(self):
        planned = {"scene": "mixed", "workload": {"steps": 10}}
        with self.assertRaisesRegex(ValueError, "differs from plan"):
            analysis.verify_manifest(planned, {**planned, "workload": {"steps": 11}}, {})

    def test_incomplete_pressure_defaults_are_rejected(self):
        text = ("[starvation] hz=10000000 duration=10 bg_cpu=0 bg_ready=10 bg_max_wait=10 bg_boosts=0 bg_progress=0 bg_dispatches=0\n"
                "[starvation] spawned=384 exited=384 reaped=383 failed=0 first_q0=384 lower_dispatches=0 gaps=0 response_total=1 response_max=1\n"
                "[starvation] front_tasks=384 front_steps=32768 bg_steps=8192")
        with self.assertRaisesRegex(ValueError, "reap"):
            analysis.pressure(text, workload("pressure"))

    def test_failed_interrupted_and_unstarted_runs_are_kept(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            runs = [{"id": name, "scene": "mixed", "policy": "rr", "mode": "trace-on", "repeat": i}
                    for i, name in enumerate(("bad", "interrupted", "absent", "malformed"), 1)]
            for run in runs:
                (root / "raw" / run["id"]).mkdir(parents=True)
            write_json(root / "plan.json", {"runs": runs, "unsupported_pressure": []})
            write_json(root / "raw/bad/run.json", {**runs[0], "status": "failed", "reason": "timeout"})
            write_json(root / "raw/interrupted/run.json", {**runs[1], "status": "running"})
            (root / "raw/malformed/run.json").write_text("{", encoding="utf-8")
            result = analysis.analyze(root)
            self.assertEqual(result["status_counts"], {"failed": 2, "not_run": 1, "incomplete": 1})
            self.assertEqual(result["runs"][0]["reason"], "timeout")


if __name__ == "__main__":
    unittest.main()
