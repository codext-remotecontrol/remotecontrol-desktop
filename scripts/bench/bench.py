#!/usr/bin/env python3
"""Glass-to-glass latency of a remote desktop viewer, measured on the viewer Mac (see docs/PERFORMANCE.md).

The host shows scripts/bench/clock.swift (or clock.html); glass.swift reads the barcode back from this Mac's
screen. The clock offset between the two Macs comes from ssh round trips (the sample with the shortest round trip,
NTP style), taken before and after every run.

  bench.py offset --host user@host
  bench.py run --host user@host --label "RustDesk LAN" --proc RustDesk [--seconds 30] [--out results/x.json]
  bench.py report results/*.json
"""

import argparse
import json
import os
import shlex
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
GLASS = os.environ.get("GLASS", "/tmp/rc-bench-glass")
# Extra ssh options, e.g. BENCH_SSH="-F /tmp/ssh_config" when the host is not in ~/.ssh/config.
SSH = ["ssh", *shlex.split(os.environ.get("BENCH_SSH", ""))]


def offset(host, samples=60):
    """(host clock - this clock, round trip) in ms, from the fastest of `samples` round trips over one ssh link."""
    p = subprocess.Popen(
        [*SSH, "-T", "-o", "BatchMode=yes", host,
         "python3 -u -c 'import sys,time\nfor _ in sys.stdin: print(time.time_ns(), flush=True)'"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    best = None
    for i in range(samples + 5):
        t0 = time.time_ns()
        p.stdin.write("\n")
        p.stdin.flush()
        remote = int(p.stdout.readline())
        t1 = time.time_ns()
        if i < 5:
            continue
        rtt = t1 - t0
        if best is None or rtt < best[1]:
            best = (remote - (t0 + t1) / 2, rtt)
        time.sleep(0.01)
    p.stdin.close()
    p.wait()
    return best[0] / 1e6, best[1] / 1e6


def received_bytes(names):
    """Bytes received so far by the processes whose name starts with one of `names` (nettop)."""
    out = subprocess.run(["nettop", "-P", "-L", "1", "-x", "-J", "bytes_in"], capture_output=True, text=True).stdout
    total = 0
    for line in out.splitlines()[1:]:
        parts = line.split(",")
        if len(parts) < 2 or not parts[1].isdigit():
            continue
        name = parts[0].rsplit(".", 1)[0]
        if any(name.lower().startswith(n.lower()) for n in names):
            total += int(parts[1])
    return total


def build_glass():
    src = os.path.join(HERE, "glass.swift")
    if not os.path.exists(GLASS) or os.path.getmtime(GLASS) < os.path.getmtime(src):
        subprocess.run(["swiftc", "-O", src, "-o", GLASS], check=True)


def analyze(lines, off_ms):
    """Latency per host frame (first time it was on this Mac's glass) and frames shown per second."""
    first = {}
    captured = 0
    for line in lines:
        parts = line.strip().split(",")
        if len(parts) != 3:
            continue
        glass, ts = float(parts[0]), int(parts[1])
        captured += 1
        if ts not in first:
            first[ts] = glass
    lat = []
    glass_times = []
    for ts, glass in first.items():
        host = glass + off_ms
        full = ts + round((host - ts) / 2**32) * 2**32
        lat.append(glass - (full - off_ms))
        glass_times.append(glass)
    if len(lat) < 10:
        return None
    lat.sort()
    glass_times.sort()
    span = (glass_times[-1] - glass_times[0]) / 1000
    gaps = sorted(b - a for a, b in zip(glass_times, glass_times[1:]))
    q = lambda xs, p: xs[min(len(xs) - 1, int(p * len(xs)))]
    return {
        "frames": len(lat),
        "captured": captured,
        "median_ms": round(statistics.median(lat), 1),
        "p95_ms": round(q(lat, 0.95), 1),
        "p99_ms": round(q(lat, 0.99), 1),
        "min_ms": round(lat[0], 1),
        "mean_ms": round(statistics.fmean(lat), 1),
        "fps_shown": round(len(lat) / span, 1) if span > 0 else 0,
        "gap_p95_ms": round(q(gaps, 0.95), 1),
        "span_s": round(span, 1),
    }


def run(a):
    build_glass()
    off0, rtt0 = (0.0, 0.0) if a.host == "local" else offset(a.host)
    bytes0 = received_bytes(a.proc) if a.proc else 0
    t0 = time.time()
    cmd = [GLASS, "--seconds", str(a.seconds)]
    if a.rect:
        cmd += ["--rect", a.rect]
    res = subprocess.run(cmd, capture_output=True, text=True)
    secs = time.time() - t0
    bytes1 = received_bytes(a.proc) if a.proc else 0
    off1, rtt1 = (0.0, 0.0) if a.host == "local" else offset(a.host)
    sys.stderr.write(res.stderr)
    stats = analyze(res.stdout.splitlines(), (off0 + off1) / 2)
    if stats is None:
        sys.exit(f"{a.label}: too few frames decoded")
    stats.update({
        "label": a.label,
        "mbps": round((bytes1 - bytes0) * 8 / secs / 1e6, 2) if a.proc else None,
        "offset_ms": round((off0 + off1) / 2, 2),
        "offset_drift_ms": round(off1 - off0, 2),
        "ssh_rtt_ms": round(max(rtt0, rtt1), 2),
        "note": a.note,
        "at": time.strftime("%Y-%m-%d %H:%M"),
    })
    print(json.dumps(stats))
    if a.out:
        os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
        with open(a.out, "w") as f:
            json.dump(stats, f, indent=1)
        if a.keep_samples:
            with open(a.out.rsplit(".", 1)[0] + ".csv", "w") as f:
                f.write(res.stdout)


def report(files):
    rows = [r for r in (json.load(open(f)) for f in files) if "median_ms" in r]  # glass-to-glass runs only
    print("| Run | median ms | p95 ms | fps shown | Mbit/s | frames |")
    print("|---|---:|---:|---:|---:|---:|")
    for r in rows:
        mbps = "" if r.get("mbps") is None else f"{r['mbps']:.1f}"
        print(f"| {r['label']} | {r['median_ms']:.1f} | {r['p95_ms']:.1f} | {r['fps_shown']:.0f} | {mbps} | {r['frames']} |")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    o = sub.add_parser("offset")
    o.add_argument("--host", required=True)
    r = sub.add_parser("run")
    r.add_argument("--host", required=True, help="ssh target of the host Mac, or 'local'")
    r.add_argument("--label", required=True)
    r.add_argument("--seconds", type=float, default=30)
    r.add_argument("--proc", action="append", default=[], help="viewer process name prefix (bandwidth)")
    r.add_argument("--rect", help="screen region to read, points: x,y,w,h")
    r.add_argument("--out")
    r.add_argument("--note", default="")
    r.add_argument("--keep-samples", action="store_true")
    p = sub.add_parser("report")
    p.add_argument("files", nargs="+")
    a = ap.parse_args()
    if a.cmd == "offset":
        off, rtt = offset(a.host)
        print(f"offset {off:.2f} ms (host - here), round trip {rtt:.2f} ms")
    elif a.cmd == "run":
        run(a)
    else:
        report(a.files)


if __name__ == "__main__":
    main()
