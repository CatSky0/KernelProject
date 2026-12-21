"""Unit tests plus corruption tests against an actual pilot (--pilot PATH)."""
import copy
import hashlib
from pathlib import Path
import re
import sys
import tempfile
import unittest
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"scripts"))
import gateway_policy as gp
from benchmark_common import load_neighbor, read_json, source_hash, sha256

analyzer = load_neighbor("analyze-gateway-policies")
PILOT = None


class PolicyTests(unittest.TestCase):
    def test_timer_modes_in_balanced_blocks(self):
        rows = gp.schedule(gp.RUNTIME, gp.SCENES, 10, 202612, gp.TIMER_MODES)
        self.assertEqual(len({r["id"] for r in rows}), 80)
        for i in range(10):
            self.assertEqual({(r["scene"], r["policy"], r["timer_mode"]) for r in rows[i*8:i*8+8]},
                             {(s, p, t) for s in gp.SCENES for p in gp.RUNTIME for t in gp.TIMER_MODES})

    def test_timer_telemetry_and_simultaneous_events(self):
        line = ("GWTIMER session=1 deadline=1 interrupts=12 periodic=8 budget=5 "
                "both=1 early=0 programs=17 late_sum=50")
        data = gp.timer_stats(line, "deadline", 1, 10_000_000)
        self.assertEqual(data["timer_budget_lateness_mean_us"], 1)
        self.assertEqual(data["timer_simultaneous_events"], 1)
        for wrong in (line.replace("both=1", "both=0"), line.replace("deadline=1", "deadline=0")):
            with self.assertRaises(ValueError):
                gp.timer_stats(wrong, "deadline", 1, 10_000_000)

    def test_strict_source_and_workload_checks(self):
        verifier = load_neighbor("verify-gateway-policies")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            workload = root / "user/src/gateway.rs"
            workload.parent.mkdir(parents=True)
            (root / "rust-toolchain.toml").write_bytes(b"test")
            workload.write_bytes(b"original")
            plan = dict(source_sha256=source_hash(root),
                        environment=dict(workload_sha256=sha256(workload)))
            verifier.verify_source(root, plan)
            with self.assertRaisesRegex(ValueError, "workload SHA-256 mismatch"):
                verifier.verify_source(root, {**plan, "environment": dict(workload_sha256="0"*64)})
            workload.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "source SHA-256 mismatch"):
                verifier.verify_source(root, plan)

    def test_complete_randomized_blocks(self):
        def matrix(seed):
            return gp.schedule(gp.POLICIES, gp.SCENES, 10, seed)
        rows = matrix(123)
        self.assertEqual(rows, matrix(123))
        self.assertNotEqual(rows, matrix(321))
        self.assertEqual(len(set(r["id"] for r in rows)), 80)
        for i in range(10):
            self.assertEqual({(r["scene"], r["policy"]) for r in rows[i*8:i*8+8]},
                             {(s,p) for s in gp.SCENES for p in gp.POLICIES})

    def test_closed_loop_round_sizes(self):
        self.assertEqual(gp.SCENES, {"normal": (6,6,6,6), "burst": (12,4,4,4)})

    def test_linear_p95(self):
        self.assertAlmostEqual(gp.distribution(range(1,25))["p95"],22.85)
        self.assertAlmostEqual(gp.distribution([10,20,30,40])["p95"],38.5)

    def test_boot_is_unit_of_analysis(self):
        _, stats = analyzer.summarize([dict(scene="burst",return_median_ms=x) for x in (1,4,50)],("scene",))
        self.assertEqual((stats[0]["n"],stats[0]["median"]), (3,4))

    def test_jain_same_window(self):
        mark=lambda t: SimpleNamespace(kind="MARK",arg0=3,task=1,time=t)
        ticks=gp.checkpoints(map(mark,[9,10,30,31]),10,30,[1,2])
        self.assertEqual(ticks,{1:32,2:0})
        self.assertEqual(gp.analysis.jain(ticks.values()), .5)
        self.assertIsNone(gp.analysis.jain([0,0]))
        with self.assertRaises(ValueError):
            gp.checkpoints([],30,10,[1,2])

    def test_budget_counts_use_weighted_mean(self):
        cap=SimpleNamespace(metadata=dict(hz=10_000_000,session=1))
        header="GWEVAL session=1 policy=mlfq-aging aging_ms=200 wake=0 q0=0 tick=100000\n"
        rows="GWEXCESS q=0 n=1 sum=30 max=30\nGWEXCESS q=1 n=2 sum=90 max=70\nGWEXCESS q=2 n=0 sum=0 max=0"
        stats, levels=gp.excess(header+rows,"mlfq-aging",cap,True)
        self.assertEqual((stats["overrun_samples"],stats["overrun_mean_us"],stats["overrun_max_us"]),(3,4,7))
        self.assertIsNone(levels[2]["overrun_mean_us"])
        self.assertIsNone(gp.excess("", "rr",cap,False)[0]["overrun_samples"])
        for bad in (header, (header+rows).replace("max=70","max=101"), (header+rows).replace("wake=0","wake=1")):
            with self.assertRaises(ValueError):
                gp.excess(bad,"mlfq-aging",cap,True)

    def test_bad_protocol(self):
        for data in (b"kp[/] >> ",b"Shell: Process 3 exited with code 1\nkp[/] >> ",
                     b"Shell: Process 3 exited with code 0\nkp[/] >"):
            with self.assertRaises(ValueError):
                gp.analysis.checked_serial(data,hashlib.sha256(data).hexdigest())


class RealSerial(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if PILOT is None:
            raise unittest.SkipTest("supply --pilot to check actual logs")
        cls.plan=read_json(PILOT/"plan.json")
        cls.item=cls.plan["runs"][0]
        folder=PILOT/"raw"/cls.item["id"]
        cls.meta=read_json(folder/"run.json")
        cls.raw=(folder/"serial.log").read_bytes()
        cls.text=gp.serial(cls.raw,cls.meta,True,cls.plan["version"])

    def test_manifest_and_hash(self):
        gp.validate_plan(self.plan)
        bad=copy.deepcopy(self.plan)
        bad["runs"].pop()
        with self.assertRaises(ValueError):
            gp.validate_plan(bad)
        with self.assertRaises(ValueError):
            gp.serial(self.raw+b"x",self.meta,True,self.plan["version"])
        for key in ("kernel_sha256","policy","boot_command","filesystem_sha256"):
            with self.subTest(field=key),self.assertRaises(ValueError):
                gp.validate_metadata(self.plan,self.item,{**self.meta,key:"wrong"})

    def test_incomplete_corrupt_and_mismatched_logs(self):
        text=self.text
        scene=self.item["scene"]
        raw=text.encode()
        for before,after in [(b"ALL PASSED",b"FAILED"),(b"exited with code 0",b"exited with code 5"),
                             (b"kp[/] >> gateway_",b"kp[/] >> gateway ")]:
            broken=raw.replace(before,after)
            with self.assertRaises(ValueError):
                gp.serial(broken,dict(self.meta,serial_sha256=hashlib.sha256(broken).hexdigest()),True,self.plan["version"])
        for before,after in [(r"KTRACE END[^\n]*",""),(r"dropped=0","dropped=1"),(r"KTRACE E 2 ","KTRACE E 1 "),
                             (r" MARK (\d+) 5 0\r?\n",r" MARK \1 5 1\n"),
                             (r" EXIT (\d+) \d+ 0",r" EXIT \1 -1 0"),
                             (r"KTRACE E [^\n]+ REAP [^\n]+\n",""),
                             (r" MARK (\d+) 7 8247587851",r" MARK \1 7 1"),
                             (r"GW(EVAL) [^\n]+\n","")]:
            bad=re.sub(before,after,text,count=1)
            self.assertNotEqual(bad,text,before)
            with self.subTest(pattern=before),tempfile.TemporaryDirectory() as d:
                with self.assertRaises((ValueError,KeyError)):
                    gp.measure(bad,scene,self.item["policy"],Path(d),
                               timer_mode=self.item.get("timer_mode"))
        with tempfile.TemporaryDirectory() as d, self.assertRaises(ValueError):
            gp.measure(text,"normal" if scene=="burst" else "burst",self.item["policy"],Path(d),
                       timer_mode=self.item.get("timer_mode"))


if __name__=="__main__":
    if "--pilot" in sys.argv:
        index=sys.argv.index("--pilot")
        PILOT=Path(sys.argv[index+1])
        del sys.argv[index:index+2]
    unittest.main()
