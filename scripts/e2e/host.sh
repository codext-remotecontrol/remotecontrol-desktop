#!/usr/bin/env bash
# One E2E host (.github/workflows/e2e.yml): shows the probe window, shares the real screen with `rc-cli host` through
# the relay until the viewer has come and gone, then checks on this machine what the viewer did.
#
# Env: PAIR (host-viewer), SECRETS (password, hosts/<pair>, files), OUT (results, uploaded), RC_CLI, PY, TYPE_TEXT,
# CLICKS, CLIP_TO_HOST, CLIP_TO_VIEWER; optional WAIT_VIEWER (s, default 2700), SCREEN (Linux, default 1680x1050).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT/downloads"
work="${RUNNER_TEMP:-/tmp}/rc-e2e-host"
rm -rf "$work" && mkdir -p "$work"
cp -R "$SECRETS/hosts/$PAIR" "$work/data"
RC_PASSWORD="$(cat "$SECRETS/password")"
export RC_PASSWORD

pids=()
cleanup() {
  for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null || true; done
  for p in ${pids[@]+"${pids[@]}"}; do
    for _ in $(seq 1 50); do kill -0 "$p" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$p" 2>/dev/null; then
      echo "pid $p ($(ps -p "$p" -o comm= 2>/dev/null)) still running 5 s after SIGTERM, killing it"
      kill -9 "$p" 2>/dev/null || true
    fi
    wait "$p" 2>/dev/null || true
  done
}
trap cleanup EXIT

wait_for() { # file pattern seconds
  local end=$((SECONDS + $3))
  until grep -Eq "$2" "$1" 2>/dev/null; do
    if [ $SECONDS -ge $end ]; then echo "timed out waiting for /$2/ in $1"; return 1; fi
    sleep 1
  done
}

if [ "$(uname -s)" = Linux ]; then
  Xvfb :99 -screen 0 "${SCREEN:-1680x1050}x24" -nolisten tcp >"$OUT/xvfb.log" 2>&1 &
  pids+=($!)
  export DISPLAY=:99
  for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.2; done
  xdpyinfo | grep dimensions
fi

"$PY" "$here/e2e.py" probe --out "$OUT/probe.json" --expect-clipboard "$CLIP_TO_HOST" \
  --reply-clipboard "$CLIP_TO_VIEWER" >"$OUT/probe.log" 2>&1 &
pids+=($!)
wait_for "$OUT/probe.json" '"window"' 60 || { cat "$OUT/probe.log"; exit 1; }
cat "$OUT/probe.json"
case "$(uname -s)" in Linux | Darwin) ;; *) "$PY" -m pip install -q pillow numpy dxcam opencv-python-headless; "$PY" "$here/e2e.py" screen-bar --probe "$OUT/probe.json" || true ;; esac

mkdir -p "$HOME/rc-e2e"
cp "$SECRETS/files/down.bin" "$HOME/rc-e2e/down.bin"

"$RC_CLI" host --data "$work/data" --no-direct --downloads "$OUT/downloads" --name "rc-e2e $PAIR" \
  >"$OUT/host.log" 2>"$OUT/host.err" &
pids+=($!)
wait_for "$OUT/host.err" 'relay: Online' 180 || { cat "$OUT/host.err"; exit 1; }
grep '^ID:' "$OUT/host.log" | tail -1
echo "online, waiting for the viewer"
wait_for "$OUT/host.log" 'session .* started' "${WAIT_VIEWER:-2700}" || { cat "$OUT/host.log" "$OUT/host.err"; exit 1; }
grep 'started' "$OUT/host.log"
wait_for "$OUT/host.log" 'session .* ended' 600 && echo "session ended ($(date -u +%H:%M:%S))" || true
sleep 2
cleanup
pids=()
cat "$OUT/host.log"
grep -v '^$' "$OUT/host.err" | tail -50 || true
"$PY" "$here/e2e.py" check-host --out "$OUT" --pair "$PAIR" --sums "$SECRETS/files/SHA256SUMS"
