# Native WebView round trips

This standalone application measures
[T-CLIENT-33](../../../docs/specs/compiled-row-runtime/09-client-and-rendering.md).
It uses a bundled page, synthetic data and no Fabric connection. Run it in the
foreground. A full run opens 1, 4 and 16 visible web views in sequence. One
sends messages and the others remain loaded. The busy condition consumes 4 ms of
the application's main thread every 16.67 ms.

Each direction uses one ASCII string per crossing. The stated size is the number
of UTF-8 bytes, including the sample ID. The clocks include transport,
serialization, dispatch and reply. They exclude creation of the input,
validation of the returned bytes, painting and engine execution. Binary data
encoded in base64 would cost more bytes. Platform string bridging may make
copies or store wider characters. These timings apply to the text transports
below.

- Page-origin measurements use `performance.now()` around the round trip. A zero
  means both timestamps fell on the same clock tick. Apple uses
  `WKScriptMessageHandlerWithReply` and Android uses `WebMessagePort`.
- For the reverse direction, the page requests a sample. Native code times its
  own echo using a monotonic clock, then returns the result. Apple uses
  `callAsyncJavaScript` with a structured argument and Android uses the same
  private port. The control messages affect achieved throughput and are outside
  the measured round trip.

## Run

Start in this directory. Keep the output folder private. Select an Xcode
installation with the iOS Simulator SDK for the Apple builds.

```sh
export OUT=$(mktemp -d)
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
bash build.sh mac
"$OUT/bench" --smoke > "$OUT/smoke.csv"
python3 report.py --smoke "$OUT/smoke.csv"
"$OUT/bench" > "$OUT/mac.csv"
python3 report.py "$OUT/mac.csv"
```

For an Apple Silicon simulator, set `SIM` to a booted simulator's UDID. After
the page displays “Finished”, copy its file and check the matrix. To run a smoke
test, append `--smoke` to the launch and report commands.

```sh
bash build.sh ios
id=dev.commonfabric.bridgebench
xcrun simctl install "$SIM" "$OUT/Bridge.app"
xcrun simctl launch --terminate-running-process "$SIM" "$id"
app=$(xcrun simctl get_app_container "$SIM" "$id" data)
cp "$app/Documents/results.csv" "$OUT/ios.csv"
python3 report.py "$OUT/ios.csv"
```

For an Android emulator, set `ANDROID_HOME` to an SDK with platform 36, build
tools 36.0.0 and platform tools. Put the JDK and `adb` on PATH. Set `AVD` to the
emulator serial. The local package uses a disposable debug key in `OUT`. Once
the page displays “Finished”, copy and check the data. For smoke mode append
`--ez smoke true` to the start command and `--smoke` to the report command.

```sh
bash build.sh android
id=dev.commonfabric.bridgebench
adb -s "$AVD" install -r "$OUT/bridge.apk"
adb -s "$AVD" shell am start -S -n "$id/.Bench"
adb -s "$AVD" exec-out run-as "$id" cat files/results.csv > "$OUT/android.csv"
python3 report.py "$OUT/android.csv"
```

These packages target local development. Record the device, OS, WebView build,
physical or virtual environment, display refresh rate and workload beside each
CSV. The 120 Hz target is a message rate. A simulator run cannot establish
latency on a 120 Hz phone or a tablet.

### Physical devices

Use a dedicated test device and keep its screen on and the application visible.
For an Android phone or tablet, use the same APK and commands with the serial of
a development device running Android 10 or later. Enable USB debugging for the
test and approve the development machine on the device. Record the Android
System WebView version and actual selected display mode.

For an iPhone or iPad, create an iOS application target in Xcode with a distinct
development bundle ID, a provisioning team and minimum deployment version 17.
Use `Bridge.swift` as its only application source. Add `bench.html` to Copy
Bundle Resources. Remove the template's storyboard. Enable the scene manifest
with multiple windows disabled. The application delegate provides the scene
configuration. Run a Release build with optimizations and the debugger detached.
After completion use Xcode's Devices and Simulators window to download the app
container. Run `report.py` on `AppData/Documents/results.csv` and record the
device's display settings.

## Read the measurements

Each full case warms up eight echoes and measures 60. The 192 rows cover both
senders, all eight sizes from 64 B to 1 MiB in factors of four, both loads, 60
and 120 Hz, and the three view counts. Smoke runs use one view, the smallest and
largest sizes, two warmups and four timed samples. The target cadence takes
about 163 seconds of messages in a full run and 1.2 seconds in smoke mode. Add
startup, reply draining and web view creation. An overloaded bridge can take
longer.

The scheduler aims for the requested interval and permits up to eight concurrent
samples to bound the backlog. The CSV gives the actual start rate and peak
outstanding requests. Check these before interpreting latency. Each row gives
the median, nearest-rank p95, maximum and count of round trips longer than a
frame (16.67 or 8.33 ms). The report checks coverage and reports the slowest
achieved rate and worst per-case statistics across sizes and view counts. A
warning marks rates below 95% of target. A low p95 at a lower achieved rate does
not establish that the bridge can sustain the requested cadence. Check this
especially on an Android emulator where a large string can back up the port.
Keep the CSV for individual conditions. A p95 within a frame leaves only the
remaining fraction for prediction and drawing.

The second table groups rows by payload size. Its median of per-case p95s
weights each condition equally. The last columns count cases that fell below 95%
of target and individual samples over budget. Report physical devices,
simulators and emulators separately with the OS, WebView version, allocated
resources and any concurrent load.

## Prototype measurements

Each target ran 192 cases of 60 round trips. The rate column counts cases below
95% of the requested cadence. The late column counts individual samples longer
than one frame, out of 11,520. The last column reports the highest p95 of any
one case.

| Target                               | Below rate |  Late |  Worst p95 |
| ------------------------------------ | ---------: | ----: | ---------: |
| Mac, M5 Max, macOS 27.2              |          0 |     1 |       5 ms |
| iPhone 17 Pro simulator              |          1 |   268 |      52 ms |
| iPad Pro M5 simulator, 11 inch       |          0 |    25 |       7 ms |
| Android API 36 emulator, WebView 133 |        142 | 5,625 | 1,690.4 ms |

The Android emulator had two CPU cores, 2,560 MB of memory and SwiftShader.
Concurrent builds and a first-boot dialog affected scheduling. None of these
runs measures performance on a physical phone. Keep the bridge bounded and
coalesce updates for hidden pages.

A separate Mac run used two live WKWebViews, the debug Rust host and a loopback
Studio light. A scripted click to the first text change took 92 ms at the median
and 185 ms at p95 over 31 clicks after four warmups, with concurrent builds. Two
faster runs ended with both views at the same level. The live run missed a
one-frame target. Measure the vote workload on release builds and physical
devices before drawing conclusions about interaction latency.
