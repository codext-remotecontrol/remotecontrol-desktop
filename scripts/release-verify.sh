#!/usr/bin/env bash
# Downloads files of a published release the way a browser does and checks each against the release: the size and
# SHA-256 GitHub reports for the asset and its line in SHA256SUMS.txt. Checks latest.json as well: the version, and
# that every platform entry has a signature and points at a file of this release.
#
#   scripts/release-verify.sh <tag> <base-url> <out-dir> <name>...
#
# <base-url> is https://github.com/<repo>/releases/download/<tag> or .../releases/latest/download.
# UPDATER_PLATFORMS (e.g. "darwin-aarch64 windows-x86_64") also downloads the files those latest.json entries point
# to into <out-dir>/updater/<platform>/ and, when minisign is installed, checks their signatures against
# UPDATER_PUBKEY (base64, as in tauri.conf.json). Env: GH_TOKEN, GITHUB_REPOSITORY.
set -euo pipefail

tag="${1:-}" base="${2:-}" out="${3:-}"
[ -n "$tag" ] && [ -n "$base" ] && [ -n "$out" ] || { echo "usage: $0 <tag> <base-url> <out-dir> <name>..." >&2; exit 2; }
shift 3
base="${base%/}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
platforms="${REQUIRED_PLATFORMS:-darwin-aarch64 darwin-x86_64 windows-x86_64 windows-aarch64 linux-x86_64 linux-aarch64}"
mkdir -p "$out"

fail() {
  echo "::error::$*"
  exit 1
}
sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
fetch() {
  curl -fsSL --retry 5 --retry-delay 5 --retry-all-errors -o "$2" "$1" || fail "could not download $1"
}

id="$(gh api "repos/$repo/releases/tags/$tag" --jq .id)" || fail "no published release $tag"
gh api --paginate "repos/$repo/releases/$id/assets?per_page=100" \
  --jq '.[] | [.name, (.size | tostring), (.digest // "" | ltrimstr("sha256:"))] | @tsv' > "$out/assets.tsv"
echo "Release $tag has $(wc -l < "$out/assets.tsv" | tr -d ' ') files; downloading from $base"
fetch "$base/SHA256SUMS.txt" "$out/SHA256SUMS.txt"

# check <asset-name> <file>
check() {
  local name="$1" file="$2" line size digest actual
  line="$(awk -F'\t' -v n="$name" '$1 == n' "$out/assets.tsv")"
  [ -n "$line" ] || fail "$name is not a file of release $tag"
  size="$(cut -f2 <<<"$line")"
  digest="$(cut -f3 <<<"$line")"
  [ "$(wc -c < "$file" | tr -d ' ')" = "$size" ] || fail "$name: downloaded $(wc -c < "$file" | tr -d ' ') bytes, the release has $size"
  actual="$(sha256 "$file")"
  [ -z "$digest" ] || [ "$actual" = "$digest" ] || fail "$name: SHA-256 $actual, GitHub has $digest"
  if [ "$name" != SHA256SUMS.txt ]; then
    tr -d '\r' < "$out/SHA256SUMS.txt" | grep -Eq "^$actual [ *]$name\$" || fail "$name: SHA-256 $actual is not in SHA256SUMS.txt"
  fi
  echo "  ok: $name ($size bytes, sha256 $actual)"
}

check SHA256SUMS.txt "$out/SHA256SUMS.txt"
for name in "$@"; do
  fetch "$base/$name" "$out/$name"
  check "$name" "$out/$name"
done

fetch "$base/latest.json" "$out/latest.json"
check latest.json "$out/latest.json"
want="${tag#v}"
version="$(jq -r .version "$out/latest.json")"
[ "$version" = "$want" ] || [ "$version" = "${want%%-*}" ] || fail "latest.json is version $version, the release is $tag"
jq -e '(.pub_date | fromdateiso8601) and (.notes | type == "string")' "$out/latest.json" >/dev/null ||
  fail "latest.json lacks pub_date or notes"
prefix="https://github.com/$repo/releases/download/$tag/"
for p in $platforms; do
  url="$(jq -r --arg p "$p" '.platforms[$p].url // empty' "$out/latest.json")"
  [ -n "$url" ] || fail "latest.json has no $p entry"
  [ -n "$(jq -r --arg p "$p" '.platforms[$p].signature // empty' "$out/latest.json")" ] || fail "latest.json: $p has no signature"
  [[ "$url" == "$prefix"* ]] || fail "latest.json: $p points outside release $tag ($url)"
  awk -F'\t' -v n="${url#"$prefix"}" '$1 == n { found = 1 } END { exit !found }' "$out/assets.tsv" ||
    fail "latest.json: $p points to ${url#"$prefix"}, which is not in the release"
done
echo "  ok: latest.json $version with $(jq '.platforms | length' "$out/latest.json") platforms"

if [ -n "${UPDATER_PLATFORMS:-}" ]; then
  pubkey=""
  if [ -n "${UPDATER_PUBKEY:-}" ] && command -v minisign >/dev/null; then
    pubkey="$out/updater.pub"
    printf '%s' "$UPDATER_PUBKEY" | base64 --decode > "$pubkey"
  fi
  for p in $UPDATER_PLATFORMS; do
    url="$(jq -r --arg p "$p" '.platforms[$p].url' "$out/latest.json")"
    name="${url#"$prefix"}"
    mkdir -p "$out/updater/$p"
    fetch "$url" "$out/updater/$p/$name"
    check "$name" "$out/updater/$p/$name"
    if [ -n "$pubkey" ]; then
      jq -r --arg p "$p" '.platforms[$p].signature' "$out/latest.json" | base64 --decode > "$out/updater/$p.minisig"
      minisign -Vq -p "$pubkey" -m "$out/updater/$p/$name" -x "$out/updater/$p.minisig" ||
        fail "latest.json: the $p signature does not match $name: installed apps would refuse the update"
      echo "  ok: $p update signature verified with the updater public key"
    fi
  done
fi
