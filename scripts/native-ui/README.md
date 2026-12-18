# Native UI subscription experiment

This local demo runs the compiled row server, Ratatui and macOS SwiftUI on
fictional data or a local Topics snapshot. Studio light also opens a loopback
web panel. Both native clients follow a single native view on a separate
presentation pattern. Topics keeps its original exports and web UI. Studio light
announces its preferred presentation.

## Run

Use macOS with Xcode, Python 3.10 or later, Deno and Rust via rustup. From the
repository root run

```sh
bash scripts/native-ui/prepare.sh
bash scripts/native-ui/Demo.command --verify
bash scripts/native-ui/Demo.command
```

Select Topics or Studio light. In Ratatui press 1 through 3 to select a
discussion, c to compose, Esc to cancel and Return to send. Use h and l for the
light. Press k, click Lock brightness in SwiftUI or click Lock this light in the
browser to freeze that level until the demo exits. Restart the demo for a fresh
light. Press q to close both clients. Each launch creates a disposable loopback
server. Noor and Eli use separate sessions of the same signing key.

The verification run drives both hosts through live subscriptions and signed
writes. It checks restrictions on fields, row existence, session roles and
verbs. A test fixture can tighten the transient provider projection before query
evaluation. A subsequent write checks that the two streams close on loss of
access. On separate lights, the test drives a Ratatui activation, a SwiftUI
activation, an Android template activation through the Rust host and a web
bridge request. The test compiles a second web button label after building
the\nhosts and checks the newly installed wording before activation. The mobile
test follows a widget, opens an item, posts a reply and checks the widget
update. It runs on the Mac without a simulator. It also checks that ordinary
calls, changed disclosures, template replacements, switched providers, stale
frames, other sessions, read-only access and restricted fields cannot complete
the lock. The temporary directory and snapshots disappear on exit.

## Mobile apps and home screen widgets

The demo targets an arm64 Android emulator and an Apple Silicon iOS Simulator.
Run `prepare.sh` first. Boot one local simulator or emulator before launching.
Keep the terminal open for the lifetime of the disposable server. Press Return
to stop it. Use only a trusted test image. The installer puts the disposable
actor's key and target registrations inside the app sandbox. Neither installer
reads a personal account key. The APK is a debuggable lab build.

For iOS, select Xcode with the iOS Simulator SDK. The build script creates
`target/FabricLab.app` with a WidgetKit extension for the simulator. The shared
app group is `group.dev.commonfabric.lab`. Running on hardware would require
provisioning the group, signing both targets and changing the transport setup.

```sh
rustup target add --toolchain 1.93.0 aarch64-apple-ios-sim
bash scripts/native-ui/apple/build.sh
bash scripts/native-ui/Demo.command --mobile ios
```

For Android, set `ANDROID_HOME` to the SDK with platform 36, build tools 36.0.0
and platform tools. Set `ANDROID_NDK_HOME` to the macOS NDK (tested with r28c)
and put a JDK on PATH. The script builds `target/android/fabric.apk` with JNI,
Android Views and RemoteViews. The launcher uses an emulator-only adb reverse
mapping to reach the host's loopback port.

```sh
rustup target add --toolchain 1.93.0 aarch64-linux-android
bash scripts/native-ui/android/build.sh
bash scripts/native-ui/Demo.command --mobile android
```

Select Topics or Studio light in the app. Add the Fabric widget from the system
widget picker. The card presentation exports `[UIwidget]` separately from
`[UIandroid]` and `[UIswift]`. For the fictional board the mobile launcher
offers a reviewed grant of reader access to `everyone` on the disposable server.
A snapshot import stays private and cannot populate a widget.

The server checks the read-only grant, public membership and provider inputs.
Before each export the host checks membership in the same space and generation,
the view and row labels and every nested value. A missing row label on a delta
inherits only from the same public row. When public access ends, the foreground
app removes its snapshot. The operating system can still show a cached copy.

Both apps write a timestamped snapshot while active. WidgetKit reads the app
group file and asks the user to open the app after one hour. Android reads the
saved file on update and resize. Neither widget opens a session or receives a
control. Links open the discussion in the app.

## Try a local Topics snapshot

Run either command after preparing the clients. The first opens the board in
Ratatui and SwiftUI. The second verifies the import and sends a test reply only
on a disposable copy.

```sh
bash scripts/native-ui/Demo.command --snapshot ~/cf-snapshots/topics-board-snapshot.json --count 300
bash scripts/native-ui/Demo.command --snapshot ~/cf-snapshots/topics-board-snapshot.json --verify
```

The loader reads the newest 300 numbered filings by default. Choose 1 to 512
consecutive topics marked public. Use only an export you can display locally.
The installed provider is `patterns/apps/topics/ui.tsx`. The loader sets the
starting number, calls the public filing, link, comment and mention verbs and
checks the returned rows. It preserves display names and topic numbers. The
signer and timestamps belong to the local replay, which changes activity order.
References outside the sample are skipped. The original file stays untouched.

Use the arrow keys and Return to open a discussion in Ratatui, or enter its
number and press Return. Page Up and Page Down scroll the discussion. In
SwiftUI, Browse filters the list by title or number. Each host follows one view
with up to 512 choices and the first 128 replies. Links and mentions are stored
on the board but omitted from these views. These commands open the native Topics
demo. Press q in the terminal to exit.

## One scene in WebGL and Metal

Run the constellation with a WebGL 2 browser. On macOS the launcher also opens
SwiftUI on the same board. Select a star in either client. Try Card and Expand
in the browser, or the expand button in the native panel. Browser links carry
the current topic number across views. Each client owns its selection. Edit the
heading with the pencil and press Return, or send a reply to add an orbiting
light. Control-C closes the disposable server. Use `--no-open` to print the
private local URL without opening either client.

```sh
bash scripts/native-ui/prepare.sh
bash scripts/native-ui/Demo.command --gpu
bash scripts/native-ui/Demo.command --verify-gpu
```

The verification command follows two split views, a card and a standalone scene
through the browser bridge. It checks live edits and rejection of expired and
cross-session actions. With the macOS client and the fictional fixture it also
drives native selection and captures Metal frames on each update. The bridge
test does not launch a browser.

With `--gpu --snapshot`, omit `--count` to load the full board or pass it to use
the bounded native sample described above. For the full board, supply a trusted
local export containing only public Topics with contiguous numbers. The importer
calls the provider's verbs on a fresh loopback space. It assigns new timestamps
and uses the export's original activity order for navigation. The title index
and oversize reply attachments are public fixture data outside the signed
subscription. Never use private data with this importer. A reply that exceeds
the single-event fuel budget gets a content-addressed placeholder in the board,
expanded locally by the GPU host.

```sh
bash scripts/native-ui/prepare.sh --release
bash scripts/native-ui/Demo.command --gpu --release --snapshot "$HOME/cf-snapshots/topics-board-snapshot.json"
```

### Authoring and host boundaries

[Constellation](authored/Constellation.tsx) defines the surface, its points,
their accessible labels and the select actions. The local lowering pass inlines
a named arrow function taking `view` and returning a surface. It hashes the
layout, ordered passes and GLSL files in one local package. Each mounted surface
carries that SHA-256 digest. CSS belongs to the browser host.

- [Topics](authored/Topics.tsx) mounts `constellation(view)` inside the
  `webPanel` split layout and the `[UIswift]` scroll view. Its `[UIgpu]` root is
  just that call. The original `[UI]` forwards to the provider.
- [Card](authored/Card.tsx) is a separate presentation with its own installation
  and subscription. It consumes activity and revision only and has no write
  grants. Selecting a point changes the cursor.
- The server evaluates `windowOf(items, "number", selected, 7)` over the
  authorized rows. The native picker follows up to 512 items in live activity
  order. The browser uses the fixture directory to request one page of seven at
  a time. Paging or searching starts a new subscription. Displayed titles
  refresh live. A full import can therefore show different neighbors in the two
  clients. Detail includes the first 128 replies.
- [WebGL](client/gpu.js) and [Metal](swift/Scene.swift) run the same quad,
  background, edge, point and label programs. Both shape text locally and expose
  real buttons over the points. SwiftUI expands inside its window. Pan, zoom and
  hover effects are browser features. The Metal wrapper supports the example's
  GLSL subset and fixed uniforms. It is not a GLSL compiler. The demo trusts one
  locally installed package. Never load untrusted shader code. The scene carries
  ordinary actions only.

## Scope

- The authored TSX in `authored/` goes through `lower.ts`. The generated
  patterns in `control/`, `card/` and `presentation/` contain the views and a
  closed graph. The demo supports a single same-space provider, a nonempty first
  window and a numeric cursor. Zero requests the authored default.
- The installer checks public contracts and writes trusted metadata for this
  private server. The server reads the graph on each evaluation. Treat this
  directory as server code. Keep the catalog local. The public schema still
  describes an internal record.
- `runtime/core/server/src/directory/application/native.rs` evaluates provider
  queries under the caller and transfers labeled data into the presenter. A
  provider change recomputes each subscribed root. The shared Rust library in
  `host/` shares one signed session across surfaces. Each surface owns its
  subscription, control handles and latest frame. Refusals appear as
  `actionError` on the frame. A withdrawn view ends its stream. Ratatui uses the
  Rust API. SwiftUI uses the C interface and Android calls the same functions
  through JNI. The library decodes deliveries and resolves opaque control
  handles against the current frame. The light web panel uses this same host
  through its C interface. The WebGL scene uses `render.py` and `cf session` for
  ordinary interactions. Python also launches the disposable server and installs
  fixtures.
- Ordinary controls carry arguments for a new signed event. The server withholds
  those controls when the composition sees confidential data.

### Replica integration

The prototype's remote backend emits `status: "current"`. A backend can also
deliver `"stored"` frames, which the host renders without controls or review
badges. Target outputs use the ordinary view protocol. The server binds the
presenter plan and export in the identifier dictionary and sends a generation
and the positions released for that view. A view without a space dependency can
report zero. The user position is optional. The provider plan is pinned by
installation.

The Rust client starts with an empty held-plan list and no resume positions or
generation. It expects a fresh baseline. A local backend still needs replica
storage, resume, prediction and offline start.

## One reviewed action

The [light provider](lamp/main.tsx) declares the protected write with
`TrustedActionWriteWithIntegrity` and binds its web button to the same handler.
The [presentation](authored/Light.tsx) returns `...page` and adds platform
buttons with `onClick={page.lock}`, a numeric disclosure and a disabled state.
`webPanel` is the demo's loopback panel. The original `[UI]` stays on the
provider. The regular browser shell does not render these extra outputs.

The lowering pass extracts the target's wording and field bindings from JSX. The
installer records the compiled graph beside the disposable space store in
`presentations/` and supplies the selected declaration to each host. An author
can edit the wording and reinstall without adding a hash to a client or server.
The provider's installed write policy supplies the action and surface. The
installer checks that the export requires a person and records its verb ID and
the presentation's view ID. The server checks that the presenter returns the
exact disclosure it resolved for the provider. The Rust host checks the two
plans, instances, IDs and template before it supplies the **Fabric · binding
verified** badge to the renderer. The badge describes the displayed binding. It
certifies neither the author nor the viewer's permission to write.

The renderer reserves the control, and only the Rust host holds its receipt. The
browser sends an opaque activation token. The CLI session cannot sign a review
supplied on standard input.

A single signed interaction binds the presenter subscription, view, delivery,
platform template, provider contract, row, disclosure and event ID. The template
digest identifies what was displayed. It conveys no approval of the author. The
server checks the live receipt, recomputes the disclosure under the caller, and
requires the same terms. The CFC review verifier checks the write and the
sequencer records the claim. Configured deployment review rules take precedence.
A stale receipt requires a fresh display and gesture.

This prototype lets any pattern author declare an action. Its trusted local
installer binds a presentation to one provider and both plan versions. Only a
zero-argument action over a public numeric value and a boolean guard on one
space-scoped row is supported. A confidential disclosure fails closed. Use
fictional data and disposable signing keys on loopback. The negative tests
exercise invalid receipts inside a test build of the host.

Cross-pattern confirmation is a
[proposed client profile](../../docs/specs/compiled-row-runtime/09-client-and-rendering.md#native-presentations-proposal).
The prototype cannot prove what pixels a person saw. Release requires an
isolated review surface, protected keys and a way to verify statements signed by
trusted publishers over each target binding and its provider contract. Publisher
verification and the cross-plan trust ruling remain open.
