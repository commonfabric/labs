#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
mkdir -p target
swiftc -parse-as-library swift/SessionCleanup.swift apple/Shared.swift apple/test/SnapshotTest.swift -o target/widget-test
target/widget-test
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cargo +1.93.0 build --locked --target aarch64-apple-ios-sim -p fabric-ui-host
sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
app=target/FabricLab.app
widget="$app/PlugIns/FabricWidget.appex"
mkdir -p "$widget"
cp presentation/main.tsx.assets "$app/scene.assets"
OUT="$PWD/$app" SWIFT_PIN="$PWD/target/iOSWebAsset.swift" bash render-host/build.sh
# Simulator entitlements belong to the executable's __TEXT section.
python3 - <<'PLIST'
import plistlib
from pathlib import Path
for target, suffix in (("Lab", ""), ("Widget", ".widget")):
    app = "CFDEMO1064.dev.commonfabric.lab" + suffix
    permissions = {
        "application-identifier": app,
        "com.apple.security.application-groups": ["group.dev.commonfabric.lab"],
    }
    if target == "Lab":
        permissions["keychain-access-groups"] = [app]
    Path(f"target/{target}.plist").write_bytes(plistlib.dumps(permissions))
PLIST
entitlements=(-Xlinker -sectcreate -Xlinker __TEXT -Xlinker __entitlements -Xlinker)
opts=(-parse-as-library -target arm64-apple-ios17.0-simulator -sdk "$sdk")
xcrun --sdk iphonesimulator swiftc "${opts[@]}" -import-objc-header host/ui.h swift/*.swift target/iOSWebAsset.swift apple/{App,Shared}.swift \
  target/aarch64-apple-ios-sim/debug/libfabric_ui_host.a "${entitlements[@]}" target/Lab.plist -o "$app/FabricLab"
# WidgetKit launches the extension through Foundation. A plain Swift
# executable exits before the system can read the widget descriptor.
xcrun --sdk iphonesimulator swiftc "${opts[@]}" -application-extension -Xlinker -e -Xlinker _NSExtensionMain \
  apple/{Widget,Shared}.swift "${entitlements[@]}" target/Widget.plist -o "$widget/FabricWidget"
python3 - "$app" "$widget" <<'PY'
import plistlib, re, subprocess, sys
from pathlib import Path

# Importing Foundation alone does not ensure the extension starts there.
binary = Path(sys.argv[2]) / "FabricWidget"
def otool(option):
    return subprocess.check_output(["xcrun", "otool", option, binary], text=True)

commands = otool("-l")
segment = re.search(r"segname __TEXT\s+vmaddr (\S+)\s+vmsize \S+\s+fileoff (\S+)", commands)
entry = re.search(r"cmd LC_MAIN\s+cmdsize \d+\s+entryoff (\S+)", commands)
if not segment or not entry:
    sys.exit("Missing widget entry point")
address = int(segment[1], 0) + int(entry[1], 0) - int(segment[2], 0)
stubs = otool("-Iv").split("(__TEXT,__stubs)", 1)[-1].split("Indirect symbols", 1)[0]
if not any(int(stub, 16) == address for stub in re.findall(
    r"(?m)^(0x[0-9a-fA-F]+)\s+\d+\s+_NSExtensionMain$", stubs
)):
    sys.exit("WidgetKit must launch through NSExtensionMain")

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
PY
for bundle in "$widget" "$app"; do
  codesign --force --sign - "$bundle"
  codesign --verify "$bundle"
done
