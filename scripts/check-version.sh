#!/usr/bin/env bash
# Checks that every version file agrees with a release version and prints the app version.
#
#   scripts/check-version.sh 2.0.1         every file must say 2.0.1
#   scripts/check-version.sh 2.0.1-rc.1    every file must say 2.0.1-rc.1, or 2.0.1 (a release candidate of 2.0.1)
#
# Files: apps/desktop/package.json, apps/desktop/src-tauri/tauri.conf.json (its "version", the file it points to, or
# the crate version when it has none), the workspace Cargo.toml and apps/desktop/src-tauri/Cargo.toml.
# scripts/bump-version.sh sets them all.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
want="${1:-}"
want="${want#v}"
[[ "$want" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || { echo "usage: $0 <x.y.z[-pre]>" >&2; exit 2; }
core="${want%%-*}"

desktop="$root/apps/desktop"
tauri="$desktop/src-tauri"
for f in "$desktop/package.json" "$tauri/tauri.conf.json" "$tauri/Cargo.toml" "$root/Cargo.toml"; do
  [ -f "$f" ] || { echo "::error::${f#"$root"/} is missing" >&2; exit 1; }
done

# The version of a TOML section, or "workspace" for version.workspace = true.
toml_version() {
  awk -v section="$2" '
    /^[[:space:]]*\[/ { line = $0; gsub(/[[:space:]]|#.*/, "", line); inside = (line == "[" section "]"); next }
    inside && /^[[:space:]]*version[[:space:]]*(\.[[:space:]]*workspace[[:space:]]*)?=/ {
      if ($0 ~ /workspace/) { print "workspace"; exit }
      sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit
    }' "$1"
}

names=() versions=()
add() { names+=("$1"); versions+=("$2"); }

add apps/desktop/package.json "$(jq -r '.version // empty' "$desktop/package.json")"
workspace="$(toml_version "$root/Cargo.toml" workspace.package)"
add Cargo.toml "$workspace"
crate="$(toml_version "$tauri/Cargo.toml" package)"
[ "$crate" = workspace ] && crate="$workspace"
add apps/desktop/src-tauri/Cargo.toml "$crate"
conf="$(jq -r '.version // empty' "$tauri/tauri.conf.json")"
case "$conf" in
  "") conf="$crate" ;;
  *.json) conf="$(jq -r '.version // empty' "$tauri/$conf")" ;;
esac
add apps/desktop/src-tauri/tauri.conf.json "$conf"

app="${versions[0]}"
bad=0
for i in "${!names[@]}"; do
  if [ "${versions[$i]}" != "$app" ] || [ -z "${versions[$i]}" ]; then bad=1; fi
done
if [ "$app" != "$want" ] && { [ "$want" = "$core" ] || [ "$app" != "$core" ]; }; then bad=1; fi

if [ "$bad" = 1 ]; then
  echo "::error::the version files don't match $want (run scripts/bump-version.sh $want and commit):" >&2
  for i in "${!names[@]}"; do echo "  ${names[$i]}: ${versions[$i]:-none}" >&2; done
  exit 1
fi
echo "$app"
