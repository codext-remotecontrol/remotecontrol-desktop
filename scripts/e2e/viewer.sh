#!/usr/bin/env bash
# One E2E viewer (.github/workflows/e2e.yml): waits for the pair's host, connects through the relay, clicks, types,
# moves a file each way and swaps clipboard texts, then checks what arrived here.
#
# Env: PAIR, SECRETS, OUT, RC_CLI, PY, TYPE_TEXT, FOCUS_CLICK, CLICKS, CLIP_TO_HOST, CLIP_TO_VIEWER; optional
# WAIT_HOST (s).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT/fetched"
RC_PASSWORD="$(cat "$SECRETS/password")"
export RC_PASSWORD
id="$("$PY" -c 'import json,sys; print(json.load(open(sys.argv[1]))["id"])' "$SECRETS/hosts/$PAIR/identity.json")"
echo "host id $id"

os_clip=--os-clipboard
if [ "$(uname -s)" = Linux ]; then
  # The clipboard needs an X server; it lives only as long as rc-cli, so it is checked through rc-cli there.
  Xvfb :98 -screen 0 1280x720x24 -nolisten tcp >"$OUT/xvfb.log" 2>&1 &
  xvfb=$!
  trap 'kill $xvfb 2>/dev/null || true; wait $xvfb 2>/dev/null || true' EXIT
  export DISPLAY=:98
  for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.2; done
  os_clip=
fi

click_args=()
for c in $FOCUS_CLICK $CLICKS; do click_args+=(--click "$c"); done
code=0
"$RC_CLI" connect "$id" --no-direct --wait-online "${WAIT_HOST:-2700}" --timeout 180 --frames 300 \
  "${click_args[@]}" --type "$TYPE_TEXT" \
  --send-file "$SECRETS/files/up.bin" --fetch-file rc-e2e/down.bin --save-dir "$OUT/fetched" \
  --clipboard "$CLIP_TO_HOST" --expect-clipboard "$CLIP_TO_VIEWER" \
  --screenshot "$OUT/screen.png" --json >"$OUT/viewer.json" 2>"$OUT/viewer.log" || code=$?
echo "rc-cli connect exited with $code"
cat "$OUT/viewer.log"
cat "$OUT/viewer.json"
"$PY" "$here/e2e.py" check-viewer --out "$OUT" --pair "$PAIR" --sums "$SECRETS/files/SHA256SUMS" $os_clip
