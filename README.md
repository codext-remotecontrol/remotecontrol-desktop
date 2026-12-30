<p align="center">
  <img src="apps/desktop/src-tauri/icons/icon.svg" width="96" height="96" alt="RemoteControl icon">
</p>

<h1 align="center">RemoteControl</h1>

<p align="center">
  Fast, open source remote desktop for macOS, Windows and Linux.<br>
  End-to-end encrypted. No account. Works out of the box.
</p>

<p align="center">
  <a href="https://codext.de/remotecontrol">Website</a> ·
  <a href="https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest">Download</a> ·
  <a href="docs/SELF_HOSTING.md">Self-hosting</a> ·
  <a href="docs/PROTOCOL.md">Protocol</a> ·
  <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <img src="docs/screenshots/main-light.png" width="720" alt="RemoteControl main window with this computer's ID and password, a connect box and saved devices">
</p>

## Download

| System | File |
|---|---|
| macOS 13+ (Apple Silicon and Intel) | [RemoteControl-macOS.dmg](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-macOS.dmg) |
| Windows 10/11 x64 | [RemoteControl-Windows-x64.exe](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Windows-x64.exe) |
| Windows 11 ARM | [RemoteControl-Windows-arm64.exe](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Windows-arm64.exe) |
| Linux x86_64 | [AppImage](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-x86_64.AppImage) · [deb](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-amd64.deb) · [rpm](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-x86_64.rpm) |
| Linux ARM64 | [AppImage](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-aarch64.AppImage) · [deb](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-arm64.deb) · [rpm](https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/RemoteControl-Linux-aarch64.rpm) |

macOS builds are signed and notarized by Apple, Windows installers are signed by Codext GmbH, and every file has a
signed build provenance attestation (`gh attestation verify <file> -R codext-remotecontrol/remotecontrol-desktop`).
The app updates itself. Linux: X11 sessions are fully supported; on Wayland, log in with an X11 session to share
your screen.

### On the phone

The app for iPhone, iPad and Android controls the same computers: choose "Connect a phone" next to your ID and scan the
code, or enter ID and password. It is free on
[Google Play](https://play.google.com/store/apps/details?id=de.codext.remotecontrol); the App Store version is in
review. It lives in [apps/mobile](apps/mobile) ([how it is built](docs/MOBILE.md)).

<p align="center">
  <img src="docs/screenshots/phone-app.jpg" width="720" alt="The phone app: the list of computers, a session, the keyboard with the computer's keys, and its files">
</p>

## How it works

1. On the computer that needs help: open RemoteControl and share its 9-digit ID and one-time password.
2. On your computer: type the ID, press Connect. With the password you're in at once; without it, the other side
   approves the request and both screens show the same 6-digit code.
3. For your own computers, set a permanent password and save them in your devices list for unattended access.

Connections go through the Codext Relay on Cloudflare's global network by default, so they work behind any NAT or
firewall without port forwarding. When both computers are on the same network or the same Tailscale tailnet,
RemoteControl switches to a direct connection by itself. You can run your own relay and pick it in Settings.

## Features

- Full control with multiple monitors, cursor drawn locally for instant pointer feel
- Approve requests with a matching 6-digit code, or connect with a one-time or permanent password
- Unattended access, launch at login, tray app
- Reachable before anyone logs in, for example after a restart (system service, off by default, [how it works](docs/SERVICE.md))
- Prevents sleep while you are away, also with the lid of a laptop closed (off by default, [how it works](docs/KEEP_AWAKE.md))
- Optional code from an authenticator app (2FA) and "approved devices only" for unattended access
- Restart the remote computer and reconnect automatically; lock it now or whenever a session ends
- Wake saved computers on your network (Wake-on-LAN)
- Devices list with groups, search, online status and passwords kept in the OS keychain
- History of incoming and outgoing connections
- Clipboard sync (text and images), file transfer both ways, remote file browser, chat, sound (macOS hosts)
- Record a session to MP4 (video only) and take screenshots of the remote screen
- Quality modes (Speed, Balanced, Quality), view-only mode, Ctrl+Alt+Del for Windows hosts
- Live stats: frame rate, latency, connection path (Relay, LAN, Tailscale)
- English and German, light and dark, automatic updates

How it compares with TeamViewer, AnyDesk and RustDesk, feature by feature: [docs/COMPARISON.md](docs/COMPARISON.md).

<p align="center">
  <img src="docs/screenshots/session-actions.png" width="360" alt="Session toolbar with the menu to lock or restart the remote computer">
  <img src="docs/screenshots/settings-two-factor.png" width="360" alt="Security settings with the code from an authenticator app turned on">
  <img src="docs/screenshots/available-before-login.jpg" width="360" alt="General settings with Available before login turned on">
  <img src="docs/screenshots/login-screen-session.jpg" width="360" alt="Session with a computer at its login screen">
</p>

## Fast

- Hardware H.264 encoding (VideoToolbox on macOS, Media Foundation on Windows, OpenH264 fallback) and hardware
  decoding with WebCodecs.
- Latency-first flow control: the sender keeps only as many frames in flight as the link carries and skips captures
  instead of queueing; an unchanged screen sends nothing.
- Streams up to the host display's refresh rate (120 Hz ProMotion, 144 and 240 Hz displays) while the link keeps up;
  the frame rate is a setting (30, 60 or Max).
- The viewer draws each frame with WebGL2 the moment it is decoded. Measured glass-to-glass latency and how it was
  measured: [docs/PERFORMANCE.md](docs/PERFORMANCE.md).
- Direct LAN and Tailscale paths are found automatically; the relay stays as a fallback. In a load test the Cloudflare
  relay held more than 150,000 idle hosts and 2,000 active sessions for over two hours (peak 160,200 hosts):
  [docs/SCALING.md](docs/SCALING.md).
- Rust core and a small native Tauri 2 shell instead of Electron.

## Secure

- End-to-end encryption between the two computers (X25519, ChaCha20-Poly1305). The relay only forwards encrypted bytes.
- Passwords are checked with SPAKE2: neither the relay nor anyone on the network learns them or can guess them
  offline. Hosts lock out after 5 wrong attempts.
- Every device has an Ed25519 key; viewers pin it and warn if it changes.
- The controlled computer always shows who is connected, with a Stop button.
- No account, no tracking, no ads. Read the [protocol](docs/PROTOCOL.md) and the [security policy](SECURITY.md).

<p align="center">
  <img src="docs/screenshots/incoming-request.png" width="360" alt="Incoming request with the 6-digit code to compare">
  <img src="docs/screenshots/host-overlay.png" width="360" alt="Indicator shown while someone controls this computer">
</p>

## Self-hosting

Run the relay on your own Cloudflare account (`cd relay && npx wrangler deploy`) or anywhere with Docker
(`ghcr.io/codext-remotecontrol/rc-relay`), then enter its address in Settings -> Connection. See
[docs/SELF_HOSTING.md](docs/SELF_HOSTING.md).

## Build from source

```sh
pnpm -C apps/desktop install
pnpm -C apps/desktop tauri dev
cargo test --workspace
```

| Path | What |
|---|---|
| `crates/rc-proto` | Wire protocol, handshake, encryption |
| `crates/rc-media` | Screen capture, video coding, input, cursor, clipboard, audio per OS |
| `crates/rc-engine` | Host and viewer sessions, relay and direct transports |
| `crates/rc-relay` | Standalone relay server (Docker) |
| `crates/rc-cli` | Headless host and viewer |
| `relay/` | Cloudflare Worker relay |
| `apps/desktop` | Tauri app (React, Tailwind CSS, shadcn/ui) |

See [CONTRIBUTING.md](CONTRIBUTING.md). Releases: [docs/RELEASING.md](docs/RELEASING.md).

## License

MIT, free for private and commercial use. Made by [Codext GmbH](https://codext.de). Version 1 (Electron) lives on
the `v1-legacy` branch.
