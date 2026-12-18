#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cargo +1.93.0 build --locked --target aarch64-apple-ios-sim -p fabric-ui-host
sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
app=target/FabricLab.app
widget="$app/PlugIns/FabricWidget.appex"
mkdir -p "$widget"
cp presentation/main.tsx.assets "$app/scene.assets"
opts=(-parse-as-library -target arm64-apple-ios17.0-simulator -sdk "$sdk")
xcrun --sdk iphonesimulator swiftc "${opts[@]}" -import-objc-header host/ui.h swift/*.swift apple/{App,Shared}.swift \
  target/aarch64-apple-ios-sim/debug/libfabric_ui_host.a -o "$app/FabricLab"
xcrun --sdk iphonesimulator swiftc "${opts[@]}" -application-extension apple/{Widget,Shared}.swift -o "$widget/FabricWidget"
python3 - "$app" "$widget" <<'PY'
import plistlib, sys
from pathlib import Path
for i,path in enumerate(sys.argv[1:]):
    p = Path(path)
    info = dict(CFBundleIdentifier="dev.commonfabric.lab" + (".widget" if i else ""),
                CFBundleDisplayName=p.stem,CFBundleName=p.stem,CFBundleExecutable=p.stem,
                CFBundlePackageType="XPC!" if i else "APPL",
                CFBundleVersion="1", CFBundleShortVersionString="1.0",
                CFBundleSupportedPlatforms=["iPhoneSimulator"], MinimumOSVersion="17.0",
                UIDeviceFamily=[1,2])
    if i:
        info["NSExtension"] = dict(NSExtensionPointIdentifier="com.apple.widgetkit-extension")
    else:
        info.update(UILaunchScreen={},CFBundleURLTypes=[dict(CFBundleURLSchemes=["fabric-lab"])])
    (p/"Info.plist").write_bytes(plistlib.dumps(info))
Path("target/group.plist").write_bytes(plistlib.dumps(
    {"com.apple.security.application-groups":["group.dev.commonfabric.lab"]}))
PY
for bundle in "$widget" "$app"; do
  codesign --force --sign - --entitlements target/group.plist "$bundle"
  codesign --verify "$bundle"
done
