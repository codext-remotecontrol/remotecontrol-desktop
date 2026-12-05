# RemoteControl protocol (v1)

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

## 2. Session

### Packets

```
handshake packet: [0x01][postcard(Handshake)]
sealed packet:    [0x02][counter u64 LE][ChaCha20-Poly1305(ciphertext + tag)]
```

On the relay one packet = one binary WebSocket frame. On a direct TCP link each packet is prefixed with its length
(u32 BE).

### Handshake

See `crates/rc-proto/src/handshake.rs` for the exact key schedule.

```
viewer -> host   ClientHello { proto, info, eph (X25519), spake: [A_onetime, A_permanent] or [] }
host   -> viewer ServerHello { proto, info, host_key, eph, spake: [B_onetime, B_permanent], sig }
viewer -> host   ClientAuth  { proofs }
host   -> viewer sealed Msg::AuthOk | sealed Msg::AwaitingApproval | Handshake::Error
```

* With a password: SPAKE2 per slot (one-time password compared lowercase, permanent password exact). The relay can't
  learn or brute-force passwords offline.
* Without a password: the host shows an approval prompt with a 6-digit code; the viewer shows the same code.
* The host signs the transcript with its identity key; the viewer pins the host key per id (trust on first use)
  and refuses a changed key unless the user confirms.
* Wrong passwords: the host allows 5 failures per 10 minutes, then answers `LockedOut` for 5 minutes.

### Encryption

ChaCha20-Poly1305, one key per direction, nonce = 4 zero bytes + counter LE, AAD = `[0x02][counter]`. Receivers
accept only increasing counters. Messages above 192 KiB are split into fragments (first plaintext byte: 1 = more,
0 = last).

### Messages

`rc_proto::msg::Msg`, postcard encoded. Flow:

1. Host: `AuthOk` (or `AwaitingApproval`, then `AuthOk` / `Bye`), then `HostInfo`, `VideoConfig`, key frame.
2. Video: `VideoFrame` (H.264 Annex B). The viewer answers every frame with `VideoAck { seq }`. The host keeps at
   most 3 unacknowledged frames in flight and skips capturing (never drops encoded frames) while the window is full,
   and adapts the bitrate (AIMD) to the measured throughput and RTT. Unchanged screens send nothing.
3. Cursor: sent separately (`CursorPos`, `CursorShape`/`CursorRef`); the viewer draws it locally for zero-latency
   pointer feel.
4. Input: viewer sends `MouseMove`/`MouseButton`/`Wheel`/`Key`/`Text`; the host ignores input without the control
   permission. `ReleaseAll` when the viewer window loses focus.
5. Files: `FileOffer` -> `FileAccept` -> `FileChunk` (64 KiB) with `FileAck` every 1 MiB (window 4 MiB) -> `FileEnd`.
6. `Ping`/`Pong` every 2 s for RTT.

### Direct path (LAN, Tailscale)

1. After `AuthOk` the host listens on TCP (port 21118, else random) and sends `Candidates { addrs }`: its LAN and
   Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48) addresses.
2. The viewer connects to all candidates in parallel (1.5 s timeout) and sends `RCD1` + the 16 byte direct tag
   (derived from the session keys). The host accepts only tags of live sessions.
3. Both sides exchange a sealed `Ping`/`Pong` over the new link. Then each side sends `SwitchPath` as its last
   message on the relay and continues on the direct link. A receiver keeps reading the relay until it got the
   peer's `SwitchPath` and buffers direct packets meanwhile, so message order is kept.
4. If the direct link breaks, both fall back to the relay the same way. The relay stays open for the whole session.
