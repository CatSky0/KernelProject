#!/usr/bin/env python3
"""Offline replay, figure provenance and optional paired observation check."""
import argparse
from collections import Counter
import csv
from pathlib import Path
import shutil
from statistics import median
import tempfile
from xml.etree import ElementTree

from benchmark_common import load_neighbor, read_json, sha256, source_hash
from gateway_policy import require, write_csv, SCENES

analyzer=load_neighbor("analyze-gateway-policies")


def read(path):
    with path.open(encoding="utf-8",newline="") as stream:
        return list(csv.DictReader(stream))


def hashes(folder):
    return {p.relative_to(folder):sha256(p) for p in folder.rglob("*") if p.is_file()}


def verify_source(source_dir, plan):
    """Compare the same build inputs fingerprinted by the collector."""
    actual = source_hash(source_dir.resolve())
    expected = plan["source_sha256"]
    require(actual == expected, f"source SHA-256 mismatch: expected {expected}, got {actual}")
    gateway = sha256(source_dir / "user/src/gateway.rs")
    require(gateway == plan["environment"]["workload_sha256"], "gateway workload SHA-256 mismatch")
    print(f"Verified source SHA-256 {actual} ({source_dir.resolve()})")


def verify(root, figures, source_dir=None):
    plan=read_json(root/"plan.json")
    if source_dir is not None:
        verify_source(source_dir, plan)
    processed=root/"processed"
    with tempfile.TemporaryDirectory() as tmp:
        copy=Path(tmp)
        shutil.copyfile(root/"plan.json",copy/"plan.json")
        shutil.copytree(root/"raw",copy/"raw")
        report=analyzer.analyze(copy)
        require(report["failed"]==0 and report["valid"]==len(plan["runs"]), "invalid boots")
        require(hashes(processed)==hashes(copy/"processed"), "offline reconstruction differed")
    runs={r["id"]:r for r in read(processed/"runs.csv")}
    for tab,n in (("queries",24),("tasks",35),("rounds",4)):
        counts=Counter(r["id"] for r in read(processed/(tab+".csv")))
        require(counts=={rid:n for rid in runs}, "wrong "+tab+" counts")
    for r in read(processed/"rounds.csv"):
        require(int(r["queries"])==SCENES[r["scene"]][int(r["logical_round"])-1], "wrong arrival pattern")
    if not figures:
        print(f"Verified {len(runs)} raw boots and full offline replay")
        return
    out=root/"figures"
    index=read_json(out/"manifest.json")
    for file,digest in index["files"].items():
        require(sha256(root/file)==digest, "chart data changed")
    names=index["charts"]
    require(len(names)==10 and {k[:2] for k in names}=={f"{i:02}" for i in range(1,11)}, "missing figure")
    for name in names:
        for ext in ("svg","png"):
            file=out/(name+"."+ext)
            require(file.stat().st_size>5000 and sha256(file)==names[name][ext], "bad figure")
            if ext=="svg":
                require(ElementTree.parse(file).getroot().tag.endswith("svg"), "malformed SVG")
    inputs=read(out/"inputs.csv")
    require({r["figure"] for r in inputs}==set(names), "chart inputs missing")
    require(len(inputs)==1+18*len(plan["policies"])*len(plan["scenes"]), "wrong chart point count")
    for r in inputs:
        ids=r["boot_ids"].split()
        if r["metric"]=="RUN intervals":
            require(len(ids)==1 and int(r["value"])==int(runs[ids[0]]["dispatches"]), "timeline mismatch")
        else:
            expected=[i for i,v in runs.items() if v["scene"]==r["scene"] and v["policy"]==r["policy"]]
            require(ids==expected and len(ids)==plan["repeats"], "chart group mismatch")
            require(median(float(runs[i][r["metric"]]) for i in ids)==float(r["value"]), "wrong figure value")
    print(f"Verified {len(runs)} raw boots, full offline replay, 10 SVG/PNG pairs, {len(inputs)} figure inputs")


def observation(quick,control,dest):
    a,b=[read_json(folder/"plan.json") for folder in (quick,control)]
    require(a["phase"]=="quick" and b["phase"]=="control", "expected paired pilot and control")
    for k in ("environment","runs","filesystem_sha256","source_sha256","workload","opensbi","jobs"):
        require(a[k]==b[k], "observation control differs: "+k)
    rows=[]
    for x,y in zip(*(read(d/"processed/runs.csv") for d in (quick,control))):
        require(x["id"]==y["id"] and x["status"]==y["status"]=="success", "missing pair")
        r=dict(id=x["id"],scene=x["scene"],policy=x["policy"],
               same_path=x["dispatch_signature"]==y["dispatch_signature"])
        for m in ("elapsed_ms","dispatch_median_ms","return_median_ms","return_p95_ms",
                  "bg_max_wait_ms","bg_progress_fixed","dispatches"):
            r[m+"_on"]=float(x[m])
            r[m+"_off"]=float(y[m])
            r[m+"_delta"]=float(x[m])-float(y[m])
        rows.append(r)
    require(len(rows)==len(a["runs"]), "unmatched rows")
    write_csv(dest,rows)


if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("experiment",type=Path)
    cli.add_argument("--figures",action="store_true")
    cli.add_argument("--source-dir", type=Path, metavar="DIR",
                     help="also require this source tree to match the collection fingerprint")
    cli.add_argument("--control",type=Path,help="compare this quick directory with a control matrix")
    args=cli.parse_args()
    try:
        verify(args.experiment, args.figures, args.source_dir)
        if args.control:
            verify(args.control, False, args.source_dir)
            observation(args.experiment, args.control, args.control/"observation.csv")
            print("Paired observer checks complete")
    except (OSError, ValueError, KeyError) as error:
        cli.exit(1, f"verification failed: {error}\n")
