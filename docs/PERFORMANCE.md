# Performance: frame rate and glass-to-glass latency

How fast a picture change on the host reaches the viewer, how many frames per second arrive, and where the time
goes. Three kinds of measurement: glass to glass on two Macs (RemoteControl 2.0.1, RustDesk, AnyDesk), glass to
glass through the desktop app on one Mac, and a loopback of the engine's video pipeline on one Mac (both this
branch, before and after its latency changes). Numbers only; what was not measured is listed at the end.

## Glass to glass, two Macs (2026-12-06)

### Method

**Clock on the host.** `scripts/bench/clock.swift` (native AppKit, full screen) draws on every display refresh
the time at which that frame is due on the glass (`CADisplayLink.targetTimestamp`, Unix ms) as a barcode: a
ruler row of 44 alternating cells and a data row with 32 bits of time, an 8 bit check and a 4 bit counter.
`scripts/bench/clock.html` is the same for browsers (they stamp a frame 2-3 refreshes before it shows, so the
native clock is used for all numbers below).

**Reader on the viewer.** `scripts/bench/glass.swift` captures the viewer Mac's own screen region of the viewer
window with ScreenCaptureKit at the display's refresh rate, finds the grid from the ruler, decodes each frame
(thresholds from the ruler's black and white, check byte must match) and prints when that frame was on the glass
(`SCStreamFrameInfo.displayTime`) next to the decoded host time.

**Clock offset.** `scripts/bench/bench.py` measures host minus viewer clock over one ssh connection: 60 round
trips, the one with the shortest round trip counts (NTP style), before and after every run; the mean is used.
Round trips were 5-6 ms; before and after differed by at most 0.7 ms.

**Numbers per run** (`bench.py run`): latency of every host frame = first time it was on the viewer's glass minus
its due time on the host's glass; median, p95, p99. *fps shown* = distinct host frames that reached the viewer's
glass per second (the host clock runs at 120 Hz). *Mbit/s* = bytes the viewer process received (`nettop`) during
the run. 30 s per run unless noted.

**Floor of the method.** Clock and reader on the same Mac give 8.9 ms: the clock's frame reaches the glass one
refresh after its due time. Every number below contains this refresh once, for every product alike.

**Setup.** Same for every product: host display and clock unchanged, viewer window 1300 x 860 points at (60, 60)
on the viewer Mac, default settings unless noted, direct LAN connection unless noted.

| | Host ("MPPvD") | Viewer |
|---|---|---|
| Machine | MacBook Pro (Mac16,8), Apple M4 Pro, 24 GB | MacBook Pro M5 Max (Mac17,11), 64 GB |
| macOS | 27.2.1 | 27.2.1 |
| Display | built-in 3024 x 1964, 120 Hz | built-in 3024 x 1986, 120 Hz |
| Network | Wi-Fi 6 GHz, 160 MHz | same access point; ping 5.2 ms |

The Wi-Fi link has a periodic stall: `ping -i 0.01` shows a round trip of 60-90 ms every ~0.5 s, about 5 of every
47 pings above 20 ms. It hits all products and dominates their p95/p99; the medians are not affected by it.

### Results

| Product, settings | median ms | p95 ms | p99 ms | fps shown | Mbit/s |
|---|---:|---:|---:|---:|---:|
| AnyDesk 9.8, LAN, default (14 s; the app quit during the run) | 22.5 | 80.1 | 89.1 | 58 | |
| RemoteControl 2.0.1, LAN direct, Balanced | 46.5 | 80.5 | 113.5 | 51 | 0.3 |
| RemoteControl 2.0.1, relay (`rc-relay.codext.de`, Cloudflare), Balanced | 76.9 | 118.2 | 151.6 | 42 | 0.3 |
| RustDesk, LAN, Balanced, 30 fps (default) | 87.6 | 137.7 | 162.6 | 25 | 0.3 |
| RustDesk, LAN, custom 50 % / 60 fps | 87.2 | 129.2 | 154.2 | 50 | 0.6 |

Raw results: `scripts/bench/results/before-*.json` (except the loopback files). RemoteControl 2.0.1 is the release
version: it streams at most 60 fps. None of this branch's changes were part of these runs.

## Loopback, one Mac (this branch)

### Method

`crates/rc-engine/examples/loopback.rs` runs host and viewer in one process: a local `rc-relay`, the direct link
over 127.0.0.1, the real screen capture and encoder on the host side, native decoding (OpenH264) on the viewer side.
Each stage stamps every frame by sequence number (`rc_engine::trace`, off unless the bench turns it on):

| Stage | From | To |
|---|---|---|
| glass to captured | when the frame was on the host's glass (`SCStreamFrameInfo.displayTime`) | the capture thread has it |
| encode | the capture thread has it | the encoder returned it (BGRA to NV12 on the CPU, VideoToolbox) |
| send queue | encoded | sealed and handed to the link's writer |
| network | handed to the writer | the viewer session has it (127.0.0.1) |
| decode | the viewer session has it | decoded by OpenH264 (queue to the decoder thread included) |
| total | on the host's glass | decoded |

`scripts/bench/motion.swift` keeps a 240 x 160 window in the bottom right corner changing on every refresh, so
ScreenCaptureKit delivers frames (it sends none for a static screen). A second variant (`--synthetic`) replaces the
screen with a 1920 x 1080 test pattern drawn on request at 120 Hz (real encoder and decoder, no screen capture).

`scripts/bench/loopback_ab.py` ran the two builds alternately (before, after, before, after, ...), 5 rounds each,
after 2 s of warm-up per run: 15 s per run with the screen, 10 s with the test pattern. Per stage the table gives
the median of the 5 run medians, the range of the run medians and the median of the run p95s. Other builds were
running on the Mac at the same time (1 minute load average 4.8-8.0, recorded per run).

Machine: MacBook Pro (Mac16,8), Apple M4 Pro (14 cores), 24 GB, macOS 27.2.1, built-in display 3024 x 1964 at 120 Hz.
Balanced, frame rate Max: 1920 x 1246 (screen) at up to 120 fps, VideoToolbox encoder.

*Before* = `a550862` (this branch before the latency changes, with the per-stage timestamps only). *After* =
`c79fe25`. Raw results: `scripts/bench/results/{before,after}-loopback-{screen,synthetic}.json` (2026-12-06).

### Results: real screen (ScreenCaptureKit)

| Stage, ms | before median | range | p95 | after median | range | p95 |
|---|---:|---:|---:|---:|---:|---:|
| glass to captured | 1.13 | 1.06-1.17 | 2.85 | 1.15 | 1.14-1.21 | 2.86 |
| encode | 6.13 | 6.12-6.17 | 6.28 | 6.13 | 6.11-6.16 | 6.28 |
| send queue | 0.02 | 0.02-0.02 | 0.02 | 0.02 | 0.02-0.02 | 0.02 |
| network (127.0.0.1) | 0.09 | 0.09-0.09 | 0.11 | 0.10 | 0.10-0.10 | 0.12 |
| decode (OpenH264) | 1.70 | 1.68-1.70 | 1.87 | 1.27 | 1.24-1.29 | 1.40 |
| **total** | **9.07** | 9.02-9.17 | 10.80 | **8.66** | 8.62-8.77 | 10.46 |
| fps decoded | 106.5 | 102.4-107.5 | | 106.6 | 106.0-107.2 | |

In 92-96 % of the frames the capture thread was already waiting when the frame was on the glass; the others had
waited 0.5 ms (median) for the thread to finish the previous frame.

### Results: test pattern (no screen capture)

| Stage, ms | before median | range | p95 | after median | range | p95 |
|---|---:|---:|---:|---:|---:|---:|
| encode | 5.42 | 5.37-5.58 | 5.56 | 5.39 | 5.36-5.46 | 5.54 |
| send queue | 0.01 | 0.01-0.02 | 0.02 | 0.01 | 0.01-0.01 | 0.02 |
| network (127.0.0.1) | 0.10 | 0.09-0.11 | 0.13 | 0.12 | 0.11-0.13 | 0.17 |
| decode (OpenH264) | 2.78 | 2.75-2.94 | 3.04 | 1.95 | 1.89-2.03 | 2.29 |
| **total** | **8.30** | 8.28-8.64 | 8.64 | **7.48** | 7.38-7.62 | 7.88 |
| fps decoded | 119.9 | 119.8-120.0 | | 120.0 | 119.9-120.1 | |

### Where the time goes

- **Encoding is the largest stage**: 6.1 ms of the 8.7 ms with the screen. Of that, VideoToolbox itself took
  5.4-5.5 ms from submitting the frame to its output and the BGRA to NV12 conversion about 0.7 ms (separate timing
  runs, 2026-12-06). None of the encoder settings tried changed the VideoToolbox time by more than run-to-run
  noise (4 s runs): `MaxFrameDelayCount` 0 (refused with -12900, not supported with low-latency rate control),
  Constrained Baseline instead of Constrained High, CAVLC instead of CABAC, no data rate limit, no power
  efficiency, without low-latency rate control, expected frame rate 240; expected frame rate 60 and `RealTime` off
  were slower (5.7 ms).
- **Capture** adds 1.1 ms (median) from the glass to the capture thread; frames do not wait behind each other: the
  capture keeps only the newest frame, and the thread almost always waits for it.
- **Sending and the link** take 0.1 ms on 127.0.0.1; a frame is handed to the link as soon as it is encoded.
- **Decoding** with OpenH264 takes 1.3 ms after the change. The app decodes with WebCodecs instead (see below).

The loopback does not contain the network between two machines, the app's path from the engine into the WebView
or the time to the viewer's glass; the next section measures those on one Mac.

## Glass to glass through the app, one Mac (this branch)

### Method

Clock, host and viewer app on the same Mac and display. `scripts/bench/clock.swift --window 560x260 --origin 0,40`
shows the clock in a floating window at the top left. The host is the loopback bench in host-only mode
(`loopback --serve 47800`: local relay, real screen capture and encoder, input from the viewer ignored). The viewer
is a release build of the desktop app with `--features bench` (own identifier next to the installed app; it
connects on start, see `apps/desktop/src-tauri/src/bench.rs`) with its session window at (580, 40), 932 x 640
points, above other windows, over the direct link on 127.0.0.1. The window shows this Mac's screen, so the clock
appears inside it; `glass.swift` reads the barcode there (`bench.py run --host local --rect 584,98,290,72`).
Latency = when a clock frame showed up in the viewer window minus when it was due on the glass, as in the two-Mac
method; the floor of the method on this Mac (clock read directly) is 8.9 ms (`results/floor-one-mac.json`).

`scripts/bench/app_loopback.py` ran the two app builds alternately, 4 rounds each: start the app, wait 6 s, read for
20 s, quit the app. Same machine as the loopback (display 1800 x 1169 points, 120 Hz), Balanced, frame rate Max,
1920 x 1246 video at up to 120 fps, WebCodecs decoding in the app. 1 minute load average 5.2-6.7.

*Before* = `673f1e3` (frames drawn with `drawImage` on a 2D canvas on `requestAnimationFrame`). *After* = this
change (frames drawn with WebGL2 on the decoder's output). Raw results:
`scripts/bench/results/{before,after}-app-loopback.json` (2026-12-06).

### Results

| | median ms | range of run medians | p95 ms (median of runs) | fps shown |
|---|---:|---:|---:|---:|
| before: 2D canvas, `requestAnimationFrame` | 42.15 | 42.0-42.3 | 42.45 | 100.4 |
| after: WebGL2, drawn on decoder output | **33.85** | 33.7-34.0 | 34.2 | 97.0 |
| floor (clock read directly) | 8.9 | | 9.2 | 118.4 |

### Where the time goes in the app

From a diagnostic build (timestamps in the WebView, not part of the branch), 2026-12-06, medians over 3 s windows:

- Engine to JavaScript (Tauri channel, raw bytes, no base64 or JSON; payloads above 1 KB go through Tauri's fetch
  path): -0.2 to 0.1 ms between the engine's wall clock and the page's, i.e. not measurable at the page clock's
  resolution. Left unchanged.
- WebCodecs decoding (submitted to output callback): 2 ms.
- Waiting for `requestAnimationFrame` after decoding: 3-4 ms. Drawing on the decoder's output instead brought the
  time from engine to draw call from 5.5 to 1.9 ms, but the glass-to-glass median stayed at 42.1 ms with the 2D
  canvas: WebKit shows a canvas change at its next rendering update either way.
- 2D canvas versus WebGL2: with WebGL2 the same frames reached the glass one refresh (8.3 ms) sooner (single runs:
  2D 42.0-42.3 ms, WebGL2 33.9 ms). Decoding in the engine (OpenH264, I420 over IPC, WebGL2) gave 34.1 ms.
- WebGL2 on `requestAnimationFrame` versus on decoder output, alternating single runs of 15 s: 34.0 / 41.7 / 34.0 ms
  versus 33.8 / 33.8 / 33.8 ms (one rAF run landed a refresh later); kept on decoder output.

With the change: 8.9 ms floor, about 7.3 ms in the host's engine (glass to sent, loopback above) and about 1.9 ms
from the engine to the WebGL draw call leave about 16 ms (two refreshes) from the draw call to the viewer's glass:
WebKit's compositing and the window server. That remainder is derived, not measured per stage.

## Changes on this branch

**Frame rate up to the host display's refresh rate.** The host captures and encodes at up to the display's refresh
rate (120 Hz ProMotion, 144/240 Hz external displays; 60 when unknown), limited by the quality preset (Quality: 30)
and by the viewer's setting (*Frame rate*: 30 / 60 / Max in Settings > Connection, 15 / 30 / 60 / Max in the
session toolbar; Max is the default). Above 60 fps only while the link keeps up: a bitrate back-off paces the
stream at 60 fps for 10 s, and the bitrate limit is 1.5 x above 60 fps. The flow control's frame limit scales with
the frame rate (12 frames at 60 fps). Session windows on macOS render at the display's refresh rate (WebKit
otherwise limits pages to about 60 fps). Measured: 120 fps decoded with the test pattern, 106-107 fps with the
screen and the motion window (loopback above); not measured on two machines.

**Latency in the app (measured glass to glass on one Mac, above):** WebCodecs frames are drawn with WebGL2
(`texImage2D` of the `VideoFrame`, `FrameRenderer`) instead of `drawImage` on a 2D canvas, and right on the
decoder's output instead of on the next `requestAnimationFrame`: 42.15 to 33.85 ms. A 2D canvas remains the
fallback without WebGL2; if WebGL can't take a `VideoFrame` the session switches to decoding in the engine.

**Latency in the engine (measured in the loopback above):**

- Capture, encoder and decoder threads and ScreenCaptureKit's queue run at user-interactive QoS on macOS (above
  normal priority on Windows). On Apple Silicon default-QoS threads may run on efficiency cores. Decode 1.70 to
  1.27 ms (screen), 2.78 to 1.95 ms (test pattern); total 9.07 to 8.66 ms and 8.30 to 7.48 ms.
- macOS frames carry the time they were on the glass (ScreenCaptureKit's display time) instead of the time they
  were delivered; the viewer and the encoder's timestamps start there.

**Correctness:**

- The frame rate the encoder is told is capped at what H.264 level 5.2 allows for the picture size
  (VideoToolbox and Media Foundation). VideoToolbox derives the level from it: 1920 x 1246 at 240 fps came out
  above level 5.2, and OpenH264 decoded none of those frames (loopback with the expected frame rate forced to 240).
  The real frame rate is unchanged.
- VideoToolbox encodes with CAVLC instead of CABAC (same change as the e2e branch: OpenH264 mis-decoded CABAC P
  frames). The encode time did not change (table above: before = CABAC, after = CAVLC).

Already in place and checked: the capture keeps only the newest frame (macOS: one slot that every new frame
replaces; Windows Desktop Duplication and X11 return the current screen); VideoToolbox runs in real time with
low-latency rate control and no frame reordering, Media Foundation with `AVLowLatencyMode`, no B frames, OpenH264
with screen content real-time usage; the viewer acknowledges a frame when it hands it to the app (WebCodecs) or
after decoding (native), and has no jitter buffer; WebCodecs is configured with `optimizeForLatency`.

## Not measured

- **The branch was not re-measured glass to glass on two machines**, neither alone nor against RustDesk or
  AnyDesk: the second Mac (the viewer above) is away for repair. The two-Mac numbers above are RemoteControl
  2.0.1, RustDesk and AnyDesk only.
- The app path was measured on one Mac only (host and viewer share the CPU, GPU and display; no network). The
  WebView stages are from a diagnostic build; the time from the draw call to the glass is derived.
- Windows (WebView2) and Linux (WebKitGTK) viewers: the WebGL2 renderer was neither run nor measured there (the
  frontend tests and build pass; the fallbacks are the same as on macOS).
- Network: the loopback link is 127.0.0.1 (0.1 ms); Wi-Fi, the relay and the flow control's behaviour on them are
  not in it.
- Windows and Linux: the latency changes compile and pass the tests there (CI); no latency was measured on them.
- The 144 and 240 Hz paths: no such display was available; 240 fps was exercised only through the encoder's
  expected frame rate in the loopback.
- AnyDesk's run is partial (14 s; the app quit).

## Reproduce

Glass to glass. On the host: build and start the clock (it needs no permission), then the product's host side.

```
swiftc -O scripts/bench/clock.swift -o /tmp/clock && /tmp/clock            # Esc quits; --motion adds a moving band
```

On the viewer: connect, put the viewer window at (60, 60) with 1300 x 860 points, then

```
python3 scripts/bench/bench.py offset --host user@host
python3 scripts/bench/bench.py run --host user@host --label "RemoteControl LAN" --proc remotecontrol \
  --rect 60,60,1300,860 --seconds 30 --out scripts/bench/results/rc-lan.json
python3 scripts/bench/bench.py report scripts/bench/results/*.json
```

The reader needs Screen Recording permission for the terminal it runs in. `BENCH_SSH` passes extra ssh options.
`bench.py run --host local` measures clock and viewer on one Mac (the floor above, or a local host).

Loopback (one Mac; Screen Recording permission for the terminal unless `--synthetic`):

```
cargo build --release -p rc-engine --example loopback && cp target/release/examples/loopback /tmp/lb-after
# the same on the commit to compare with, copied to /tmp/lb-before
swiftc -O scripts/bench/motion.swift -o /tmp/motion
python3 scripts/bench/loopback_ab.py before=/tmp/lb-before after=/tmp/lb-after --rounds 5 --seconds 15 \
  --motion /tmp/motion --out "scripts/bench/results/{name}-loopback-screen.json"
python3 scripts/bench/loopback_ab.py before=/tmp/lb-before after=/tmp/lb-after --rounds 5 --seconds 10 \
  --out "scripts/bench/results/{name}-loopback-synthetic.json" --synthetic
```

A single run: `target/release/examples/loopback --seconds 20 [--synthetic] [--quality speed|balanced|quality]`.

App glass to glass (one Mac; Screen Recording permission for the terminal; the clock and the session window cover
the top of the screen for every run):

```
cargo build --release -p rc-engine --example loopback
(cd apps/desktop && pnpm build)
TAURI_CONFIG='{"identifier":"de.codext.remotecontrol.bench"}' \
  cargo build --release -p remotecontrol --features bench,tauri/custom-protocol && cp target/release/remotecontrol /tmp/app-after
# the same on the commit to compare with, copied to /tmp/app-before
swiftc -O scripts/bench/clock.swift -o /tmp/clock
python3 scripts/bench/app_loopback.py before=/tmp/app-before after=/tmp/app-after --rounds 4 --seconds 20 \
  --host-bin target/release/examples/loopback --clock /tmp/clock --rect 584,98,290,72 \
  --out "scripts/bench/results/{name}-app-loopback.json"
```

Without `--rect` the runner only shows the layout; the rect is where the clock's barcode appears inside the session
window and depends on the display's size in points.
