# RemoteControl protocol (v2)

Two parts:

1. **Relay protocol**: how hosts register their id and how a viewer and a host get a pipe between them. The relay
   only forwards bytes; it never sees passwords, keys, pictures or input.
2. **Session protocol**: end-to-end encrypted messages between viewer and host, the same on every path (relay, LAN,
   Tailscale). Code: `crates/rc-proto`.

Terms: a **host** shares its screen, a **viewer** controls it. Every device has a 9-digit **id** (first digit 1-9)
and a long-term Ed25519 **identity key**.

## 1. Relay

Default relay: `wss://rc-relay.codext.de` (Cloudflare Worker + one Durable Object per device id, `relay/`).
Self-hosting: the same Worker on your own Cloudflare account, or the standalone server `crates/rc-relay` (Docker).
Both implementations follow this section exactly and must pass the same conformance tests
(`crates/rc-relay/tests/conformance.rs`, also runnable against any relay with `RC_RELAY_URL`).

All WebSocket control messages are JSON text frames `{"t": "...", ...}` (`rc_proto::relay`). Session payload is
binary frames, forwarded verbatim. Max frame: 256 KiB (`rc_proto::wire::MAX_PACKET` fits); larger frames are
refused (close 4006).

### HTTP

| Request | Answer |
|---|---|
| `GET /v1/health` | `200 {"ok":true,"version":"2.0.0"}`, with `Access-Control-Allow-Origin: *` |
| `GET /v1/presence?ids=123456789,987654321` (max 100 ids) | `200 {"123456789":{"online":true,"last_seen":1733356800000}, ...}`. `last_seen` is the start (Unix ms) of the UTC day the host was last connected. Unknown or malformed ids: `{"online":false,"last_seen":null}`. More than 100 ids: `400`. Over the rate limit: `429 {"error":"rate_limited"}` |
| anything else | `404` |

Requests with an `Origin` header to `/v1/presence` or to the WebSocket endpoints get `403`. Native clients send
none; this keeps web pages from using their visitors' browsers to scan ids or open sessions.

### Relay host

Signatures name the relay they are made for, so a relay can't replay them on another relay. `<relay-host>` is the
host of the relay URL the client connects to, lowercase, with `:<port>` only when the port is not the scheme's
default (443 for `wss`, 80 for `ws`): `rc-relay.codext.de`, `relay.example.com:8443`, `127.0.0.1:8080`, `[::1]:8080`
(`rc_proto::keys::relay_host`). The relay checks signatures against the `Host` of the request (the Worker:
the request URL's host; rc-relay: the `Host` header without `:80`/`:443`, or `--public-host` when a proxy
rewrites it).

### Host control socket: `GET /v1/host?id=<id>` (WebSocket)

1. Relay sends `{"t":"challenge","nonce":"<base64 of 32 random bytes>"}`.
2. Host sends `{"t":"auth","key":"<base64 Ed25519 public key>","sig":"<base64 signature>","name":"Daniel's Mac","os":"macos","ver":"2.0.0"}`
   where `sig` signs the UTF-8 bytes of `rc-relay-auth-v1:<relay-host>:<id>:<nonce>`
   (`rc_proto::keys::relay_auth_message`). All five fields are strings.
3. Relay verifies the signature (strict Ed25519; small-order keys are refused).
   * No key stored for this id yet: store it (the id is now claimed by this key), answer `{"t":"ok","claimed":true}`.
   * Stored key equals `key`: `{"t":"ok","claimed":false}`.
   * Different key: `{"t":"error","code":"id_taken"}`, close 4001. The host then generates a new id and retries.
   * Bad signature / malformed / no auth within 10 s: `{"t":"error","code":"bad_auth"}`, close 4003.
4. Only one control socket per id: a newly authenticated socket replaces the old one (old gets close 4002 `replaced`).
5. Keep-alive: host sends `{"t":"ping"}` every 25 s, relay answers `{"t":"pong"}` (the Worker answers with
   `setWebSocketAutoResponse`, without waking the Durable Object). `{"t":"ping"}` works on every socket, also
   before auth.
6. Relay -> host when a viewer connects: `{"t":"incoming","sid":"<16 hex>","name":"<viewer name>","os":"<viewer os>","country":"DE"|null}`.
   `name` is cut to 64 characters, `os` to 32. `country` comes from Cloudflare; rc-relay always sends `null`.
   The host answers by opening an accept socket (below). It may ignore it (the viewer times out).

### Viewer session socket: `GET /v1/connect?id=<id>&name=<urlencoded>&os=<os>` (WebSocket)

1. Host offline (no authenticated control socket): `{"t":"error","code":"offline"}`, close 4004.
2. Ten viewers already waiting for this host (not yet paired), or more than 10 connects from the client's IP to
   this id in the last minute (see Limits): `{"t":"error","code":"rate_limited"}`, close 4008.
3. Otherwise the relay creates a `sid`, sends `{"t":"waiting","sid":"<sid>"}` to the viewer and `incoming` to the host.
4. If the host doesn't join within 20 s: `{"t":"error","code":"timeout"}`, close 4005.
5. When paired, both sockets get `{"t":"paired"}`. From then on every binary frame from one side is forwarded to the
   other unchanged and in order. Text frames after pairing: `{"t":"ping"}` gets `{"t":"pong"}`, others are ignored.
6. When either side closes, the relay closes the other with 4010 `peer_left`.

### Host session socket: `GET /v1/accept?id=<id>&sid=<sid>&sig=<base64url signature>` (WebSocket)

`sig` signs `rc-relay-accept-v1:<relay-host>:<id>:<sid>` (`rc_proto::keys::relay_accept_message`) with the identity
key stored for `id` (base64url, no padding, because it is in a query string). Unknown/expired/already paired sid or
bad signature: `{"t":"error","code":"bad_auth"}`, close 4003. On success both sockets of the pair get
`{"t":"paired"}`.

Malformed id on any WebSocket endpoint: `{"t":"error","code":"bad_request"}`, close 4006.

### Limits

Counted per client IP; IPv6 addresses count per /48.

| What | Limit |
|---|---|
| `/v1/connect`, all ids together | 60 per minute |
| `/v1/connect` to one id | 10 per minute |
| `/v1/host` + `/v1/accept` together | 120 per minute |
| `/v1/presence` | 30 per minute |
| Viewers waiting for one host (per id, all IPs) | 10 at a time |

WebSocket requests over a limit get `{"t":"error","code":"rate_limited"}`, close 4008; presence gets `429`.

* Cloudflare relay: the per-IP limits over all ids are kept by one `Limiter` Durable Object per client IP (token
  buckets in memory); Workers Rate Limiting in front of it only sheds floods. The per-id limits live in the id's
  Durable Object.
* rc-relay: all limits are exact (token buckets). In addition: at most 5 new ids per IP per hour (more:
  `rate_limited`, 4008), at most 64 open WebSockets per IP (more: HTTP `429`), a global connection cap, and
  refusals of unauthenticated requests (`bad_auth`, `id_taken`, `bad_request`, `rate_limited`) are sent after
  ~3 s. Behind a reverse proxy it reads the client IP from the last `X-Forwarded-For` entry (`--trust-proxy`).

### What the relay keeps

* Stored per id: the public key that claimed it and `last_seen` as a UTC day. Nothing else is stored.
* No logs of connections, IP addresses, ids or names. The Worker has Cloudflare invocation logs turned off and logs
  only unexpected errors, without request details. Cloudflare itself still sees the traffic as the network
  operator (TLS ends at Cloudflare; session content stays end-to-end encrypted).
* In memory only, for rate limiting: the Worker keeps, per host, a 32-bit hash of each viewer IP for one minute
  (with the host's control socket) and per-IP token buckets (in the `Limiter` Durable Object of that IP, and in
  Workers Rate Limiting counters). rc-relay keeps per-IP counters for up to an hour (new ids) and open socket
  counts.
* Viewer `name`/`os` are passed to the host and not kept.

### Scaling notes (Cloudflare)

* One Durable Object per device id (`idFromName(id)`); it holds that host's control socket and its live sessions.
  Thousands of idle hosts cost nothing thanks to WebSocket hibernation; each session only touches its host's DO.
* `presence` fans out to the DOs of the requested ids (max 100), and is rate limited per IP.
* Measured with 100,000+ concurrent hosts and 1,000+ active sessions: `docs/SCALING.md`.

## 2. Session

### Packets

```
handshake packet: [0x01][postcard(Handshake)]
sealed packet:    [0x02][counter u64 LE][ChaCha20-Poly1305(ciphertext + tag)]
```

On the relay one packet = one binary WebSocket frame. On a direct TCP link each packet is prefixed with its length
(u32 BE).

### Handshake

`PROTO_VERSION` = 2; a peer with another version gets `Error::Version`. Exact key schedule:
`crates/rc-proto/src/handshake.rs`.

```
viewer -> host   ClientHello { proto, info, commit, password: bool }
host   -> viewer ServerHello { proto, info, host_key, eph, spake: [B_onetime, B_permanent] or [], sig }
viewer -> host   ClientAuth  { eph, spake: [A_onetime, A_permanent] or [], proofs, viewer_key, sig }
host   -> viewer sealed Msg::AuthOk | sealed Msg::AwaitingApproval | Handshake::Error
```

* **Commitment.** The viewer first sends only `commit = SHA256("rc/v2/commit" || eph || spake msgs)` and reveals
  its X25519 `eph` and SPAKE2 messages in ClientAuth. The host checks them against the commitment before it
  computes anything. The host's values are fixed (and signed) before the viewer's are known, and the viewer's
  before the host's: neither side, nor a relay in the middle, can grind its values to steer the shared code.
* **Transcript.** `th = SHA256("rc/v2/transcript" || ClientHello || ServerHello without sig)`; the host signs
  `"rc/v2/server-sig" || th` with its identity key. `th2 = SHA256("rc/v2/transcript2" || th || commit)` salts the
  key derivation: `HKDF(salt = th2, ikm = dh || spake key)`.
* **Viewer identity.** The viewer signs `"rc/v2/client-sig" || th2 || proofs` with its own Ed25519 identity key
  (`viewer_key`). The host shows its fingerprint and whether this device (claimed id + key) was approved on this
  computer before ("known device"). Names from the other side are shown without control or bidi override
  characters and cut to 64 characters.
* **Passwords.** SPAKE2 per slot (one-time password compared lowercase, permanent password exact). The relay can't
  learn or brute-force passwords offline. Each slot's proof is `HKDF-Expand(prk, "rc/v2/proof")`.
* **No password: approval.** The host shows a prompt with a 6-digit code (`SAS`, derived from the DH secret of both
  sides' ephemeral keys and both transcripts); the viewer shows the same code while it waits. Only without a
  password may the host choose approval: a viewer that offered a password accepts only password keys, and aborts
  when `AuthOk.mode` differs from the mode its keys proved, or when an approval arrives without `AwaitingApproval`
  first.
* **Second factor (v2.0.2).** A host can require a code from an authenticator app (TOTP, RFC 6238: HMAC-SHA1, 6
  digits, 30 s, one step of drift either side) for sessions with the permanent password. Its first sealed message is
  then `SecondFactorRequired { wrong: false }` instead of `AuthOk`. A viewer that can answer sends `Features` with
  `second-factor` at once and later `SecondFactor { code, trust }`; the host answers `SecondFactorRequired { wrong:
  true }` or `AuthOk`. A viewer that stays silent for 5 s (2.0 drops the message) gets `Bye { "error: ..." }` with
  the reason. Wrong codes count toward the password limit below; a code works once; the viewer has 2 minutes.
  `trust: true` makes the host skip the code for this viewer key for 30 days (the host user can forget all trusted
  keys; a new secret forgets them too). The one-time password and approvals never ask for a code.
* **Approved devices only (host setting).** The host may let the permanent password connect unattended only from
  viewer keys its user approved before. For any other key the host first sends `AwaitingApproval`, shows the prompt
  and then sends `AuthOk { mode: Password }`. Viewers since 2.0 accept this order, so it needs no new message.
* **Host key pinning.** The viewer pins the host key per id (trust on first use) only after a password session or
  an approval with the code shown, and refuses a changed key unless the user confirms.
* **Limits.** Wrong passwords: 5 failures per 10 minutes, then `LockedOut` for 5 minutes. Each attempt is reserved
  before the handshake work, so parallel guesses count too (`failures + in-flight >= 5` is refused). A one-time
  password works once: it is replaced the moment it is used. Approval requests: one open request per viewer key,
  three in total (`Busy`); after a decline or timeout the same key is refused (`Denied`) for 60 s.

### Encryption

ChaCha20-Poly1305, one key per direction, nonce = 4 zero bytes + counter LE, AAD = `[0x02][counter]`. Counters
are gapless per direction: a receiver accepts only `last + 1` and ends the session on a gap or a replay, except
right after a path fell back (packets lost with a dead direct link). Messages above 192 KiB are split into
fragments (first plaintext byte: 1 = more, 0 = last).

### Messages

`rc_proto::msg::Msg`, postcard encoded. Flow:

1. Host: `AuthOk` (or `AwaitingApproval`, then `AuthOk` / `Bye`), then `HostInfo`, `VideoConfig`, key frame.
2. Video: `VideoFrame` (H.264 Annex B). The viewer answers every frame (cumulatively) with `VideoAck { seq }`. The
   host limits what is unacknowledged and skips capturing (never drops encoded frames) while the window is full:
   * frames: `clamp(ceil(srtt * fps) + 1, 3, max(12, fps / 5))` (srtt from `Ping`/`Pong`, fps = current target),
     so long paths still get the full frame rate;
   * bytes: at most `1.5 * delivery_rate * base_delay`, where the delivery rate is the 2 s windowed maximum of
     per-ack samples (bytes acknowledged while the frame was in flight / its ack delay) and the base delay is the
     ack delay of a frame sent while nothing else was in flight (no queueing in it). Two frames may always be in
     flight. A base delay older than 10 s is re-measured by letting the window drain once. This keeps a slow
     uplink from building a queue: delay stays near RTT plus a few frame transmission times.

   The bitrate adapts (AIMD) to frame-ack delay above the base delay, stalls on the byte limit and measured
   throughput. Waiting on the frame limit (a round trip already holds its frames) is no reason to back off.
   Unchanged screens send nothing.

   Frame rate: `SetQuality { max_fps }` caps it (0 = no cap; viewers before 2.0.2 send 60). The host streams at
   `min(max_fps, preset limit, refresh rate of the shared display)`: Speed and Balanced allow up to 240 fps, Quality
   30; a display that reports no refresh rate counts as 60 Hz. Above 60 fps only while the link keeps up: after a
   bitrate back-off the host paces frames at 60 fps for 10 s. The bitrate limit is 1.5 x the preset's above 60 fps.
3. Cursor: sent separately (`CursorPos`, `CursorShape`/`CursorRef`); the viewer draws it locally for zero-latency
   pointer feel.
4. Input: viewer sends `MouseMove`/`MouseButton`/`Wheel`/`Key`/`Text`; the host ignores input without the control
   permission. `ReleaseAll` when the viewer window loses focus.
5. Files: `FileOffer` -> `FileAccept` -> `FileChunk` (at most 64 KiB) with `FileAck` every 1 MiB (window 4 MiB)
   -> `FileEnd`. At most 4 transfers per direction at once. The host checks the files permission on every file
   message and allows only paths inside the user's home folder (and the downloads folder), after resolving links,
   never hidden entries or secret / autostart folders (`Library` on macOS, `AppData` on Windows), and never
   overwrites a file (`name (1).ext`).
6. Audio (only while the viewer asked for it with `SetAudio` and has the audio permission): `AudioConfig
   { sample_rate: 48000, channels: 2 }`, then `AudioFrame { ts_us, opus }`, 20 ms Opus frames at about 96 kbit/s.
7. `Ping`/`Pong` every 2 s for RTT.
8. Optional features (v2.0.2). New messages are appended to `Msg`, so their wire index never changes the older ones;
   a 2.0 peer cannot decode them and drops them (it logs and continues). The host sends `Features { list }` right
   after `HostInfo`; the viewer answers with its own `Features`. A peer that sent none is treated as 2.0: the viewer
   offers nothing that needs a feature.
   * `restart`: viewer `Restart` -> host `ActionResult { action: "restart", error: None }`, then the host restarts
     (`error: Some(..)` if it can't). `lock`: viewer `LockScreen` -> host locks its screen and answers
     `ActionResult { action: "lock", .. }`. Both need the control permission (`error: "permission denied"`).
   * `autostart`: the host app starts with the user's login, so a viewer can reconnect after a restart. After a
     confirmed restart the viewer polls `/v1/presence` (every 4 s) until the host went offline and is online again,
     then connects as usual.
   * `login-screen` (v2.1): nobody is logged in there. Only view and control; the host has no `lock`.
   * Handover (v2.1): when the app and the login screen host of a computer take turns, the one that steps back ends
     its sessions with `Bye { "handover" }`. The viewer polls the presence and connects again when the other one is
     online under the same id and key. Older viewers show that the other side ended the session.
   * `wake-info`: the host sends `WakeInfo { macs }` after `Features` (see 9).
   * `second-factor` (viewer): it can answer `SecondFactorRequired` (see the handshake).
   * Hosts may lock their screen when the last session ends (a local setting, no message).
9. Wake-on-LAN: a host with `wake-info` sends `WakeInfo { macs }` after `Features`: the MAC addresses (6 bytes each)
   of its physical Ethernet and Wi-Fi adapters, connected ones first, at most 8, possibly none. Loopback, VPN,
   Tailscale, Docker, bridge and virtual machine adapters are left out where the OS tells them apart, and so are idle
   adapters with a locally administered address. The viewer keeps at most 8 unicast, non-zero addresses; the app
   stores them with the saved device. To wake it, the app sends a magic packet (6 x `0xFF`, then the address 16
   times) by UDP broadcast to `255.255.255.255:9` and to the directed broadcast of each local IPv4 network on ports 9
   and 7, three times (`rc_engine::wake`). Nothing relays these packets: they only reach a computer on the viewer's
   own local network, and only if wake-on-LAN is enabled in its firmware and OS.

### Direct path (LAN, Tailscale)

1. After `AuthOk` the host listens on TCP (port 21118, else random) only on the addresses it offers, and sends
   `Candidates { addrs }`: its LAN and Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48) addresses, never public
   ones. The listener is shared by all sessions and closed when the last one ends.
2. The viewer connects to all candidates in parallel (1.5 s timeout). The first connection proves its session
   without revealing the session's direct tag (derived from the session keys):

   ```
   viewer -> host: "RCD2" || route_id         route_id = SHA256("rc/v2/direct-route" || direct_tag)[..16]
   host -> viewer: nonce (16 random bytes)
   viewer -> host: HMAC-SHA256(direct_tag, "rc/v2/direct-proof" || nonce)
   ```

   The host closes connections with an unknown route id or a wrong proof, keeps at most 32 connections in this
   state and gives each 2 s.
3. Both sides exchange a sealed `Ping`/`Pong` over the new link, sealed with a probe key
   (`SHA256("rc/v2/probe-key" || direction key)`) and its own counter, so the main counters stay gapless. Then each
   side sends `SwitchPath` as its last message on the relay and continues on the direct link. A receiver keeps
   reading the relay until it got the peer's `SwitchPath` and buffers direct packets meanwhile, so message order
   is kept.
4. If the direct link breaks, both fall back to the relay the same way. The relay stays open for the whole session.
   Control messages (chat, input, file control, settings) sent on the direct link in the last 15 s are sent again
   on the relay as `Resent { counter, msg }`; the receiver drops those at or below the last counter it processed.
   The viewer dials the direct path again after 2 s, 5 s, 15 s, then every 60 s.
