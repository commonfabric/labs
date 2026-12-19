---
status: historical
created: 2026-12-07
archived: 2026-12-19
reason: "Implementation proposal tied to the retired Cell stack."
---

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
event caused it. It names the fix too: carry the raising context through to
the callback. This plan is that fix, for both ways a navigation is enacted:

- **In process.** With server execution off, and in its optimistic client
  half, the worker enacts a navigation through `navigateCallback` in a
  post-commit flush (`legacyNavigate`, `optimisticNavigate`).
- **From a served intent.** Server execution is on by default in deployed
  topologies (`SERVER_EXECUTION_DEFAULT_ENABLED`, read by the
  `productionServer` and `remoteClient` presets and the browser shell); a
  bare `Runtime` and the test and `localDev` presets stay off. The served run writes a navigate
  intent to the session's effects instance, and the client's effects channel
  enacts it (`effects-channel.ts`). An intent enacts there instead of in
  process whenever the click cascades through a second handler (the
  optimistic half refuses an attempt-minted capture), whenever the
  authoritative intent arrives before the speculative run seals, and for an
  `echo: false` send. A fix that covers only the in-process path fixes the
  bug some of the time.

## The rule

A navigation goes to the **client** (the attached document's end of the
worker's IPC) whose event caused it:

- raised by an event from a client that is still attached: that client;
- raised by an event from a client that has departed: dropped and logged
  once, never handed to the owner, because moving another document's view is
  the bug this plan removes;
- no raising client known: the owner, as today.

It routes to the client, not to a mount. A button that removes its own panel,
or a host that remounts on a click, still gets its navigation, because the
document is still there. A document with several mounts decides for itself
what a navigation means, as a single-document shell does now.

A single-document host sees no change: every raising client is the owner.

## Design

### 1. In process: a client token on the send

The worker's processor mints one frozen object per attached client when the
client attaches, and keeps a `WeakMap` from that object to the client's
entry. The entry is either live, holding the `WorkerClient`, or departed.
When the client detaches, the processor marks its entry departed and lets
go of the `WorkerClient`, but keeps the entry while the token is still
referenced. A departed client therefore stays distinguishable from an unknown
token, which the rule needs: one is dropped, the other goes to the owner, and
no dead channel stays reachable. This object is the client's **raising
token**. The runner never looks inside it, and it never enters a cell, an
event value, the wire or storage.

It has to be an object that patterns cannot make. Patterns hold real stream
cells and can pass send options, which is why `runtimeInjectedEventKeys` is
minted rather than accepted as data (`cell.ts`). A token the map does not know
is treated as no token.

The token enters at the places the worker sends an event on a client's
behalf:

- `WorkerReconciler`, built per mount, is given its client's token at
  construction, and each of its stream send sites passes it in the send
  options;
- `handleCellSend` and `handleCellSendReviewed`, which today are not given
  the client, are given it. Both send through `#sendCellEvent` and
  `#enqueueCellEvent`, which make the one `cell.send` or `sendEvent` call
  for the request. That call passes the token. A reviewed action reaches
  the same call through the `send` that `#enqueueCellEvent` hands to
  `bindNativeUiControl`, so `bindNativeUiControl` itself does not change.

`StreamSendOptions` gains `raisedBy?: RaisingToken`, an opaque branded type
exported for hosts of the runtime and not for patterns.

### 2. In process: the event carries it to the navigation

`cell.send` passes `raisedBy` to `scheduler.queueEvent`, and the queued event
keeps it. Every place that rebuilds a queued event field by field keeps it
too: the shaper release, the piece-load re-queue, `requeueToRunAgain`,
`requeueForBackoff` and the last-wins collapse in `events.ts`. In the
collapse the token stays with the payload it came with, so the event that
survives keeps its own document.

The running handler's transaction carries the token the way it carries the
event's time: on the transaction to the handler's frame (`dispatchedEventTime`
to `eventTime`). An event sent from inside a running handler reads it from the
frame, so a navigation several handler hops after the click still reaches the
clicked document.

`navigate-context.ts` already carries server-execution event context from the
handler to the `navigateTo` action, through the deferred-start sites in
`runner.ts` (three of them) and the builtin instantiation site. The token
rides the same carrier, which becomes
`{ event?: NavigateEventContext; raisedBy?: RaisingToken }`. The served arm
still requires `event` and refuses without it, as now.

The token is captured **only onto builtins of the handler-result pattern
itself**, the pattern the handler returned (`#handlerResultPatterns`). It is
not captured onto the builtins of pieces that pattern starts. Otherwise a click
in document A that creates a piece with a reactive `navigateTo` deep inside it
would hand that navigation to A minutes later, when document B or a sync
changes its input. That navigation is not a consequence of A's click, so it
carries no token and goes to the owner.

`NavigateCallback` becomes
`(target: Cell, origin: { raisedBy?: RaisingToken; rootEvent?: RootEventRef }) => void`.
`legacyNavigate` and `optimisticNavigate` pass the action's token as
`raisedBy`. The effects channel passes `rootEvent` for a served intent
(§3). Callbacks that ignore the second argument keep working.

### 3. Served intents: the root event

A served intent is written to shared storage, where an in-process token
cannot go, so the intent carries plain data instead: the **root event**.
This names the client-fired event at the root of the cascade that produced
the navigation. An `eventId` is unique only among one stream's entries
(`events.md` §4), so the root event is the pair of the stream's address
(space and document) and the `eventId`, a `RootEventRef`, and the worker's
table is keyed by that pair. Two streams that hold equal ids cannot
overwrite each other's entry. The table records only ids the worker mints
itself for a client's send (`mintEventId`, a fresh random UUID per send).
A client's send cannot carry a caller-supplied id: neither `CellSend` nor
`CellSendReviewed` has the field, and the reconciler never sets it. Caller
ids come from ingress callers such as the CLI and an agent's invocation, which
have no attached document and go to the owner by the rule. So a pair can
recur only as a retry of that same send from that same client, and
compaction below the stream's dedupe horizon cannot hand an entry to another
client.

Being accepted into a serving wave does not make an intent final: settlement
can still withdraw it. The worker's record for the root event therefore has
to last until the intent is either enacted or withdrawn, not only until it
is accepted (open question 1).

- **Minting it.** Under server execution every client-fired root event
  already has a durable `eventId`, minted by the client's runtime when it
  appends the event (`cell.ts`). The worker records `(stream, eventId) →
  client` for each one it appends on a client's behalf, from the token on
  that send.
- **Inheriting it.** A cascade already inherits its root actor
  (`firedAt.user`, `firedAt.session`) hop by hop (`events.md` §2). The root
  event is inherited with it: a served hop's run context carries the root
  event of the event it is handling, and an event it emits carries the same
  one.
- **Writing it.** `servedNavigate` writes it into the intent entry as
  `rootEvent`. This is an added optional field, and a client that does not
  know it ignores it.
- **Enacting it.** The effects channel passes `{ rootEvent }` in the
  callback's origin. The worker's callback looks it up and routes by the
  rule above. The table maps the pair to the client's token, so a root event
  whose client has departed resolves to a departed entry and is dropped.
  Only a root event it has no record of goes to the owner.

The intent is only enacted by a client of the same session, and every
document attached to one worker is that session, so the field reveals nothing
that session did not mint itself.

This changes the server-execution specification: the intent shape in
`protocol.md` §5, the inheritance rule in `events.md` §2, and `builtins.md`
§4. The change is additive, but it goes through that specification's owner
before code.

### 4. The worker routes

The worker's `navigateCallback` in `runtime-processor.ts` resolves the origin
to a client's entry, from the token through the `WeakMap` or from the root
event id through the table to a token. It checks for a departed entry before
it falls back to the owner: a departed entry is dropped and logged once, a
live one gets the `NavigateRequest`, and only an origin with no entry at all
goes to the owner.

The attached document's `RuntimeClient` already listens for
`navigaterequest` on its own connection. lib-shell already turns it into
`cf-navigate` on that document's global (`lib-shell/src/runtime.ts`). Nothing
changes in either one.

A host that today listens only in the owning document has to listen in each
attached document. That is the host's own change. `host-embedding.md` says it.

## Cases that still go to the owner, or are refused

These have no raising client. Each one is listed here so that nobody reads it
as a bug in this plan. With server execution off they go to the owner, as
today. With it on, `navigateTo` needs a firing event's context
(`builtins.md` §4), so the served arm refuses them and the optimistic arm
skips them; nothing reaches any document, and this plan does not change
that.

- A navigation from a reactive `navigateTo` that no handler-result pattern
  holds, such as one driven by a `$value` write or one inside a piece that a
  click created.
- A navigation from an LLM tool call, which runs outside any handler frame
  (`llm-dialog.ts`).
- A navigation from a timer or any other sessionless chain.
- A navigation from an event an ingress caller sent with its own delivery id,
  such as the CLI or an agent invocation. No document raised it.

## Approaches ruled out

- **Send it to the focused document.** That guesses, and a navigation that
  flushes after the focus moves goes to the wrong place.
- **One runtime per document.** That fixes routing by giving up the shared
  heap, memory session and compile cache that attachment exists for.
- **Have the host work out which pane was clicked.** The host sees DOM events,
  but not which handler run caused which navigation. Matching them up by time
  is the same guess.
- **Route by mount.** A mount can be gone while its document is still there.
  Routing by mount drops navigations the document would have taken, and adds
  a field no receiver uses yet.
- **The root event alone, for both paths.** With server execution off, a
  send mints no durable event id. The in-process token is needed there, and
  the token is also what fills the worker's root-event table.

## Tests

In `runtime-client`, with two clients attached to one worker. Each test is
run with server execution off and with it on. Tests 1, 3, 4, 5, 6 and 7 must
fail when routing is reverted to "always the owner", which shows they test
the routing. Tests 2 and 8 are controls that pass before and after the
change.

1. A click in the attached client's mount whose handler calls `navigateTo`
   posts `NavigateRequest` to that client and nothing to the owner.
2. Control: the same click in the owner's mount posts to the owner only.
3. A cascade, where the handler sends to a second stream whose handler
   navigates, reaches the clicked client. With server execution on, this
   goes through a served intent.
4. With server execution on, an authoritative intent that arrives before the
   speculative run seals still reaches the clicked client.
5. A `CellSend`, and a `CellSendReviewed`, from the attached document whose
   handler navigates reaches that document.
6. A mount replaced under the same id between the click and the flush still
   reaches its client.
7. A client that detaches between the click and the flush gets nothing, and
   neither does the owner.
8. Control: a click in A creates a piece whose inner reactive `navigateTo`
   later fires because of B. That navigation goes to the owner, not to A.

In `runner`:

- `raisedBy` reaches the `navigateTo` action of a handler-result pattern
  through every capture site, with server execution off and on.
- `raisedBy` does not reach the builtins of a piece that pattern starts.
- It survives each re-queue and the collapse.

## Stages

- [ ] 1. Specification change for the root event, with the
      specification's owner.
- [ ] 2. `RaisingToken`, `StreamSendOptions.raisedBy`, carrying it on the
      queued event at every rebuild site, and inheriting it through the
      frame, with the runner tests.
- [ ] 3. Capturing it onto handler-result builtins only, and the callback's
      second argument.
- [ ] 4. Inheriting the root event along the served cascade, the intent
      field, and passing it through the effects channel.
- [ ] 5. The processor's token map and root-event table, given to the
      reconciler, `handleCellSend` and `handleCellSendReviewed`, and the
      routing, with the
      two-client tests.
- [ ] 6. Replace the known-gap paragraph in
      `multi-document-runtime-attachment.md` with the rule as built, and say
      in `host-embedding.md` that a host listens in each attached document.

## Open questions

1. **How long the worker keeps a root event's entry.** It has to last until
   every intent that event produces has been settled, that is enacted or
   withdrawn. Acceptance into a serving wave is not enough. An event may produce no
   intent, and the intent is sealed in its own commit, separate from the
   handling, so "until the handling lands" is not obviously long enough. No
   timer and no unbounded growth. The candidate is to keep it as long as the
   client's speculative record of that event, if the authoritative handling
   is known to arrive no earlier than its intents. That needs checking
   against the effects protocol.
2. **When the raising document has gone.** Should a navigation whose raising
   document has gone be dropped, as proposed, or handed to the owner marked
   as orphaned so the host chooses?

## Not covered here

`navigateTo` inside an `action()` bound to `onClick` does not navigate, while
the same call in an inline arrow does. That happens with one document, and
this plan does not explain or fix it. It is tracked separately.
