#!/bin/bash
# Google Play bundle and an APK of the same build, signed with the upload key.
# Needs ~/.android-keystores/remotecontrol/keystore.properties (or KEYSTORE_PROPERTIES).
set -euo pipefail
cd "$(dirname "$0")/.."
props="${KEYSTORE_PROPERTIES:-$HOME/.android-keystores/remotecontrol/keystore.properties}"
get() { sed -n "s/^$1=//p" "$props"; }
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
out="${OUT:-/tmp/remotecontrol-android}"
rm -rf "$out" && mkdir -p "$out"

scripts/build-engine.sh android
CI=1 bunx expo prebuild --clean -p android --no-install

# The passwords go in through the environment, not the command line.
export ORG_GRADLE_PROJECT_RC_STORE_FILE="$(get storeFile)" ORG_GRADLE_PROJECT_RC_STORE_PASSWORD="$(get storePassword)"
export ORG_GRADLE_PROJECT_RC_KEY_ALIAS="$(get keyAlias)" ORG_GRADLE_PROJECT_RC_KEY_PASSWORD="$(get keyPassword)"
# Two packages at once don't fit into the 2 GB of Expo's template.
gradle=(./gradlew "-Dorg.gradle.jvmargs=-Xmx4g -XX:MaxMetaspaceSize=1g")
(cd android && "${gradle[@]}" :app:dependencies --configuration releaseRuntimeClasspath >"$out/dependencies.txt" 2>&1)
if grep -qE 'com\.google\.(mlkit|firebase|android\.gms|android\.datatransport)' "$out/dependencies.txt"; then
  echo "Google's ML Kit or Play Services are back in the app, see $out/dependencies.txt" >&2
  exit 1
fi
(cd android && "${gradle[@]}" :app:bundleRelease :app:assembleRelease --max-workers="${JOBS:-6}" >"$out/gradle.log" 2>&1) ||
  { tail -60 "$out/gradle.log"; exit 1; }
cp android/app/build/outputs/bundle/release/app-release.aab "$out/RemoteControl.aab"
cp android/app/build/outputs/apk/release/app-release.apk "$out/RemoteControl.apk"
ls -lh "$out"/RemoteControl.*
