#!/usr/bin/env bash
# One E2E machine (.github/workflows/e2e.yml): goes through the pairs in the same order as the other two machines,
# sharing its screen (host.sh) where it is the host and connecting (viewer.sh) where it is the viewer. Every pair
# involves two of the three machines and all go in one order, so each pair runs as soon as both are free.
#
# Env: ME (linux, windows or macos), PAIRS (host-viewer ...), OUT (one folder per pair and role below it), and what
# host.sh and viewer.sh need: SECRETS, RC_CLI, PY, FOCUS_CLICK, CLICKS.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
run="${GITHUB_RUN_ID:-local}"
out="$OUT"
failed=""
for pair in $PAIRS; do
  host="${pair%-*}"
  viewer="${pair#*-}"
  if [ "$host" = "$ME" ]; then
    role=host
  elif [ "$viewer" = "$ME" ]; then
    role=viewer
  else
    continue
  fi
  echo "::group::$role $pair ($(date -u +%H:%M:%S))"
  code=0
  PAIR="$pair" OUT="$out/e2e-$role-$pair" \
    TYPE_TEXT="Hello rc-e2e $run $pair äß€" \
    CLIP_TO_HOST="viewer to host $run $pair ✓" \
    CLIP_TO_VIEWER="host to viewer $run $pair ✓" \
    "$here/$role.sh" || code=$?
  echo "::endgroup::"
  if [ $code -eq 0 ]; then
    echo "$role $pair: ok"
  else
    echo "::error::$role $pair failed ($code)"
    failed="$failed $role-$pair"
  fi
done
if [ -n "$failed" ]; then
  echo "failed:$failed"
  exit 1
fi
