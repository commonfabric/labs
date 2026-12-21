#!/bin/bash
# Builds the local, self-contained benchmark in a private output directory.
set -euo pipefail
cd "$(dirname "$0")"
out=${OUT:-$(mktemp -d)}
mkdir -p "$out"
out=$(cd "$out" && pwd)
case "${1-}" in
  mac)
    cp bench.html "$out"
    swiftc -parse-as-library -O Bridge.swift -o "$out/bench"
    echo "Built $out/bench" >&2
    ;;
  ios)
    app="$out/Bridge.app"
    mkdir -p "$app"
    cp bench.html "$app"
    xcrun --sdk iphonesimulator swiftc -parse-as-library -O \
      -target arm64-apple-ios17.0-simulator \
      -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
      Bridge.swift -o "$app/Bridge"
    python3 - "$app" <<'PY'
import plistlib
import sys
from pathlib import Path

info = dict(CFBundleIdentifier="dev.commonfabric.bridgebench",
            CFBundleDisplayName="Fabric bridge", CFBundleName="Bridge",
            CFBundleExecutable="Bridge", CFBundlePackageType="APPL",
            CFBundleVersion="1", CFBundleShortVersionString="1.0",
            CFBundleSupportedPlatforms=["iPhoneSimulator"], UIDeviceFamily=[1, 2],
            MinimumOSVersion="17.0", UILaunchScreen={},
            UIApplicationSceneManifest={"UIApplicationSupportsMultipleScenes": False})
(Path(sys.argv[1]) / "Info.plist").write_bytes(plistlib.dumps(info))
PY
    codesign --force --sign - "$app"
    codesign --verify "$app"
    echo "Built $app" >&2
    ;;
  android)
    sdk=${ANDROID_HOME:?Set ANDROID_HOME}
    tools="$sdk/build-tools/36.0.0"
    jar="$sdk/platforms/android-36/android.jar"
    work=$(mktemp -d "$out/build.XXXXXXXX")
    trap 'rm -r "$work"' EXIT
    mkdir "$work/assets" "$work/classes"
    cp bench.html "$work/assets"
    "$tools/aapt2" link -I "$jar" -o "$work/app.apk" \
      --manifest AndroidManifest.xml -A "$work/assets"
    javac -source 11 -target 11 -Xlint:-options -classpath "$jar" \
      -d "$work/classes" Bench.java
    "$tools/d8" --min-api 29 --lib "$jar" --output "$work" \
      "$work"/classes/dev/commonfabric/bridgebench/*.class
    (cd "$work" && zip -q app.apk classes.dex)
    "$tools/zipalign" -f 4 "$work/app.apk" "$work/aligned.apk"
    if [ ! -e "$out/debug.jks" ]; then
      keytool -genkeypair -keystore "$out/debug.jks" -alias androiddebugkey \
        -keyalg RSA -storepass android -keypass android -validity 365 \
        -dname "CN=Local bridge benchmark"
    fi
    "$tools/apksigner" sign --ks "$out/debug.jks" --ks-pass pass:android \
      --out "$out/bridge.apk" "$work/aligned.apk"
    "$tools/apksigner" verify "$out/bridge.apk"
    echo "Built $out/bridge.apk" >&2
    ;;
  *)
    echo "Usage: bash build.sh mac|ios|android" >&2
    exit 2
    ;;
esac
