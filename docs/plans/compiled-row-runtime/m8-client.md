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

M8.1 first. M8.2 to M8.6 own different modules and run at the same time.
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
  M11 knows the size of the rest.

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

### M8.5 The first screen

- [ ] **Goal.** The option chosen in M5.8, built for every pattern.
- **Read first.** Client and rendering: "The first screen", "The browser
  host".
- **Files owned.** `runtime/row-client/src/boot/`.
- **Tests.** The size of the WebAssembly build and its start time are
  within the module's budget, measured on a cold browser profile.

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

### M8.7 The figures

- [ ] **Goal.** Every end-to-end target, on compiled patterns, in browsers,
      through the proxy.
- **Role.** The measurer.

## Gate

- M8.1 passes.
- Every end-to-end target holds on compiled patterns in browsers.
- The WebAssembly build is within its size and start budget.
- M8.6 is merged with T-CLIENT-16 passing in a browser, or recorded as
  waiting for its rulings.
