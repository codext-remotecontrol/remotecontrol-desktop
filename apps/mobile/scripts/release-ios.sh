#!/bin/bash
# App Store build: archive, export, and with --upload send it to App Store Connect.
# Needs the distribution certificate in the keychain and, in the environment or ~/.config/remotecontrol/ios:
#   PROFILE_UUID (file profile-uuid), ASC_KEY_ID, ASC_ISSUER_ID, SIGN_IDENTITY (file asc.env), keychain.pass for the
#   keychain remotecontrol-signing, the API key in ~/.appstoreconnect/private_keys
set -euo pipefail
export LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8
cd "$(dirname "$0")/.."
conf="$HOME/.config/remotecontrol/ios"
[ -f "$conf/asc.env" ] && . "$conf/asc.env"
if [ -f "$conf/keychain.pass" ]; then
  security unlock-keychain -p "$(cat "$conf/keychain.pass")" "$HOME/Library/Keychains/remotecontrol-signing.keychain-db"
fi
PROFILE_UUID="${PROFILE_UUID:-$(cat "$conf/profile-uuid")}"
team=STSYBH724K
identity="${SIGN_IDENTITY:-Apple Distribution: Codext GmbH ($team)}"
out="${OUT:-/tmp/remotecontrol-ios}"
rm -rf "$out" && mkdir -p "$out"

scripts/build-engine.sh ios
CI=1 bunx expo prebuild --clean -p ios --no-install
(cd ios && pod install)

xcodebuild -workspace ios/RemoteControl.xcworkspace -scheme RemoteControl -configuration Release \
  -destination 'generic/platform=iOS' -archivePath "$out/RemoteControl.xcarchive" -derivedDataPath "$out/dd" \
  -jobs "${JOBS:-8}" DEVELOPMENT_TEAM=$team archive \
  CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="$identity" PROVISIONING_PROFILE_SPECIFIER="$PROFILE_UUID" \
  >"$out/archive.log" 2>&1 || { tail -40 "$out/archive.log"; exit 1; }

cat >"$out/export.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>teamID</key><string>$team</string>
<key>signingStyle</key><string>manual</string>
<key>signingCertificate</key><string>$identity</string>
<key>provisioningProfiles</key><dict><key>de.codext.remotecontrol</key><string>$PROFILE_UUID</string></dict>
<key>uploadSymbols</key><true/>
<key>destination</key><string>export</string>
</dict></plist>
PLIST
xcodebuild -exportArchive -archivePath "$out/RemoteControl.xcarchive" -exportPath "$out" \
  -exportOptionsPlist "$out/export.plist" >"$out/export.log" 2>&1 || { tail -30 "$out/export.log"; exit 1; }
ls -lh "$out"/*.ipa

if [ "${1:-}" = "--upload" ]; then
  xcrun altool --upload-app -f "$out"/*.ipa -t ios --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID"
fi
