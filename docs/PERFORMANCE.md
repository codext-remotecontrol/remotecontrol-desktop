# Performance: frame rate and glass-to-glass latency

How fast a picture change on the host reaches the viewer's screen, how many frames per second arrive, and what
that costs in bandwidth, measured on two Macs with RemoteControl, RustDesk and AnyDesk. Numbers only; what could
not be measured is listed at the end.

## Method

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
| Machine | MacBook Pro, HOSTCHIP | MacBook Pro M5 Max (Mac17,11), 64 GB |
| macOS | HOSTOS | 27.2.1 |
| Display | built-in 3024 x 1964, 120 Hz | built-in 3024 x 1986, 120 Hz |
| Network | Wi-Fi 6 GHz, 160 MHz | same access point; ping 5.2 ms |

The Wi-Fi link has a periodic stall: `ping -i 0.01` shows a round trip of 60-90 ms every ~0.5 s, about 5 of every
47 pings above 20 ms. It hits all products and dominates their p95/p99; the medians are not affected by it.

## Results

RESULTS

## Where the time goes (RemoteControl, LAN)

BREAKDOWN

## Changes

CHANGES

## Not measured

LIMITS

## Reproduce

On the host: build and start the clock (it needs no permission), then the product's host side.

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
