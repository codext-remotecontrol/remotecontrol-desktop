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
Both implementations follow this section exactly and must pass the same conformance tests.

All WebSocket control messages are JSON text frames `{"t": "...", ...}` (`rc_proto::relay`). Session payload is
binary frames, forwarded verbatim. Max binary frame: 256 KiB (`rc_proto::wire::MAX_PACKET`); larger frames are
refused (close 4006).

### HTTP

| Request | Answer |
|---|---|
| `GET /v1/health` | `200 {"ok":true,"version":"2.0.0"}` |
| `GET /v1/presence?ids=123456789,987654321` (max 100 ids) | `200 {"123456789":{"online":true,"last_seen":1733400000000}, ...}` (unknown ids: `{"online":false,"last_seen":null}`) |
| anything else | `404` |

CORS: `Access-Control-Allow-Origin: *` on the HTTP endpoints.

### Host control socket: `GET /v1/host?id=<id>` (WebSocket)

1. Relay sends `{"t":"challenge","nonce":"<base64 of 32 random bytes>"}`.
2. Host sends `{"t":"auth","key":"<base64 Ed25519 public key>","sig":"<base64 signature>","name":"Daniel's Mac","os":"macos","ver":"2.0.0"}`
   where `sig` signs the UTF-8 bytes of `rc-relay-auth-v1:<id>:<nonce>` (`rc_proto::keys::relay_auth_message`).
3. Relay verifies the signature.
   * No key stored for this id yet: store it (the id is now claimed by this key), answer `{"t":"ok","claimed":true}`.
   * Stored key equals `key`: `{"t":"ok","claimed":false}`.
   * Different key: `{"t":"error","code":"id_taken"}`, close 4001. The host then generates a new id and retries.
   * Bad signature / malformed / no auth within 10 s: `{"t":"error","code":"bad_auth"}`, close 4003.
4. Only one control socket per id: a newly authenticated socket replaces the old one (old gets close 4002 `replaced`).
5. Keep-alive: host sends `{"t":"ping"}` every 25 s, relay answers `{"t":"pong"}` (the Worker answers with
   `setWebSocketAutoResponse`, without waking the Durable Object).
6. Relay -> host when a viewer connects: `{"t":"incoming","sid":"<16 hex>","name":"<viewer name>","os":"<viewer os>","country":"DE"|null}`.
   The host answers by opening an accept socket (below). It may ignore it (the viewer times out).

The relay stores per id: the public key, `last_seen` (updated on auth and on disconnect). Nothing else.

### Viewer session socket: `GET /v1/connect?id=<id>&name=<urlencoded>&os=<os>` (WebSocket)

1. Host offline (no authenticated control socket): `{"t":"error","code":"offline"}`, close 4004.
2. Rate limit: more than 30 connects per minute to one id, or more than 10 per minute from one IP to one id:
   `{"t":"error","code":"rate_limited"}`, close 4008.
3. Otherwise the relay creates a `sid`, sends `incoming` to the host and `{"t":"waiting","sid":"<sid>"}` to the viewer.
4. If the host doesn't join within 20 s: `{"t":"error","code":"timeout"}`, close 4005.
5. When paired, both sockets get `{"t":"paired"}`. From then on every binary frame from one side is forwarded to the
   other unchanged and in order. Text frames after pairing: `{"t":"ping"}` gets `{"t":"pong"}`, others are ignored.
6. When either side closes, the relay closes the other with 4010 `peer_left`.

### Host session socket: `GET /v1/accept?id=<id>&sid=<sid>&sig=<base64url signature>` (WebSocket)

`sig` signs `rc-relay-accept-v1:<id>:<sid>` with the identity key stored for `id` (base64url, no padding, because
it is in a query string). Unknown/expired sid or bad signature: `{"t":"error","code":"bad_auth"}`, close 4003.
On success both sockets of the pair get `{"t":"paired"}`.

### Scaling notes (Cloudflare)

* One Durable Object per device id (`idFromName(id)`); it holds that host's control socket and its live sessions.
  Thousands of idle hosts cost nothing thanks to WebSocket hibernation; each session only touches its host's DO.
* `presence` fans out to the DOs of the requested ids (max 100).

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
   * frames: `clamp(ceil(srtt * fps) + 1, 3, 12)` (srtt from `Ping`/`Pong`, fps = current target), so long paths
     still get the full frame rate;
   * bytes: at most `1.5 * delivery_rate * base_delay`, where the delivery rate is the 2 s windowed maximum of
     per-ack samples (bytes acknowledged while the frame was in flight / its ack delay) and the base delay is the
     ack delay of a frame sent while nothing else was in flight (no queueing in it). Two frames may always be in
     flight. A base delay older than 10 s is re-measured by letting the window drain once. This keeps a slow
     uplink from building a queue: delay stays near RTT plus a few frame transmission times.

   The bitrate adapts (AIMD) to frame-ack delay above the base delay, window stalls and measured throughput.
   Unchanged screens send nothing.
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
