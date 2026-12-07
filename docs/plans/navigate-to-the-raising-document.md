# Sending a pattern's navigation to the document that raised it

## Why

When several documents share one runtime (see
[multi-document runtime attachment](../features/multi-document-runtime-attachment.md)),
a pattern's `navigateTo` goes to the document that started the runtime, not to
the document whose button was clicked.

For a host that shows each pattern in its own web view, that document is
usually a page that draws nothing. It has no view to move. If it acts on the
request, it navigates itself away and every attached document goes with it.
So a host has to drop the request, and a `navigateTo` behind a button in an
attached document does nothing. A person clicks and nothing happens, with no
error anywhere they can see.

The attachment document names this as a known gap, not a policy:
`NavigateCallback` is `(target: Cell) => void`, it is called from a
post-commit effect flush, and by then nothing in hand says which document's
event caused it. It names the fix too: the runner carries the raising context
through to the callback. This plan is that fix.

## What changes for a caller

- A `navigateTo` that is a consequence of a DOM event goes to the document
  whose mount the event came from.
- A navigation with no raising document (a pattern that navigates on its own,
  not because of an event) goes to the owner, as today.
- A single-document host sees no change: the raising document is the owner.
- If the raising document has detached by the time the navigation flushes,
  the navigation is dropped and logged. It does not fall back to the owner,
  because moving another document's view is the bug this plan removes.

## Design

The runtime already carries one piece of event context across exactly this
gap. Under server execution, `navigate-context.ts` copies the firing event's
id and acting session from the handler's run to the `navigateTo` action, at
two capture points in `runner.ts`. This plan carries one more field through
those same points instead of building a second path.

### 1. The raising mount is a token, not data

The worker's processor mints one opaque token per VDOM mount when it handles
`VDomMount`, and keeps a map from token to `(WorkerClient, mountId)`. The
token is an object reference. The runner never looks inside it, and it never
enters a cell, an event value, the wire or storage. A pattern cannot forge
one or read one. It is in-process provenance, the same kind of thing as
`runtimeInjectedEventKeys` on `StreamSendOptions`.

The processor forgets a mount's token on unmount and a client's tokens when
the client departs.

### 2. The reconciler sends with it

`WorkerReconciler` is built per mount, so it is given that mount's token at
construction. Its handlers call `stream.withTx(undefined).send(event)` today,
at three sites. Each passes the token in the send options:
`send(event, { raisedBy })`.

`StreamSendOptions` gains `raisedBy?: RaisingMount`, where `RaisingMount` is
an opaque branded type exported for hosts of the runtime and not for patterns.

### 3. The event carries it to its handler

`cell.send` passes `raisedBy` to `scheduler.queueEvent`, and the queued event
keeps it. That includes the re-queues that already keep an event's original
time: a shaper release and a piece-load re-queue.

When the handler runs, its transaction is tagged with the event's `raisedBy`.
An event sent from inside a running handler inherits that handler's
`raisedBy`, the way it already inherits the handler's time. So a
`navigateTo` several handler hops after the click still reaches the document
that was clicked.

### 4. The navigation action carries it to the callback

The two capture points in `navigate-context.ts` copy the context onto the
start transaction and then onto the builtin's action. They copy `raisedBy`
from the instantiating transaction as well.

Today the context is derived only from server-execution run stamps, so with
the flag off nothing is captured. With this change `raisedBy` is captured in
both arms. The carrier becomes `{ event?: NavigateEventContext; raisedBy?:
RaisingMount }`, one carrier with two independent fields. The served arm still
requires `event` and refuses without it, exactly as now.

`NavigateCallback` becomes `(target: Cell, origin: { raisedBy?: RaisingMount })
=> void`. `legacyNavigate` and `optimisticNavigate` pass the action's
`raisedBy`. Callbacks that ignore the second argument keep working.

### 5. The worker routes by it

The worker's `navigateCallback` in `runtime-processor.ts` looks up the token:

- no token: post `NavigateRequest` to the owner, as today;
- a token for a client still attached: post `NavigateRequest` to that client,
  adding the `mountId`, so a document with several mounts knows which one
  asked;
- a token whose client has departed: drop it and log once.

The attached document's `RuntimeClient` already listens for
`navigaterequest` on its own connection, so it needs no change. Whatever
navigation handler that document installed then runs.

`mountId` is an optional field on `NavigateRequestNotification`, and a
receiver that does not know it ignores it.

## What this does not do

- **Served intents.** Under server execution the served half writes a
  navigate intent to the session's effects instance, and the session's client
  enacts it. That record is durable and shared, and a mount token is neither,
  so the intent cannot carry one. The optimistic client half enacts through
  `navigateCallback` and gets `raisedBy` like the legacy arm. A served intent
  that no optimistic run enacted first (a cascade hop's attempt-minted
  capture) still goes to the owner. See the open questions.
- **What a host does with the navigation.** Whether a host opens the target
  beside the raising view, replaces it, or asks first stays the host's
  decision, as it is for a single document.
- **Session-scoped results.** Every attached document still shares one memory
  session, so `navigateTo`'s session-scoped result cell is still shared. That
  is what the shell already does with several pieces in one document.

## Approaches ruled out

- **Send it to the focused document.** That guesses, and a navigation that
  flushes after focus moves goes to the wrong place.
- **One runtime per document.** That fixes routing by giving up the shared
  heap, memory session and compile cache that attachment exists for.
- **Have the host work out which pane was clicked.** The host sees DOM events
  but not which handler run caused which navigation. Correlating them by time
  is the same guess.

## Tests

In `runtime-client`, with two clients attached to one worker:

1. A click in the attached client's mount whose handler calls `navigateTo`
   posts `NavigateRequest` to that client, with its `mountId`, and nothing to
   the owner.
2. The same in the owner's mount posts to the owner only.
3. A handler that sends to a second stream whose handler navigates (a
   cascade) still reaches the clicked client.
4. A navigation with no event behind it reaches the owner.
5. A client that detaches between the click and the flush gets nothing, and
   neither does the owner.
6. A handler written as an `action()` and one written as an inline arrow both
   route the same way.

Each is checked by reverting the routing to "always the owner" and seeing it
fail.

In `runner`, a unit test that `raisedBy` reaches the `navigateTo` action
through both capture points with the server-execution flag off and on.

## Stages

- [ ] 1. `RaisingMount`, `StreamSendOptions.raisedBy`, queued-event carriage
      and handler inheritance, with the runner unit test.
- [ ] 2. Capture into the navigate carrier, and the callback's second
      argument.
- [ ] 3. The processor's token map, reconciler construction, routing and the
      `mountId` field, with the two-client tests.
- [ ] 4. Replace the known-gap paragraph in
      `multi-document-runtime-attachment.md` with the rule as built, and
      describe the `mountId` field in `host-embedding.md`.

## Open questions

1. Should a served intent that no optimistic run enacted go to the raising
   document? The worker could remember `nonce → raisedBy` for the
   optimistic captures it saw. An attempt-minted capture has a different
   nonce from its authoritative twin, though, so the map would miss exactly
   the case that needs it.
2. Should a navigation whose raising document has gone be dropped, as
   proposed, or handed to the owner flagged as orphaned, so a host can choose
   what to do with it?
