#!/usr/bin/env python3
"""Interleaved A/B runs of the loopback bench (crates/rc-engine/examples/loopback.rs) on one machine.

Build the two versions to compare and copy the binaries aside, e.g.

    cargo build --release -p rc-engine --example loopback && cp target/release/examples/loopback /tmp/lb-before
    swiftc -O scripts/bench/motion.swift -o /tmp/motion
    python3 scripts/bench/loopback_ab.py before=/tmp/lb-before after=/tmp/lb-after --rounds 5 --seconds 15 \
        --motion /tmp/motion --out scripts/bench/results/loopback-{name}.json

Runs A, B, A, B, ... (each with the motion window, so the screen changes every refresh), records the 1 minute load
average before every run and writes one JSON per version: every run, plus per stage the median of the run medians
and the range (lowest and highest run median) across runs.
"""

import argparse
import json
import os
import statistics
import subprocess
import tempfile
import time


def run_once(binary, seconds, extra, motion):
    with tempfile.NamedTemporaryFile(suffix=".json", delete=False) as f:
        out = f.name
    m = subprocess.Popen([motion]) if motion else None
    try:
        if m:
            time.sleep(0.7)
        subprocess.run([binary, "--seconds", str(seconds), "--warmup", "2", "--out", out, *extra],
                       check=True, stdout=subprocess.DEVNULL, timeout=seconds + 60)
    finally:
        if m:
            m.terminate()
            m.wait()
    with open(out) as f:
        r = json.load(f)
    os.unlink(out)
    return r


def summarize(runs):
    stages = sorted({k for r in runs for k in r["stages"] if r["stages"][k]})
    out = {}
    for s in stages:
        meds = [r["stages"][s]["median_ms"] for r in runs if r["stages"].get(s)]
        p95s = [r["stages"][s]["p95_ms"] for r in runs if r["stages"].get(s)]
        out[s] = {
            "median_ms": round(statistics.median(meds), 2),
            "run_medians_min_ms": min(meds),
            "run_medians_max_ms": max(meds),
            "p95_ms_median": round(statistics.median(p95s), 2),
        }
    fps = [r["fps_decoded"] for r in runs]
    return {"stages": out, "fps_decoded_median": statistics.median(fps), "fps_decoded_range": [min(fps), max(fps)]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("versions", nargs=2, help="name=binary")
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--seconds", type=int, default=15)
    ap.add_argument("--motion", help="motion window binary (scripts/bench/motion.swift); not for --synthetic")
    ap.add_argument("--out", required=True, help="output path with {name}")
    ap.add_argument("--note", default="")
    a, extra = ap.parse_known_args()  # anything else goes to the bench, e.g. --synthetic
    versions = [v.split("=", 1) for v in a.versions]
    runs = {name: [] for name, _ in versions}
    for i in range(a.rounds):
        for name, binary in versions:
            load = os.getloadavg()[0]
            r = run_once(binary, a.seconds, extra, a.motion)
            r["label"] = name
            r["round"] = i + 1
            r["load_avg_1m"] = round(load, 2)
            runs[name].append(r)
            s = r["stages"]
            print(f'{name:8} round {i + 1} load {load:5.1f} fps {r["fps_decoded"]:6.1f} '
                  f'total {s["total"]["median_ms"]:6.2f} (p95 {s["total"]["p95_ms"]:6.2f})', flush=True)
    for name, _ in versions:
        doc = {
            "version": name,
            "at": time.strftime("%Y-%m-%d %H:%M"),
            "method": "crates/rc-engine/examples/loopback.rs via scripts/bench/loopback_ab.py, "
                      f"{a.rounds} interleaved rounds of {a.seconds} s",
            "args": extra,
            "note": a.note,
            "summary": summarize(runs[name]),
            "runs": runs[name],
        }
        with open(a.out.format(name=name), "w") as f:
            json.dump(doc, f, indent=1)
            f.write("\n")


if __name__ == "__main__":
    main()
