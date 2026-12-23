#!/usr/bin/env bash
# Signs Windows files (exe, dll, installers) with Authenticode through Azure Artifact Signing. jsign does the signing,
# so it runs on Windows (Git Bash), macOS and Linux. The Tauri bundler calls it for every file it signs.
#
#   scripts/windows-sign.sh <file>...
#
# Env: AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET (an app registration with the "Artifact Signing
# Certificate Profile Signer" role), WINDOWS_SIGNING_ENDPOINT (https://neu.codesigning.azure.net/),
# WINDOWS_SIGNING_ACCOUNT, WINDOWS_SIGNING_PROFILE; JSIGN_JAR (path of jsign.jar) unless jsign is installed.
# Without WINDOWS_SIGNING_ACCOUNT the files stay unsigned: an error in the official repository, a warning in a fork.
set -euo pipefail

OFFICIAL_REPO="codext-remotecontrol/remotecontrol-desktop"
[ $# -gt 0 ] || { echo "usage: $0 <file>..." >&2; exit 2; }

if [ -z "${WINDOWS_SIGNING_ACCOUNT:-}" ]; then
  if [ "${GITHUB_REPOSITORY:-}" = "$OFFICIAL_REPO" ]; then
    echo "::error::the Windows signing secrets are missing: official builds are never shipped unsigned (docs/RELEASING.md)"
    exit 1
  fi
  echo "::warning::no Windows signing setup: $* stay unsigned (SmartScreen will warn)"
  exit 0
fi

for name in AZURE_TENANT_ID AZURE_CLIENT_ID AZURE_CLIENT_SECRET WINDOWS_SIGNING_ENDPOINT WINDOWS_SIGNING_PROFILE; do
  [ -n "${!name:-}" ] || { echo "::error::$name is missing (docs/RELEASING.md)"; exit 1; }
done

if [ -n "${JSIGN_JAR:-}" ]; then
  jsign=(java -jar "$JSIGN_JAR")
elif command -v jsign >/dev/null; then
  jsign=(jsign)
else
  echo "::error::jsign is missing: set JSIGN_JAR or install jsign"
  exit 1
fi

files=()
for f in "$@"; do
  [ -f "$f" ] || { echo "::error::$f does not exist"; exit 1; }
  # Git Bash: a path both bash and Java read (C:/a/b.exe).
  if command -v cygpath >/dev/null; then f="$(cygpath -m "$f")"; fi
  files+=("$f")
done

# The secret goes to curl on stdin and the token to jsign through the environment: neither shows up in `ps`.
WINDOWS_SIGNING_TOKEN="$(printf '%s' "$AZURE_CLIENT_SECRET" | curl -fsS --retry 3 \
  "https://login.microsoftonline.com/$AZURE_TENANT_ID/oauth2/v2.0/token" \
  -d grant_type=client_credentials -d "client_id=$AZURE_CLIENT_ID" -d scope=https://codesigning.azure.net/.default \
  --data-urlencode client_secret@- | sed -n 's/.*"access_token":"\([^"]*\)".*/\1/p')"
[ -n "$WINDOWS_SIGNING_TOKEN" ] || { echo "::error::Azure returned no access token (AZURE_CLIENT_SECRET expired?)"; exit 1; }
export WINDOWS_SIGNING_TOKEN

endpoint="${WINDOWS_SIGNING_ENDPOINT#https://}"
endpoint="${endpoint%%/*}"
echo "Signing ${files[*]}"
sign() {
  MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "${jsign[@]}" --storetype TRUSTEDSIGNING --keystore "$endpoint" \
    --storepass env:WINDOWS_SIGNING_TOKEN --alias "$WINDOWS_SIGNING_ACCOUNT/$WINDOWS_SIGNING_PROFILE" \
    --tsaurl http://timestamp.acs.microsoft.com --tsmode RFC3161 --tsretries 5 --replace "${files[@]}"
}
# A release signs dozens of files, and one request that Azure drops would fail all of it.
for wait in ${WINDOWS_SIGNING_WAITS:-5 20 60}; do
  if sign; then exit 0; fi
  echo "::warning::signing failed, trying again in $wait s"
  sleep "$wait"
done
sign
