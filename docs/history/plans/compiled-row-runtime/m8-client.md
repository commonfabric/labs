---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M8 The client

Milestone 8 of [the implementation plan](README.md). It replaces the one
hand-written template of M3 with the general browser host: templates from
compiled views, bindings for the existing components, pending events for
every handler, the chosen first screen, trusted actions, and guest frames.

Specification:
[Client and rendering](../../../specs/compiled-row-runtime/09-client-and-rendering.md).

Needs: [M7](m7-compiler.md) for compiled views. The protocol and the
pending-event work can start after Gate A.

## Work packages

M8.1 first. M8.2, M8.4 to M8.6, and M8.8 own different modules and run at
the same time. M8.3 needs M8.8, and M8.8 needs nothing from M8.3.
M8.9 needs M8.3 and M8.4. M8.10 needs M8.2 to M8.6 and M8.9. M8.11 needs
[M7.12](m7-compiler.md). M8.12 needs M8.4 and M8.9. M8.13 needs M8.3,
M8.4, M8.12, and [M7.10](m7-compiler.md). M8.7 last.

### M8.1 Tests in browsers

- [ ] **Goal.** Browser tests for what a person sees, written before the
      host that passes them.
- **Role.** Tester.
- **Files owned.** `runtime/client/integration/`.
- **Tests to write.**
  - A list reordered on the server keeps each row's element, focus, and
    sub-pattern state.
  - An event shows on its author's screen within one frame. When the server
    refuses it, the screen returns to the authoritative state. A second
    event that depended on the refused one is also undone.
  - Two pending events on one row, acknowledged in order, never show an
    intermediate state that neither the client nor the server held.
  - A cold open is one response and no further request before first paint.
  - A value withheld from a viewer is in no message the browser receives,
    in any representation. The test inspects the socket's frames.
  - A session's rows are not sent to another session.
  - A trusted action whose evidence was built by the page's own script is
    refused.
- **Rules.** Tests wait on events and never on time. A browser test runs
  unsandboxed on macOS, as
  [the testing guide](../../../development/TESTING.md#browser-tests-in-agent-sandboxes)
  says.

### M8.2 Templates

- [ ] **Goal.** The browser host instantiates a compiled template, fills
      its holes from rows, and applies row deltas to the smallest region.
- **Read first.** Client and rendering: "Templates and holes",
  "Sub-patterns in lists".
- **Files owned.** `runtime/client/src/render/`.

### M8.3 Bindings for existing components

- [ ] **Goal.** Each existing `cf-` component that the four workloads use
      receives values and sends events through a handle, with no component
      reading a cell.
- **Read first.** Client and rendering: bindings.
- **Files owned.** `runtime/client/src/bindings/`. Changes to
  components in `runtime/ui/` are limited to what the binding needs.
- **Rules.** The list of components and what each needed is recorded, so
  M11 knows the size of the rest. A text field's binding meets the three
  requirements of CLIENT-11: no submit and no replacement during an
  input-method composition, a reset that reaches the inner field, and one
  event for one gesture. Where a component does not, the component is
  changed, and its existing tests still pass.
- **Tests.** T-CLIENT-20's cases for a text field. A bundle of one bound
  component for the new client holds no file of `runtime-client`,
  `runner`, or `html`. The ceiling on the whole client is M8.5's test.

### M8.4 Pending events

- [ ] **Goal.** A handler whose lookups the client holds runs locally in
      the core on a gesture, its writes are shown as pending, and the
      server's outcome replaces them. Any other event is sent and shown as
      in flight until the server's frame arrives (CLIENT-49, CLIENT-50).
- **Read first.** Client and rendering: "Pending events".
- **Files owned.** `runtime/client/src/pending/`.
- **Rules.** The local run uses the same plan and the same core as the
  server. No prediction is written by hand. A handler whose result depends
  on rows the client does not hold is not predicted, and the view shows the
  event as in flight.

### M8.5 The first screen

- [ ] **Goal.** The option chosen in M5.8, built for every pattern.
- **Read first.** Client and rendering: "The first screen", "The browser
  host".
- **Files owned.** `runtime/client/src/boot/`.
- **Tests.** T-CLIENT-15, measured on a cold browser profile. The size of
  the WebAssembly build and its start time are within the module's budget.
  The JavaScript the browser loads before the first screen of each
  workload meets both JavaScript limits of CLIENT-12. Report the combined
  decoded size and check the combined gzip limit with WebAssembly. Include
  the shell, the worker, the browser host, and every kept
  component the screen's templates bind. The check reads the bytes from
  the browser's network record and not from a bundle built for the test,
  and it runs in continuous integration.

### M8.6 Trusted actions

- [ ] **Goal.** A trusted action's arguments are built by the server from
      what it showed, and its gesture evidence comes from something the
      server did not construct.
- **Needs.** [C.2, C.7, and C.8](contracts-lane.md) for the session
  handshake, `outcome` queries, and space restore journals, M2
  for the store, and M4 for maintained views. The rulings on verifying a
  trusted action, on
  gesture evidence, and on the check in the browser are in
  [Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).
- **Read first.** Client and rendering: "Trusted actions". Labels and
  policy: LABEL-25 to LABEL-28.
- **Files owned.** `runtime/client/src/trusted/`, the matching checks
  in `runtime/core/kernel/` under the correspondence gate, and the D52
  signer-table, speculative `live_root`, `apply_provisional`, and burst-seal
  hooks in `runtime/core/store/`, `runtime/core/exec/`, and
  `runtime/core/server/src/session/` (after C.2).
- **Tests.** T-LABEL-11, T-CLIENT-24, T-CLIENT-27, T-CLIENT-32, T-STORE-30,
  T-STORE-31's speculative-burst cases, T-VIEW-28's provisional-delta
  cases, T-LABEL-43's speculative-bound cases, T-SPACE-7's shell surface,
  T-CONN-6's reviewed-action gesture-claim restore case, the live
  reviewed-gesture and speculative-burst cases of T-CALL-8 and T-CALL-11
  (with effect-sink dispatch-count assertions completed in
  [M9.2](m9-effects-and-agents.md)), and the cases of
  T-CLIENT-20 and T-LABEL-38 for evidence.

### M8.8 The UI package and the shell without the replaced packages

- [ ] **Goal.** `runtime/ui` and the shell's views build with no import of
      `runtime-client`, `runner`, or `html`, apart from the components
      listed for removal.
- **Read first.** The overview's table of what is replaced and what is
  kept. Client and rendering: CLIENT-9 to CLIENT-12.
- **Files owned.** A new interface package in `base/` that names a handle
  for a value, a handle for an event, and the services a component asks
  its host for, and imports nothing from `runtime/`. The import lines of
  `runtime/ui/src/` and `runtime/shell/src/`.
- **Rules.** Today's renderer provides the interface from cells, and the
  new client provides it from the core, so a component has one source and
  both runtimes use it until M12. A component that exists only to show a
  cell or a piece is not moved. It is named in a removal list kept beside
  the check, keeps its imports while today's runtime uses it, and is
  deleted with that runtime in [M12](m12-cutover.md). The list only
  shrinks: the check fails when a file is added to it after this package
  merges. Beside each file the list records the imports of replaced
  packages the file has, and the check fails when a listed file imports
  anything from them that its entry does not record. Nothing here
  changes what a component does under today's runtime.
- **Done when.** A check fails on an import of a replaced package from
  either tree by a file that is not on the removal list, and every
  component's existing tests pass under today's
  renderer through the interface.

### M8.9 The shared editor and presence

- [ ] **Goal.** `cf-code-editor` bound to a text field: local edits as
      pending events, remote edits delivered as edits and mapped over the
      pending ones, highlights and margin rows from ranges, selections
      that carry a version, and presence rooms relayed by the server host.
- **Needs.** M8.3, M8.4, and [M5.13](m5-rows-and-composition.md).
- **Read first.** Client and rendering: "A shared editor".
- **Files owned.** `runtime/client/src/bindings/editor/`, and the
  presence relay in `runtime/core/server/src/presence/`. Changes to
  `runtime/ui/src/v2/components/cf-code-editor/` are limited to what the
  binding needs.
- **Rules.** The editor's existing features (prose Markdown, mentions,
  backlinks, mathematics) keep their tests. The shared note is written by
  hand as a plan with its comments.
- **Tests.** T-CLIENT-21, and the end-to-end rows of the shared-text
  targets.

### M8.10 The chat extensions in browsers

- [ ] **Goal.** Every scenario and every condition of
      [the chat extensions workload](../../../specs/compiled-row-runtime/16-chat-extensions-workload.md)
      passing in browsers, on plans compiled from source.
- **Needs.** M8.2 to M8.6 and M8.9, [M7.9](m7-compiler.md), and
  [M5.14](m5-rows-and-composition.md). The suite uses templates, pending
  events, the first screen, and the trusted surface of R4's confirmation,
  as well as the shared editor.
- **Files owned.** The browser suite under
  `runtime/client/test/chat-extensions/`.
- **Rules.** A browser per person, through the proxy, with Bea's
  connection delayed by a varying amount in the S scenarios. No session
  reloads where a scenario says so. The suite waits on events and never
  on a time. It runs with both settings off and with both on.
- **Tests.** T-VERIFY-5, for the browser run.
- **Role.** One implementer.

### M8.11 Source on demand

- [ ] **Goal.** The browser host sends `save` and `source`, shows the
      diagnostics of a `saved` message at their locations, and receives
      no source it did not ask for.
- **Needs.** [M7.12](m7-compiler.md).
- **Read first.** Client and rendering: CLIENT-86 and CLIENT-87.
- **Files owned.** `runtime/client/src/source/`.
- **Tests.** T-CLIENT-22.

### M8.12 Presence

- [ ] **Goal.** A presence field of a compiled pattern: the client applies
      and publishes a session's own value with no event, the server host
      relays each room's entries within its bounds, and a view's last
      stage reads them. The text field's room of M8.9 becomes one room
      among these.
- **Needs.** M8.4 for predictions, and M8.9 for the relay it generalizes.
- **Read first.** Client and rendering: "Presence". Server host:
  "Presence". Labels and policy: LABEL-106. Pattern language: LANG-130 to
  LANG-132.
- **Files owned.** `runtime/client/src/presence/`, and the relay in
  `runtime/core/server/src/presence/`, which M8.9 hands over.
- **Rules.** The relay holds nothing but the latest value of each entry,
  and keeps a set of changed entries for each receiver and no queue.
- **Tests.** T-CLIENT-28, T-LABEL-41, and T-SERVER-17.

### M8.13 Guest frames

- [ ] **Goal.** A guest declared with a contract runs in a sandboxed
      frame: the host builds the frame from the bundle's files, speaks
      version 1 of the bridge, keeps the frame's label, and gives the
      guest its inputs, rows through windows, verbs with outcomes,
      presence, and, where the contract asks, the viewer and the
      participants. The authoring package ships the guest module and a
      host for tests.
- **Needs.** M8.3, M8.4, M8.12, and [M7.10](m7-compiler.md) for files in
  a bundle.
- **Read first.** Client and rendering: "Guest frames". Pattern language:
  LANG-133 to LANG-135. Compiler and plan: PLAN-104. Labels and policy:
  LABEL-107.
- **Files owned.** `runtime/client/src/guest/`, the guest module and
  the host for tests under `base/pattern-language/guest/`, and the
  file route in `runtime/core/server/src/files/`. Changes to
  `runtime/ui/src/v2/components/cf-iframe/` are limited to what the
  frame's construction needs.
- **Rules.** Nothing of the earlier bridge is kept: no cell, no path, no
  SQLite. The gate that holds a committed guest script to its source,
  `deno task check-iframe-bundles`, covers the guests of compiled
  patterns in this repository, and each is built with the guest module.
- **Tests.** T-CLIENT-16, T-CLIENT-29, and T-CLIENT-30, in each supported
  browser.

### M8.14 Links and the title

- [ ] **Goal.** A pattern's inside links, outside links, opened results,
      and title reach the host application, which acts on the person's
      own activation. The shell moves its location and sets the page's
      title. A mount in another page hands each request and each title
      to the application and changes nothing of that page.
- **Needs.** M8.2, M8.4, and [M7.3](m7-compiler.md) for the two sink
  classes, the `Opened` result type, and the title output.
- **Read first.** Client and rendering: "Links and the title". Pattern
  language: LANG-138 to LANG-140. Labels and policy: LABEL-109.
  Addresses: ADDR-11, ADDR-16, and ADDR-21.
- **Files owned.** The link binding and the title in
  `runtime/client/src/`, the requests a mount hands its application
  in `runtime/lib-shell/src/row/mount.ts`, and the shell's handling of
  them in `runtime/shell/src/row/`.
- **Rules.** The mount sets no location, history entry, or title, and
  opens no window, in a page it does not own. No pattern in this
  repository builds a location of the shell from an address as text. A
  URL that is a plan constant or a person's own unchanged is sent, and
  every other URL is refused until an exchange rule releases it. The
  exchange rules are built as proposed and marked
  `RULING-PENDING(LABEL-109)`. The host draws no review of a URL.
- **Tests.** T-CLIENT-31 and T-LABEL-42, in each supported browser.

### M8.7 The figures

- [ ] **Goal.** Every end-to-end target on compiled patterns in browsers
      through the proxy, together with the signed-interaction and
      speculative-burst server targets, wire bounds, and TGT-21 work-count
      and unrelated-history scaling checks (at 100, 1,000, and 10,000 rows
      of unrelated history with the visible window fixed) of D52 (T-TGT-15).
- **Role.** The measurer.

## Gate

- M8.1 passes.
- Every end-to-end target holds on compiled patterns in browsers.
- M8.10 is merged, and the browser run of the chat extensions passes
  every condition with both settings off and with both on (T-VERIFY-5).
- M8.9 is merged with T-CLIENT-21 passing, and the shared-text targets
  hold with five people typing.
- M8.11 is merged with T-CLIENT-22 passing.
- M8.12 is merged with T-CLIENT-28 and T-SERVER-17 passing.
- M8.13 is merged with T-CLIENT-16, T-CLIENT-29, and T-CLIENT-30 passing.
- M8.14 is merged with T-CLIENT-31 and T-LABEL-42 passing.
- The three end-to-end rows of
  [the mixed-kind targets](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#mixed-kind-targets)
  hold in browsers on the mixed list and the mixed board. These two run
  from the hand-written plans of [M5.10](m5-rows-and-composition.md),
  because their member plans are generated and the language lane writes
  no source for them.
- The ceiling on the WebAssembly build's size is set with the owner
  (CORE-17) and enforced. The deployment pins the build by committing it,
  committing the hash of a published build, or building it in continuous
  integration and embedding it with the browser files in the server binary
  (CORE-18). The served files match the listed manifest (CONN-25).
- The WebAssembly build is within its size and start budget, and the
  JavaScript loaded before the first screen meets its own limits and the
  combined gzip limit with WebAssembly (T-CLIENT-15).
- M8.6 is merged with T-CLIENT-24, T-CLIENT-27, T-CLIENT-32, T-SPACE-7's
  shell surface, T-CONN-6's reviewed-action gesture-claim restore case, and
  the live reviewed-gesture and speculative-burst cases of T-CALL-8 and
  T-CALL-11 passing in a browser, and D52's
  signed-interaction and speculative-burst targets, wire bounds, and TGT-21
  work-count and unrelated-history scaling checks (across 100, 1,000, and
  10,000 rows of unrelated history with the visible window fixed) hold
  (M8.7, T-TGT-15).
