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

[Run 47670126055](https://github.com/codext-remotecontrol/remotecontrol-desktop/actions/runs/47670126055) (commit
`728546c`, 6 December 2026), all checks green, relay only through `wss://rc-relay.codext.de`:

| Host | Viewer | Picture (decoded / host screen) | Frames, fps | Clicks (left, right) | Typing | File to host | File to viewer | Clipboard to host | Clipboard to viewer | Encoder |
|---|---|---|---|---|---|---|---|---|---|---|
| linux | macos | 1680x1050 / 1680x1050, 99 % probe, bar 120x60 | 300, 50.7 | yes | yes | yes | yes | yes | yes | openh264 |
| linux | windows | 1680x1050 / 1680x1050, 99 % probe, bar 120x60 | 353, 55.6 | yes | yes | yes | yes | yes | yes | openh264 |
| macos | linux | 1024x768 / 1024x768, 83 % probe, bar 120x58 | 300, 17.7 | yes | yes | yes | yes | yes | yes | videotoolbox |
| macos | windows | 1024x768 / 1024x768, 83 % probe, bar 120x58 | 300, 19.5 | yes | yes | yes | yes | yes | yes | videotoolbox |
| windows | linux | 1024x768 / 1024x768, 93 % probe, bar 120x60 | 300, 23.4 | yes | yes | yes | yes | yes | yes | openh264 |
| windows | macos | 1024x768 / 1024x768, 93 % probe, bar 120x60 | 300, 24.0 | yes | yes | yes | yes | yes | yes | openh264 |

RTT through the relay was 107 to 154 ms, the first frame arrived 28 to 301 ms after connecting. The macOS runners
share a 1024x768 screen at about 18 fps (VideoToolbox without a GPU), Windows about 24 fps.

Bugs this test found: a Mac host's picture fell apart on viewers that decode with OpenH264 (VideoToolbox used CABAC,
now CAVLC; `rc-media` has a regression test), macOS dropped all but the first character of text input in apps that
read one character per key event (Tk), and `rc-cli` introduced itself to hosts as "rc-cli on Synthetic". In the
harness: the hosts on macOS failed after all their checks passed (bash 3.2 treats an empty array as unset under
`set -u`), and with one job per host and per viewer, busy runners started two pairs' halves 45 minutes apart so they
never met (run 47628149006); one job per OS fixed that and needs 3 instead of 12 runners.

### Windows runners: DXGI duplication and partial repaints

On the windows-2025 runners, desktop duplication (DXGI) hands out pictures in which a window that repaints only a
small area shows that area only partly updated: the probe's moving bar came out 98 or 110 instead of 120 pixels
wide, cut on its leading edge, on every Windows host in five runs. It is not `rc-media` or the codec:

* GDI screen grabs on the same runner at the same time showed the bar whole (24 of 24);
* another DXGI client, Python's `dxcam`, saw it cut in 63 of 86 frames (run 47667063408);
* the same picture sequence encoded and decoded with OpenH264 on a Mac keeps the bar whole in every frame, and
  releasing the duplicated frame only after the copy was mapped (as Chromium does) did not change it.

The probe on Windows now repaints its whole window on every tick; `dxcam` then saw the bar whole in 177 of 177
frames (run 47669436680), and so do the viewers.

### VideoToolbox on the macOS runners

`rc-media`'s `long_sequence_decodes_with_openh264` (macOS) failed in 9 of 13 attempts on macos-15 runners at a random
frame with a Y PSNR of 22 to 25 dB, and passes every time on a Mac. Instrumented and run 10 times alongside the other
`rc-media` tests on a runner, all 7 failing sequences had the same cause: the runner's `VTEncoderXPCService` was
replaced mid-sequence (another pid after it), the new one sent a key frame nobody asked for 2 frames before the
first bad frame, and the P frames after it decoded at about 20 dB. The 3 sequences that passed had neither, and the same
sequence run on its own passed 20 of 20 times. The test now reports exactly that case (unrequested key frame and a
new service pid) as a VideoToolbox malfunction, which `hardware_test` retries once on CI and then skips with a
notice; every other frame below 35 dB still fails, and off CI everything fails.
