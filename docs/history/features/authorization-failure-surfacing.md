---
status: historical
created: 2026-07-24
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Surfacing authorization failures from storage sync

An authorization failure — a client and server disagreeing over an
`EXPERIMENTAL_*` option that trips the ACL, an audience mismatch, or a plain ACL
denial — must reach a caller waiting on storage sync as a real, typed error
rather than a silent absent read or an endless wait. Getting there spans three
layers: the memory protocol classifies the failure, the memory client acts on
that classification during reconnect, the runner storage layer records it per
space, and the callers that reach a particular space surface it. This document
describes how the pieces fit.

## The classification: recoverable versus permanent

The pivot is telling apart an authorization failure a retry can heal from one it
never will. A `session.open` — or, on a connection that authenticates each key
once, the `connection.auth` a session's reopen depends on — is denied for one
of two kinds of reason:

- **Recoverable (retriable).** The connection-challenge and invocation-freshness
  anti-replay checks: an expired, already-used, or mismatched challenge, or a
  stale signed `exp`. Each reconnect attempt discards the failed transport
  connection before running `hello` on a fresh one that issues a new challenge,
  so a token-refresh window or a challenge race can heal on the next attempt. A
  transport without connection-reset support terminates recovery with the
  original failure instead of retrying a handshake it cannot renew. A Mode A
  router also marks a refusal retriable when it rests on a condition that
  passes, such as the space's toolshed being down; that heals by waiting, not by
  a new connection.
- **Permanent.** An audience or protocol mismatch, a malformed invocation, or an
  ACL capability shortfall (the principal lacks `READ`, a malformed or ownerless
  ACL, a genesis requirement). The same configuration or ACL state produces the
  same denial every time.

The server marks the recoverable subset with `retriable: true` on the
`AuthorizationError` response (see
[`../history/specs/memory-v2/04-protocol.md`](../specs/memory-v2/04-protocol.md)); every
other authorization failure is permanent. The marker rides the wire so the
client classifies without parsing error messages. A server that sends no marker
is read as permanent — the safe default for an authorization decision.

## Memory client: terminate rather than loop

`runtime/memory/v2/client.ts` acts on the classification during reconnect:

- A **permanent** authorization denial reopening a session terminates just that
  session with the real error, the same way a `session/revoked` does: its
  outstanding commits and caught-up waiters reject with it, and its next watch
  or transact rethrows it. This holds for a denial anywhere in the reopen — the
  `session.open` itself or the watch re-establishment a fresh (non-resumed)
  reopen issues. Sessions for other spaces on the same client keep running: a
  denial on one space is not a client-wide failure. A permanent denial of a
  `connection.auth` terminates every session mounted as that key, and no
  other.
- A **retriable** authorization race or transport-level disconnect can recover
  on a transport that supports resetting its connection. If restoration fails
  and the transport cannot reset, the client terminates with the original error.
  A retriable denial of a session that authenticates through `connection.auth`,
  such as a router's while its toolshed is down, instead holds that session
  alone (`SpaceSession.held`): it keeps its commits and waiters and retries its
  reopen on the same connection with the reconnect backoff, while the
  connection's other sessions keep running. A retried reopen that fails for a
  reason only a new connection heals restarts the connection, after a backoff
  that grows until no session is held.
- A **server that cannot take declared holdings** (no `sessionHoldings` in its
  hello) terminates a session whose consumer installed a holdings provider, the
  same per-session way: the declaration is what makes skipping the older
  delivery paths safe, so restoring without it would silently reintroduce the
  elision those paths permit (04-protocol.md §4.1.1). A session with no provider
  restores on the declaration-less paths as ever.
- A **permanent protocol-flag mismatch at `hello`** — the peers disagree on a
  data-model wire contract, so no session can open at all — stops the whole
  reconnect loop and is remembered, so every request on that
  fundamentally-incompatible transport fails fast with the real error.

The reconnect loop therefore has no unbounded retry-on-anything path: a
permanent failure ends it (per session for a session-open denial, per key for
a connection-authentication denial, client-wide for a handshake mismatch), and
only recoverable and transport-level conditions retry, on transports that can
discard a failed connection.

`SpaceSession.subscribeTermination` delivers the error that ends an established
session immediately, and the runner's replica reports it as access loss when it
is a permanent (non-retriable) `AuthorizationError`. An `unauthorized` revocation carries
that error. A `taken-over` revocation closes with `SessionRevokedError`, which
is a termination but not access loss. A recoverable challenge race that ends the
session is likewise not access loss. Normal close and an ordinary disconnect do
not terminate the session. A late subscriber receives the retained error until
the session is replaced successfully.

`StorageManager.subscribeSpaceAccessChange` observes both a new authoritative
denial and its clearance after a successful authorized reopen. Renderers use
this notification to restore retained cells after an explicit regrant and
session replacement. `subscribeSpaceAccessLoss` remains loss-only.

## Runner storage: record it per space, keep the barrier silent

`runtime/runner/src/storage/v2.ts` preserves the failure and exposes it without
changing what the sync barrier does:

- `toPullError` keeps a real `AuthorizationError` — its name, message, and the
  server's markers, `retriable` and `deleted` among them — rather than
  flattening it to a `ConnectionError`.
  `PullError` admits `AuthorizationError`.
- Each replica holds its current authorization status: a permanent
  (non-retriable) `AuthorizationError` from a watch refresh is remembered, and a
  successful refresh clears it. A transient connection error or a retriable race
  leaves it unchanged, so a blip neither masks nor manufactures a denial.
- `synced()` resolves quietly on a denial, and a per-doc `sync()` reads the doc
  as absent. This is deliberate: a denied read collapses to a silent absent
  value, so a denied CROSS-SPACE link — a pattern that reads data in a space the
  viewer cannot access — does not fail the reader. The global sync barrier
  aggregates every open space, so rejecting there would fail a whole runtime
  settle on one incidental unauthorized link.
- `StorageManager.authorizationError(space)` returns the remembered, throwable
  error for a SPECIFIC space, or undefined when it is authorized. A caller that
  must reach a particular space reads this after `synced()` and surfaces it
  deliberately, so the denial is scoped to the space the caller asked for and
  never leaks onto an unrelated cross-space read.

The storage provider exposes `subscribeSpaceAccessLoss` and `spaceAccessError`
for consumers of already-rendered cells. An authoritative session loss updates
the affected space immediately, without waiting for another document watch. An
explicit successful session replacement after a new grant clears the old
verdict. The runtime client forwards `spaceaccesslost` with the affected space,
and `spaceaccessrestored` with the space once a retry admits the principal
again; it does not send the server's diagnostic error text to the UI. For a
deleted space
([`space-access.md`](space-access.md#a-deleted-space)) `spaceaccesslost` also
carries `deleted: true`, the one marker of the refusal it forwards. A space
already refused that turns out to be deleted is reported again, with the
marker, to the storage provider's loss and access-change observers alike. A
request to the worker that fails on a refused space crosses with
`RuntimeErrorCode.SpaceAccessRefused`, or with `RuntimeErrorCode.SpaceDeleted`
for a deleted one
([`space-access.md`](space-access.md#keeping-the-answer-current)).

The worker renderer subscribes at cell boundaries. Revoking a foreign target
removes that target's content and event handlers while retaining the authorized
Loom root and sibling panels. Revoking the root removes its rendered content.
Subscription teardown also cancels pending render callbacks so they cannot
restore a removed subtree. Transient transport errors preserve the mounted
content and do not masquerade as revoked authority. What stands in for revoked
content reads "Access unavailable" beside a Retry button, which asks for the
revoked space once more, and the status reads "Retrying…" until the answer
comes; an
admission restores the content. Content of a deleted space is replaced by a
placeholder reading "Deleted", marked `data-space-deleted`, with no Retry
button. A page opened on a deleted space has no content to replace, and the
shell says instead that the space was deleted
([`space-access.md`](space-access.md#a-deleted-space)).

A `cf-render` or `cf-picker` bound to content of a revoked space shows the same
placeholder as revoked content shown directly, while its binding is withheld,
and the binding is made again, mounting the content, once the space is in reach
again.

## Runtime incompatibility: replace the client

An admission refusal marked `clientUpdateRequired: true` says that this runtime
cannot mount until its code is replaced. It is independent of the error name;
the expression-result identity check sends it on a `SessionRevokedError`. A
`session/revoked` with the reason `instance-names` (INV-16) carries no message,
so the memory client ends that session with a `SessionRevokedError` that carries
the marker and a message made from the space.
A refused restore keeps the server's actual reason. The memory client remembers
the update requirement across mounts, and the storage manager retains it across
spaces and route changes. Reads, access Retry, and ACL notices cannot trigger
fresh admission attempts from that runtime. A permission denial without the
marker remains per-space and can be reconsidered after an access event.

An initial permanent authorization or update-required refusal is retained just
like a terminated session. A failed access Retry retains its permission refusal
too, so ordinary reads do not each open another session. An unmarked
`SessionRevokedError` on a failed open discards that mount, allowing a later
operation to attempt admission again. This does not reopen an established
session that was taken over. Transient failures remain recoverable.

`StorageManager.clientUpdateRequired()` returns the retained explanation and
whether writes were unconfirmed when the refusal was observed.
`subscribeClientUpdateRequired()` reports changes and immediately replays the
current status. The uncertainty stays recorded after rejected writes leave the
pending set, and subsequent writes in that runtime also set it. This is a
conservative warning, not proof that a write was lost or saved.

The worker reports this status with `RuntimeErrorCode.ClientUpdateRequired` to
its connected clients and replays it to clients that attach later. The shell
shows persistent reload guidance, including a request to copy recent edits
when writes were unconfirmed. The guidance fits every refusal it shows: a reload
loads the runtime the deployment serves, retrying access cannot change the
runtime, and a refusal that comes back after a reload means that the deployment
cannot open that space. It preserves the browser's leave-page warning
for those writes and never reloads automatically. Updating the CLI checkout
and starting a new process is the equivalent recovery for a command-line host.
This recovery mechanism does not enable client-generation retirement.

## CLI: surface the denial for the space it was asked to reach

The CLI reads `storageManager.authorizationError(space)` for the one space it
operates on and throws the real `AuthorizationError` when it is set, at three
places, and none uses a wall-clock guard. They differ in what establishes the
verdict first:

- `loadPieces` authenticates the space session when the connection opens
  (`ensureSpaceSession()`), then checks. It does not sync the space cell: by
  default the space record stays unread until an operation addresses it, so a
  denial surfaces from the session open itself. A caller that passes
  `deferSpaceCellSync: false` gets the older eager `synced()` before the same
  check.
- The ACL operations check after the ACL read or write, since that access is
  what pulls the space and records the verdict.
- The headless wish read checks after its own space's sync, and reads only that
  space, so a denied cross-space profile load stays the expected "no profile
  yet" absent read.

The `newPiece` 60-second bound is unrelated and remains. That hang is a
scheduler `idle()` park in `getResult(piece).pull()` waiting for a pattern to
quiesce — a different mechanism this signal does not cover.

## Connecting a controller: one check for every client that opens a space

`PiecesController.initialize` builds a client runtime over a deployed API and
returns a controller for one space. It opens that space's session, reads
`storageManager.authorizationError(space)`, and throws what it finds, so a
caller reaching a space this way does not write the check itself. The FUSE
mount, the agent harness's Fabric session, and the integration suites'
controllers all connect through it.

## Scope and trade-offs

The reconnect classification governs reconnection for **every** memory client —
shell, toolshed, and the CLI — not only the CLI. A permanent authorization
failure terminates with a typed error, and the holder is expected to surface or
recover from that error.

Two properties follow from terminating rather than looping:

- **A later grant heals only on an event.** A terminated session does not reopen
  on its own. A holder that wants to pick up an ACL granted later asks once, on
  an event saying the grant may have happened:
  `StorageManager.retrySpaceAccess(space)`, which `Runtime` and `RuntimeClient`
  pass through, opens the session again through the same admission. If it is
  admitted, it repeats the loads the refusal failed; if it is refused, the
  refusal is recorded where the first one was. The memory server supplies one
  such event itself, on a connection where both peers advertise
  `admissionNotice`. When an access-list change gives `READ` to a principal it
  refused a space on such a connection, it sends that connection
  `session/admissible` ([`04-protocol.md`](../specs/memory-v2/04-protocol.md)
  §4.2.2), and the storage manager answers a notice naming its own principal
  with that retry, which the server may still refuse. The notice reaches a
  connection that is still open: a shared connection, or the connection of a
  session the change revoked. A routed connection is told nothing, and a
  connection-per-space client closes the connection its first refusal of a
  space arrived on, so in those cases the event has to come from the host. The
  shell asks on events a grant may lie behind: the person pressing the
  renderer's Retry button, navigating into a refused space, or coming back to
  the page. [`space-access.md`](space-access.md) lists them. Retrying a denied
  reopen on a schedule until an administrator acts is the retry-loop the
  engineering principles forbid; the CLI reports the error and exits. A
  genuinely transient or recoverable condition — a token-refresh window, a
  challenge race, a transport blip — can heal on a fresh connection when the
  transport supports reset. Classification as retriable does not supply that
  transport capability.

  A serving host also reports admitted ACL changes to already-open providers.
  When that notice and an authorization termination have both arrived, the
  provider opens through server admission and restores its retained watches,
  including watches that previously confirmed a document absent. The input
  barrier includes that restoration. A refused reopen retains its failed
  loads for a later ACL notice; it starts no retry loop.
- **A wedged-but-reachable backend still waits.** With no wall-clock guard, a
  backend that completes the handshake but then never answers the authenticated
  sync (and never closes the transport) leaves `synced()` waiting with no event
  to terminate it — the same liveness gap the builtins and the scheduler share,
  not specific to authorization. A backend that is simply down is caught
  earlier: the CLI's `healthCheck()` probe fails first. A wall-clock bound here
  would again fail a legitimately slow but healthy sync, so the liveness signal
  belongs in the transport layer.
