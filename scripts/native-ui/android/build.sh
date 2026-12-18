#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
sdk=${ANDROID_HOME:?Set ANDROID_HOME}
tools="$sdk/build-tools/36.0.0"
jar="$sdk/platforms/android-36/android.jar"
ndk="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/darwin-x86_64/bin"
export CC_aarch64_linux_android="$ndk/aarch64-linux-android28-clang"
export AR_aarch64_linux_android="$ndk/llvm-ar"
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo +1.93.0 build --locked --target aarch64-linux-android -p fabric-ui-host
out="$PWD/target/android"
work=$(mktemp -d "$CARGO_TARGET_DIR/apk.XXXXXXXX")
trap 'rm -r "$work"' EXIT
mkdir -p "$out" "$work/lib/arm64-v8a" "$work/classes" "$work/src"
"$CC_aarch64_linux_android" -shared -Wl,-z,max-page-size=16384 -Wl,--no-undefined -Wl,--exclude-libs,ALL -O2 \
  android/jni.c target/aarch64-linux-android/debug/libfabric_ui_host.a -llog -ldl -lm \
  -o "$work/lib/arm64-v8a/libfabric.so"
"$ndk/llvm-strip" "$work/lib/arm64-v8a/libfabric.so"
"$tools/aapt2" compile --dir android/res -o "$work/res.zip"
"$tools/aapt2" link -I "$jar" -o "$work/app.apk" --manifest android/AndroidManifest.xml \
  --java "$work/src" "$work/res.zip"
javac -source 11 -target 11 -Xlint:-options -classpath "$jar" -d "$work/classes" \
  "$work/src/dev/commonfabric/ui/R.java" android/src/*.java
"$tools/d8" --min-api 29 --lib "$jar" --output "$work" "$work"/classes/dev/commonfabric/ui/*.class
(cd "$work" && zip -q app.apk classes.dex lib/arm64-v8a/libfabric.so)
"$tools/zipalign" -f -P 16 4 "$work/app.apk" "$work/aligned.apk"
if [ ! -e "$out/debug.jks" ]; then
  keytool -genkeypair -keystore "$out/debug.jks" -alias androiddebugkey -keyalg RSA \
    -storepass android -keypass android -validity 365 -dname "CN=Local Fabric experiment"
fi
"$tools/apksigner" sign --ks "$out/debug.jks" --ks-pass pass:android --out "$out/fabric.apk" "$work/aligned.apk"
"$tools/apksigner" verify "$out/fabric.apk"
