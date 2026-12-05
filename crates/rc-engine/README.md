# rc-engine

Session engine of RemoteControl 2.0: the **host service** (this computer is shared), **viewer sessions** (control
another computer) and the transports between them (relay WebSocket, direct TCP over LAN / Tailscale). Async on
tokio; capture, encoding, decoding, input and clipboard run on dedicated threads.

The desktop app (`apps/desktop/src-tauri`) implements `docs/APP_API.md` as thin glue over this crate. Every type in
`rc_engine::api` serializes to exactly the JSON the UI expects, so events and command arguments pass through
unchanged.

## Quick start

```rust
use rc_engine::*;

// Once at startup (inside the tokio runtime)
let identity = Identity::load_or_create(&data_dir)?;           // id + Ed25519 key, identity.json (0600)
let known_hosts = KnownHosts::load(&data_dir);                 // pinned host keys, known_hosts.json
let host = HostService::start(identity, Platform::system(), host_config, Arc::new(move |ev: HostEvent| {
    // forward to Tauri events, see the table below
}));

// Viewer: `connect`
let mut opts = ViewerOptions::new(&relay_url, &id);
opts.password = password;
opts.known_hosts = known_hosts.clone();
let session = ViewerSession::connect(opts, Platform::system());
// `session_attach`: route events and video to the window's channels
let snapshot = session.attach(
    Arc::new(move |ev: SessionEvent| { events_channel.send(ev).ok(); }),
    Arc::new(move |buf: Vec<u8>| { video_channel.send(buf).ok(); }),
);
```

## Host side

`HostService` (cheap to clone):

| App API | Engine |
|---|---|
| `app_state` | `host.state()` -> `HostState { device_id, relay: RelayStatus, one_time_password, permanent_password_set, sessions, pending }` |
| `update_settings` | `host.set_config(HostConfig)` (relay URL / name changes reconnect, `direct.enabled = false` closes the listener) |
| `refresh_one_time_password` | `host.refresh_one_time_password()` |
| `set_permanent_password` | `host.set_permanent_password(Option<String>)` |
| `incoming_get` | `host.incoming(request_id)` -> `IncomingRequest` (viewer name/os/device id, SAS, default permissions) |
| `incoming_respond` | `host.respond(request_id, accept, Option<Permissions>)` |
| `host_session_update` | `host.set_permissions(session_id, Permissions)` (live, sends `PermissionsChanged`) |
| `host_session_disconnect` | `host.disconnect(session_id)` |
| `host_chat` | `host.chat(session_id, text)` |
| Quit | `host.shutdown().await` (all sessions get `Bye`) |

`HostConfig`: `relay_url`, `device_name`, `accept_mode` (`Ask` / `PasswordOnly` / `Off`), `one_time_password`
(slot on/off), `permanent_password`, `default_permissions`, `direct: DirectConfig { enabled, port (21118, falls back to
random), gather_interfaces, extra_addrs, offer_delay }`, `downloads_dir`, `approval_timeout` (60 s), `app_version`.

Events (`HostEvent`, delivered to the callback; never block in it):

| Event | Tauri |
|---|---|
| `StateChanged` | re-emit `app-state` from `host.state()` |
| `IdChanged { id }` | the relay said `id_taken`; a new id was generated and saved (also a `StateChanged`) |
| `IncomingRequest { request_id }` | `incoming-request`, open window `incoming-<requestId>` |
| `IncomingCancelled { request_id }` | `incoming-cancelled` (viewer left, or nobody answered within `approval_timeout`) |
| `SessionStarted / SessionChanged(HostSession)`, `SessionEnded { session_id, reason }` | `app-state`, tray, `host-overlay` |
| `Chat { session_id, from, text, ts }` | `host-chat` |
| `File { session_id, transfer }` | `host-file` |
| `SessionError { session_id, message }` | show the message (no screen recording permission, Wayland, ...); the session ends and the viewer gets the same text |

Behaviour:

* Relay control socket `/v1/host`: challenge/auth, `{"t":"ping"}` every 25 s (dead after 60 s without pong),
  reconnect with jittered exponential backoff (1 s .. 30 s). `relay.status`: `connecting` while dialing, `online`,
  `offline` (with `error`) while waiting to retry, `error` for auth problems or when another instance took the id.
* Each `incoming` opens `/v1/accept` and runs the handshake with password slots `[one-time, permanent]`.
  5 wrong passwords within 10 min lock passwords out for 5 min (`LockedOut`). Approval requests show the SAS.
* Any number of concurrent sessions; each has its own capture pipeline, cursor, input and clipboard threads.

## Viewer side

`ViewerSession` (cheap to clone, all methods non-blocking):

| App API | Engine |
|---|---|
| `connect` | `ViewerSession::connect(ViewerOptions, Platform)`; `session.session_id()` |
| `session_attach` | `session.attach(EventSink, VideoSink) -> SessionSnapshot` (also requests a key frame) |
| `session_input` | `session.input(Vec<InputEvent>)` (consecutive moves are coalesced) |
| `session_command` | `session.command(SessionCommand)` |
| `session_retry_with_password` | `session.retry_with_password(pw)` (reconnects the same session) |
| `accept_host_key_change` | `session.accept_host_key_change()` (pins the presented key, reconnects) |

`ViewerOptions`: `relay_url`, `device_id`, `password`, `name`, `own_device_id`, `known_hosts`, `direct`,
`decode_mode`, `clipboard_sync`, `quality`, `max_fps`, `downloads_dir`, `reconnect`.

* Status: `connecting` -> `handshaking` -> (`awaiting-approval` with `sas`) -> `connected`; `closed` carries a
  `CloseCode` (`offline`, `wrong-password`, `locked-out`, `denied`, `password-required`, `host-key-changed`,
  `timeout`, `version`, `network`, `peer-left`, `closed-by-host`, `closed-by-me`). After `closed` the session waits
  for `retry_with_password` / `accept_host_key_change`; drop it or call `disconnect` to end it.
* Sessions with a password reconnect by themselves after network failures (`reconnecting`, up to 6 tries in 60 s).
* Host keys are pinned per id on first successful login (TOFU). A different key closes with `host-key-changed`;
  `session.offered_fingerprint()` shows the new one.
* Video goes to the `VideoSink` in the APP_API layouts (`rc_engine::video::{webcodecs_packet, native_packet,
  parse_header}`); the engine acknowledges each frame after the sink returned. `decode-mode: native` decodes with
  `Platform::open_decoder` on a separate thread and delivers I420. Before the first `attach`, frames are dropped
  (and acknowledged) and a key frame is requested on attach.
* `stats` once per second: `fps`, `kbps` (all received bytes), `rttMs` (0.01 ms resolution, 0 until measured),
  `path`, `encoder` (sent by the host).
* `SessionSnapshot` also carries `code` / `reason` once closed, so a window that attaches late sees why.

## Other entry points

* `rc_engine::relay::check(url)` -> `RelayCheck` (`test_relay`), `rc_engine::relay::presence(url, ids)` (`presence`).
* `KnownHosts::{get, fingerprint, pin, forget}` for the address book's `fingerprint` and "forget device".
* `Platform::system()` (rc-media backends) and `Platform::synthetic()` / `Platform::synthetic_with(SyntheticOptions)`
  (test pattern, pass-through encoder, recording injector, in-memory clipboard) for tests and `rc-cli --synthetic`.

## Transports and paths

One encrypted channel per session (`src/channel.rs`) runs over the paired relay socket plus at most one direct
TCP link:

* **Sending**: three lanes, control (input, acks, cursor, chat) > video > bulk (file chunks). One sender task seals a
  message only when the current link's writer has room (queue of one message), so counters follow wire order and a
  file transfer delays video by at most one 64 KiB chunk. Each link has its own reader and writer task; writes time
  out (dead links are detected).
* **Direct path**: after `AuthOk` the host offers `Candidates` (its LAN, Tailscale and global IPv6 addresses on the
  shared listener, port 21118 or random). The viewer dials all in parallel (1.5 s), the first connection that
  answers sends `RCD1` + direct tag; the listener routes it by tag. Each side probes the link with a sealed
  `Ping { nonce }` / `Pong`, then sends `SwitchPath` as its last message on the relay and continues on the direct
  link. Receivers keep reading the relay until the peer's `SwitchPath` and buffer the direct link meanwhile, so
  order is kept. Probe packets are opened with a separate per-link opener and never disturb the main counter.
* **Fallback**: if the direct link closes, fails to write or is silent for 6 s, both sides continue on the relay
  (`SwitchPath { to: None }`). The video window is reset with a key frame, file senders resend from the last
  acknowledged offset, receivers repeat their position, and the host releases pressed keys. The relay stays open
  for the whole session (keep-alive pings every 25 s).
* Ping/Pong every 2 s (RTT); a session silent for 15 s is closed.

## Clipboard

Polled every 500 ms on a per-session thread using the platform's change token (cheap on macOS), only changes are
sent, content from the peer is written immediately and never echoed back. Text up to 4 MiB on the control lane, PNG
images up to 16 MiB on the bulk lane. Host: needs the clipboard permission; viewer: `clipboard-sync` command.

## Video pipeline (host)

Dedicated capture + encode thread per session. At most 3 frames unacknowledged; while the window is full nothing
is captured (encoded frames are never dropped). `Unchanged` screens send nothing; a key frame requested on a static
screen reopens the capture to get a fresh picture. Key frames on session start, request, display switch, size
change and path fallback. The encoded picture never exceeds 3840x2160 (the capture width is reduced for portrait
and ultrawide displays). `Captured::Timeout` and `Captured::Unchanged` send nothing. `MediaError::Permission` /
`Unsupported` from the capture or encoder end the session with the backend's message on both sides
(`HostEvent::SessionError`, viewer `closed` with `closed-by-host` and that reason); other errors are retried. A display
that disappears falls back to display 0 (primary). AIMD bitrate from frame-ack delay, window stalls and measured throughput, starting at
4 Mbps:

| Quality | max width | fps | max bitrate |
|---|---|---|---|
| Speed | 1600 | 60 | 8 Mbps |
| Balanced | 1920 | 60 | 16 Mbps |
| Quality | native up to 3840 | 30 | 30 Mbps |

## Files

`FileOffer` -> `FileAccept` -> 64 KiB `FileChunk`s, at most 4 MiB unacknowledged, `FileAck` every 1 MiB and once more
after the file is in place -> `FileEnd`. Data goes to a hidden `.name.<id>.rcpart` first and is renamed to a unique
name (`name (1).ext`). Names are sanitized. Hosts accept, serve (`FetchFile`) and list (`ListDir`, `''` = home)
only with the files permission.

## Tests

`cargo test -p rc-engine` runs unit tests plus end-to-end tests with synthetic media over a small in-test relay
(`tests/common/relay.rs`, PROTOCOL.md section 1): `auth`, `video_input`, `files_chat`, `paths`, `lifecycle`,
`measure` (prints frame rate and capture-to-viewer latency with `--nocapture`). `with_rc_relay` runs the main
scenarios against the real relay server (`crates/rc-relay`) in-process. `cargo test -p rc-cli` runs the `rc-cli`
binary against both relays.

Live check against the production relay:

```sh
rc-cli host --synthetic --password pw &           # prints ID and one-time password
rc-cli connect <id> --password pw --frames 300 --synthetic [--no-direct]
```
