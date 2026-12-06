#!/usr/bin/env bash
# Per-run E2E material (.github/workflows/e2e.yml), shared with the host and viewer jobs through the Actions cache
# (never through artifacts or logs): a session password, one host identity per pair, claimed on the relay once, and
# a file for each direction with its SHA-256.
#
# Usage: setup.sh <dir> <pair>...   (env RC_CLI)
set -euo pipefail
dir="$1"
shift
mkdir -p "$dir/hosts" "$dir/files" "$dir/logs"
umask 077
openssl rand -base64 24 | tr -d '\n' >"$dir/password"
head -c 5242997 /dev/urandom >"$dir/files/up.bin"
head -c 4194319 /dev/urandom >"$dir/files/down.bin"
(cd "$dir/files" && sha256sum up.bin down.bin >SHA256SUMS && cat SHA256SUMS)

for pair in "$@"; do
  log="$dir/logs/$pair"
  "$RC_CLI" host --synthetic --no-direct --data "$dir/hosts/$pair" >"$log.out" 2>"$log.err" &
  pid=$!
  end=$((SECONDS + 90))
  until grep -q 'relay: Online' "$log.err"; do
    if [ $SECONDS -ge $end ] || ! kill -0 $pid 2>/dev/null; then
      cat "$log.err"
      kill $pid 2>/dev/null || true
      exit 1
    fi
    sleep 0.5
  done
  kill $pid
  wait $pid 2>/dev/null || true
  id="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["id"])' "$dir/hosts/$pair/identity.json")"
  echo "$pair: host id $id (claimed)"
done
rm -rf "$dir/logs"
