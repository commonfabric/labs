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
bridge request. The test compiles a second web button label after building the
hosts and checks the newly installed wording before activation. The mobile test
follows a widget, opens an item, posts a reply and checks the widget update. It
runs on the Mac without a simulator. It also checks that ordinary calls, changed
disclosures, template replacements, switched providers, stale frames, other
sessions, read-only access and restricted fields cannot complete the lock. The
temporary directory and snapshots disappear on exit.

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
and put JDK 17 or later on PATH. The script uses `curl`, `shasum` and `unzip` to
install Gradle 9.3.1 with a pinned digest. It resolves the pinned Android,
Kotlin, Compose and coroutines dependencies from Google and Maven Central. It
builds `target/android/fabric.apk` with JNI, a Compose launcher, Android
controls and RemoteViews. The launcher uses an emulator-only adb reverse mapping
to reach the loopback port.

```sh
rustup target add --toolchain 1.93.0 aarch64-linux-android
bash scripts/native-ui/android/build.sh
bash scripts/native-ui/Demo.command --mobile android
```

Select Topics or Studio light in the app. Add the Fabric widget from the system
widget picker. The card presentation exports `[UI.widget]` separately from
`[UI.android]` and `[UI.swiftUI]`. For the fictional board the mobile launcher
offers a reviewed grant of reader access to `everyone` on the disposable server.
A snapshot import stays private and cannot populate a widget.

The server checks the read-only grant, public membership and provider inputs.
Before each export the host checks membership in the same space and generation,
the view and row labels and every nested value. A missing row label on a delta
inherits only from the same public row. When public access ends, the foreground
app removes its snapshot. The operating system can still show a cached copy.

Both apps write a timestamped snapshot while active. WidgetKit reads the app
group file and asks the user to open the app after one hour. Android checks the
saved file in a dedicated widget process on update and resize. Both readers
ignore future timestamps and snapshots at least an hour old. Android's widget
process runs under the same application identity. Neither widget opens a session
or receives a control. Links open the discussion in the app.

Choose **Close session and forget local copy** in Android's Storage tab or
Apple's reader menu to stop the reader and remove the widget file. The app asks
the system to refresh its widgets. A queued frame from the closed session cannot
publish again. Android's **Remove local storage** keeps the live reader and its
public widget running. Closing a demo session leaves the launcher's fixture in
place until the launcher exits.

If either removal fails, retry closing the session. Both apps attempt the other
removal and report which data remains. A retry after recreation opens only the
local replica for erasure. It cannot replay queued writes. If Android can no
longer recover a key, the app removes the unusable key material. Inaccessible
encrypted files can remain on the device.

### Check widget isolation

Use a disposable simulator or emulator with fictional discussions. Place a
widget with the system picker. Open a discussion from the widget, post a reply,
check the new count and close the session. Wait for a new timeline or resize the
widget before checking that the discussion disappears.

For T-CLIENT-35, trace only the widget process during these updates. On Android,
use the debug app's `run-as` identity and trace `openat`, `socket` and `connect`
in `dev.commonfabric.ui:widget`. On the iOS simulator, attach LLDB to
`FabricWidget` and count calls to the timeline provider, file opens, SQLite
opens, socket creation and connections. The extension reads `widget.json` from
the app group. To test the extension independently of the app, replace and
withdraw a fictional snapshot there and switch the widget size after each
change.

Require a visible change and an observed snapshot read. A missing callback makes
a trace inconclusive. Check for an attempted read of the missing file after
withdrawal, no replica access and no network calls. A trace covers the observed
callbacks only. The system can cache their results.

#### Observations on disposable devices

| Trace                                                                  | Snapshot access                                                                           | What appeared                                                                                                          |
| ---------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| Android API 36, arm64, launcher widget, `strace` on the widget process | Five successful opens of `widget.json` and one `ENOENT` after sign-out                    | Three replies, then four after sending a reply in the app, then “Open Fabric to reconnect”                             |
| iOS 26.5 simulator, WidgetKit, LLDB on the extension                   | Five `getTimeline` calls, each reaching `current` and opening the app group snapshot path | Medium with four replies, large with five after fixture replacement, small with “Open Fabric to refresh” after removal |

Neither trace showed a socket, connection or replica open during the observed
updates. On iOS the file came from a synthetic fixture. The Android app wrote
its snapshot from the live loopback board. These observations cover the launcher
processes on the named devices.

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
  `webPanel` split layout and the `[UI.swiftUI]` scroll view. Its `[UI.gpu]`
  root is just that call. The original `[UI]` forwards to the provider.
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
  subscription, control handles and latest frame. The frame's `actionError` says
  what happened to the last action unless it committed: the server refused it,
  it failed, or it ran with a result that the reader may not see. The last of
  these is not an error. An installed presentation belongs to one version of the
  presenter and of its provider. When either is updated, the server ends the
  view. It can be opened again once the operator has reinstalled the
  presentation. An action can run before the server answers `busy` or the
  connection ends. The library then asks for the outcome of that event, also
  after a reconnect, and accepts no other action from the surface until it
  knows. A withdrawn view ends its stream. Ratatui uses the Rust API. SwiftUI
  uses the C interface and Android calls the same functions through JNI. The
  library decodes deliveries and resolves opaque control handles against the
  current frame. The light web panel uses this same host through its C
  interface. The WebGL scene uses `render.py` and `cf session` for ordinary
  interactions. Python also launches the disposable server and installs
  fixtures.
- Ordinary controls carry arguments for a new signed event. The server withholds
  those controls when the composition sees confidential data.

## Read and write from application code

The app owns a Rust session. Ratatui calls it directly. Swift and Android use
the C ABI and Android adds JNI. One reader can keep three kinds of subscriptions
open together.

- Write native overrides alongside `...page` with the imported `UI`. The demo
  lowers `[UI.terminal]`, `[UI.swiftUI]`, `[UI.android]`, `[UI.widget]` and
  `[UI.gpu]` to parameterized data queries. For example, the SwiftUI host
  selects `[UI.swiftUI]` and follows the installed `native_swiftUI` query. The
  wrapper delegates the provider's other exports through the pattern compiler.
  Ordinary named JSX views keep their own render protocol.
- Application code follows named exports. The [reading list](headless/main.tsx)
  exposes only data and an ordinary verb. The native Topics screen uses the
  provider's activity, detail and comment exports directly.
- An embedded web view receives template registrations and changes for its own
  mount. The host resolves a `web-view` child to the installed provider's
  original `[UI]`. Providers with only `[UI.web]` need a default view for this
  mount. The mixed screen shows an application-owned summary above that UI. See
  [the renderer](render-host/README.md).

In Swift, a view owns the task that consumes a query. A replacement query
cancels its predecessor. For example, inside a throwing async function with a
`Topics` reader, consume complete, ordered snapshots with

```swift
let query = try topics.activity()
for try await page in try query.snapshots() {
    print(page.status, page.position, page.value.count)
}
```

The Swift query also offers `changes(_:)` for consumers applying edits. On
Android, `FabricData.follow(query)` returns a Flow and `observe(query)` adapts
it for Compose. The Rust [headless example](host/examples/headless.rs) follows
two views while writing through a third export. The ABI keeps labels, row
references and positions with each observation. A disconnected feed must clear
live content before rebinding. An update of the pattern also reports
`reconnecting`, and the feed continues with the new version. The server ends a
feed in the same way when the reader loses access. The library therefore asks
once more before it reports `withdrawn`, which terminates the observation.

Run `bash scripts/native-ui/Demo.command --verify-native` after the debug build.
This creates a disposable, fictional space and tests headless reads and writes,
offline restart, native controls and the original UI through the shared library
in WebKit. It opens a discussion, types “Noodles” in Lunch Poll without
submitting it, closes the ballot and opens two views of the light. After both
light views close, the test reopens Lunch Poll on the same connection. It checks
the saved option “Soup” in the tally and the private draft “Noodles” in the
option field.

The [Lunch Poll check](render-host/README.md#pending-display-values) measures a
pending vote while the server is stopped. The command needs the WebKit
installation used by the browser integration suite. Use `--serve` to keep an
isolated fixture open.

### Replica integration

Output retention requires two choices. The deployment advertises `replica` and
one bounded `retain-output-v1:<milliseconds>` lifetime. The application opts in
with a device key. The disposable deployment offers ten minutes. The mobile apps
use Keychain or Android Keystore to protect the key. A separate SQLite database
per reader holds encrypted output payloads and queued calls. Query identifiers,
plan hashes, sizes, generation, positions and deadlines are storage metadata.

For a session opened with `ui_session_with_replica`, call
`ui_session_forget_replica` to sign out. This closes the local session to new
requests before erasing the replica. Retry a failed erase on the same handle. If
the handle is gone, call `ui_erase_local` before signing in again. It erases the
current login. For sessions opened with `ui_session_open`, forgetting the
replica does nothing.

Other sessions opened with `ui_session_with_replica` for the same login check
SQLite's change counter at 250 ms intervals on a worker. When the original login
disappears, the host ends the session. If the check fails, the host logs a
storage error and closes that session without erasing the login. Clear native
views on stream closure, discard withdrawn observations and reset embedded
pages. A suspended application can observe the change later. Sign-out cannot
recall a call already accepted by the server. A new login with the same device
key has its own lifetime.

An attached reader also caches the signed public server description. A Rust
engine client that only needs metadata can register for discovery and revocation
with `client.cache_server_description(&replica)`. Choose this or a full
attachment. Only a full attachment can store rows. If a reduced offer no longer
covers the saved rows, the call withdraws the replica and returns an error.
Reopen the replica before registering again. The demo apps attach the full store
only when the server offers output retention. Metadata-only registration is a
separate Rust API. Use `replica.server_description(endpoint)` or
`session.stored_server(endpoint)` for offline diagnostics. The lookup checks the
exact scheme and authority, pinned deployment, signature and original `validFor`
interval. Treat a missing or expired copy as unavailable. A busy writer can skip
the copy, and saved views have priority over it. Reconnect always performs fresh
discovery. Cached offers grant no features.

For a live export the writer follows the subscription even while a pane is
hidden. Each server delivery updates all affected stored windows and withdrawals
in one transaction. Dropping the subscription ends tracking. A one-shot preload
stays at its original positions.

Only public output and output limited by absolute expiry are eligible. A stored
window preserves the labeled baseline and its order. Controls and review
receipts require a live delivery. A named export can resume an unchanged first
window by position, generation and projection digest. The server checks the
current release and sends fresh label and binding dictionaries. After a delta,
or for a presentation with an encoded cursor, reconnect requests a full window.
A Rust host can request one bounded extent through `Client::preload_export` and
read part of it with `Replica::load_window`. The preload leaves no open
subscription and cannot evict a mounted window. Retained views track the
specific stored record so a second process can withdraw a view before delivery
or while it is visible.

A live subscription or a stored screen protects its window from eviction by
other clients of the same reader. Keep the `StoredLease` returned by
`StoredOutput::into_parts` for the lifetime of the screen. The writer publishes
subscription changes asynchronously. Clients share a claim until the last view
closes. If a process exits, the next writer under pressure can reclaim its
windows through an operating system lock. The empty `.instance-N` files next to
the database are reusable lock slots.

While disconnected, the host loads stored screens on a worker. It skips or
abandons those loads as soon as a live lease is ready. Reconnecting with the
same retention lifetime only needs a read. The host checks the reader and allows
100 ms for storage validation. If that times out it retires the output cache and
publishes an online lease without storage. The worker cannot attach storage
later. Queued calls remain encrypted for a future authorized session.

Deliveries wait for the disk in memory, up to 16 MiB. A delivery over that limit
removes the stored copies of the windows it updates. Those windows stay on
screen and are stored again after their next subscription.

A server that is unreachable, busy or unavailable leaves stored views in place
until their deadlines, and the host keeps trying to connect. A server that
refuses the reader's authentication, authority or features ends them.

If the database is damaged or has an unknown format, opening the replica
replaces the file. Stored views are lost and the server delivers them again.
Queued calls and failures that can still be read move to the new file. If any
cannot, the list of queued calls gets an entry with the status `possibly-lost`
and no address, which the person can dismiss. A file written under another
device key is left unchanged, and opening it fails.

If live windows fill the budget, a new or growing window may stay online only.
The store drops any obsolete copy and rejects deliveries older than the missed
update. A new confirmation at the same positions can fit again. After more than
4,096 distinct pending misses, adding a missing window requires reopening its
subscription. Existing windows keep updating. Expiry, withdrawal and sign-out
still remove displayed copies.

An application can explicitly prepare an ordinary scalar verb while connected,
queue it while disconnected and inspect its stable event ID on restart. A queued
call can be waiting or uncertain. Uncertain calls check the recorded outcome
first. Use `Replica::enqueue_call_after` or supply `after` with the event IDs of
prerequisite calls when enqueuing through the data interface. The sender checks
their receipts in the confirmed generation before sending. Retry deadlines
survive restart. A restore that changes the generation leaves prerequisites
unconfirmed. Refusal also stops dependent calls. A failed call remains visible
until dismissed. See the [offline example](host/examples/offline.rs).

The permission to queue a verb ends with the server's retention lifetime. A call
queued before then keeps its place however long the device stays offline. The
call states the plan that was current when the application prepared the verb.
The server compares the verb's arguments in that plan with the current one. If
they are equal, the call runs. If they differ, its status becomes
`plan-changed`.

Enable local storage, then open **Offline requests** from the SwiftUI reader
menu or the Android storage screen. Choose **Prepare offline additions** while
connected. A host can then queue a reading list title even while disconnected.
The list shows the pending and unsuccessful requests for the reader on this
installation. Closing the list discards the draft. Sign-out also clears the
list. Dismissal acknowledges a failed request without resending it.

In Swift, iterate over `try session.queuedCalls()` with `for try await`. In
Kotlin, collect `data.queuedCalls()` and clear the screen on a null list. Both
open `follow-queued` on a replica session. Each update replaces the list. It
includes the event ID, address, status and an optional prerequisite ID.
Arguments, results and refusal details stay out of the feed. Intermediate states
can pass between samples. Use the event ID to check an outcome when it matters.
Removal from the list alone does not confirm a commit.

The native web host can reuse a verified executable across launches. Pass the
receiving core to `Client::mount_with_core` and call `Client::remember_plan`
after the first paint. A Rust client can opt in with either registration above.
The encrypted archive contains the root and its static imports, up to 32 plans
and 4 MiB. The client resolves the root online and rechecks the archive with the
current verifier before reporting any held hashes. The demo allows 50 ms for
this lookup. A pending archive occupies no installed plan slots until the core
accepts the first delivery. If the copy is missing, busy, incompatible or too
slow, the server can send the plans as usual. No saved executable restores a
session, gesture, endorsement or subscription.

The store does not persist private input relations. A web view can reopen a
[public notice](render-host/passive/main.tsx) from **Web → Bulletin** as plain
text when its verified template has no controls and its one complete labeled row
contains only public strings. The host regenerates that text from the record,
clears it on expiry or withdrawal and requires a live mount for interaction.
Topics needs a live web mount. Incremental catch-up across changed positions,
weak holds and offline prediction over held inputs belong to
[module 30](../../docs/specs/compiled-row-runtime/30-client-replica.md).

## One reviewed action

The [light provider](lamp/main.tsx) declares the protected write with
`TrustedActionWrite<Default<boolean, false>, typeof lock, "Lock", "LockLight">`
and binds its web button to the same handler. The
[presentation](authored/Light.tsx) returns `...page` and adds platform buttons
with `onClick={page.lock}`, a numeric disclosure and a disabled state.
`webPanel` is the demo's loopback panel. The original `[UI]` stays on the
provider. The regular browser shell does not render these extra outputs.

Mounted reviews use the deployment time in the session challenge plus monotonic
elapsed time. This keeps a fast device clock from dating a tap in the future.
The display still checks label expiry on the device clock. The server checks the
render receipt and its age. A stale receipt refreshes the mount and requires
another gesture.

Each target can mount one reviewed button. Its provider action must be a
`Verb<void>`. Supporting arguments would require including those values in the
disclosure and checking them again at commit. The headless `--press` command
refuses reviewed buttons.

The lowering pass extracts the target's wording and field bindings from JSX. The
installer records the compiled graph beside the disposable space store in
`presentations/` and supplies the selected declaration to each host. An author
can edit the wording and reinstall without adding a hash to a client or server.
Each button declares `data-ui-pattern="LockLight"`, `data-ui-action="Lock"` and
`data-ui-event-integrity="LockLight"`. The server checks these three literals
against the provider's independent write policy. The native profile supports one
event integrity name per control. A custom control supplies its UI name to
`Stream::confirm` along with the mounted control it displayed. The host checks
that name against its current binding and signs the full delivery record on
activation. The terminal, SwiftUI and Android applications return the name from
that binding, so the check cannot detect a wrong control there. The installer
checks that the export requires a person and records its verb ID and the
presentation's view ID. The server checks that the presenter returns the exact
disclosure it resolved for the provider. The Rust host checks the two plans,
instances, IDs and template before it supplies the **Fabric · binding verified**
badge to the renderer. The badge describes the displayed binding. It certifies
neither the author nor the viewer's permission to write.

The renderer reserves the control, and only the Rust host holds its receipt. The
browser sends an opaque activation token. The CLI session cannot sign a review
supplied on standard input.

A single signed interaction binds the presenter subscription, view, delivery,
platform template, provider contract, row, disclosure and event ID. The template
digest identifies what was displayed. It conveys no approval of the author. The
server checks the live receipt, recomputes the disclosure under the caller, and
requires the same terms. The CFC review verifier checks the write and the
sequencer records the claim. The prototype accepts a cross-pattern confirmation
only when `require_plan_endorsement` is false and the provider has no explicit
review rules. Listing the provider in `endorsed_plans` cannot approve a separate
presentation in strict mode. A stale receipt requires a fresh display and
gesture.

This prototype lets any pattern author declare an action. Its trusted local
installer binds a presentation to one provider and both plan versions. Only a
zero-argument action over a public numeric value and a boolean guard on one
space-scoped row is supported. A confidential disclosure fails closed. Use
fictional data and disposable signing keys on loopback. The negative tests
exercise invalid receipts inside a test build of the host.

Cross-pattern confirmation is a
[proposed client profile](../../docs/specs/compiled-row-runtime/09-client-and-rendering.md#native-presentations-proposal).
The prototype cannot prove what pixels a person saw. Release requires an
isolated review surface and protected keys. The operator accepts a
presentation's wording by installing it. Before anyone else can install one, the
server needs a way to verify statements signed by trusted publishers over each
target binding and its provider contract. Publisher verification remains open.
