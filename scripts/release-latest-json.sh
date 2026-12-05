#!/usr/bin/env bash
# Merges the updater-<platform>.json entries of a release folder into the Tauri updater manifest (latest.json).
#
#   scripts/release-latest-json.sh <dist-dir> <version> <tag> <notes-file> > latest.json
#
# Every platform in PLATFORMS (default: all six) must be there, and every entry must name a file of the folder.
# The URLs point at the versioned files of the tag, so an app always downloads the file its signature belongs to.
# Env: GITHUB_REPOSITORY.
set -euo pipefail
shopt -s nullglob

dist="${1:-}" version="${2:-}" tag="${3:-}" notes="${4:-}"
[ -d "$dist" ] && [ -n "$version" ] && [ -n "$tag" ] && [ -f "$notes" ] ||
  { echo "usage: $0 <dist-dir> <version> <tag> <notes-file>" >&2; exit 2; }
repo="${GITHUB_REPOSITORY:-codext-remotecontrol/remotecontrol-desktop}"
platforms="${PLATFORMS:-darwin-aarch64 darwin-x86_64 windows-x86_64 windows-aarch64 linux-x86_64 linux-aarch64}"

entries=("$dist"/updater-*.json)
[ "${#entries[@]}" -gt 0 ] || { echo "::error::no updater-*.json in $dist" >&2; exit 1; }
for p in $platforms; do
  f="$dist/updater-$p.json"
  [ -f "$f" ] || { echo "::error::latest.json would miss $p" >&2; exit 1; }
  asset="$(jq -r .asset "$f")"
  [ -s "$dist/$asset" ] || { echo "::error::$p points to $asset, which is not in $dist" >&2; exit 1; }
  [ -n "$(jq -r '.signature // empty' "$f")" ] || { echo "::error::$p has no signature" >&2; exit 1; }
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
