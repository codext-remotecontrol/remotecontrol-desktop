# Testing RemoteControl

What is tested where, from single functions to real sessions between Windows, Linux and macOS.

| Level | Where | Runs | What it covers |
|---|---|---|---|
| Unit | `#[cfg(test)]` in every crate, `apps/desktop/src/**/*.test.ts` | CI | Wire format, handshake and cipher (`rc-proto`); color conversion, scaling, H.264 parsing, OpenH264 round trips, clipboard (`rc-media`); flow control, file transfer, paths, identity (`rc-engine`); relay limits and store (`rc-relay`); the UI's video, input and audio pipelines |
| Platform | `rc-media` tests on the machine they run on; `.github/workflows/media-platform-tests.yml` | CI on macOS, Windows and Linux; the platform workflow on demand | Real screen capture, hardware and software encoders, input and cursor; Windows desktop capture details, Linux under Xvfb, Wayland detection |
| Integration | `crates/rc-engine/tests`, `crates/rc-relay/tests`, `crates/rc-cli/tests` | CI | Whole sessions in one process with synthetic media: sign-in and approval, video and input, files and chat, audio, reconnects and direct paths, flow control over shaped links; the same against the real `rc-relay` server; relay protocol conformance (`docs/PROTOCOL.md`); the `rc-cli` binary against a host in the test |
| Relay | `relay/test`, `.github/workflows/relay.yml` | Pushes to `relay/` on main, tags | The Cloudflare Worker's tests and deploy, conformance against the deployed relay, a session through the published Docker image |
| Cross-OS E2E | `.github/workflows/e2e.yml`, `scripts/e2e` | Weekly, `v*` tags, on demand | Real sessions between Windows, Linux and macOS machines through the production relay, below |
| Scale | `.github/workflows/loadtest.yml`, `crates/rc-loadtest` | On demand | 100,000+ hosts and 1,000+ sessions on a copy of the relay: `docs/SCALING.md` |
| Release | `.github/workflows/release.yml`, `verify-downloads.yml` | Tags, daily | Signed and notarized builds; downloads checked as users' machines would (`docs/RELEASING.md`) |

CI (`.github/workflows/ci.yml`, pushes to `main`, `v2`, `v2-*` and pull requests) runs `cargo test --workspace` and
`cargo clippy --workspace --all-targets -- -D warnings` on macOS, Windows and Linux, and the desktop UI's typecheck,
tests and build.

## Cross-OS E2E

Six pairs: Windows, Linux and macOS each share their real screen, and each of the other two connects to it, on
GitHub-hosted runners (windows-2025, ubuntu-24.04 with Xvfb at 1680x1050, macos-15) through
`wss://rc-relay.codext.de`, relay only (`--no-direct`; the runners are in different networks anyway).

* **Setup** claims one host id per pair on the relay and creates a session password and two random files (5 and
  4 MB). They reach the three machines through the Actions cache, never through artifacts or logs, and the cache
  entry is deleted at the end of the run.
* **Machines**: one job per OS (`scripts/e2e/run.sh`) goes through the six pairs in one fixed order, as the host
  where it shares its screen and as the viewer where it connects, so every pair runs once both of its machines are
  free and no pair needs a runner of its own.
* **Host**: a probe window (`scripts/e2e/e2e.py probe`, Tk) fills the screen in a known colour with a bar that moves
  every 16 ms, and logs every key, click and clipboard text that reaches it. `rc-cli host` shares the real screen
  (no `--synthetic`).
* **Viewer**: `rc-cli connect --json` waits for the host, decodes 300+ frames in Rust (OpenH264), clicks into the
  probe (left, then right), types `Hello rc-e2e <run> <pair> äß€` (US keys, the rest as text input), sends one file,
  fetches the other, puts a text on the clipboard and waits for the host's answer, and saves the last picture.
* **Checks**, each on the machine where the effect shows:
  * connected, 300+ frames, fps, RTT and time to the first frame recorded;
  * the decoded picture has the size of the host's screen (Tk's screen size, the "balanced" preset scales above
    1920 wide), 25 % or more of it is the probe's colour (the real screen, not a test pattern), and the moving bar
    appears once, whole and in its size (stale copies or smears mean the decoder lost track of the stream);
  * input: the probe got the typed text exactly and both clicks within 3 px of where they were aimed, with the
    right buttons;
  * files: SHA-256 of the file on the receiving machine equals the original, both directions;
  * clipboard: the probe saw the viewer's text on the host's clipboard (read with Tk) and the viewer got the
    host's answer (read back from the system clipboard; on Windows and macOS also after `rc-cli` exited).
* **Report**: one table in the run summary and the `e2e-report` artifact (Markdown and JSON); screenshots, probe logs
  and both sides' logs are in the `e2e-linux`, `e2e-windows` and `e2e-macos` artifacts, one folder per pair and
  role (`e2e-host-<pair>`, `e2e-viewer-<pair>`).

Run it from Actions, "E2E", "Run workflow" (another relay can be given there). Re-run all jobs of a run, not single
ones: the setup is part of it. A machine waits up to 45 minutes for its partner in a pair, so a runner that is busy
elsewhere can join late.

### Latest run

RUN_TABLE

Bugs this test found: a Mac host's picture fell apart on viewers that decode with OpenH264 (VideoToolbox used CABAC,
now CAVLC; `rc-media` has a regression test), macOS dropped all but the first character of text input in apps that
read one character per key event (Tk), and `rc-cli` introduced itself to hosts as "rc-cli on Synthetic".
