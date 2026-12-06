#!/usr/bin/env python3
"""Glass to glass through the desktop app on one Mac: clock, host and viewer app on the same display.

The clock (clock.swift) runs in a window at the top left; the host (loopback example, `--serve`) captures the
screen; a bench build of the app (`--features bench`, own identifier, see apps/desktop/src-tauri/src/bench.rs)
connects to it over the LAN direct link and shows the screen in its session window on the right; glass.swift reads
the clock's barcode inside that window. Latency = when a clock frame showed up in the viewer minus when it was due on
the glass (bench.py with --host local), so it contains the clock's own refresh like the two-Mac numbers.

    python3 scripts/bench/app_loopback.py before=/tmp/app-before after=/tmp/app-after --rounds 4 --seconds 20 \
        --host-bin target/release/examples/loopback --clock /tmp/clock --rect X,Y,W,H \
        --out "scripts/bench/results/{name}-app-loopback.json"

Runs the versions alternately (A, B, A, B, ...); every run starts the app, waits for the picture, reads for
--seconds and quits the app. Without --rect it only shows the layout for --seconds (to find the rect).
"""

import argparse
import json
import os
import signal
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH_ID = "de.codext.remotecontrol.bench"
CLOCK = (560, 260)      # clock window size, points, at (0, 40)
VIEWER = (580, 40, 932, 640)  # session window x, y, w, h, points


def write_settings(port):
    d = os.path.expanduser(f"~/Library/Application Support/{BENCH_ID}")
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, "settings.json")
    s = json.load(open(path)) if os.path.exists(path) else {}
    s.update({"relayUrl": f"ws://127.0.0.1:{port}", "syncClipboard": False, "autoUpdate": False,
              "launchAtLogin": False, "directConnections": True, "maxFps": 0, "defaultQuality": "balanced"})
    json.dump(s, open(path, "w"), indent=1)


def start_host(binary, port):
    p = subprocess.Popen([binary, "--serve", str(port), "--seconds", "3600"], stdout=subprocess.PIPE, text=True)
    line = p.stdout.readline().split()
    if len(line) < 3 or line[0] != "serving":
        p.kill()
        sys.exit(f"host did not start: {line}")
    return p, line[1], line[2]


def run_app(binary, host_id, password, log=None):
    env = dict(os.environ, RC_BENCH_CONNECT=f"{host_id} {password}", RC_BENCH_WINDOW=",".join(map(str, VIEWER)))
    err = open(log, "w") if log else subprocess.DEVNULL
    return subprocess.Popen([binary, "--background"], env=env, stdout=subprocess.DEVNULL, stderr=err)


def stop(p):
    if p and p.poll() is None:
        p.send_signal(signal.SIGINT)
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


def measure(rect, seconds, label):
    with tempfile.NamedTemporaryFile(suffix=".json", delete=False) as f:
        out = f.name
    r = subprocess.run([sys.executable, os.path.join(HERE, "bench.py"), "run", "--host", "local", "--label", label,
                        "--rect", rect, "--seconds", str(seconds), "--out", out], capture_output=True, text=True)
    if r.returncode != 0:
        sys.stderr.write(r.stderr)
        return None
    res = json.load(open(out))
    os.unlink(out)
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("versions", nargs="+", help="name=app binary")
    ap.add_argument("--rounds", type=int, default=4)
    ap.add_argument("--seconds", type=int, default=20)
    ap.add_argument("--settle", type=float, default=6, help="seconds from app start to measuring")
    ap.add_argument("--host-bin", required=True)
    ap.add_argument("--clock", required=True)
    ap.add_argument("--port", type=int, default=47800)
    ap.add_argument("--rect", help="the clock's barcode inside the viewer window: x,y,w,h points")
    ap.add_argument("--out", help="output path with {name}")
    ap.add_argument("--note", default="")
    ap.add_argument("--app-log", help="app's stderr per run, path with {name} and {round}")
    a = ap.parse_args()
    versions = [v.split("=", 1) for v in a.versions]
    write_settings(a.port)
    clock = subprocess.Popen([a.clock, "--window", f"{CLOCK[0]}x{CLOCK[1]}", "--origin", "0,40"])
    host, host_id, _ = start_host(a.host_bin, a.port)
    password = "loopback-bench"
    runs = {name: [] for name, _ in versions}
    app = None
    try:
        if not a.rect:
            app = run_app(versions[0][1], host_id, password)
            time.sleep(a.seconds)
            return
        for i in range(a.rounds):
            for name, binary in versions:
                load = os.getloadavg()[0]
                log = a.app_log.format(name=name, round=i + 1) if a.app_log else None
                app = run_app(binary, host_id, password, log)
                time.sleep(a.settle)
                r = measure(a.rect, a.seconds, name)
                stop(app)
                app = None
                time.sleep(1)
                if r is None:
                    print(f"{name} round {i + 1}: no result", flush=True)
                    continue
                r.update({"round": i + 1, "load_avg_1m": round(load, 2)})
                runs[name].append(r)
                print(f'{name:8} round {i + 1} load {load:5.1f} median {r["median_ms"]:6.1f} p95 {r["p95_ms"]:6.1f} '
                      f'fps {r["fps_shown"]:6.1f}', flush=True)
    finally:
        stop(app)
        stop(host)
        clock.terminate()
        clock.wait()
    if not a.out:
        return
    for name, _ in versions:
        rs = runs[name]
        if not rs:
            continue
        meds = [r["median_ms"] for r in rs]
        doc = {
            "version": name,
            "at": time.strftime("%Y-%m-%d %H:%M"),
            "method": f"scripts/bench/app_loopback.py, {a.rounds} interleaved rounds of {a.seconds} s",
            "note": a.note,
            "summary": {
                "median_ms": round(statistics.median(meds), 2),
                "run_medians_min_ms": min(meds),
                "run_medians_max_ms": max(meds),
                "p95_ms_median": round(statistics.median(r["p95_ms"] for r in rs), 2),
                "fps_shown_median": statistics.median(r["fps_shown"] for r in rs),
            },
            "runs": rs,
        }
        with open(a.out.format(name=name), "w") as f:
            json.dump(doc, f, indent=1)
            f.write("\n")


if __name__ == "__main__":
    main()
