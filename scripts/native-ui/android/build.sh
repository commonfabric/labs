#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
sdk=${ANDROID_HOME:?Set ANDROID_HOME}
tools="$sdk/build-tools/36.0.0"
ndk="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/darwin-x86_64/bin"
export CC_aarch64_linux_android="$ndk/aarch64-linux-android28-clang"
export AR_aarch64_linux_android="$ndk/llvm-ar"
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo +1.93.0 build --locked --target aarch64-linux-android -p fabric-ui-host
out="$PWD/target/android"
OUT="$out/assets" bash render-host/build.sh
lib="$out/jni/arm64-v8a"
mkdir -p "$lib"
"$CC_aarch64_linux_android" -shared -Wl,-z,max-page-size=16384 -Wl,--no-undefined -Wl,--exclude-libs,ALL -O2 \
  android/jni.c target/aarch64-linux-android/debug/libfabric_ui_host.a -llog -ldl -lm \
  -o "$lib/libfabric.so"
"$ndk/llvm-strip" "$lib/libfabric.so"

if [ ! -e "$out/debug.jks" ]; then
  keytool -genkeypair -keystore "$out/debug.jks" -alias androiddebugkey -keyalg RSA \
    -storepass android -keypass android -validity 365 -dname "CN=Local Fabric experiment"
fi

version=9.3.1
checksum=b266d5ff6b90eada6dc3b20cb090e3731302e553a27c5d3e4df1f0d76beaff06
gradle="$out/gradle-$version/bin/gradle"
if [ ! -x "$gradle" ]; then
  work=$(mktemp -d "$out/download.XXXXXXXX")
  trap 'rm -r "$work"' EXIT
  curl --fail --silent --show-error --location --retry 2 \
    --proto '=https' --proto-redir '=https' \
    "https://downloads.gradle.org/distributions/gradle-$version-bin.zip" \
    --output "$work/gradle.zip"
  echo "$checksum  $work/gradle.zip" | shasum -a 256 --check -
  unzip -q "$work/gradle.zip" -d "$work"
  mv "$work/gradle-$version" "$out/"
fi

export GRADLE_USER_HOME="${GRADLE_USER_HOME:-$out/gradle-home}"
"$gradle" -p android --project-cache-dir "$out/cache" testDebugUnitTest assembleDebug assembleDebugAndroidTest
# adb consumes a neighboring v4 signature if present. Gradle signs the
# debug APK in place and emits no separate signature.
rm -f "$out/fabric.apk.idsig"
cp "$out/app/outputs/apk/debug/FabricLab-debug.apk" "$out/fabric.apk"
"$tools/zipalign" -c -P 16 4 "$out/fabric.apk"
"$tools/apksigner" verify "$out/fabric.apk"
