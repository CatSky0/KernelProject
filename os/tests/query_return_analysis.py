"""Host checks for gateway query correlation and coordinator accounting."""
from dataclasses import replace
import hashlib
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from benchmark_common import load_neighbor

tool = load_neighbor("analyze-query-return")


def fixture():
    # (time, lifecycle, event, arg0, arg1). Two query workers reuse PID 5.
    rows = [
        (0, 2, "CREATE", 1, 0),
        (1, 2, "READY", 0, 0),
        (2, 2, "DISPATCH", 0, 0),
        (3, 2, "MARK", 1, 1),
        (4, 2, "MARK", 4, 0),
        (5, 10, "CREATE", 2, 0),
        (6, 10, "READY", 0, 0),
        (7, 2, "BLOCK", -1, 0),
        (8, 10, "DISPATCH", 2, 0),
        (9, 10, "MARK", 5, 0),
        (10, 10, "EXIT", 11, 0),
        (11, 2, "WAKEUP", 10, 5),
        (12, 2, "READY", 0, 0),
        (20, 2, "DISPATCH", 10, 0),
        (22, 10, "REAP", 2, 0),
        (23, 2, "MARK", 9, 0),
        (24, 2, "MARK", 4, 1),
        (25, 11, "CREATE", 2, 0),
        (26, 11, "READY", 0, 0),
        (27, 2, "PREEMPT", 3, 0),
        (28, 2, "READY", 0, 0),
        (29, 11, "DISPATCH", 2, 0),
        (30, 11, "MARK", 5, 1),
        (31, 11, "EXIT", 12, 0),
        (36, 2, "DISPATCH", 11, 0),
        (37, 11, "REAP", 2, 0),
        (38, 2, "MARK", 9, 1),
        (39, 2, "EXIT", 0, 0),
        (40, 2, "REAP", 1, 0),
    ]
    return [tool.trace.Event(i, t, 2 if task == 2 else 5, task, kind, 0, a, b)
            for i, (t, task, kind, a, b) in enumerate(rows, 1)]


def capture(events, dropped=0):
    count = len(events)
    capacity = count if dropped else 128
    header = (f"KTRACE BEGIN v=1 session=1 owner=1 policy=mlfq-aging hz=10000000 start=0 end=41 "
              f"capacity={capacity} first=1 stored={count} dropped={dropped}")
    lines = [f"KTRACE E {e.seq} {e.time} {e.pid} {e.task} {e.kind} {e.level} {e.arg0} {e.arg1}"
             for e in events]
    text = "\n".join([header, *lines, f"KTRACE END session=1 stored={count}"]).encode()
    return text, {"serial_sha256": hashlib.sha256(text).hexdigest()}


def correlate(events):
    data, manifest = capture(events)
    report, timeline = tool.verify_capture(data, manifest)
    return tool.correlate(report.events, timeline, 1, (1, 1))


class QueryReturnTests(unittest.TestCase):
    def test_pid_reuse_and_no_assumed_wakeup(self):
        queries, _, _ = correlate(fixture())
        first, second = queries
        self.assertEqual([r["query_pid"] for r in queries], [5, 5])
        self.assertEqual([r["query_task"] for r in queries], [10, 11])
        self.assertEqual([r["logical_round"] for r in queries], [1, 2])
        self.assertEqual([first["matching_wakeup_seq"], second["matching_wakeup_seq"]], [12, ""])
        self.assertEqual([r["exit_to_reap_ticks"] for r in queries], [12, 6])
        self.assertEqual([r["reap_to_return_ticks"] for r in queries], [1, 1])
        self.assertEqual([first[f"coordinator_{s}_ticks"] for s in ("ready", "run", "block", "unknown")],
                         [8, 2, 1, 1])
        self.assertEqual([second[f"coordinator_{s}_ticks"] for s in ("ready", "run", "block", "unknown")],
                         [5, 1, 0, 0])

    def test_clipping_unknown_and_conservation(self):
        totals, pieces = tool.partition(5, 25, [(0, 3, "RUN"), (0, 10, "BLOCK"),
                                               (14, 16, "READY"), (16, 35, "RUN")])
        self.assertEqual(pieces, [(5, 10, "BLOCK"), (10, 14, "UNKNOWN"), (14, 16, "READY"), (16, 25, "RUN")])
        self.assertEqual(sum(totals.values()), 20)

    def test_equal_timestamps_are_valid(self):
        totals, pieces = tool.partition(11, 11, [(0, 11, "BLOCK"), (11, 13, "READY")])
        self.assertEqual(sum(totals.values()), 0)
        self.assertEqual(pieces, [])

    def test_overlap_rejected(self):
        with self.assertRaisesRegex(ValueError, "intervals overlap"):
            tool.partition(3, 10, [(2, 7, "BLOCK"), (6, 11, "READY")])

    def test_wrong_reaper_rejected(self):
        events = [replace(e, arg0=1) if e.kind == "REAP" and e.task == 10 else e for e in fixture()]
        with self.assertRaisesRegex(ValueError, "reaper and receiver disagree"):
            correlate(events)

    def test_reap_before_same_tick_dispatch_rejected(self):
        events = fixture()
        # Move query REAP before coordinator DISPATCH without moving it before EXIT.
        events[13:15] = [replace(events[14], seq=14, time=20), replace(events[13], seq=15)]
        with self.assertRaisesRegex(ValueError, "not running"):
            correlate(events)

    def test_out_of_order_trace_rejected(self):
        events = fixture()
        events[6] = replace(events[6], seq=22)
        with self.assertRaisesRegex(ValueError, "sequence or timestamp violation"):
            tool.verify_capture(*capture(events))

    def test_truncated_or_tampered_capture_rejected(self):
        payload, meta = capture(fixture())
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            tool.verify_capture(payload[:-1], meta)
        broken = payload.rsplit(b"\n", 1)[0]
        with self.assertRaisesRegex(ValueError, "missing valid BEGIN or END"):
            tool.verify_capture(broken, {"serial_sha256": hashlib.sha256(broken).hexdigest()})

    def test_dropped_events_rejected(self):
        with self.assertRaisesRegex(ValueError, "buffer overflow"):
            tool.verify_capture(*capture(fixture(), dropped=1))


if __name__ == "__main__":
    unittest.main()
