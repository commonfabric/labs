# M8 The client

Milestone 8 of [the implementation plan](README.md). It replaces the one
hand-written template of M3 with the general browser host: templates from
compiled views, bindings for the existing components, pending events for
every handler, the chosen first screen, trusted actions, and guest frames.

Specification:
[Client and rendering](../../specs/compiled-row-runtime/09-client-and-rendering.md).

Needs: [M7](m7-compiler.md) for compiled views. The protocol and the
pending-event work can start after Gate A.

## Work packages

M8.1 first. M8.2, M8.4 to M8.6, and M8.8 own different modules and run at
the same time. M8.3 needs M8.8, and M8.8 needs nothing from M8.3.
M8.7 last.

### M8.1 Tests in browsers

- [ ] **Goal.** Browser tests for what a person sees, written before the
      host that passes them.
- **Role.** Tester.
- **Files owned.** `runtime/row-client/integration/`.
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
  [the testing guide](../../development/TESTING.md#browser-tests-in-agent-sandboxes)
  says.

### M8.2 Templates

- [ ] **Goal.** The browser host instantiates a compiled template, fills
      its holes from rows, and applies row deltas to the smallest region.
- **Read first.** Client and rendering: "Templates and holes",
  "Sub-patterns in lists".
- **Files owned.** `runtime/row-client/src/render/`.

### M8.3 Bindings for existing components

- [ ] **Goal.** Each existing `cf-` component that the four workloads use
      receives values and sends events through a handle, with no component
      reading a cell.
- **Read first.** Client and rendering: bindings.
- **Files owned.** `runtime/row-client/src/bindings/`. Changes to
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

The installed occurrence-card fixture binds the original `cf-checkbox` to
a keyed child's stored Boolean through the existing lazy component handle.
Its action uses the same verified owner token as the sibling button. The
[Chromium rehearsal](../../../runtime/core/tests/composition/child_occurrences.py)
exercises the original button, keyboard and pointer checkbox changes, stable
element and row identity after reorder, and state after host reopen. A second
actor and a read-only session cannot use the captured action token. The
fixture keeps its existing executable plan and field lock. The checkbox is
part of the newly installed display fragment. Previously installed consumers
keep their pinned provider fragment.

### M8.4 Pending events

- [ ] **Goal.** A handler whose lookups the client holds runs locally in
      the core on a gesture, its writes are shown as pending, and the
      server's outcome replaces them. Any other event is sent and shown as
      in flight until the server's frame arrives (CLIENT-49, CLIENT-50).
- **Read first.** Client and rendering: "Pending events".
- **Files owned.** `runtime/row-client/src/pending/`.
- **Rules.** The local run uses the same plan and the same core as the
  server. No prediction is written by hand. A handler whose result depends
  on rows the client does not hold is not predicted, and the view shows the
  event as in flight.

Installed Checklist predicts an existing-row check when the browser holds
the complete authorized projection. The verifier checks the public
relation, full unfiltered view, and exact key dependency of the update. The
writer receives plan identity and binding metadata alongside the confirmed
view, for at most 128 rows. The gesture fetches the verified plan by digest,
and the worker runs the ordinary core. It discards stale local results and
waits for authority on reader, partial-window, or other unsupported paths.
General support-row selection and per-hole prediction remain open.

### M8.5 The first screen

- [ ] **Goal.** The option chosen in M5.8, built for every pattern.
- **Read first.** Client and rendering: "The first screen", "The browser
  host".
- **Files owned.** `runtime/row-client/src/boot/`.
- **Tests.** T-CLIENT-15, measured on a cold browser profile. The size of
  the WebAssembly build and its start time are within the module's budget.
  The JavaScript the browser loads before the first screen of each
  workload is under CLIENT-12's ceiling, compressed and not. That is the
  whole client as shipped: the shell, the browser host, and every kept
  component the screen's templates bind. The check reads the bytes from
  the browser's network record and not from a bundle built for the test,
  and it runs in continuous integration.

### M8.6 Trusted actions and guest frames

- [ ] **Goal.** A trusted action's arguments are built by the server from
      what it showed, and its gesture evidence comes from something the
      server did not construct. A guest frame is an opaque function with
      declared inputs and outputs.
- **Needs.** The rulings on verifying a trusted action and on guest frames
  in
  [Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).
- **Read first.** Client and rendering: "Trusted actions", "Guest frames".
  Labels and policy: LABEL-25 to LABEL-28.
- **Files owned.** `runtime/row-client/src/trusted/` and the matching
  checks in `runtime/core/kernel/`, under the correspondence gate.
- **Tests.** T-CLIENT-16, in a browser: a guest that tries to fetch a URL
  is blocked by the browser. After a confidential value is delivered to a
  guest, a message from it to a less restricted destination is refused. A
  guest that sends events faster than the cap is held to the cap.

The browser host can require activation on a native button bound to an
exported verb. Authored `data-browser-activation=""` lowers to verified
action metadata before the host renders it. The host checks a trusted native
click and transient activation before reading bound arguments or sending the
event. A native button exposes keyboard activation and its role and accessible
name. The declaration is per button and applies to installed aliases. Lunch
Poll uses a display-only successor that preserves the executable plan, rows
and receipts. Server role and scope checks still apply.

This check covers the normal browser dispatch path. The native store has an
internal reviewed-snapshot binding for CLIENT-80. It stores opaque canonical
snapshot bytes alongside the nonce, target identities, hashes and positions.
A native test distinguishes equal snapshots on different rows and patterns.
The storage transaction consumes a matching claim with the handler update.
It checkpoints the tombstone in the host's external restore journal before
returning the result. An interrupted checkpoint is recovered under the
writer fence before serving again. Stopped restore retains journaled
consumption and discards pending review snapshots. No served action issues
or consumes these records. Live review still requires server materialization,
evidence verification and row-bound argument reconstruction. Guest CSP, output handling
and delivery pacing remain open under T-CLIENT-16.

CLIENT-65–73 and CLIENT-80 specify the reviewed-action protocol, including
the canonical labeled review snapshot under CFC §§6 and 18.4, binding the
review to one row, reconstructing arguments on the server, and consuming a
nonce on commit. The CFC ruling determines what assurance the shell can
claim from a signature by the session principal's key. Browser-side label
checks, guest frames, and the proposed alternative of recomputing the
disclosure set have separate open rulings. FabriChat sends and replies use
ordinary authorized actions today. See the
[protocol](../../specs/compiled-row-runtime/09-client-and-rendering.md#trusted-actions)
and its [open rulings](../../specs/compiled-row-runtime/09-client-and-rendering.md#rulings-needed).

### M8.8 The UI package and the shell without the replaced packages

- [ ] **Goal.** `runtime/ui` and the shell's views build with no import of
      `runtime-client`, `runner`, or `html`.
- **Read first.** The overview's table of what is replaced and what is
  kept. Client and rendering: CLIENT-9 to CLIENT-12.
- **Files owned.** A new interface package in `base/` that names a handle
  for a value, a handle for an event, and the services a component asks
  its host for, and imports nothing from `runtime/`. The import lines of
  `runtime/ui/src/` and `runtime/shell/src/`.
- **Rules.** Today's renderer provides the interface from cells, and the
  new client provides it from the core, so a component has one source and
  both runtimes use it until M12. A component that exists only to show a
  cell or a piece is listed for removal and is not moved. Nothing here
  changes what a component does under today's runtime.
- **Done when.** A check fails on an import of a replaced package from
  either tree, and every component's existing tests pass under today's
  renderer through the interface.

The shared [component host interface](../../../base/component-host/src/index.ts)
defines value reads, writes and resets, form value services, and DOM gesture
delivery. The existing renderer gives the registered CFInput its cell-backed
controller at registration. Its strict form commits and admission stay in that
controller. The compiled host registers the same component with the draft value
handle and consumes its submit gesture through the shared event interface.
CFCheckbox uses a host value and change event in a compiled FabriChat thread.
Its existing renderer supplies the cell controller, including delayed reads,
strict form commits and buffered validation. The three component bundles
require the shared interface and reject replaced runtime packages in their
source maps.
The refusal message is shared by the renderer, shell and components.

Remaining runtime dependencies include cell resolution and guarded watches in
other kept input adapters, piece routes and address resolution
in the shell, renderer-owned cell and piece navigation in CFCellLink and
CFPieceMenu, and HTML rendering and boundary subscriptions in CFRender. The
shell debugger also calls renderer instrumentation through
`runtime/shell/src/lib/debug-utils.ts`. The build check covers these three entries.
A replacement path for those services and the package-wide import gate remain
open.

### M8.7 The figures

- [ ] **Goal.** Every end-to-end target, on compiled patterns, in browsers,
      through the proxy.
- **Role.** The measurer.

The compiled host can send the authorized first frame as inert JSON in the
document for a canonical workload address, including a pattern installed after startup. The server assembles the
authorized frame before it emits document bytes. In single-space
mode this works with the existing session on `/default/` workload paths.
With a directory it uses the equivalent one-segment document paths under
`/spaces/<space>/`, where the browser already sends that space's session
cookie. An existing host resource such as the progress page keeps its URL. The unscoped canonical named paths, topic and room deep links, and
missing or stale sessions still use the normal first-frame request. Document
responses carry `no-store`.

The browser consumes the frame once for the matching initial route and
opens the scoped subscription after first paint. A durable change committed
after document delivery is picked up by that subscription. This removes
the separate first-data request on the scoped document route. Public asset
requests are still separate, and the experiment does not establish
T-CLIENT-9's full previously unseen client bundle, cross-space badge
accounting, or reference-machine time target.

## Gate

- M8.1 passes.
- Every end-to-end target holds on compiled patterns in browsers.
- The WebAssembly build is within its size and start budget, and the
  JavaScript loaded before the first screen is under its ceiling
  (T-CLIENT-15).
- M8.6 is merged with T-CLIENT-16 passing in a browser, or recorded as
  waiting for its rulings.
