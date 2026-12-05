# RemoteControl 2.0

Fast, open source remote desktop for macOS, Windows and Linux by [Codext](https://codext.de/remotecontrol).

Work in progress on branch `v2`: a full rewrite in Rust + Tauri. The previous Electron version lives on branch
`v1-legacy`.

* `crates/rc-proto` wire protocol, handshake, encryption
* `crates/rc-media` screen capture, H.264, input, cursor, clipboard per platform
* `crates/rc-engine` host and viewer sessions, transports (relay, LAN, Tailscale)
* `crates/rc-relay` standalone relay server (self-hosting)
* `crates/rc-cli` headless host/viewer for tests
* `relay/` Cloudflare Worker relay (default: rc-relay.codext.de)
* `apps/desktop` the Tauri app

Specs: `docs/PROTOCOL.md`, `docs/APP_API.md`.
