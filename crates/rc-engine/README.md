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
opts.identity = Some(identity.clone());                        // signs the handshake: the host recognises us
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
| `incoming_get` | `host.incoming(request_id)` -> `IncomingRequest` (viewer name/os/claimed device id, key fingerprint, `known_device`, SAS, default permissions) |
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
  5 wrong passwords within 10 min lock passwords out for 5 min (`LockedOut`); attempts are reserved before the
  handshake, so parallel guesses count. The one-time password is replaced as soon as it was used
  (`StateChanged`). Approval requests show the SAS; one open request per viewer key and three in total (`Busy`),
  and a viewer that was declined or not answered is refused for 60 s.
* Viewers sign the handshake with their identity key. `HostSession` / `IncomingRequest` carry its fingerprint and
  `known_device` (this claimed id + key was approved here before; stored in `known_viewers.json` next to
  `identity.json`). Names are cleaned of control / bidi characters and cut to 64 characters.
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

`ViewerOptions`: `relay_url`, `device_id`, `password`, `name`, `own_device_id`, `identity` (`None` = a throwaway key
for this session), `known_hosts`, `direct`, `decode_mode`, `clipboard_sync`, `quality`, `max_fps`, `downloads_dir`,
`reconnect`.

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
* `record` (`SessionCommand::Record { enabled, dir }`) writes the received H.264 to MP4 without re-encoding
  (`src/recorder.rs`, `src/mp4.rs`; video only). It starts at the next key frame, keeps going through reconnects,
  continues in `<name> (2).mp4` when the picture size or encoder changes, and is completed on stop, `closed`,
  `disconnect` or drop (`wait_ended` returns after the last file is written). `recording` events report the file,
  size and duration.

## Other entry points

* `rc_engine::relay::check(url)` -> `RelayCheck` (`test_relay`), `rc_engine::relay::presence(url, ids)` (`presence`).
* `KnownHosts::{get, fingerprint, pin, forget}` for the address book's `fingerprint` and "forget device".
* `wake::send(macs)` sends wake-on-LAN packets (`wake_device`); `screenshot::save(dir, host, png)` writes a session
  screenshot (`save_screenshot`); `totp` checks authenticator codes (`second_factor_*`).
* `HostService::{approved_devices, forget_approved_device, forget_trusted_devices}` for the security settings.
* `Platform::system()` (rc-media backends) and `Platform::synthetic()` / `Platform::synthetic_with(SyntheticOptions)`
  (test pattern, pass-through encoder, recording injector, in-memory clipboard) for tests and `rc-cli --synthetic`.

## Transports and paths

One encrypted channel per session (`src/channel.rs`) runs over the paired relay socket plus at most one direct
TCP link:

* **Sending**: three lanes, control (input, acks, cursor, chat) > video > bulk (file chunks). One sender task seals a
  message only when the current link's writer has room (queue of one message), so counters follow wire order and a
  file transfer delays video by at most one 64 KiB chunk. Each link has its own reader and writer task; writes time
  out (dead links are detected).
* **Direct path**: after `AuthOk` the host offers `Candidates` (its LAN and Tailscale addresses, never public
  ones). The shared listener binds only those addresses (port 21118 or random) and closes when the last session
  ends. The viewer dials all in parallel (1.5 s); the first connection proves its session with an HMAC
  challenge-response keyed by the secret direct tag (`RCD2`, PROTOCOL.md); at most 32 unproven connections, 2 s
  each. Each side probes the link with a sealed `Ping { nonce }` / `Pong` under a separate probe key, then sends
  `SwitchPath` as its last message on the relay and continues on the direct link. Receivers keep reading the
  relay until the peer's `SwitchPath` and buffer the direct link meanwhile, so order is kept. Packet counters are
  gapless per link; a gap ends the session except right after a fallback.
* **Fallback**: if the direct link closes, fails to write or is silent for 6 s, both sides continue on the relay
  (`SwitchPath { to: None }`). Control messages of the last 15 s (chat, input, file control) are sent again as
  `Resent` and deduplicated by counter, so nothing is lost with the dead link. The video window is reset with a key
  frame, file senders resend from the last acknowledged offset, receivers repeat their position. The viewer dials
  the direct path again after 2 s, 5 s, 15 s, then every 60 s. The relay stays open for the whole session
  (keep-alive pings every 25 s).
* Ping/Pong every 2 s (RTT); a session silent for 15 s is closed.

## Clipboard

Polled every 500 ms on a per-session thread using the platform's change token (cheap on macOS), only changes are
sent, content from the peer is written immediately and never echoed back. Text up to 4 MiB on the control lane, PNG
images up to 16 MiB on the bulk lane. Host: needs the clipboard permission; viewer: `clipboard-sync` command.

## Video pipeline (host)

Dedicated capture + encode thread per session. Adaptive in-flight window: `clamp(ceil(srtt * fps) + 1, 3, 12)`
frames and at most `1.5 * delivery rate * base delay` bytes unacknowledged (PROTOCOL.md); while the window is full
nothing is captured (encoded frames are never dropped). `Unchanged` screens send nothing; a key frame requested on a static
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
name (`name (1).ext`); nothing is ever overwritten. Names are sanitized. At most 4 transfers per direction, chunks
above 64 KiB cancel the transfer. Hosts accept, serve (`FetchFile`) and list (`ListDir`, `''` = home) only with the
files permission (checked on every file message) and only inside the home and downloads folders, after resolving
links, without hidden entries or `Library` (macOS) / `AppData` (Windows).

## Audio

Host only, while the viewer enabled it (`SessionCommand::Audio`) and has the audio permission: system sound as
Opus, 48 kHz stereo, 20 ms frames, about 96 kbit/s (`AudioConfig`, `AudioFrame`). The viewer emits `audio-config`
and delivers each frame on the video channel (flags bit 2). Capture is macOS only for now; Windows and Linux report
no audio.

## Tests

`cargo test -p rc-engine` runs unit tests plus end-to-end tests with synthetic media over a small in-test relay
(`tests/common/relay.rs`, PROTOCOL.md section 1): `auth`, `sign_in`, `video_input`, `files_chat`, `paths`,
`lifecycle`, `audio`, `flow` (150 ms RTT and a 4 Mbit/s uplink via a shaped relay), `measure` (prints frame rate
and capture-to-viewer latency with `--nocapture`). `with_rc_relay` runs the main
scenarios against the real relay server (`crates/rc-relay`) in-process. `cargo test -p rc-cli` runs the `rc-cli`
binary against both relays.

Live check against the production relay:

```sh
rc-cli host --synthetic --password pw &           # prints ID and one-time password
rc-cli connect <id> --password pw --frames 300 --synthetic [--no-direct]
```
