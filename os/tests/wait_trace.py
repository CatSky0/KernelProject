"""Check the wait test's real trap, scheduler and trace ordering."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from benchmark_common import load_neighbor

trace = load_neighbor("analyze-trace")


def check(path):
    capture, = trace.read_captures(path.read_text(encoding="utf-8", errors="replace"))
    status, reasons, timeline = trace.assess(capture)
    assert status == "complete", reasons
    events = capture.events
    parent, = (t for t in timeline.tasks.values() if t.parent == capture.metadata["owner"])
    children = {t.exit_code: t for t in timeline.tasks.values() if t.parent == parent.task}
    assert set(children) == {31, 32, 33, 34, -3}
    assert children[31].pid == children[32].pid and children[31].task != children[32].task
    exits = {event.task: index for index, event in enumerate(events) if event.kind == "EXIT"}
    reaps = {event.task: index for index, event in enumerate(events) if event.kind == "REAP"}
    blocks = [(i, e) for i, e in enumerate(events) if e.task == parent.task and e.kind == "BLOCK"]
    wakes = [(i, e) for i, e in enumerate(events) if e.task == parent.task and e.kind == "WAKEUP"]
    assert [event.arg0 for _, event in wakes] == [children[code].task for code in (33, 34, -3)]
    assert len(blocks) == len(wakes) == 3
    assert exits[children[31].task] < reaps[children[31].task] < blocks[0][0]
    assert blocks[0][0] < exits[children[32].task] < exits[children[33].task]
    for (begin, block), (end, wake) in zip(blocks, wakes):
        assert begin < exits[wake.arg0] < end < reaps[wake.arg0]
        assert block.arg0 in (-1, wake.arg1)
        assert all(e.task != parent.task for e in events[begin + 1:end])
        own = [event.kind for event in events[end + 1:reaps[wake.arg0]] if event.task == parent.task]
        assert "READY" in own and "DISPATCH" in own and own.index("READY") < own.index("DISPATCH")
    assert blocks[1][1].arg0 == -1
    print(f"{path.name}: verified 3 BLOCK → child EXIT → WAKEUP → READY → DISPATCH → REAP chains")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
