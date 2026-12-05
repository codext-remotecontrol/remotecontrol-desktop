#!/usr/bin/env bash
# Copies one platform's Tauri bundles into a release folder: the versioned files, copies under the stable names the
# website links to (releases/latest/download/<name>) and the platform's latest.json entries (updater-<platform>.json).
#
#   scripts/release-stage.sh <macos | windows-x64 | windows-arm64 | linux-x86_64 | linux-aarch64> <bundle-dir> <out-dir>
#
# Env: VERSION (the app version), NO_UPDATER=1 when the build has no updater signatures (forks without the key).
set -euo pipefail
shopt -s nullglob

kind="${1:-}" bundle="${2:-}" out="${3:-}"
[ -n "$kind" ] && [ -d "$bundle" ] && [ -n "$out" ] || { echo "usage: $0 <kind> <bundle-dir> <out-dir>" >&2; exit 2; }
: "${VERSION:?VERSION is not set}"
PRODUCT="${PRODUCT:-RemoteControl}"
mkdir -p "$out"

# The only file matching a glob.
one() {
  local matches=("$@")
  [ "${#matches[@]}" -eq 1 ] || { echo "::error::expected one bundle, found ${#matches[@]}: ${matches[*]:-none} (in $bundle)" >&2; return 1; }
  printf '%s\n' "${matches[0]}"
}

# put <file> <name> [stable-name]
put() {
  cp "$1" "$out/$2"
  [ -z "${3:-}" ] || cp "$1" "$out/$3"
  echo "  $2${3:+ (also $3)}"
}

# updater <platform> <asset-name> <file-the-signature-belongs-to>
updater() {
  if [ "${NO_UPDATER:-}" = 1 ]; then return; fi
  [ -s "$3.sig" ] || { echo "::error::$3.sig is missing: is TAURI_SIGNING_PRIVATE_KEY set?" >&2; exit 1; }
  jq -n --arg platform "$1" --arg asset "$2" --arg signature "$(tr -d '\r\n' < "$3.sig")" \
    '{platform: $platform, asset: $asset, signature: $signature}' > "$out/updater-$1.json"
  echo "  latest.json: $1 -> $2"
}

case "$kind" in
  macos)
    dmg="$(one "$bundle"/dmg/*.dmg)"
    put "$dmg" "$(basename "$dmg")" "$PRODUCT-macOS.dmg"
    if [ "${NO_UPDATER:-}" != 1 ]; then
      tarball="$(one "$bundle"/macos/*.app.tar.gz)"
      name="${PRODUCT}_${VERSION}_universal.app.tar.gz"
      put "$tarball" "$name"
      updater darwin-aarch64 "$name" "$tarball"
      updater darwin-x86_64 "$name" "$tarball"
    fi
    ;;
  windows-x64 | windows-arm64)
    arch="${kind#windows-}"
    exe="$(one "$bundle"/nsis/*-setup.exe)"
    put "$exe" "$(basename "$exe")" "$PRODUCT-Windows-$arch.exe"
    platform=windows-x86_64
    [ "$arch" = arm64 ] && platform=windows-aarch64
    updater "$platform" "$(basename "$exe")" "$exe"
    ;;
  linux-x86_64 | linux-aarch64)
    arch="${kind#linux-}"
    deb_arch=amd64
    [ "$arch" = aarch64 ] && deb_arch=arm64
    appimage="$(one "$bundle"/appimage/*.AppImage)"
    put "$appimage" "$(basename "$appimage")" "$PRODUCT-Linux-$arch.AppImage"
    deb="$(one "$bundle"/deb/*.deb)"
    put "$deb" "$(basename "$deb")" "$PRODUCT-Linux-$deb_arch.deb"
    rpm="$(one "$bundle"/rpm/*.rpm)"
    put "$rpm" "$(basename "$rpm")" "$PRODUCT-Linux-$arch.rpm"
    updater "linux-$arch" "$(basename "$appimage")" "$appimage"
    ;;
  *)
    echo "unknown platform $kind" >&2
    exit 2
    ;;
esac
