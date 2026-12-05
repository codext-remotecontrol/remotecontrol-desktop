#!/usr/bin/env bash
# Writes the release notes of a tag: <out>/changes.md (the commits since the previous release, also the notes the
# updater shows) and <out>/notes.md (a download table for the files in <dist>, then the changes).
#
#   scripts/release-notes.sh <tag> <dist-dir> <out-dir> [commit]
#
# The previous release is the closest older v* tag; a stable release skips release candidates. Needs the full
# history and tags (actions/checkout with fetch-depth: 0). Env: GITHUB_REPOSITORY.
set -euo pipefail

tag="${1:-}" dist="${2:-}" out="${3:-}" head="${4:-HEAD}"
[ -n "$tag" ] && [ -d "$dist" ] && [ -n "$out" ] || { echo "usage: $0 <tag> <dist-dir> <out-dir> [commit]" >&2; exit 2; }
repo="${GITHUB_REPOSITORY:-codext-remotecontrol/remotecontrol-desktop}"
product="${PRODUCT:-RemoteControl}"
mkdir -p "$out"

exclude=(--exclude "$tag")
[[ "$tag" == *-* ]] || exclude+=(--exclude "v*-*")
previous="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "${exclude[@]}" "$head" 2>/dev/null || true)"
if [ -n "$previous" ]; then
  range="$previous..$head"
elif base="$(git merge-base "$head" origin/v1-legacy 2>/dev/null)"; then
  range="$base..$head"
else
  range="$head"
fi

limit=200
git log --no-merges --format='- %s (%h)' "$range" | head -n "$limit" > "$out/changes.md"
total="$(git rev-list --no-merges --count "$range")"
if [ "$total" -gt "$limit" ]; then echo "- and $((total - limit)) more" >> "$out/changes.md"; fi
[ -s "$out/changes.md" ] || echo "- No changes" > "$out/changes.md"

url() { printf 'https://github.com/%s/releases/download/%s/%s' "$repo" "$tag" "$1"; }
link() { [ -f "$dist/$2" ] && printf '[%s](%s)' "$1" "$(url "$2")"; }
row() {
  local label="$1" cells=() c
  shift
  while [ $# -gt 0 ]; do
    c="$(link "$1" "$2" || true)"
    [ -n "$c" ] && cells+=("$c")
    shift 2
  done
  if [ "${#cells[@]}" -gt 0 ]; then
    local joined="${cells[0]}" i
    for ((i = 1; i < ${#cells[@]}; i++)); do joined+=" · ${cells[$i]}"; done
    echo "| $label | $joined |"
  fi
}

{
  echo "## Download"
  echo
  echo "| Platform | Files |"
  echo "|---|---|"
  row "macOS (Apple Silicon and Intel)" DMG "$product-macOS.dmg"
  row "Windows x64" Installer "$product-Windows-x64.exe"
  row "Windows ARM64" Installer "$product-Windows-arm64.exe"
  row "Linux x86_64" AppImage "$product-Linux-x86_64.AppImage" deb "$product-Linux-amd64.deb" rpm "$product-Linux-x86_64.rpm"
  row "Linux ARM64" AppImage "$product-Linux-aarch64.AppImage" deb "$product-Linux-arm64.deb" rpm "$product-Linux-aarch64.rpm"
  echo
  echo "Installed apps update themselves. Checksums: $(link SHA256SUMS.txt SHA256SUMS.txt || echo SHA256SUMS.txt)"
  echo
  echo "## Changes"
  echo
  cat "$out/changes.md"
  if [ -n "$previous" ]; then
    echo
    echo "**Full changelog:** https://github.com/$repo/compare/$previous...$tag"
  fi
} > "$out/notes.md"
