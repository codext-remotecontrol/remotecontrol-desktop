#!/usr/bin/env bash
# Sets the release version in every version file and commits it as "Release vX.Y.Z".
#
#   scripts/bump-version.sh 2.0.1 [--no-commit]
#
# Then tag and push: git tag v2.0.1 && git push origin HEAD v2.0.1
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:-}"
version="${version#v}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || { echo "usage: $0 <x.y.z> [--no-commit]" >&2; exit 2; }
commit=1
[ "${2:-}" = "--no-commit" ] && commit=0

desktop="$root/apps/desktop"
tauri="$desktop/src-tauri"
export VERSION="$version"

# The first "version" key of a JSON file (the top-level one in package.json and tauri.conf.json).
json_set() {
  perl -0pi -e 's/("version"\s*:\s*")[^"]*(")/$1$ENV{VERSION}$2/' "$1"
}

# `version = "..."` of a TOML section; a section with version.workspace = true is left alone.
toml_set() {
  SECTION="$2" perl -pi -e '
    if (/^\s*\[/) { ($h = $_) =~ s/\s|#.*//g; $in = ($h eq "[$ENV{SECTION}]") }
    if ($in && !$done && s/^(\s*version\s*=\s*")[^"]*(")/$1$ENV{VERSION}$2/) { $done = 1 }
  ' "$1"
}

old="$(jq -r '.version // empty' "$desktop/package.json")"
json_set "$desktop/package.json"
conf="$(jq -r '.version // empty' "$tauri/tauri.conf.json")"
if [ -n "$conf" ] && [[ "$conf" != *.json ]]; then json_set "$tauri/tauri.conf.json"; fi
toml_set "$root/Cargo.toml" workspace.package
toml_set "$tauri/Cargo.toml" package

# Cargo.lock carries the versions of the workspace crates.
if command -v cargo >/dev/null; then
  (cd "$root" && { cargo update --workspace --offline --quiet 2>/dev/null || cargo update --workspace --quiet; })
elif [ -n "$old" ] && [ -f "$root/Cargo.lock" ]; then
  OLD="$old" perl -0pi -e 's/(\[\[package\]\]\nname = "[^"]+"\nversion = ")\Q$ENV{OLD}\E("\n(?!source))/$1$ENV{VERSION}$2/g' "$root/Cargo.lock"
fi

"$root/scripts/check-version.sh" "$version" >/dev/null

files=(apps/desktop/package.json apps/desktop/src-tauri/tauri.conf.json apps/desktop/src-tauri/Cargo.toml Cargo.toml Cargo.lock)
if [ "$commit" = 1 ] && git -C "$root" rev-parse --git-dir >/dev/null 2>&1; then
  if git -C "$root" diff --quiet -- "${files[@]}"; then
    echo "Already at $version."
  else
    git -C "$root" commit -q -m "Release v$version" -- "${files[@]}"
    echo "Committed \"Release v$version\"."
  fi
  echo "Next: git tag v$version && git push origin HEAD v$version"
else
  echo "Version set to $version in: ${files[*]}"
fi
