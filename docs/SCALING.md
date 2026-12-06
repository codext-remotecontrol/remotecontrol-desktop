# Relay scaling (Cloudflare)

Measured load on the Cloudflare relay (`relay/`), not extrapolated: 100,000+ concurrent host connections plus
1,000+ active sessions with traffic, and a soak with 160,200 hosts plus 2,124 sessions held for 2 h 10 min through
two mass reconnects, on a copy of the production Worker. What was run, what came out, what it costs.

## Method

**Staging relay.** The production code deployed as a second Worker, `rc-relay-loadtest`, on
`rc-relay-loadtest.codext.de` (same zone and edge as `rc-relay.codext.de`): `wrangler deploy --env loadtest`
(`relay/wrangler.jsonc`). The only difference is `IP_LIMIT_FACTOR=1000`, which multiplies the per-IP limits of the
`Limiter` Durable Object, and that environment's Workers Rate Limiting bindings are 1000 times higher, because
all load comes from a few GitHub runner IPs. Production sets no factor; the test "per-IP limit factor" in
`relay/test/relay.test.ts` pins the production limits (60/120/30 per minute) when the variable is absent. Per-id
limits (10 connects per IP and id, 10 waiting viewers) are unchanged; the generators never hit them.

**Generator** (`crates/rc-loadtest`, Rust, tokio + rustls like the app):

* Idle hosts: `/v1/host`, challenge, Ed25519 auth over `rc-relay-auth-v1:<relay-host>:<id>:<nonce>`, then
  `{"t":"ping"}` every 25 s as the app does; reconnect with backoff after a drop.
* Sessions: each with its own host (control socket as above), viewer `/v1/connect`, host `/v1/accept` with the
  accept signature, then the host sends 8 KiB binary frames at 30 fps (about 2 Mbit/s) and the viewer answers each
  with a 16 byte frame (like `VideoAck`). The host measures the echo RTT of every frame
  (host -> relay -> viewer -> relay -> host).
* Presence: every 10 s per generator, 100 of its own ids; answers are checked against the generator's own state.
* Production health: generator 0 polls `https://rc-relay.codext.de/v1/health` every 10 s; a second probe ran
  outside GitHub.
* Ramp: all generators start at the same wall-clock time and open their sockets evenly over the ramp, then hold.
* Results: mergeable latency histograms (2 % buckets), counters per error and close code, a 5 s timeline on a
  wall-clock grid; `rc-loadtest aggregate` merges the generators.

**Runner.** `.github/workflows/loadtest.yml` (manual): build the generator, deploy the staging Worker, run a matrix
of generators on `ubuntu-24.04` (port range widened, file limit raised), aggregate (job summary and a
`loadtest-results` artifact), delete the staging Worker (always, also after a failure or cancel). Run it with
`gh workflow run loadtest.yml` (defaults: the runs below). Locally:
`npx wrangler dev --env loadtest --local-upstream 127.0.0.1:8787` in `relay/` (keeps the local host that the
signatures name) and `cargo run -p rc-loadtest --release -- run --url ws://127.0.0.1:8787 --hosts 200 --sessions 5`.

## Results

Two runs with the same parameters: 16 generators x (6,600 idle hosts + 69 sessions), ramp 600 s (sockets opened
in the first 540 s), hold 420 s.

| | [Run 1](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47586848795) | [Run 2](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47590566865) |
|---|---|---|
| Idle hosts, peak concurrent (target 105,600) | **105,600** | **102,972** |
| Control sockets incl. session hosts, peak | 106,704 | 104,049 |
| WebSockets open, peak | 108,912 | 106,201 |
| Active sessions with traffic, peak (target 1,104) | **1,104** | **1,076** |
| >= 100,000 hosts and >= 1,000 sessions at the same time | **505 s** | **495 s** |
| Hosts on the same socket for the whole 420 s hold | 105,557 | 102,862 of 102,971 |
| Sessions on the same sockets for the whole hold | 1,100 | 1,076 |
| Host connect + auth success per attempt | 99.997 % (105,719 / 105,722) | 71.6 % (103,538 / 144,515), see below |
| Session pairing success | 100 % (1,108) | 98.7 % (1,076 / 1,090), see below |
| Presence queries / answers checked / wrong answers | 1,422 / 142,044 / 0 | 1,353 / 135,154 / 0 |
| Connections dropped without a close frame | 117 hosts, 4 sessions | 116 hosts, 0 sessions |
| Relay output during the hold | 2.17 Gbit/s | 2.12 Gbit/s |
| Frames host -> viewer sent / not delivered | 24,818,283 / 699 | 24,291,767 / 705 |
| Auth, challenge to `ok`: p50 / p95 / p99 | 42 / 67 / 80 ms | 43 / 67 / 84 ms |
| Online (TCP + TLS + upgrade + auth): p50 / p95 / p99 | 279 / 527 / 864 ms | 297 / 537 / 709 ms |
| Pairing (viewer connect to both `paired`): p50 / p95 / p99 | 145 / 208 / 315 ms | 157 / 212 / 243 ms |
| Echo RTT under load, 24 M samples: p50 / p95 / p99 | 44 / 80 / 96 ms | 46 / 82 / 96 ms |
| Ping to pong: p50 / p99 | 22 / 47 ms | 22 / 47 ms |
| Presence, 100 ids: p50 / p95 / p99 | 629 / 2,106 / 7,190 ms | 668 / 1,762 / 2,148 ms |
| Production `/v1/health` from generator 0 | 116 / 116 OK, p99 119 ms | 117 / 117 OK, p99 69 ms |
| Production `/v1/health` from outside GitHub (every 10 s) | 247 / 247 OK, max 447 ms | 266 / 266 OK, max 450 ms |
| Production Worker errors during the run | 0 | 0 |

Latencies are measured on GitHub's runners (Azure, US); the Durable Objects ran in SJC, LAX, IAD, EWR, ORD and DFW.
The echo RTT passes the host's Durable Object twice (frame to the viewer, ack back to the host).

Earlier runs: [one generator, 6,000 hosts + 50 sessions](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47584557615)
(100 % success, 98.5 Mbit/s relayed) and a [pipeline check with 1,000 hosts](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47583465769).

## Soak run

[Run 47621688640](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47621688640),
2026-12-06: 18 generators x (8,900 idle hosts + 118 sessions), ramp 1,200 s (07:21:05 to 07:41:05 UTC), hold
7,800 s (to 09:51:05 UTC), presence every 15 s, `waves: 2400:close,4800:silent`, goal 150,000 hosts and 2,000
sessions. Each wave takes 20 % of every generator's idle hosts offline at the same instant; they reconnect with the
app's backoff (1 to 2 s). `close`: the old socket is closed (without a close frame) at the reconnect. `silent`: the
old socket is left open without traffic for 120 s, like a computer that lost its network. Numbers from
`rc-loadtest aggregate` over the 18 result artifacts (the same as the run's own `loadtest-results` summary, apart
from the wave fix below).

| | Soak |
|---|---|
| Generators (Cloudflare location) | 18 on GitHub: IAD 9, LAX 2, MSP 2, PDX 2, SJC 2, DFW 1; a 19th is missing, see below |
| Idle hosts, peak concurrent (target 160,200) | **160,200** |
| Control sockets incl. session hosts, peak | 162,324 |
| WebSockets open, peak | 166,572 |
| Active sessions with traffic, peak (target 2,124) | **2,124** |
| >= 150,000 hosts and >= 2,000 sessions at the same time | **7,975 s** (07:38:10 to 09:51:05 UTC, 5 s samples), minus about 2 s per wave (below) |
| Hosts on the same socket for the whole 7,800 s hold (wave reconnects not counted as drops) | 159,213 of 160,200 |
| Sessions on the same sockets for the whole hold | 2,102 of 2,124 |
| Host connect + auth success per attempt | 99.9996 % (225,480 / 225,481; one HTTP 500) |
| Session pairing success | 100 % (2,153, incl. 29 re-pairings after drops) |
| Presence queries / answers checked / wrong answers | 10,494 / 1,046,662 / 68, see below |
| Connections dropped without a close frame | 1,164 hosts (0.73 % in 2.5 h), 18 session hosts, 29 sessions |
| Largest drop burst | 36 sockets in one second |
| Relay output during the hold | 4.18 Gbit/s |
| Frames host -> viewer sent / not delivered | 539,022,833 / 1,123 |
| Auth, challenge to `ok`: p50 / p95 / p99 | 26 / 54 / 69 ms |
| Online (TCP + TLS + upgrade + auth): p50 / p95 / p99 | 225 / 537 / 992 ms |
| Pairing (viewer connect to both `paired`): p50 / p95 / p99 | 100 / 196 / 225 ms |
| Echo RTT under load, 539 M samples: p50 / p95 / p99 | 28 / 71 / 85 ms |
| Ping to pong: p50 / p99 | 12 / 40 ms |
| Presence, 100 ids: p50 / p95 / p99 | 291 / 798 / 1,362 ms |
| Production `/v1/health` from generator 0 (every 10 s) | 915 / 915 OK, p99 140 ms, max 318 ms |
| Production Worker during the run (Cloudflare analytics, 07:10 to 10:10 UTC) | 3,384 requests, 0 errors; its Durable Objects 0 CPU, memory or internal-limit errors |
| Staging Worker errors (Cloudflare analytics) | 0 |
| Generator resources per 4 vCPU runner | peak RSS 281 to 290 MiB, CPU mean 0.45 cores, highest 5 s sample 1.14 cores |

| Wave (UTC) | Hosts dropped / back online | Recovery per host: p50 / p95 / p99 / max | Back to 160,200 (5 s samples) | Below 150,000 (derived) |
|---|---|---|---|---|
| 1, 08:21:05, `close` | 32,130 / 32,130 | 1.76 / 2.42 / 2.57 / 2.96 s | 5 s | about 1.9 s, lowest about 128,070 |
| 2, 09:01:05, `silent` | 31,986 / 31,986 | 1.73 / 2.37 / 2.42 / 12.4 s | 15 s | about 2.0 s, lowest about 128,210 |

Recovery is measured from the drop to `ok` on the new socket and includes the app's 1 to 2 s backoff; the
relay's part is the online time above. All wave hosts are offline together for at least 1 s, shorter than the 5 s
samples, so the lowest count (hosts before the wave minus hosts dropped) and the time below 150,000 (the recovery
time by which enough hosts were back) are derived from the per-host recovery times, not sampled.

* **Missing generator.** A 19th generator (`--shard 50`, 2,000 idle hosts, no sessions, same schedule) ran on a Mac
  outside GitHub, together with the production probe from outside GitHub and a live error tail of the staging
  Worker. Its result file and both logs did not reach GitHub before that Mac went offline, so none of the numbers
  here include it; the relay carried about 2,000 more hosts than measured. The 18 GitHub generators were all
  planned (`generators: 18`) and all delivered results.
* **Errors.** Three HTTP 500 answers from the staging relay in 2.5 h: one host connect (07:34 UTC) and two presence
  queries (08:00 and 08:50 UTC); the cause is unknown (the error tail is lost with the Mac).
* **Wrong presence answers.** All 68 said "online" for a host that was offline on the generator's side, between
  losing its socket and reconnecting. In a wave the old socket is still open then (`close`: until the reconnect 1
  to 2 s later; `silent`: 120 s), and after a TCP reset the relay may not have seen the loss yet, so "online" is
  the expected answer (inferred; the generator does not record when they happened). None said "offline" for an
  online host.
* **Drops** were spread over the whole run (no minute with more than 78), all TCP resets without a close frame as in
  runs 1 and 2; every host reconnected, and all 160,200 hosts and 2,124 sessions were online at the end of the hold.
* **Aggregator fix.** A wave fires on the 5 s sample grid, so the sample at the wave already missed some of its
  hosts: the job summary showed "hosts before" 159,433 and 159,669 and "back to before" 5 s for both waves. `aggregate` now
  takes the sample before the wave and adds the derived lowest count and time below the goal; the minute table
  lists every minute (it stopped after 60).

## What limited it

* **Nothing on the relay side.** Every generator that could open TCP connections reached its target, the
  Worker reported 0 errors and the Durable Objects 0 CPU, memory or internal-limit errors. The generators had
  headroom too (run 1: about 184 MiB RSS and a load average below 1 on 4 vCPUs per 6,670 sockets). Production was
  not affected (table above).
* **One runner's network in run 2.** Generator 3 stopped at about 4,085 concurrent TCP connections (01:11:40 UTC);
  every new connect from it then timed out (38,133) or was refused (2,819) at the TCP level, while its open sockets
  kept working and the 15 other runners had no failure against the same two Cloudflare addresses at the same
  time. That is a per-destination outbound limit of that runner (about 2,048 ports per address, inferred), not
  Cloudflare. All of run 2's failed attempts, presence timeouts and the 14 failed pairings came from that runner.
  Fix: the workflow now spreads each generator's sockets over more Cloudflare anycast addresses that serve the same
  host by SNI (each checked before use), and every generator records its public IP and Cloudflare location
  ([check run](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47593133483)).
* **Dropped connections** (about 0.11 % of hosts per run) ended without a WebSocket close frame (TCP reset) and
  came in bursts that hit several runners in the same second (run 2: 56 sockets from generators 2, 10 and 13 at
  01:20:47 UTC). The relay never closes a socket without a close code, so these are connection losses on the path,
  most likely single Cloudflare edge servers being restarted (inferred, not visible from outside). Each host
  reconnected within a few seconds, as the app does.
* **Exceptions.** Run 1 recorded 23 to 51 (sampled) uncaught exceptions in WebSocket event handlers, all within
  one minute (00:27 UTC, during the ramp). Run 2, with the same load, had none, also in a live error tail. Their
  message is unknown (Workers Logs were not readable with the available token); whatever they caused is included
  in the counts above.
* **Presence** is the slowest call: one RPC to each of the 100 Durable Objects, most of them hibernated. Answers
  were always correct; p99 was 2.1 to 7.2 s.

Not covered: more than about 167,000 sockets, holds longer than 2 h 10 min, and clients outside the US (all
GitHub generators ran in US Azure regions; the one outside GitHub in the soak left no results).

## Cost

Measured for the staging Worker with Cloudflare's GraphQL analytics (adaptive sampling, a few percent of noise),
at Workers Paid list prices before the monthly included usage:

| Per full run | Run 1 | Run 2 |
|---|---|---|
| Worker requests | 110,687 | 108,302 |
| Durable Object WebSocket message events | 48.0 M | 48.8 M |
| Durable Object upgrades, alarms, RPCs | 0.45 M | 0.45 M |
| Billed Durable Object requests (messages 20:1) | 2.85 M | 2.89 M |
| Durable Object duration | 4,747 GB-s | 5,717 GB-s |
| SQLite rows written | 193,856 | 209,008 |
| Cost at list price | **$0.72** | **$0.75** |

Estimated before the big runs, from a 6,000-host run: $1 per full run, at most $8 if WebSocket messages were
billed 1:1. All load-test runs together came to about $1.6 at list price, most of it inside the plan's included
usage (1 M Durable Object requests, 400,000 GB-s, 50 M rows written, 10 M Worker requests per month).

**Soak run: estimated, not measured.** The staging Worker was deleted before its usage was read, and Cloudflare's
analytics return no Durable Object rows for a deleted Worker (checked on 2026-12-06 for the whole day, which also
covers runs 1 and 2). So the soak's cost is estimated from the generators' exact counts and the per-message numbers
of runs 1 and 2, at the list prices of 2026-12-06 (Durable Objects: $0.15 per million requests, incoming WebSocket
messages 20:1, $12.50 per million GB-s, $1.00 per million rows written; Workers: $0.30 per million requests, $0.02
per million CPU ms, no egress charge):

| Soak (estimate) | |
|---|---|
| Worker requests (generators' count; the sampled analytics show 169,000 to 183,000) | 242,423 |
| Incoming WebSocket messages (frames, acks and auth messages; pings are free) | 1,078 M |
| Billed Durable Object requests (messages 20:1, 0.23 M upgrades, 0.24 M `Limiter` RPCs, 0.23 M alarms, 1.05 M presence RPCs) | 55.7 M |
| Durable Object duration (runs 1 and 2: 99 to 117 GB-s per million messages) | 107,000 to 126,000 GB-s |
| SQLite rows written (about 2 per new id, as in runs 1 and 2) | about 0.35 M |
| Worker CPU (analytics) | 259 s |
| Cost at list price | **about $10.2** ($8.35 requests, $1.3 to 1.6 duration, $0.35 rows, $0.08 Worker) |

Duration, rows and Worker requests stay inside the plan's monthly included usage; the included 1 M Durable Object
requests were already used by the earlier runs, so the soak adds about $8.4 to the bill (estimate). Not included:
the missing generator outside GitHub (2,000 idle hosts, no sessions; well under $0.10 by the unit costs below).

Unit costs from these numbers:

* An idle, connected host costs nothing: keep-alive pings are answered by the WebSocket auto-response (not billed,
  no duration) and its Durable Object hibernates. Each (re)connect costs about $0.8 per million in requests (one
  Worker request, the upgrade, the `Limiter` RPC, the auth-deadline alarm, the auth message at 1/20) plus up to
  $2 per million in rows written (measured: about 2 rows per new id).
* A session at 30 frames/s plus acks is 60 incoming messages/s, or 3 billed requests/s: about $1.6 per 1,000
  session-hours, plus about $0.3 per 1,000 session-hours of duration.
* Presence costs one Durable Object request per id and query; the app polls every 15 s while the device list is
  visible (an open list of 10 devices: about $0.3 a month).
