#!/usr/bin/env bash
# Merges the updater-<platform>.json entries written by release-stage.sh into the Tauri updater manifest.
#
#   scripts/release-latest-json.sh <entries-dir> <files-dir> <version> <tag> <notes-file> > latest.json
#
# Every platform in PLATFORMS (default: all six) must be there, and every entry must name a file of <files-dir>.
# The URLs point at the versioned files of the tag, so an app always downloads the file its signature belongs to.
# With UPDATER_PUBKEY (base64, as in tauri.conf.json) every signature is checked with minisign against its file:
# installed apps refuse an update whose signature doesn't match their public key.
# Env: GITHUB_REPOSITORY.
set -euo pipefail
shopt -s nullglob

entries_dir="${1:-}" dist="${2:-}" version="${3:-}" tag="${4:-}" notes="${5:-}"
[ -d "$entries_dir" ] && [ -d "$dist" ] && [ -n "$version" ] && [ -n "$tag" ] && [ -f "$notes" ] ||
  { echo "usage: $0 <entries-dir> <files-dir> <version> <tag> <notes-file>" >&2; exit 2; }
repo="${GITHUB_REPOSITORY:-codext-remotecontrol/remotecontrol-desktop}"
platforms="${PLATFORMS:-darwin-aarch64 darwin-x86_64 windows-x86_64 windows-aarch64 linux-x86_64 linux-aarch64}"

entries=("$entries_dir"/updater-*.json)
[ "${#entries[@]}" -gt 0 ] || { echo "::error::no updater-*.json in $entries_dir" >&2; exit 1; }
for p in $platforms; do
  f="$entries_dir/updater-$p.json"
  [ -f "$f" ] || { echo "::error::latest.json would miss $p" >&2; exit 1; }
  asset="$(jq -r .asset "$f")"
  [ -s "$dist/$asset" ] || { echo "::error::$p points to $asset, which is not in $dist" >&2; exit 1; }
  [ -n "$(jq -r '.signature // empty' "$f")" ] || { echo "::error::$p has no signature" >&2; exit 1; }
  if [ -n "${UPDATER_PUBKEY:-}" ]; then
    command -v minisign >/dev/null || { echo "::error::minisign is not installed" >&2; exit 1; }
    work="$(mktemp -d)"
    printf '%s' "$UPDATER_PUBKEY" | base64 --decode > "$work/key.pub"
    jq -r .signature "$f" | base64 --decode > "$work/file.sig"
    minisign -Vq -p "$work/key.pub" -m "$dist/$asset" -x "$work/file.sig" ||
      { echo "::error::$p: the signature of $asset doesn't match the updater public key in tauri.conf.json" >&2; exit 1; }
    rm -rf "$work"
    echo "$p: $asset, signature verified" >&2
  fi
done

jq -s --arg version "$version" --rawfile notes "$notes" \
  --arg pub_date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg base "https://github.com/$repo/releases/download/$tag/" '
  {
    version: $version,
    notes: ($notes | rtrimstr("\n")),
    pub_date: $pub_date,
    platforms: (map({key: .platform, value: {signature: .signature, url: ($base + (.asset | @uri))}}) | from_entries)
  }' "${entries[@]}"
