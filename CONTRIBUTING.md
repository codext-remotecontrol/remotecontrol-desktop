# Contributing

Thanks for helping. Bug reports, fixes and features are welcome.

## Build

Requirements: Rust (stable), Node 22+, pnpm 10+. Linux also needs the packages listed in
`.github/workflows/ci.yml`.

```sh
pnpm -C apps/desktop install
pnpm -C apps/desktop tauri dev      # run the app
cargo test --workspace              # all Rust tests
```

Headless tools for testing: `cargo run -p rc-cli -- host --synthetic` and `cargo run -p rc-cli -- connect <id>`
(`connect --help`: clicks, typing, files, clipboard, screenshot, JSON summary). What is tested where:
[docs/TESTING.md](docs/TESTING.md).
Run your own relay: see [docs/SELF_HOSTING.md](docs/SELF_HOSTING.md).

## Layout

| Path | What |
|---|---|
| `crates/rc-proto` | Wire protocol, handshake, encryption |
| `crates/rc-media` | Screen capture, video coding, input, cursor, clipboard per OS |
| `crates/rc-engine` | Host and viewer sessions, relay and direct transports |
| `crates/rc-relay` | Standalone relay server |
| `crates/rc-cli` | Headless host and viewer |
| `relay/` | Cloudflare Worker relay |
| `apps/desktop` | Tauri app (React + Tailwind + shadcn/ui) |

## Pull requests

- Keep changes focused; add tests for behaviour changes.
- `cargo fmt`, `cargo clippy -- -D warnings` and `pnpm -C apps/desktop typecheck` must pass.
- Protocol changes need an update of `docs/PROTOCOL.md` and a version bump of `PROTO_VERSION` when they break
  compatibility.
