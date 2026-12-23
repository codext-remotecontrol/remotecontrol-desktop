#!/bin/bash
# Builds crates/rc-mobile for the app. The results are not in git.
#   scripts/build-engine.sh ios       -> modules/remote-engine/ios/RcMobile.xcframework (device + simulator)
#   scripts/build-engine.sh android   -> modules/remote-engine/android/src/main/jniLibs
# ABIS="arm64-v8a" builds only that one for Android.
set -euo pipefail
app="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$app/../.." && pwd)"
module="$app/modules/remote-engine"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.100.1}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/mobile}"
cd "$root"

ios() {
  export IPHONEOS_DEPLOYMENT_TARGET=16.4
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim >/dev/null 2>&1
  local libs=()
  for t in aarch64-apple-ios aarch64-apple-ios-sim; do
    cargo rustc -p rc-mobile --lib --release --locked --target "$t" --crate-type staticlib
    local headers="$CARGO_TARGET_DIR/$t/headers"
    rm -rf "$headers" && mkdir -p "$headers/RcMobile"
    cp "$root/crates/rc-mobile/include/rc_mobile.h" "$headers/RcMobile/"
    printf 'module RcMobile {\n  header "rc_mobile.h"\n  export *\n}\n' >"$headers/RcMobile/module.modulemap"
    libs+=(-library "$CARGO_TARGET_DIR/$t/release/librc_mobile.a" -headers "$headers")
  done
  rm -rf "$module/ios/RcMobile.xcframework"
  xcodebuild -create-xcframework "${libs[@]}" -output "$module/ios/RcMobile.xcframework" >/dev/null
  echo "RcMobile.xcframework ready"
}

android() {
  local sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
  local ndk="${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}"
  local host; host="$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64"
  local bin="$ndk/toolchains/llvm/prebuilt/$host/bin" api=26
  export ANDROID_NDK_HOME="$ndk" ANDROID_NDK_ROOT="$ndk" ANDROID_NDK="$ndk"
  local out="$module/android/src/main/jniLibs"
  for abi in ${ABIS:-arm64-v8a armeabi-v7a x86_64}; do
    local target clang
    case "$abi" in
      arm64-v8a) target=aarch64-linux-android clang=aarch64-linux-android ;;
      armeabi-v7a) target=armv7-linux-androideabi clang=armv7a-linux-androideabi ;;
      x86_64) target=x86_64-linux-android clang=x86_64-linux-android ;;
    esac
    rustup target add "$target" >/dev/null 2>&1
    local under="${target//-/_}" upper
    upper="$(echo "$under" | tr '[:lower:]' '[:upper:]')"
    export "CC_$under=$bin/$clang$api-clang" "CXX_$under=$bin/$clang$api-clang++" "AR_$under=$bin/llvm-ar"
    export "CARGO_TARGET_${upper}_LINKER=$bin/$clang$api-clang"
    # Google Play needs 16 KB pages.
    export "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
    cargo rustc -p rc-mobile --lib --release --locked --target "$target" --crate-type cdylib
    mkdir -p "$out/$abi"
    "$bin/llvm-strip" --strip-unneeded -o "$out/$abi/librc_mobile.so" "$CARGO_TARGET_DIR/$target/release/librc_mobile.so"
  done
  ls -lh "$out"/*/librc_mobile.so
}

case "${1:-}" in
  ios) ios ;;
  android) android ;;
  *) echo "usage: $0 ios|android" >&2; exit 2 ;;
esac
