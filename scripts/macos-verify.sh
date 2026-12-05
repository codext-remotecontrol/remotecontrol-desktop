#!/usr/bin/env bash
# Fails unless every given macOS download opens without a Gatekeeper prompt: signed with the Developer ID of
# Codext GmbH, hardened runtime, secure timestamp, notarized with a stapled ticket (apps and DMGs).
#
#   scripts/macos-verify.sh <file.dmg | file.app | file.app.tar.gz>...
#
# APPLE_TEAM_ID (default STSYBH724K) is the team the signature must belong to. MACOS_ARCHS (e.g. "arm64 x86_64")
# are the architectures every app's executable must contain. CERT_WARN_DAYS (default 45) warns when the signing
# certificate runs out soon; the check fails once it has.
set -euo pipefail

TEAM="${APPLE_TEAM_ID:-STSYBH724K}"
WARN_DAYS="${CERT_WARN_DAYS:-45}"
WORK="$(mktemp -d)"
MOUNTS=()
cleanup() {
  for m in "${MOUNTS[@]:-}"; do [ -n "$m" ] && hdiutil detach "$m" -quiet -force 2>/dev/null || true; done
  rm -rf "$WORK"
}
trap cleanup EXIT

fail() {
  echo "::error::$*"
  exit 1
}

signer() {
  local path="$1" kind="${2:-code}" info
  info="$(codesign -dvv "$path" 2>&1)" || fail "$path is not signed"
  grep -q "^Authority=Developer ID Application: .*($TEAM)$" <<<"$info" ||
    fail "$path is not signed with a Developer ID of team $TEAM ($(grep -m1 -E '^(Authority|Signature)=' <<<"$info" || echo unsigned))"
  grep -q "^TeamIdentifier=$TEAM$" <<<"$info" || fail "$path has another team identifier"
  [ "$kind" = disk ] || grep -q "flags=.*runtime" <<<"$info" || fail "$path is signed without the hardened runtime"
  grep -q "^Timestamp=" <<<"$info" || fail "$path has no secure timestamp"
  codesign --verify --strict --verbose=2 "$path"
  certificate "$path"
  echo "  signed: $(grep -m1 '^Authority=' <<<"$info" | cut -d= -f2-), $(grep -m1 '^Timestamp=' <<<"$info")"
}

certificate() {
  local dir="$WORK/certs-$RANDOM" until
  mkdir -p "$dir"
  codesign -d --extract-certificates="$dir/cert" "$1" 2>/dev/null || true
  [ -f "$dir/cert0" ] || fail "could not read the signing certificate of $1"
  until="$(openssl x509 -inform DER -in "$dir/cert0" -noout -enddate | cut -d= -f2)"
  # Signatures stay valid after expiry thanks to the timestamp, but new releases can no longer be signed.
  openssl x509 -inform DER -in "$dir/cert0" -noout -checkend 0 >/dev/null ||
    fail "the Developer ID certificate expired on $until (docs/RELEASING.md: rotate the Apple certificate)"
  openssl x509 -inform DER -in "$dir/cert0" -noout -checkend $((WARN_DAYS * 86400)) >/dev/null ||
    echo "::warning::the Developer ID certificate expires on $until: renew it and update APPLE_CERTIFICATE before then"
}

gatekeeper() {
  local out
  out="$(spctl --assess --verbose=2 "$@" 2>&1)" || fail "Gatekeeper rejects ${*: -1}: $out"
  grep -q "source=Notarized Developer ID" <<<"$out" || fail "${*: -1} is not notarized: $out"
  echo "  gatekeeper: $(tr '\n' ' ' <<<"$out")"
}

app() {
  local path="$1" exe archs a
  echo "app: $path"
  signer "$path"
  codesign --verify --deep --strict --verbose=2 "$path"
  xcrun stapler validate "$path" >/dev/null || fail "$path has no stapled notarization ticket"
  gatekeeper --type execute "$path"
  if command -v syspolicy_check >/dev/null; then
    syspolicy_check distribution "$path" || fail "syspolicy_check rejects $path"
  fi
  if [ -n "${MACOS_ARCHS:-}" ]; then
    exe="$path/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$path/Contents/Info.plist")"
    archs="$(lipo -archs "$exe")"
    for a in $MACOS_ARCHS; do
      [[ " $archs " == *" $a "* ]] || fail "$exe lacks $a (has: $archs)"
    done
    echo "  architectures: $archs"
  fi
}

dmg() {
  local path="$1" mnt found=0 a
  echo "dmg: $path"
  signer "$path" disk
  xcrun stapler validate "$path" >/dev/null || fail "$path has no stapled notarization ticket"
  gatekeeper --type open --context context:primary-signature "$path"
  mnt="$WORK/mnt-$RANDOM"
  mkdir -p "$mnt"
  hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$mnt" "$path" < <(yes 2>/dev/null) >/dev/null || fail "could not open $path"
  MOUNTS+=("$mnt")
  for a in "$mnt"/*.app; do
    [ -d "$a" ] || continue
    found=1
    app "$a"
  done
  [ "$found" = 1 ] || fail "$path contains no app"
}

tarball() {
  local path="$1" dir="$WORK/tar-$RANDOM" found=0 a
  echo "update bundle: $path"
  mkdir -p "$dir"
  tar -xzf "$path" -C "$dir"
  for a in "$dir"/*.app; do
    [ -d "$a" ] || continue
    found=1
    app "$a"
  done
  [ "$found" = 1 ] || fail "$path contains no app"
}

[ $# -gt 0 ] || fail "usage: $0 <file.dmg|file.app|file.app.tar.gz>..."
for target in "$@"; do
  [ -e "$target" ] || fail "$target does not exist"
  case "$target" in
    *.dmg) dmg "$target" ;;
    *.app) app "$target" ;;
    *.tar.gz) tarball "$target" ;;
    *) fail "$target: not a .dmg, .app or .app.tar.gz" ;;
  esac
done
echo "All macOS files pass Gatekeeper."
