#!/usr/bin/env bash
# Uploads files to a GitHub release, three at a time, each replacing an asset of the same name (also one a failed
# try left behind). Prints the download URL of every file.
#
#   scripts/release-upload.sh <release-id> <file>...
#
# Env: GH_TOKEN, GITHUB_REPOSITORY.
set -euo pipefail

[ -n "${GH_TOKEN:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] || { echo "::error::GH_TOKEN and GITHUB_REPOSITORY must be set"; exit 1; }
RELEASE_ID="$1"
shift
[ "$#" -gt 0 ] || exit 0
export RELEASE_ID

upload_one() {
  local file="$1" name type old out try size
  [ -f "$file" ] || { echo "::error::$file does not exist"; return 1; }
  # GitHub stores spaces in asset names as dots.
  name=$(basename "$file" | tr ' ' '.')
  case "$name" in
    *.dmg) type=application/x-apple-diskimage ;;
    *.json) type=application/json ;;
    *.txt) type=text/plain ;;
    *.gz) type=application/gzip ;;
    *) type=application/octet-stream ;;
  esac
  out=$(mktemp)
  for try in 1 2 3 4; do
    old=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID/assets?per_page=100" --jq ".[] | select(.name == \"$name\") | .id") || true
    for id in $old; do gh api -X DELETE "repos/$GITHUB_REPOSITORY/releases/assets/$id" >/dev/null || true; done
    # A stalled upload (under 50 KB/s for a minute) is given up and tried again.
    if curl -fsS -X POST -T "$file" --speed-limit 51200 --speed-time 60 \
      -H "Authorization: Bearer $GH_TOKEN" -H "Accept: application/vnd.github+json" -H "Content-Type: $type" \
      "https://uploads.github.com/repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID/assets?name=$name" -o "$out"; then
      jq -r '.browser_download_url // empty' "$out"
      rm -f "$out"
      return 0
    fi
    # curl can give up while GitHub still finishes a big upload: an asset that arrived whole counts.
    size=$(wc -c < "$file" | tr -d ' ')
    if gh api --paginate "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID/assets?per_page=100" \
      --jq ".[] | select(.name == \"$name\" and .state == \"uploaded\" and .size == $size) | .browser_download_url" | grep .; then
      rm -f "$out"
      return 0
    fi
    echo "::warning::upload of $name failed (try $try)"
    sleep $((try * 15))
  done
  rm -f "$out"
  echo "::error::could not upload $name"
  return 1
}
export -f upload_one

printf '%s\0' "$@" | xargs -0 -n1 -P3 bash -c 'upload_one "$0"'
