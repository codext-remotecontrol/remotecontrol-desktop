#!/usr/bin/env python3
"""Cross-OS end-to-end test helpers (.github/workflows/e2e.yml, docs/TESTING.md).

probe         full-screen window on the host: a known colour, a moving bar so the screen keeps changing, and a log
              of the keys, clicks and clipboard texts that reach it (written to --out as JSON after every change);
              answers the viewer's clipboard text with its own
check-host    checks on the host what the viewer did (probe log, received file, rc-cli host log)
check-viewer  checks the viewer's rc-cli JSON summary, the fetched file and the clipboard
report        merges all pairs into a Markdown table and fails when a check failed
"""

import argparse
import hashlib
import json
import os
import sys
import time
from pathlib import Path

PROBE_RGB = (0x2A, 0x9D, 0x8F)
MAX_WIDTH = 1920  # the "balanced" quality preset (crates/rc-engine/src/pipeline.rs)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def sums(path):
    out = {}
    for line in Path(path).read_text().splitlines():
        digest, name = line.split(maxsplit=1)
        out[name.lstrip("*")] = digest
    return out


def write_json(path, value):
    tmp = f"{path}.tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False, indent=1)
    os.replace(tmp, path)


def read_json(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def parse_clicks(spec):
    out = []
    for item in spec.split():
        parts = item.split(",")
        out.append((float(parts[0]), float(parts[1]), parts[2] if len(parts) > 2 else "left"))
    return out


def expected_size(w, h, max_width=MAX_WIDTH):
    if max_width and w > max_width:
        w, h = max_width, (h * max_width + w // 2) // w
    return [max(w & ~1, 2), max(h & ~1, 2)]


# ------------------------------------------------------------------------------------------------------- probe


def probe(a):
    import tkinter as tk

    root = tk.Tk()
    root.title("rc-e2e probe")
    w, h = root.winfo_screenwidth(), root.winfo_screenheight()
    root.geometry(f"{w}x{h}+0+0")
    bg = "#%02x%02x%02x" % PROBE_RGB
    root.configure(bg=bg)
    try:
        root.attributes("-topmost", True)
    except tk.TclError:
        pass
    canvas = tk.Canvas(root, width=w, height=h, bg=bg, highlightthickness=0, cursor="crosshair")
    canvas.pack(fill="both", expand=True)
    bar = canvas.create_rectangle(0, h - 140, 120, h - 80, fill="#e9c46a", outline="")
    label = canvas.create_text(w // 2, h // 2, text="rc-e2e probe", fill="white", font=("Helvetica", 32))
    state = {
        "pid": os.getpid(),
        "platform": sys.platform,
        "tk": root.tk.call("info", "patchlevel"),
        "screen": [w, h],
        "typed": "",
        "keys": [],
        "clicks": [],
        "clipboard_seen": [],
        "clipboard_replied": False,
        "started": time.time(),
    }

    def save():
        write_json(a.out, state)

    def on_key(e):
        state["keys"].append(e.keysym)
        if e.char and (e.char.isprintable() or e.char == " "):
            state["typed"] += e.char
        canvas.itemconfigure(label, text=state["typed"][-60:] or "rc-e2e probe")
        save()

    def on_click(e):
        state["clicks"].append({"x": e.x_root, "y": e.y_root, "button": e.num, "t": time.time()})
        root.focus_force()
        canvas.create_oval(e.x_root - 6, e.y_root - 6, e.x_root + 6, e.y_root + 6, outline="white", width=3)
        save()

    pos = [0]

    def tick():
        pos[0] = (pos[0] + 12) % max(w - 120, 1)
        canvas.coords(bar, pos[0], h - 140, pos[0] + 120, h - 80)
        root.after(16, tick)

    def clipboard_text():
        for kind in ("UTF8_STRING", "STRING") if root.tk.call("tk", "windowingsystem") == "x11" else (None,):
            try:
                return root.clipboard_get(type=kind) if kind else root.clipboard_get()
            except tk.TclError:
                continue
        return None

    def poll_clipboard():
        t = clipboard_text()
        if t and t not in state["clipboard_seen"]:
            state["clipboard_seen"].append(t)
            save()
        if a.expect_clipboard and t == a.expect_clipboard and not state["clipboard_replied"]:
            root.clipboard_clear()
            root.clipboard_append(a.reply_clipboard)
            root.update()
            state["clipboard_replied"] = True
            state["clipboard_replied_at"] = time.time()
            save()
        root.after(250, poll_clipboard)

    root.bind_all("<KeyPress>", on_key)
    root.bind_all("<ButtonPress>", on_click)
    root.lift()
    root.focus_force()
    root.update()
    state["window"] = [root.winfo_rootx(), root.winfo_rooty(), root.winfo_width(), root.winfo_height()]
    save()
    root.after(16, tick)
    root.after(250, poll_clipboard)
    root.mainloop()


# ------------------------------------------------------------------------------------------------------ checks


class Checks:
    def __init__(self):
        self.items = {}

    def add(self, name, ok, detail=""):
        self.items[name] = {"ok": bool(ok), "detail": detail}
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")

    @property
    def ok(self):
        return all(c["ok"] for c in self.items.values())


def check_host(a):
    out = Path(a.out)
    c = Checks()
    p = read_json(out / "probe.json") or {}
    log = (out / "host.log").read_text(encoding="utf-8", errors="replace") if (out / "host.log").exists() else ""
    c.add("session", "started:" in log and " ended: " in log, next((l for l in log.splitlines() if "started:" in l), "no session"))
    typed = p.get("typed", "")
    c.add("typed", a.type_text in typed, f"probe got {typed!r}")
    w, h = p.get("screen", [0, 0])
    clicks = p.get("clicks", [])
    for i, (fx, fy, button) in enumerate(parse_clicks(a.clicks)):
        want = {"left": {1}, "middle": {2}, "right": {3}}[button]
        if sys.platform == "darwin" and button == "right":
            want = {2, 3}  # Tk 8.6 on macOS reports the right button as 2
        x, y = round(fx * w), round(fy * h)
        hit = [k for k in clicks if abs(k["x"] - x) <= 3 and abs(k["y"] - y) <= 3 and k["button"] in want]
        c.add(f"click{i + 1}", hit, f"{button} at {x},{y}: probe got {[(k['x'], k['y'], k['button']) for k in clicks]}")
    seen = p.get("clipboard_seen", [])
    c.add("clipboard_to_host", a.clip_to_host in seen, f"probe saw {seen!r}")
    c.add("clipboard_reply", p.get("clipboard_replied", False), "probe put the reply on the clipboard")
    want = sums(a.sums)["up.bin"]
    got_path = out / "downloads" / "up.bin"
    got = sha256(got_path) if got_path.exists() else None
    c.add("file_from_viewer", got == want, f"sha256 {got} (want {want})")
    result = {"pair": a.pair, "role": "host", "ok": c.ok, "checks": c.items, "screen": [w, h], "window": p.get("window"), "tk": p.get("tk")}
    write_json(out / "host-result.json", result)
    return 0 if c.ok else 1


def check_viewer(a):
    out = Path(a.out)
    c = Checks()
    v = read_json(out / "viewer.json") or {}
    c.add("connected", v.get("connected"), v.get("error") or "")
    c.add("summary_ok", v.get("ok"), v.get("error") or "")
    c.add("frames", (v.get("frames") or 0) >= a.min_frames, f"{v.get('frames')} frames, {v.get('fps', 0):.1f} fps, rtt {v.get('rtt_ms')} ms")
    files = {(f["name"], f["direction"]): f for f in v.get("files", [])}
    want = sums(a.sums)
    up = files.get(("up.bin", "upload"), {})
    c.add("file_to_host_sent", up.get("status") == "done" and up.get("sha256") == want["up.bin"], f"{up.get('status')} {up.get('sha256')}")
    down = out / "fetched" / "down.bin"
    got = sha256(down) if down.exists() else None
    c.add("file_from_host", got == want["down.bin"], f"sha256 {got} (want {want['down.bin']})")
    c.add("clipboard_from_host", v.get("clipboard_received") == a.clip_to_viewer, f"got {v.get('clipboard_received')!r}")
    if a.os_clipboard:
        text = os_clipboard()
        c.add("os_clipboard", text == a.clip_to_viewer, f"system clipboard after the session: {text!r}")
    c.add("screenshot", (out / "screen.png").exists(), str(v.get("decoded")))
    result = {"pair": a.pair, "role": "viewer", "ok": c.ok, "checks": c.items, "summary": v}
    write_json(out / "viewer-result.json", result)
    return 0 if c.ok else 1


def os_clipboard():
    import tkinter as tk

    root = tk.Tk()
    root.withdraw()
    try:
        return root.clipboard_get()
    except tk.TclError:
        return None
    finally:
        root.destroy()


# ------------------------------------------------------------------------------------------------------ report


def picture_share(png):
    """Share of the picture in the probe's colour: the host's real screen, not a test pattern."""
    try:
        from PIL import Image
    except ImportError:
        return None
    img = Image.open(png).convert("RGB")
    img.thumbnail((480, 480))
    px = list(img.getdata())
    near = sum(1 for p in px if all(abs(p[i] - PROBE_RGB[i]) <= 24 for i in range(3)))
    return near / max(len(px), 1)


def report(a):
    root = Path(a.dir)
    pairs = sorted(a.pairs.split())
    rows, results, failed = [], {}, False
    for pair in pairs:
        host_os, viewer_os = pair.split("-")
        h = read_json(root / f"e2e-host-{pair}" / "host-result.json") or {"ok": False, "checks": {}}
        vdir = root / f"e2e-viewer-{pair}"
        v = read_json(vdir / "viewer-result.json") or {"ok": False, "checks": {}, "summary": {}}
        s = v.get("summary") or {}
        hc, vc = h.get("checks", {}), v.get("checks", {})
        ok = lambda checks, *names: all(checks.get(n, {}).get("ok") for n in names)
        screen = h.get("screen") or [0, 0]
        decoded = s.get("decoded")
        size_ok = bool(decoded) and decoded == expected_size(*screen)
        share = picture_share(vdir / "screen.png") if (vdir / "screen.png").exists() else None
        real = share is not None and share >= 0.25
        checks = {
            "connected": bool(s.get("connected")),
            "picture": size_ok and real,
            "input": ok(hc, "typed", *[k for k in hc if k.startswith("click")]) and any(k.startswith("click") for k in hc),
            "files": ok(hc, "file_from_viewer") and ok(vc, "file_to_host_sent", "file_from_host"),
            "clipboard": ok(hc, "clipboard_to_host", "clipboard_reply") and ok(vc, "clipboard_from_host"),
        }
        all_ok = all(checks.values()) and h.get("ok") and v.get("ok")
        failed |= not all_ok
        mark = lambda b: "yes" if b else "**no**"
        rows.append(
            f"| {host_os} | {viewer_os} | {mark(checks['connected'])} "
            f"| {'x'.join(map(str, decoded or ['?']))} of {'x'.join(map(str, screen))}, {round((share or 0) * 100)} % probe {mark(checks['picture'])} "
            f"| {s.get('fps', 0):.1f} | {s.get('rtt_ms', 0):.1f} | {s.get('first_frame_ms') or 0:.0f} | {s.get('encoder', '')} "
            f"| {mark(checks['input'])} | {mark(checks['files'])} | {mark(checks['clipboard'])} |"
        )
        results[pair] = {"ok": bool(all_ok), "checks": checks, "screen": screen, "decoded": decoded, "probe_share": share,
                         "fps": s.get("fps"), "rtt_ms": s.get("rtt_ms"), "first_frame_ms": s.get("first_frame_ms"),
                         "kbps": s.get("kbps"), "encoder": s.get("encoder"), "frames": s.get("frames"),
                         "host": h.get("checks"), "viewer": v.get("checks")}
    md = [
        f"## Cross-OS E2E ({a.relay})",
        "",
        "| Host | Viewer | Connected | Picture (decoded of host screen) | fps | RTT ms | First frame ms | Encoder | Input | Files | Clipboard |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
        *rows,
        "",
        "Input: typed text and a left and a right click arrived in a window on the host. Files: one file each way, "
        "SHA-256 checked on the receiving machine. Clipboard: text each way, read back on the receiving machine.",
    ]
    text = "\n".join(md) + "\n"
    Path(a.out).write_text(text, encoding="utf-8")
    write_json(Path(a.out).with_suffix(".json"), results)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(text)
    print(text)
    return 1 if failed else 0


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("probe")
    p.add_argument("--out", required=True)
    p.add_argument("--expect-clipboard", default="")
    p.add_argument("--reply-clipboard", default="")
    for name in ("check-host", "check-viewer"):
        p = sub.add_parser(name)
        p.add_argument("--out", required=True)
        p.add_argument("--pair", required=True)
        p.add_argument("--sums", required=True)
        p.add_argument("--type-text", default=os.environ.get("TYPE_TEXT", ""))
        p.add_argument("--clicks", default=os.environ.get("CLICKS", ""))
        p.add_argument("--clip-to-host", default=os.environ.get("CLIP_TO_HOST", ""))
        p.add_argument("--clip-to-viewer", default=os.environ.get("CLIP_TO_VIEWER", ""))
        p.add_argument("--min-frames", type=int, default=100)
        p.add_argument("--os-clipboard", action="store_true")
    p = sub.add_parser("report")
    p.add_argument("--dir", required=True)
    p.add_argument("--pairs", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--relay", default="")
    a = ap.parse_args()
    return {"probe": probe, "check-host": check_host, "check-viewer": check_viewer, "report": report}[a.cmd](a) or 0


if __name__ == "__main__":
    sys.exit(main())
