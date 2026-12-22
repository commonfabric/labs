# Native engine host and mixed presentations

The native applications share a Rust engine with the web client. A person
can use native controls, an embedded web view and a pattern's own native
presentation on the same instance. Each reader has one core, session, row
image, signing sequence and pending queue. A profile or a change of read
authority selects a different reader. The host owns credentials and applies
CFC to reads, disclosures, gestures and retained data.

Follow [D54](../specs/compiled-row-runtime/decisions.md),
[the client contract](../specs/compiled-row-runtime/09-client-and-rendering.md),
[interface and reads](../specs/compiled-row-runtime/19-interface-and-reads.md)
and [the replica](../specs/compiled-row-runtime/30-client-replica.md).
[Weaver](../specs/compiled-row-runtime/24-surfaces.md#weaver) can cut over
through CFS before moving the engine into its application process.

## Delivery and review

Work through the stages below. Record a check only after inspecting the
evidence. Give each stage to an independent reviewer, address the findings
and repeat the relevant checks. Keep the compiler and pattern migration
for paired declarations independently landable. Verify the native contract
against that work before integration. Keep Topics unmodified.

### 1. Establish the boundary and measure the bridge

- [x] Map the existing row transport, browser engine, rendered mounts and
  native bindings. Specify where authority, ordering and subscription IDs
  are assigned. Identify changes to the host and any CFC ruling needed
  before changing policy. Record the native gesture decision in the spec.
- [x] Run the Mac, simulator and emulator portion of T-CLIENT-33 for the
  bridge transport. Exercise 64 B through 1 MiB at 60 and 120 messages per
  second, with 1, 4 and 16 web views and an idle or busy main thread. Record
  median and p95 by direction, size and device on Mac and in the phone
  and tablet simulators and Android emulator. Compare latency with the
  frame interval and document copy and encoding costs.
- [ ] Complete T-CLIENT-33 on a physical 120 Hz phone and tablet. Keep those results
  separate from simulator and emulator evidence.
- [x] Review the plan, benchmark, measured limits and transport decision.

### 2. Restore both sides of native trust

- [x] Require the provider to name the reviewed action, surface and event
  integrity. Require an independent declaration by the presenter for web,
  SwiftUI, Compose and Ratatui. Match both declarations when linking and
  when resolving the installed plans. Include the exact template, control,
  disclosures, instance, row, verb and positions in the verified delivery.
- [x] Allow a custom host control to state which UI it implements. The
  host attests to the gesture and what it showed. The name is the only
  extra API argument. The runtime binds the target path and snapshot
  digest to a retrievable labeled render record (§3.8.1 and §8.15.9).
  Keep space administration and cross-plan admission separate. The server
  verifies the statement against the requested contract and deployment policy. Keep
  credentials, nonce selection, labels and evidence construction outside
  pattern content. A web view may only report facts for its delivered node.
- [x] Exercise valid, absent, mismatched, disabled, stale and replayed
  actions, including the same verb behind two controls, changed disclosure,
  withdrawn authority, different readers, a required endorsement and an
  offline attempt. Review compiler, host and server together.

### 3. Give native controls a data interface

- [x] First establish one authenticated engine session. Prove that a
  READ-12 row subscription and a rendered subscription advance in one
  frame with a single receipt. Deliver ordered deltas separately from
  coalesced complete screens. Use distinct authority for exported verbs
  and rendered handlers even when their numbers collide.

- [x] Expose typed exports and row references from the installed interface.
  Support one read, windowed follow, parameter changes, cancellation and
  ordinary verb invocation with a stable event ID and labeled outcome.
  Preserve view, existence and field labels through deltas and withdrawal.
  A caller only reads named exports and writes through exported verbs.
- [x] Add Swift async sequences and SwiftUI observation, Kotlin Flow and
  Compose collection, and a Rust consumer. Build the Kotlin, coroutines
  and Compose dependencies and exercise the installed APK. Tie ownership to mounted views.
  Release on cancellation and isolate a superseded subscription's events.
  Support both full observations and ordered deltas. Expose freshness,
  waiting, prediction, refusal and withdrawal.
- [x] Demonstrate an independent headless pattern, plus a native Topics
  list, parameterized detail and composer using the existing exports.
  Verify updates without polling, cleanup, CFC revocation and outcome
  delivery. Review the API and platform lifetimes.

### 4. Host one engine and embed web content

- [x] Link the native build of the core. Share authenticated transport and
  receipt routing across rendered and rows-format subscriptions (READ-12).
  Handle mixed frames, plans, labels, confirmed mounts, prediction, ticks,
  disconnect and replacement baselines. Move target renderers to this host.
- [x] Share identical confirmed inputs, projections and decoded records
  across overlapping native engine mounts. Test independent order,
  divergence, reconvergence, rollback and releasing the last reference.
- [x] Transfer matching row updates by reference at changed positions for
  named exports. Verify the complete result with current labels, recover
  from an invalid transfer and exercise withdrawal after reopening.
- [ ] Extend catch-up to input holds and mounted engine snapshots. Measure
  the upload cost on unchanged views and the work of computing a new
  release on the server.
- [x] Package the matching browser renderer and components into each
  application. Mount the original UI by address in WKWebView and Android
  WebView. Scope commands and template registration to each mount. Send one
  buffer per gesture and at most one acknowledged server update per frame.
  Coalesce hidden views and resume them with one current update.
- [x] Keep keys, tokens, files and network requests with the host. Bind
  guest labels to frames before prediction. Reject messages from another
  origin, guest or retired mount. Reconstruct reviewed evidence from what
  the core delivered. Test a changed render report.
- [x] Compare native and WebAssembly change lists for the same recording.
  Confirm prediction on two mounts before the reply in the engine test.
- [x] Measure a pending Lunch Poll vote before the server can answer in
  desktop WebKit. Verify the tally, pressed state and removal on settlement.
  Exercise a display-only response and preserve the current render sequence.
- [x] Show a session-local counter prediction in two visible web views
  before the reply, one update on resume after hiding a view for ten
  seconds, and a mixed native and web Topics screen. Measure the ballot
  gesture and inspect each web view's website data, cookies, storage APIs
  and named globals on Mac (part of T-CLIENT-34).

Four recorded change lists matched between native and Wasm. One engine
test withheld the server reply and observed prediction on both mounts.
Live WebKit and Android tests exercised two views, a ten-second hidden
interval, review confirmation and cancellation. The
[bridge measurements](../../scripts/native-ui/bridge-bench/README.md)
cover Mac and simulated mobile devices. Native engine mounts share exact
row payloads after each successful delivery. Native input edits use
temporary columns for the touched keys and the same validation and
publication path as Wasm. With a disposable server paused for three
seconds, two WebKit views both drew a session-local counter change
during the pause. A durable counter with no authorized input binding
and the Studio light waited for the server. The WebKit
[ballot test](../../scripts/native-ui/render-host/README.md#pending-display-values)
measures the initiating view's pending display. In two sets of 11 votes
the median click to DOM update was 17 ms and 6 ms. The first run exceeded
one frame at 60 Hz during parallel builds. Physical device timing
and reliable one-frame feedback remain to be verified.

In a Mac application with two WKWebViews, both counters changed before
the disposable server resumed. Three changes during ten seconds with
one pane hidden produced one update when it returned. The same reader
then opened Lunch Poll and Topics. Across 31 scripted votes, the median
time from click to pending DOM change was 1 ms and p95 was 2 ms. Each
vote settled before the next click. A reply through the Swift binding
updated the SwiftUI header and the original web discussion together.
All four web views had empty website data stores and no credential
globals among the names checked. The checks leave other script memory unexamined.

### 5. Keep a durable replica

- [x] Enforce opt-in output retention. Bind an encrypted SQLite store to
  one deployment and delegated reader. Apply the deployment lifetime and
  label deadlines, and omit a window if any label disallows storage.
  Exercise wrong readers, process restarts and concurrent readers.
- [x] Use a bounded writer and publish confirmed positions and output
  atomically per window. Exercise eviction, stale writers, replacement
  with the same deadline, withdrawal, sign-out and expiry on disk and in
  buffered deliveries.
- [x] Open retained outputs before connecting. Support confirmation of
  an unchanged named window, restore gaps and replacement baselines.
  Preload a bounded extent, check order and labels in a local slice and
  keep dormant windows from displacing mounted ones.
- [x] Persist prepared ordinary scalar invocations before sending. Keep
  stable IDs, unsent and uncertain states, prerequisites and retry times.
  Exercise sender ownership, restart, expiry, receipt loss, refusal and
  dependent rollback. Keep reviewed gestures online.
- [x] Observe pending calls and failures across sessions on one device.
  Show the list in SwiftUI and Compose. Prepare and queue an ordinary
  reading list addition, dismiss failures and clear the screen on withdrawal.
  This covers the local queue list within REPLICA-56.
- [ ] Extend protocol and server for weak holds, negotiated extents,
  welcome limits and separately authorized input holds. Keep input
  evaluation off by default pending the module 30 ruling.
- [x] Publish all retained output windows and withdrawals of one delivery
  in one SQLite transaction. Test a failed write and reopen, eviction
  after replacement, an unpolled sibling and a withdrawal after the
  host inbox fills.
- [x] Protect live native output windows across clients of the same reader.
  Exercise a second writer, the last close, process exit without unmount,
  growth beyond capacity, delayed writes, expiry and sign-out.
- [x] Cache a signed public server description separately from rows. Check
  the original deadline, deployment and origin on restart. Exercise a
  deployment without a row retention offer, delayed writers with different
  budgets, expiry, sign-out and an offline host with a silent endpoint.
- [x] Persist verified plans independently of rows. Reopen a rendered
  subscription using the live root and the existing held plan hashes.
  Check a cold reader, corruption, wrong root, retirement and fresh delivery.
- [x] Observe sign-out across native sessions using the SQLite change
  counter (REPLICA-56). Exercise an idle live screen, a headless follow,
  a buffered read, a full web queue and immediate login with the same key.
- [ ] Persist support and input relations independently.
  Remap label numbers. Extend frame transactions to input
  holds. Verify input eviction, instance identities, notices and queue
  takeover under REPLICA-51–58.
- [ ] Evaluate and predict locally over complete authorized inputs. Compare
  results, order and labels against fresh deliveries. Verify prediction
  rollback and session writes across restart. Review each storage stage.
- [x] Exercise widget publication, replacement, withdrawal and expiry in
  both platforms' snapshot readers. Test Android sign-out across rotation.
  Check that the WidgetKit binary links no session or replica library.
- [x] Place the Android widget in the launcher. Trace the widget process
  during resize, a reply and sign-out. Check that the reply count changes,
  withdrawal clears the card and the process opens no socket or replica.
- [x] Verify the Apple extension entry point against the linked binary
  and check that the simulator gallery lists FabricLab.
- [x] [Trace WidgetKit file, SQLite and network calls](../../scripts/native-ui/README.md#check-widget-isolation) during five timeline
  callbacks. Verify a changed and withdrawn fixture in the iPhone
  simulator. Repeat the Android check with the live fictional board.

On an Android 36 emulator the reader prepared a reading list addition
online. With the server route removed, the app restarted, queued one book
and restarted again. The list showed the same waiting event. After the
route returned, the book appeared once. The Swift loopback fixture queued
an empty title, observed the corresponding refusal and dismissed it.

The implemented output path uses a bounded worker, encrypted SQLite images
and an independent queue of explicitly prepared scalar calls. The store
partitions by deployment and delegated reader. A matching complete first
window can resume at its positions unless a restore gap requires a new
baseline. A changed view gets a new baseline that can reuse updates from
the retained projection where the values and labels are unchanged. In the
100-row loopback test after one write, the request grew from 122 to 3,418
bytes and the reply fell from 10,994 to 4,834 bytes. The server still evaluates the whole view. Bounded one-shot preloads
allow local slicing within the retained extent. The queue preserves retry
deadlines and dependency IDs. The sender checks prerequisite receipts in
the confirmed generation before replay.
On Android, retained Topics and detail screens opened cold with no port
forwarding. Restoring the connection re-enabled the composer and delivered
a new reply. A verified single-row public notice reopened as text with a
silent endpoint and cleared on withdrawal. Interactive browser mounts,
including Topics, still require a connection.

### 6. Compose presentations and verify delivery

- [x] Support a pattern-authored web child in a native layout. Resolve an
  authorized view reference through the engine and scope lifetime, sizing,
  navigation, focus and accessibility to the mount. Provide a fallback on
  hosts without web views. Exercise target selection, original web fallback,
  nested mount replacement, GPU regions and public widgets.
- [x] Replay 300 topics locally and confirm a terminal reply in SwiftUI.
  Check the light action across the desktop renderers, the Android emulator
  and the custom host. Exercise cold offline startup and recovery of the
  native discussion and data screens on Android. Inspect the four iPad
  simulator screens with a separate fictional board.
- [x] Reopen native Topics and Data on the iPad simulator with a silent
  endpoint. Test offline Bulletin in both mobile web views. Use the Android
  emulator to check reconnect with a hidden pane and removal of the copy.
  The iPad Bulletin test uses a launch harness to opt in and select the
  notice. Topics and Data use the stock app with the same device store.
- [ ] Verify interactive web mounts offline and check the interaction
  budget on physical devices.
- [ ] Update the user guide, design artifact and live contracts. Complete
  independent review, formatting, lint, workspace types, pattern checks,
  relevant Rust and platform suites, documentation and CFC gates. Archive
  this plan after the stages land. Push to the native PR, address all review
  threads, wait through the relay and verify the final head is green.
