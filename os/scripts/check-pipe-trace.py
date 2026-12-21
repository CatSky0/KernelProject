#!/usr/bin/env python3
"""Check a functional trace and reject corrupted copies."""
import argparse
from collections import Counter
from copy import deepcopy
from pathlib import Path

from benchmark_common import load_neighbor
trace=load_neighbor("analyze-trace")


def check(log):
    cap,=trace.read_captures(log.read_text(encoding="utf-8",errors="replace"))
    s,errors,timeline=trace.assess(cap)
    assert s=="complete",errors
    assert cap.metadata["v"]==3
    kinds=Counter(e.kind for e in cap.events)
    assert kinds["PIPE_CREATE"]==kinds["PIPE_FREE"]>=4
    assert kinds["PIPE_READ_BLOCK"] and kinds["PIPE_WRITE_BLOCK"]
    assert kinds["PIPE_READ_BLOCK"]+kinds["PIPE_WRITE_BLOCK"]==kinds["PIPE_WAKE"]
    assert all(p["freed"] for p in timeline.pipes.values())
    blocks=[(x,y,t) for x,y,t,_,k in timeline.intervals if k in ("PIPE_READ","PIPE_WRITE")]
    for a,b,t in blocks:
        assert not any(w==t and x<b and y>a for x,y,w,_,k in timeline.intervals if k=="RUN")
    wake=next(i for i,e in enumerate(cap.events) if e.kind=="PIPE_WAKE")
    for mutation in ("budget","duplicate","no-wake","after-free","legacy","early","concurrent"):
        wrong=deepcopy(cap)
        es=wrong.events
        if mutation=="budget":
            es[wake].arg1+=1
        if mutation=="duplicate":
            target=next(e for e in es[wake+1:] if e.task==es[wake].task)
            target.kind,target.arg0,target.arg1=es[wake].kind,es[wake].arg0,es[wake].arg1
        if mutation=="no-wake":
            es[wake].kind="MARK"
        if mutation=="after-free":
            end=next(e for e in es if e.kind=="PIPE_FREE")
            after=next(e for e in es if e.seq>end.seq)
            after.kind,after.arg0,after.arg1="PIPE_IO",end.arg0,3
        if mutation=="legacy":
            wrong.metadata["v"]=2
        if mutation=="early":
            w=es.pop(wake)
            after_block=max(i for i,e in enumerate(es[:wake]) if e.task==w.task
                            and e.kind in ("PIPE_READ_BLOCK","PIPE_WRITE_BLOCK"))+1
            w.time=es[after_block-1].time
            es.insert(after_block,w)
            for seq,e in enumerate(es,wrong.metadata["first"]): e.seq=seq
        if mutation=="concurrent":
            target=next(e for e in es[wake+1:] if e.task==es[wake].task and e.kind=="READY")
            target.kind="DISPATCH"
        assert trace.assess(wrong)[0]!="complete",mutation
    print(f"{log.name}: read blocks={kinds['PIPE_READ_BLOCK']} write blocks={kinds['PIPE_WRITE_BLOCK']}, "
          f"balanced lifecycles, seven corrupted traces rejected")


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("log",type=Path)
    check(p.parse_args().log)
