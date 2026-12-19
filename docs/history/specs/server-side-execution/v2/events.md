---
status: historical
created: 2026-08-04
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/04-core-execution.md
---

# v2 detail: events — the client's computational commit

Normative spec for Phase 3 (D-v2-1). Assumes
[README.md](README.md) §3.6 and [serving-loop.md](serving-loop.md).

## Anchors

- Event machinery: `runtime/runner/src/scheduler/events.ts`
  (`queueSchedulerEvent`, `addSchedulerEventHandler`,
  `SchedulerEventQueueState`), durable identity in
  `runtime/runner/src/scheduler/event-identity.ts`, preflight in
  `event-preflight-dependencies.ts`. The server-side handler run reuses
  this machinery inside the SpaceServer's runtime — do not build a second
  event executor.
- Handler registration rides the SpaceServer's graph-structure load
  for demanded values and queued events (serving-loop.md §1 — no
  piece-start step); `addSchedulerEventHandler` is already the hook.

## 1. The event, as data

An event is an **authored append to a stream document**:

```jsonc
// committed by the client session, ordinary authored commit
{
  "stream": <entity link to the stream doc>,
  "eventId": <durable id from event-identity>,     // client-minted
  "payload": <JSON>,                                // see §3
  "firedAt": {                    // SERVER-STAMPED — see below
    "user": <principal DID>,      //   from the commit envelope
    "session": <sessionId>,       //   from the commit envelope
    "clientSeq": n                //   client-minted; orders one
  }                               //   session's own appends only
}
```

Admission (protocol.md §2): append authority on the stream doc + CAS.
Nothing about the event says or implies "I ran something."

The "authored append" definition covers CLIENT-fired and DELEGATED
(cross-space) events. A server-emitted SAME-SPACE event has the
identical shape — minus `clientSeq`, which is client-minted only
and absent on every server-originated event (§2, LT7) — but
different carriage: it rides as a
stream-entry WRITE within the wave's own derived commit — §2's
same-space carriage rule (LT1, RULED 2026-08-03).

**Field provenance, normatively (T1 + S6).** `eventId` and `firedAt`
are ENVELOPE fields for admission, not payload — admission reads
both (protocol.md §2, §7). `firedAt` is **server-stamped**: the
memory server writes `user` and `session` from the authenticated
commit envelope at admission, and a client-supplied `firedAt` that
disagrees is REJECTED, never corrected. For DELEGATED appends
(protocol.md §2's server-produced authored row) the stamp source is
the VALIDATED acting identity carried in the commit metadata — the
originating chain actor, per §2's inheritance rule — never the
delegating envelope; the value is server-controlled either way.
It carries the USER as well
as the session because scopes.md §5 resolves a handler's scoped
reads and writes against the acting user; deriving the user from the
append later would reintroduce exactly the binding the stamp already
made. `payload` is the only client-authored content field, and
`clientSeq` the only client-minted part of `firedAt`.

A handler never reads `eventId` itself. `eventKey()` returns it a key derived
from `eventId`, the acting user and the stream (`deriveEventKey()` in
`event-identity.ts`), which every run of the event shares, the client's echo and
the served run included, and which another actor sending the same `eventId`
does not ([`features/event-key.md`](../../../../features/event-key.md)).

The shape is settled as specced — every field above is load-bearing
(RULED 2026-08-02); a later follow-up adds integrity provenance to
events (e.g. attesting an authentic DOM origin).

## 2. Lifecycle, end to end

An admitted entry can exist in the store before the serving replica sees it.
Before queuing a durable event, the drain validates both `eventId` and `seq`
at the stored index in the replica. On a mismatch, it publishes this space's
pending subscription frames and awaits an ordered response on the serving
connection. This barrier consumes published input without waiting for sealed
wave writes to become durable. A drain pass attempts it at most once. Under the
store read-through posture the serving connection carries no frames for the
space: the replica learns of a commit when the feed re-reads the documents it
wrote, and the drain, which lists pending entries from the store, can run ahead
of that refresh. There the drain reads the entries document from the store into
the replica instead, with nothing to wait for, on any mismatch.

After the response or the read, the drain reads the stored entries again, finds
the same immutable identity, and validates its current index in the replica. A
consumed or compacted entry needs no dispatch. A failed synchronization or a
view still hidden by a local write defers that entry and every later arrival
across streams.
Scheduler quiescence does not establish completion for these unqueued events:
the space watermark stays below the earliest deferred sequence until a fresh
scan can process it. The existing input wake and deferral backstop re-arm that
scan. Ending the serving tenure abandons an outstanding drain continuation.

```
client                          server (SpaceServer)
------                          --------------------
handler fires
├─ capture payload (§3)
├─ commit event append ────────► subscription delivers commit
├─ speculative echo:            ├─ classify: event-append
│  run handler + graph          ├─ enqueue via facade.queueEvent
│  on the overlay               ├─ wave: handler runs AUTHORITATIVELY
│  (speculation.md)             │  (writes = ordinary in-memory writes)
│                               ├─ derivations run to fixpoint
│                               └─ ONE derived commit, carrying
│                                  consequenceOf: [eventId...] and the
◄──────────────────────────────────watermark; push to subscribers
└─ reconcile: overlay entries
   for eventId retire; rendered
   state now authoritative
```

- A client fire made inside a writable transaction (an imperative
  `send` within `editWithRetry`, say) is work that transaction launched,
  and it happens only if the transaction commits. Scheduler-v2's I10
  states that for the work a handler attempt launches; this rule extends
  it to every writable transaction a client fire goes through. The
  intent is tracked and the event appended from the transaction's
  post-commit outbox, at the commit's verdict and only on success. A
  transaction that fails or is aborted fired nothing: no intent is
  outstanding for it, no outcome is signaled, and the echo its local run
  left on the overlay is retired, with the echoes of the cascade that run
  queued, however late those run. So an attempt run again fires its event once, under the id
  that attempt minted, or under the caller's own id, which every attempt
  shares. A fire through a transaction that has already committed
  happens at once, and one through a transaction that has already failed
  does not happen. A fire with no transaction, or through a read-only
  one, happens at once.
- Server-originated events (`stream.send()` from a handler cascade
  or a served computation, piece-to-piece) enter at "enqueue" and
  are otherwise identical — one path, two producers — but their
  ACTOR is INHERITED, never blanked (owner, 2026-08-03): **an event
  emitted by ANY run carries that run's acting identity — events
  run as the session they originated from.** Uniform across run
  kinds (LT6, RULED 2026-08-03): a handler run's emitted event
  carries the event actor the handler ran as; a DEMANDED derivation
  run's emitted event carries the demand-supplied instance identity
  — a session-instance run's event is session-bearing
  (`firedAt = {user, session}`), a user-instance run's carries the
  user with `session = "server"`, a space-scope run's carries
  neither. A cascade
  rooted in a client event therefore preserves the ROOT
  (user, session) hop by hop, so session-scoped consequences land
  in the ORIGINATING session's instances (scopes.md §5) —
  navigateTo above all, whose intent must address the session that
  actually acted (builtins.md §4). Only an event with NO acting
  session anywhere in its chain — a space- or user-instance
  derivation's `stream.send()`, a
  timer — enters with `firedAt.session = "server"`. Server-
  originated events carry NO `clientSeq` (LT7, RULED 2026-08-03):
  `clientSeq` orders one CLIENT session's own appends and nothing
  else; server-emitted entries are ordered by stream seq alone.
  **The renderer-trust attestation rides the durable entry (fan-out
  stage B, 2026-08-17 — verification-coverage.md OW34; the sister of
  the entry's `runtimeInjectedEventKeys` carriage — the runtime-
  injection provenance the served dispatch re-mints so the closed-
  world gate judges the payload as the firing client's runtime did —
  and re-minted with the same in-process trust argument).** A client-fired event's entry
  carries `rendererTrusted: true` IFF the firing RUNTIME saw the
  process-local renderer-trust mark on the sent event (the mark the
  renderer's dispatch sets and pattern code cannot reach) — the
  runtime writes it, never the pattern, and admission refuses any
  value but `true`; absent means not attested. The served dispatch
  RE-MARKS the entry's payload before the handler runs, so a per-user
  served handler's UI-contract-gated (owner-protected) write records
  the trusted-event policy input the CFC ladder requires — under the
  same in-process trust the client-side gate ran under (the entry was
  committed under the firing client's own admission). A payload that
  merely CLAIMS renderer provenance in its fields is not attested. A
  served cascade forwarding a renderer-trusted event object keeps the
  attestation (the in-process propagation's durable twin).
  **Same-space carriage (LT1, RULED 2026-08-03).** A server-emitted
  append whose target stream lives in the SAME space gets its
  durable stream entry as a WRITE WITHIN the wave's own derived
  commit — never a separate commit, never the outbox. The entry
  carries `eventId` and the inherited `firedAt` as WRITE-LEVEL
  fields (protocol.md §7 sanctions the carriage); there is no
  separate event-append admission — the derived commit's lease
  check admits it, and the stamp needs no validation because the
  stamping party and the admitting party are one trust environment
  (protocol.md §1). Idempotency is the stream's `eventWatermark`
  exactly as for client events: an entry processed in its own wave
  commits together with its consequences and the watermark advance;
  an entry a budget-exhausted wave could not process commits as
  durable input and reprocesses under the seq > `eventWatermark`
  rule (§4, §5). NOTHING here blocks the wave: the same-space entry
  is a write into the space's OWN store, and a cross-space emission
  is handed to the OUTBOX post-commit (serving-loop.md §3) — the
  loop never awaits another space, connected or not. When the target
  stream lives in ANOTHER space, the append travels via the outbox as an
  authored commit (protocol.md §2b)
  — and the acting identity travels WITH it as validated commit
  metadata, so inheritance crosses spaces too (protocol.md §2's
  delegated-append stamping).
  **A SESSIONLESS actor has no session instance**: if a
  no-acting-session handler
  run attempts a SESSION-SCOPED write, there is no instance to write
  — that is a runtime ERROR naming this bullet, not a fallback to
  the space instance and not a silently minted session. It is the
  same rule, for the same reason, as the sessionless `navigateTo`
  error (builtins.md §4); scopes.md §5 states the scope-side half.
  User-scoped writes under a sessionless event are equally an error
  unless the event carries an acting user.
- Ordering: per stream, events process in commit-seq order. Across
  streams in one space, wave order (arrival). No global ordering claim
  beyond the space's commit sequence — same as today. A consequence
  takes effect at its event's place in the firing session's order: a
  write that session committed after the event supersedes the
  consequence writes it overwrote (serving-loop.md §3d). A requeue
  decided at the wave commit keeps the per-stream order: the later
  entries of that stream the wave processed requeue with the requeued
  head and re-drain behind it. It does not reach another stream, so a
  later entry of another stream the wave consequenced keeps its commit,
  and across streams the arrival order holds between requeues
  (PROPOSED 2026-10-23, awaiting ruling; serving-loop.md §3d).
  A wave commits the consequence of an entry the drain delivered only
  when every earlier entry of the stream has its consequence in the
  store, or in a contribution the same wave sealed before it: a run that
  sealed first ran without the earlier entry's writes. A same-wave
  in-process copy (§4) carries no stored entry and is not held to this.
  The serving loop commits a wave only once the wave before it has its
  outcome, so the store is final about every earlier wave by then. The
  wave requeues a consequence that would overtake an earlier entry the
  store holds undelivered (`events.streamOrderRequeues`), and the drain
  delivers that entry again behind the earlier one. This covers an
  earlier entry whose own seal failed, which never reached a wave, and
  one an earlier wave requeued. The drain queues a pass's entries
  together and the scheduler runs them before their seals settle, so the
  order is held where consequences commit rather than where entries are
  queued.
- **Terminal positions.** An error consequence, a T3 dropped notice,
  and a `needs-attention` notice each complete processing at the event's
  arrival position even when the handler produces no domain writes. A
  terminal decision sealed into a wave does not release later events:
  the arrival barrier opens only after the wave outcome confirms that
  the authoritative consequence or notice durably committed. A notice
  that fails before seal, resolves `{ error }`, is rebased out at
  commit, or belongs to a refused wave leaves the earlier event pending
  and later handlers blocked. This rule does not decide OW63's separate
  question of whether the existing across-stream order binds across
  pieces.
- **Batching is at the COMMIT level only (D-v2-2, ruled 2026-08-02)**:
  the wave commits once, at scheduler idle, with `consequenceOf` listing
  every event processed. Handler-visible semantics are UNCHANGED from
  today's client: handlers run eagerly, but only after preflight makes
  any dirty state inputs current (D-v2-2) — the scheduler recomputes a
  dirty computed input on demand before the handler that reads it runs
  (`isInvalidNode` in `event-preflight-dependencies.ts` — preflight
  recomputes an input that is invalid OR has never run, so the
  lazy-computed case is literally in the code; CT-1795's staleness park
  is an extra gate on top) — the common case being not rapid-fire but a
  lazy computed nothing has pulled yet, which the handler must and does
  see fresh. An input the handler's argument schema declares opaque, by the
  outermost entry of its `asCell`, is one it hands on without reading, so its
  writer owes the handler nothing and the preflight leaves it alone. A
  `Stream<void>` input (`asCell: ["stream", "opaque"]`) is a stream whose
  payload is opaque: the handler sends to it through its link, so the
  preflight brings that link's writers up to date as for a read. Handlers
  never read last-wave state: events drain as part of regular execution —
  the loop is simply not idle until all events are processed — and the
  preflight ahead of each dispatch makes the
  inputs a handler reads current. Within that rule the serving
  scheduler's pass takes every ready event behind the head as well, each
  through its own preflight, and settles the derivations once behind all
  of them (`facade.ts`, `#processExecuteEventPhases`): the demanded
  derivations several events invalidate run once per pass rather than
  once per event. A head the preflight parks on its loads, behind events
  the pass already ran, ends the pass without its settle: the pass that
  the park's end queues dispatches it and settles behind it, and the
  continuation queues no pass for the work that waits. A pass something
  else asks for while the park holds defers the same way, so a write
  from elsewhere waits for the park's end as well. The park ends when
  its loads settle, when one fails, or when a drop takes the parked head
  off the queue first, as the flush deadline's purge of an in-process
  leftover does, and each queues that pass; a head the event phases
  drop on their own leaves its park to end at its loads' release, which
  queues it then. A head held for its handler's input presync
  (scheduler-v2 README §7.5) ends the pass the same way; the hold ends
  when the presync settles or when a drop takes the head off the queue,
  and each queues that pass. A head that
  parks before the pass ran any handler leaves the settle to run as
  before. The scheduler is not idle while a head is parked, so a serving
  cycle whose flush deadline comes before the park ends commits the
  handlers' writes, consequence marks included, a wave ahead of the
  derivations over them. That is the deadline's trade (serving-loop.md
  §3: a consequence is visible while the wave behind it keeps deriving),
  taken whenever a park outlasts the deadline; W does not cover those
  inputs until the derivations land. A client that runs the piece
  derives over the consequence itself; a web client under view-scoped
  replication, which runs none of it, shows the consequence a wave
  before the derived view. That window is accepted for the batching it
  buys: settling at every park instead would run the derivations once
  per parked event rather than once over the events of a pass. An event
  whose preflight finds an invalid input ends the run, so the settle
  recomputes that input before the event dispatches. Undemanded
  intermediates are skipped by pull-based laziness as before; the wave's
  single derived commit carries every event the pass took.
- Server enqueue goes through the scheduler facade (`facade.queueEvent`
  — the wake-shaping entry point), never raw `queueSchedulerEvent`, so
  server-enqueued events get the same shaping as client ones.
- The inherited backlog collapse (`queueSchedulerEvent` in `events.ts`) would
  last-wins-coalesce DURABLE intents; under the flag, collapse is
  DISABLED for durable-id stream events — backpressure is shaped at the
  binding layer instead (README §3.8). (Ledger L8: the owner may yet
  prefer collapse that lists every collapsed id in `consequenceOf`.)

## 3. Payload capture rule

Handler inputs are **explicit**: the event payload plus cells the handler
reads. Any client-only ephemeral value the handler's semantics need
(viewport, selection, local time-of-fire) MUST be captured into the
payload at fire time by the binding layer. The server-side run reads
payload + cells only. A handler reaching for ambient client state is a
pattern bug; the ts-transformers lint for this is a Phase 3 follow-up,
not a blocker. Handlers whose consequences provision spaces
(`.inSpace`) MUST additionally be deterministic given payload + cells —
no clock, no randomness — because replay convergence depends on
re-deriving the same ids (protocol.md §2b); that lint trails with the
ambient-state one.

## 4. Idempotency (exactly-once consequences)

- The derived commit that carries a handler's consequences records
  `consequenceOf: [eventId...]` in its commit metadata.
- Per stream, the server tracks `eventWatermark` = seq of the last event
  whose consequences committed — a field ON the stream doc, written in
  the same derived commit (never its own commit).
- Reprocessing rule (recovery, serving-loop.md §6): an event replays iff
  its stream seq > `eventWatermark`. At-or-below: skip, count
  `skippedIdempotent`.
- The consequence commit and the watermark advance are atomic (same
  transaction), so there is no window where an event is both consumed and
  replayable. Under a mid-wave conflict they rebase TOGETHER into the
  retried commit, never separately (serving-loop.md §3d).
- **The dedupe horizon**: admission enforces `eventId` uniqueness only
  among stream entries with seq > `eventWatermark` (protocol.md §2);
  duplicates of an event at or below it are rejected by the processing
  watermark instead — the replay rule above skips them, counted
  `skippedIdempotent`. Stream entries at or below `eventWatermark` MAY
  therefore compact (the store-growth lesson: a consumed intent needs
  no eternal stream copy to keep dedupe sound). This compaction allowance
  does not apply while an entry carries an unresolved `needs-attention`
  notice. Retry or Dismiss records its resolution; only a resolved entry
  may compact under the ordinary watermark rule.
- Cascade sends minted inside a handler attempt get fresh ids per
  attempt (`mintEventId`'s per-transaction origin state in
  `event-identity.ts`); harmless under exactly-once, because only the
  committing attempt's cascades escape the wave.
- Today's receipt-cell exactly-once (`commitPreconditions`, on by
  default) is SUBSUMED by `eventWatermark` under the flag; the two
  mechanisms MUST NOT be active for the same event
  (runtime-mapping.md N26).
- **Result carriage (RULED 2026-08-29 — owner: "yes, Serving-side
  receipt/result write, as that is indeed what i said before"):** the
  subsumption above retires the receipt's EXACTLY-ONCE role only — its
  RESULT-CARRIAGE role (verb contract WS-C/D readback:
  `tx.handlingReceiptLink`, `plainResultReceipts`, `cf piece call`'s
  `.result`/`.receipt`) is replaced by a SERVING-SIDE write. Every
  served handler completion writes the handling's receipt/result cell —
  even when the declared value is undefined, so the `{}` existence
  witness stands — in the handler run's own transaction, so the write
  seals into the run's wave with the entry's `consequenced` mark (§4's
  mark/effects atomicity) and rides the same carriage as every other
  served event-handler write. The cell's id is the `receipt:` scheme over
  a hash of the durable event id and the stream (`handlingReceiptId()`,
  RULED 2026-11-03): one event on one stream names one cell, whichever
  runtime handled it and whoever sent it, so a sender names the receipt
  without running the handler. A flag-OFF client that handles an event
  writes the same cell, create-only. A flag-ON
  client's diverted echo publishes that address on its transaction, and
  so does a send with `echo: false`, which queues no echo and starts no
  piece, and the durable-ack coupling settles the sender's callback only
  after the handling consequenced — the receipt is durable before the
  address is ever dereferenced. The
  callback reads that outcome rather than the echo's: where the echo's
  own transaction failed — an echo that withdrew (speculation.md §2), or
  one whose commit was refused — the transaction it is handed reports
  done once the handling consequenced. A delivery that fails instead
  reports `status: "error"` with an `EventDeliveryError` whose `kind`
  names the failure (`append-refused`, or the §5 outcome: `errored` when
  the handler threw, `refused`, `dropped`, `needs-attention`) and whose
  `reason` carries the outcome's words. A sender
  that needs only its own act on the record takes the send's
  `onAppended` hook, which settles when the append is durable and
  carries the delivery outcome; the commit callback keeps the coupling
  above, and a client that reads the receipt waits for it there.
  Exactly-once for the write is the single serving writer plus the
  store's CAS on the result cell ("all handlers write result cells
  (even if the value is undefined), and the CAS for that is the
  write-once guarantee" — the owner's model): a lost CAS means a writer
  already landed this handling's receipt (a re-served replay converging
  on the same id, or a pre-created cell) and is a LOUD
  NO-OP — first-writer-wins, the OFF arm's receipt-collision
  semantics — never a second write, never an error that fails the wave.
  No create-only mark rides the wave (the invariant above holds); the
  client's own write stays disabled.
- **The `receipt:` scheme is reserved for these cells, and nothing
  enforces that yet (RULED 2026-11-03).** It says what a document is, and
  it is where a later check can refuse authored writes under the flag. Until
  then a client holding write authority can author a `receipt:` document,
  and the served handling that finds it takes the no-op above. What stands in
  is that an event id cannot be predicted before the send; after the append
  anyone who can read the stream can see it. The stream in the hash is what
  keeps an id replayed onto another stream from reaching this receipt, a case
  a write check alone would not stop, since the server writes both.
- **The drain's own re-scan (stage C tuning, 2026-08-18):** the drain
  queues a pending entry into the serving scheduler AT MOST ONCE until
  the store has spoken for it — a re-drain skips an entry whose earlier
  drain copy is still queued, held, or running, OR whose consequence
  mark is sealed into a wave the store has not yet committed
  (`events.drainInFlightSkips`); the copy is released by the wave
  outcome (committed or requeued — every abort arm reports its
  event-handler contributions as requeued), by a deferral (no mark; the
  rescan retries), by its final callback when nothing of it reached a
  wave (an aborted run), or by a notice that
  failed to stage — a still-pending entry then re-drains exactly as
  before. Releasing at the copy's SEAL would not do: the mark rides an
  uncommitted wave while the entry is still pending, and a re-drain in
  that window would queue the second copy. This is the mark path's
  at-most-one-copy discipline, made robust to the honest flush deadline
  (serving-loop.md §3): a cycle that ends before its drained event ran
  re-arms the scan, and the next cycle's drain used to queue a second
  copy — a per-cut-cycle multiplier on a NON-IDEMPOTENT handler. Stated
  narrowly: it dedupes the drain against ITSELF only — the drain half
  of the invariant below.
- **One entry, one COMPLETED delivery (RULED 2026-08-18 — owner:
  "agreed with your recommendations", on #5969's double-dispatch
  dossier and the coordinator's concurrence; the cross-producer
  invariant the drain sentence above left owed):** **"One durable
  stream entry is delivered to its handler exactly once as a COMPLETED
  run, regardless of dispatch path or reference count. An entry whose
  in-process (LT1 same-wave) run does not complete within its
  appending wave is dispatched by the drain alone; the serving loop
  purges unrun in-process leftovers at the flush deadline and skips at
  the drain any id already queued or run with a durable entry. A
  derivation-kind emitter's superseded LT1 leftover re-arms nothing and
  its orphan delivery is REFUSED (never delivered without a durable
  entry)."** The two producers the sentence unifies are the
  durable-entry + drain path (the store's unconsequenced entries,
  re-scanned per cycle) and the LT1 same-space in-process copy (§2:
  the emitting handler's tx writes the durable entry AND queues the
  event in-process for its own wave, `streamEntry`-less — "the batch
  owns the mark"). Under OFF there is one in-process queue and one
  handler registration per stream link, so exactly-once holds BY
  CONSTRUCTION; the served path's second producer with no dedupe
  between them was a serving-loop PARITY GAP, not a pattern bug
  (#5969's Flag 1: one eventId consequenced by 2–5 derived commits per
  click on the lunch gate; the two-browsers lockdown toggle is the
  same class through the re-drain variant alone). COMPLETED is the
  operative word: a run whose consequence commit lost a per-doc basis
  CAS is REQUEUED — rolled back to unconsequenced and re-delivered by
  the drain in a later wave (serving-loop.md §3d) — which is one
  completed delivery, not two, so the invariant binds completions,
  never dispatch attempts. Enforcement lives in the serving loop at
  two seams: (α) a PURGE, synchronous at the flush-deadline decision
  (before the scheduler's next turn), of every LT1 in-process leftover
  that has not run — discriminator `served !== undefined &&
  served.streamEntry === undefined`; a plain in-process event on the
  serving runtime carries neither and is never purged — whose durable
  entry is the truth the next drain re-runs WITH a `streamEntry`, so
  the mark lands; and (β) the per-eventId drain SKIP of an entry
  already queued (shaper-HELD events included) or already run in the
  still-open wave, taken ONLY on the strength of a copy that carries a
  mark path (a `streamEntry`-bearing dispatch), never on a
  `streamEntry`-less leftover, which cannot mark. The drain-against-
  itself guard above is (β) for the drain's own copies; (α) and the
  in-wave half of (β) are OWED to the design build stage
  (verification-coverage.md OW35). The third clause decides the
  sub-case the dossier left open: a DERIVATION-kind emitter's LT1
  append riding a doc whose derived write is per-doc supersede-DROPPED
  (serving-loop.md §3d — the drop RE-ARMS NOTHING, RULED 2026-08-05)
  has no durable entry and nothing re-emits it; delivering the
  leftover anyway would be an ORPHAN consequence — one delivery, zero
  entries, the same invariant broken from the other side — so it is
  REFUSED. The cross-space twin already has this shape: a cross-space
  append is a durable outbox row, re-sent on activation and deduped at
  the target's `eventId` horizon (serving-loop.md §5) — the durable row
  is the truth and every delivery path dedupes against it, exactly as
  here. Scope, so it is not misread: the client's speculative echo
  COMMITS NOWHERE (it renders only — speculation.md §1), and the
  AUTHORED event commit and the DERIVED result commit are TWO commits;
  the invariant binds the RESULT side — how many times one durable
  entry's consequences are committed — while the authored append's
  exactly-once is the `eventId` dedupe horizon above. NOT ruled, and
  refused: "make handlers idempotent" — it contradicts OFF parity and
  would make every non-idempotent handler (append / increment / toggle)
  wrong under serving, which this section's exactly-once exists to
  prevent. `events.processed > events.appended` is NOT the signature
  (re-drains inflate `processed`; in-wave LT1 cascades count in
  neither); per-event run counts are.
- **LANDED (stage C build W3, 2026-08-19 — the (α) build the sentence
  above owed; verification-coverage.md OW35 CLOSED):** the serving loop
  enforces the sentence at THREE seats, the two it names plus the
  in-flight residue the purge cannot reach, which its own wording ("does
  not complete within its appending wave") requires — recorded as a
  DATED clarification of the enforcement paragraph, not a change to the
  ruled sentence; RATIFIED as amended — RULED 2026-08-19 (the marker
  and the owner's quote close the AMENDED note below). **(α1) the
  purge:** synchronously at the flush-deadline
  decision, every scheduler-QUEUED LT1 in-process copy (`served !==
  undefined && served.streamEntry === undefined`, not yet dispatched) is
  removed (`events.lt1LeftoversPurged`); no notice lands on the entry
  (the copy carries no failure hook — it could never mark), the entry
  stays pending, the next drain delivers it once WITH a `streamEntry`.
  **(α1b) the late-seal refusal:** an LT1 copy already RUNNING at the
  deadline seals after its appending wave — the wave its EMITTER sealed
  into, carried on the copy as the emitter's transaction and resolved at
  the dispatch stamp — closed; the seal destination refuses it BEFORE it
  enters any wave (`events.lt1LateSealsRefused`), so nothing of it
  reaches the serving replica and the drain's copy, running next, reads
  clean state. This is the lunch gate's vote-toggle double (W0's l1:
  commit 64 held the in-process copy's unmarked add AND the drain copy's
  marked toggle-off, `consequenceOf` deduping to one id) — a case the
  purge alone would not have fixed. **(α2) the drain skip** for an id
  already queued, shaper-held, or run WITH a durable entry in the open
  wave is the trio's in-flight guard (`events.drainInFlightSkips`): the
  guard entry is set BEFORE the scheduler's `queueEvent`, which holds
  shaped events synchronously, so a held copy is "queued" to the guard;
  the drain is the only producer of `streamEntry`-bearing copies, so no
  second in-wave producer exists today. **(α3) the orphan refusal:** the
  wave's requeue closure refuses an LT1 copy's contribution — disposition
  `dropped`, never reported as requeued, nothing re-armed
  (`events.orphanDeliveriesRefused`) — when NO surviving contribution of
  that wave appends its entry: the emitter's sidecar write was superseded
  (a derivation's per-doc drop), the emitter dropped whole or requeued, or
  the emitter's seal never entered the wave; readers of the refused run,
  its own cascade grandchildren, and its same-eventId siblings fold
  through the same closure. The run-count pins
  (`executor-events-down.test.ts`, "(α1)+(α1b)+(α4)", "(α1b)+(α4)",
  "(α3)") count completed runs from the store — the handler's
  non-idempotent effect applied exactly once per durable entry
  and exactly one derived commit naming each event — with the killing
  mutations recorded in the W3 build report.
- **AMENDED by W3's independent review (2026-08-19; B1 / M1 — the
  same-eventId SIBLING shape); RATIFIED as it stands — RULED
  2026-08-19 (the close of this note):** an event can contribute SEVERAL
  transactions to one wave — the handler run plus a separate
  event-handler-stamped tx carrying the same `eventId`, in production
  the served `navigateTo`'s intent tx (builtins.md §4), committed inline
  mid-run. As built, (α1b) and (α3) assumed the LT1 copy's handler tx
  was the event's ONLY same-eventId contribution, and in that corner the
  code was WEAKER than the ruled sentence's letter: when the sibling
  sealed into the appending wave and the handler's own tx did not (an
  async handler still running at the deadline, refused at its late
  seal), the batch marked the entry `consequenced` on the SIBLING's
  survival, so the drain never re-delivered it — zero completed runs, a
  lost delivery (a regression against the W1 base, where the late copy
  committed unmarked one wave later and delivered). FIXED and pinned:
  (i) a seq-less entry is marked consequenced ONLY by the LT1 copy's
  OWN surviving run (`WaveRunContext.lt1 === true`) — a sibling-only
  survival leaves the entry unmarked and the drain delivers it once,
  with a `streamEntry` (the re-run's re-issued intent dedupes on its
  deterministic nonce at apply); (ii) the (α3) orphan refusal folds the
  copy's same-eventId siblings — neither half of an orphan lands, and
  `events.orphanDeliveriesRefused` counts once per EVENT. Pins:
  `executor-events-down.test.ts` "(α1b)+(α4) + a same-eventId SIBLING
  tx" (red on the build tip: the entry marked, `processed` 1, the
  effect 0×) and "(α3) + a same-eventId SIBLING tx" (red on the build
  tip: the intent half landed). RESIDUAL, recorded and not ruled: in
  the late-seal shape the sibling's write lands in the appending wave
  while the handler's consequences land with the drain's run one wave
  later — the event's contributions SPLIT across two commits (the
  appending wave "could not process" the entry, §2 — it commits as
  durable input and reprocesses); the split is idempotent by the
  intent's nonce dedupe, and a store-side per-event commit count reads
  2 for it exactly as it reads 1 for a same-wave double (W0's l1) —
  the handler's effect is the run-count witness, never that count. A
  tightening that also withdraws the timing-orphaned sibling from the
  appending wave (so intent and consequences re-land together) is
  named, not built — owner-visible.

  **RULED 2026-08-19 — the late-seal-refusal clarification RATIFIED
  as it now stands**, in this amended form (the lt1-only survivor
  marking, the orphan refusal's same-eventId sibling fold, the
  late-seal SPLIT residual stated, the tightening named and not
  built), answering the coordinator's ratification question (the
  plan's owner item (7); recommendation: ratify as written). The
  owner, in chat:

  > ack

  — owner (Berni), 2026-08-19. The DATED/AMENDED trail above stays
  as the amendment history — the marker records ratification, it
  does not erase the trail — and the split-residual tightening
  (withdrawing the timing-orphaned sibling so intent and consequences
  re-land together) STAYS a named, not-built follow-on.

FORBIDDEN: a processed-events table; per-event acks from clients;
handler-run provenance records; a handler delivery with no durable
stream entry behind it; requiring pattern handlers to be idempotent as
the double-dispatch remedy (parity with the OFF arm is the serving
loop's duty).

## 5. Failure semantics

- Handler throws server-side: commit NO consequences; write the existing
  handler-error surface (same shape clients show today) as the derived
  commit for that event, advance `eventWatermark` past it (an error IS
  the consequence — else a poison event wedges the stream), push.
- A served handler's run that holds its serving worker's thread until the
  watchdog ends the worker, or in which the worker's thread runs out of
  memory, ends as a throw does: the worker the space is placed on next writes
  the error as the event's consequence, saying which of the two ended the
  run, advances `eventWatermark` past it, and does not run the handler for
  that event again. The pool learns which event the run handled from the
  worker's run beacon (serving-loop.md §2, "The watchdog"). Running it again
  would end the next worker the same way, with the event still first in its
  space. The space's other pending events run as before.
- Handler commit refused PRE-STORAGE by a typed deterministic CFC
  verdict (`CfcCommitRefusalError`): the same rule as the throw above
  — the refusal IS the consequence. The entry carries its safe error
  message, `eventWatermark` advances past it, and the unconditional
  dropped-write report still fires. A crash while preparing the commit
  is a distinct `CommitPreparationError`; it is a delivery failure,
  not a CFC verdict. So is a CFC refusal that is not wholly a verdict,
  which keeps the retryable `StorageTransactionAborted` name: prepare
  could not evaluate an input the transaction did not have, or the
  prepared state drifted (`runtime/runner/src/cfc/verdict-reason.ts`),
  and a fresh attempt may land the write that sealing an error would
  end. An explicit handler abort is a handler-error consequence, not an
  infrastructure retry.
- **Outcome withheld under a foreign join.** The entry's `consequenced`
  mark is the event's processed claim (CFC §6.2.2), which takes nothing
  of what the handler read: the CFC gate neither stamps nor measures it
  (`runtime/runner/src/executor/processed-claim.ts`;
  [specs#94](https://github.com/commonfabric/specs/pull/94)). Where the
  handler's flow join carries a clause the stream's space doesn't admit,
  the entry also says the same thing however the handling ended: a
  commit, a throw, a CFC verdict, an explicit abort and an ACL-document
  refusal each leave `consequenced` and `withheld: true`, and none of
  `error`, `status` or `reason`. A drain-delivered run writes `withheld`
  in its own transaction, the wave writes it beside a same-wave copy's
  mark, and the consequence notice writes it for a failure. The sender's
  durable-ack coupling reports every such outcome as `done`, on a view
  `isWithheldDelivery()` names, never as a failure, since the handling
  may have committed; the overlay signals `withheld`. Neither the sender
  nor a reader of the stream's space learns whether the handling
  committed. What the handling wrote stays
  readable under its own labels. A dispatch whose handler did not run is
  withdrawn rather than marked, and under such a join its deferral, and the
  drop notice its deferrals can harden into, carry fixed text in place of the
  runner's reason, which can name a document the run reached. A delivery failure that ends in
  `needs-attention` made no claim: the event was not handled and stays
  retryable, and its record holds fixed text and the failure's class,
  `unknown` for a commit preparation, and nothing of what the run read.
- **Handler body DID NOT RUN — not a consequence (RULED 2026-08-27;
  mark/effects atomicity, the a04 write-side member).** A served
  dispatch whose handler body never executed — the runner's
  argument-did-not-resolve skip ("action argument is undefined … not
  running") — commits NOTHING: the dispatch's transaction, which
  carries the entry's pre-stamped `consequenced` mark (§4), is
  WITHDRAWN whole. The entry stays pending-unconsequenced, the
  standard re-drain re-delivers it, and the retried handler's
  cause-derived (idempotent) writes converge. A handler's write into
  another space at a link-hop target whose document has not arrived
  (`pendingHopDoc`) records the same skip while that document's load
  is in flight: read without a stream schema, the target's stream
  marker is what tells a send from a write, and there it is
  unknowable, so the write is neither sent nor attempted (a value
  write would open a second space's writer, which the transaction
  refuses, and lose the event); the re-run reads the loaded document
  and sends. A target the load confirms absent writes as before. A
  body that did run is withdrawn too, a throw from it included, when
  it read, in a space other than its home, a document whose load is in
  flight and of which the replica holds nothing, not even a confirmed
  absence. Such a document is one the body reached through a link it
  resolved while it ran, which no dependency CT-1795's preflight park
  walks names, and the read returned the schema's default, or
  nothing, in place of the stored value. That entry is not left to
  the drain: the serving scheduler requeues it with its carriage and
  parks it on those loads as the preflight park parks a head, and the
  copy's final callback waits for the run that follows, so it runs
  again once they settle and a load it already waited for does not
  withdraw it again. When every failed load failed by authorization,
  with durable evidence of the refusal (the access list's revision), it
  runs again on what the replica holds; any other failure, a revoked
  session's not least, defers it as a failed preflight load does. A read in
  the home space needs none of this, since the wave holds the run's
  home-space reads to the store's head (serving-loop.md §3d) once the
  run seals a write there, as a drain's copy always does with its
  consequence mark; an LT1 in-process copy that writes only into other
  spaces seals nothing at home, so its home-space reads count too, and
  so do every run's that threw, which seals nothing at all. The
  run that reads a document its load confirms absent proceeds with
  that absence. So does a run reading a document in a space the
  server refuses the serving identity, which commits the schema's
  default: a load in a space whose access the runtime has lost
  (`spaceAccessError()`) delivers nothing, so the check made after the
  run does not wait on one, and a run that reads such a space reads the
  lost state, whether or not a retry of the space's access is in flight.
  The checks made as a run reads (`resolveAsCell()` among them) take that
  load as they take any other, except in a deleted space, where no load
  lands and the run proceeds. Any other refusal can be lifted, so there the
  run is withdrawn. So is a run that writes or sends through a link into
  any lost space, deleted ones included, since the target may be a stream
  and the write would replace the link.
  Sealing the skip is the
  defect this rule prevents: the mark committed ALONE — a 1-op derived
  commit, the user's event permanently consumed with zero effects and
  no error (the b1-lifts a04 red, seqs 53/56). Consequence atomicity
  is contribution-level all-or-nothing: if ANY effect of a consequence
  contribution is withdrawn or requeued by the wave, the mark goes
  with it — §4's same-transaction carriage plus the wave's
  whole-contribution requeue and same-eventId fold enforce that at the
  wave; this rule closes the DISPATCH-side arm, where the effects
  never entered the transaction at all. The drain treats the
  withdrawal as a plain deferral (in-flight guard released, rescan
  armed, counted `handlerNotRunDeferrals`, serving-loop.md §7), so a
  PERMANENTLY unresolvable argument hardens through the bounded
  deferral budget into the visible T3 drop notice instead of wedging
  the stream. A withdrawal whose run read a scoped instance the serving
  loop has not produced, in the stream's own space, while a writer that
  owes it will still run, is settlement instead (counted
  `handlerNotRunWaits` as well). "Owes" is link resolution's
  `unproducedScopedInstance` (serving-loop.md §3d), and "will run" is
  the scheduler's own test for queueing the writer: invalid or never
  run, and live, a materializer, or pending; on a fanned-out writer, the
  instance must also be one its current demanders produce and not
  current, since the run supply runs no other. Such a deferral spends no
  deferral budget and arms no backstop: the entry waits on that
  instance and is not dispatched again until a commit writes it (a write
  to another instance of the document does not wake it) or a writer of
  the document finishes a run that was not withdrawn, or stops writing
  it. The second wake is what reaches a writer whose run leaves the
  instance absent, which commits no write to it. Once dispatched again,
  the entry is judged afresh; and
  the drain stops its pass at the waiting entry, so later arrivals in
  the space wait behind it. Time and unrelated commits decide nothing
  about it. A tenure that parks forgets the wait, and the next one
  dispatches the entry afresh. A withdrawal with nothing
  owed, or owed only by a writer that is dormant or clean, spends the
  budget as above, so an argument that nothing will change still ends
  in the drop notice, and an instance in another space, whose commits
  this loop does not see, takes the budget too. A writer that stays
  queued without ever producing holds the entry, and §2's arrival-order
  barrier holds the space's later arrivals behind it, as a load in
  flight holds a client dispatch (RULED 2026-11-17, owner). The withdrawal carries §2's per-space arrival-order
  BARRIER with it, exactly as the load-park failure arm does — both
  halves: every later-arrived durable served entry already QUEUED
  behind the withdrawn dispatch in the same space defers too
  (`cause: "arrival-barrier"`, counted with the other barrier
  followers), and a withdrawal landing while a drain pass is mid-
  iteration stops the pass before it queues later arrivals behind the
  barrier's back — else a later arrival's consequence lands ahead of
  the withdrawn entry's re-drain, the b01 inversion. A requeue decided
  at the wave commit — a stale recorded read, a semantic rebase
  conflict, or a write to a database the commit does not attach
  (serving-loop.md §3d) — is the barrier's third arm: the later entries
  of the same stream that sealed into that wave, those the wave appends
  included, are withdrawn with the requeued head, and the drain holds
  them, and every later same-space arrival, behind it until its replay
  commits; a head waiting on §3d's catch-up gate is a deferred head like
  any other (PROPOSED 2026-10-23, awaiting ruling). The piece-start
  deferral (a served entry whose piece could not be started, or whose
  piece stands registered between pattern graphs — T3) carries
  the same in-queue sweep; cross-space neighbours and LT1 in-process
  copies are excluded from the sweep,
  as everywhere. (α) preserved: the mark still commits exactly once, only
  never without its effects. An LT1 in-process copy takes the same
  withdrawal through its abort alone — the batch marks only a
  SURVIVING lt1 run (§4), so the durable entry lands unmarked and the
  next drain delivers it once, with a `streamEntry`.
- **A CLIENT dispatch whose handler body did not run is re-run by the
  scheduler, never sealed.** The same skip on a client-side event has no
  durable entry and no drain, so the scheduler is its only re-deliverer.
  An argument that reads as `undefined` on a replica still loading what
  the argument reaches is a cold read rather than a schema mismatch: a
  computation reading a document the replica does not hold publishes
  `undefined` until the load lands, by design, so a handler reading
  through it finds its argument unresolved in exactly that window. A
  body that did run is withdrawn the same way, a throw from it
  included, when it read a document still loading, as the served rule
  above describes, in a space its commit does not write. Its re-run is
  parked on that load, spending none of the retry window below, since
  waiting on a load is settlement; a load that fails otherwise than by
  authorization drops it, reporting the error the withdrawn run threw.
  A read in a space the commit writes travels with that commit, which
  the store refuses when the read is stale; a run that threw makes no
  commit, so every one of its reads counts. A one-shot
  (`retries: false`) is not withdrawn, since it is never run again: one
  that read a document still loading commits what it read, the
  schema's default, as one with nothing in flight does. Sealing the skip
  would fire the commit callback on a transaction that
  wrote nothing, which a caller reads as a completed handling. The
  finalize withdraws the transaction and requeues the event within the
  retry window a stale-basis rejection gets, drawing on the same budget:
  parked on the loads the run's own reads registered when any are in
  flight (their landing re-invalidates the computation), otherwise after
  the backoff step. The requeued head takes the dependency preflight
  again, which waits for an invalid upstream computation. The requeued
  event holds the queue's head while it waits, so a re-run with nothing
  to park on is also counted against `HANDLER_NOT_RUN_BACKOFF_LIMIT`
  (eight, the drain's deferral threshold): an argument nothing in flight
  will resolve fails after those few short steps instead of holding every
  later event for the window. Past either bound the handling fails loudly
  — `EventHandlerNotRunError` through the scheduler error channel, the
  callback seeing the aborted transaction. A
  one-shot (`retries: false`) off events-down is not re-run: its callback
  sees the aborted transaction at once, and nothing reaches the error
  channel. Under events-down a client dispatch without a served carriage,
  one-shot or not, is the speculative echo of an entry the server
  re-drains itself, and takes neither arm: its skip seals as an empty
  speculative commit that the authoritative consequence replaces.
- A served event's typed delivery failure records a server-owned
  processing checkpoint on its stream entry. Dispatch-load and
  commit-preparation failures accumulate only intervals in which the
  failure is active. Waiting without positive recovery evidence spends
  budget; a typed recovery signal closes that interval, persists a
  `recovering` state, and wakes one retry. Its dependency
  recomputation, continuations, and in-flight replica loads are
  settlement and spend no budget. A repeat failure starts another
  active interval without erasing the accumulated time. A served
  `RetryImmediately` used for in-space name resolution is settlement
  and never creates or ages this checkpoint. Only a committed handler
  consequence or terminal notice clears it. A commit-preparation
  failure carries §2's arrival-order barrier as the other deferral arms
  do: every later same-space arrival already queued behind the failed
  head defers with it. A head retried after such a failure is the last
  entry its drain pass queues, and a pass that finds that retry still
  in flight queues nothing behind it, so the events behind it wait in
  the drain for the pass its outcome arms rather than for the backstop
  rescan a swept event waits for. An input wake such a pass takes is
  kept for the attempt after the one in flight.
- The failed-state budget is 60 seconds. This terminal-disposition
  budget is an explicit exception to the repository's no-timeout rule:
  it starts only after an observed failure, never cancels an in-flight
  operation, and checks current recovery state before terminalizing.
  `timeout`, `unknown`, and commit-preparation failures receive one
  immediate clean reattempt while remaining in the failed state.
  Attempt counts are observations, not the terminal predicate. A
  persisted wall-clock delta is clamped at zero and capped at the budget.
  A forward jump can therefore terminalize early, but remains visible in the
  cover's first/last timestamps and capped accumulated failure time. A failed
  checkpoint write leaves the event and its arrival barrier
  pending; only committed checkpoint age survives restart or lease
  handoff. A dispatch-load checkpoint names the failed document instance
  independently of the storage-manager lifetime. Only successful settlement
  of a new generation for that same document is positive recovery evidence;
  starting the generation is not. A successful load after storage-manager
  recreation can therefore wake one recovery attempt. A
  `program-unavailable` checkpoint (§5's program-closure wait, above)
  names the closure's entry document instead, and the commit that writes
  that document into the space is its positive recovery evidence. A
  tenure that replays such a checkpoint and finds the document already
  in the store takes that as the evidence.
- A current-ACL authorization denial is immediately permanent only when
  its typed verdict carries the durable ACL revision and distinguishes the
  denial from a revoked or missing session. A load refused because its space
  is deleted is not a failure of the load at all (the deleted-space rule
  below). A required-load denial uses the
  `dispatch-load` phase; a proven-no-commit denial while finalizing a handler
  commit uses `commit-finalization`. A `RowLabelCommitError` is a
  proven-no-commit protocol verdict in `commit-finalization` and terminalizes
  immediately, and so is an `UnencodableValueError`, the boundary codec's
  refusal of a value the handler wrote. For a refused wave, the engine
  attaches the failed operation index and the accumulator maps that operation
  to its owning served event. A refusal that names no operation, an
  untyped store failure or a foreign batch's refusal among them, never
  terminalizes the events beside the one at fault: the wave withdraws the
  later half of what it holds and commits the rest, halving again while
  the store refuses, so the events not at fault commit or requeue
  (serving-loop.md §3d). Only an event whose run the store refuses on
  its own records a failure, a `commit-finalization` failure of class
  `unknown`, which nothing shows is permanent: it takes the clean
  reattempt and the input wakes above, holds the arrival barrier, and
  seals its `needs-attention` notice once the failed-state budget is
  spent. The notice is sealed only while the store holds the entry
  without its consequence, which rides the home commit in the same
  transaction, so the store itself shows that no consequence committed.
  Authorization or protocol-shaped failures without positive evidence,
  and ambiguous storage-time or transport outcomes, are not authorized
  for explicit replay.
- A serving runtime's refusal of a foreign scoped read (protocol.md §2's
  grant-scoped read) is no load in flight. The read's scope, the
  runtime's serving posture and the foreign space's access list decide
  it, so the same read from the same runtime is refused every time until
  that list changes, and the storage manager registers no pending load
  for it, so a served event's preflight never parks on one. While the
  reading actor's grant is still being asked for, the read is a load in
  flight like any other: the preflight parks on it, and a run that
  reaches such a document in its body alone is withdrawn and runs again
  once the load settles; a refusal settles it as an absence, not as a
  failure of the load, so the event dispatches and what decides it is
  what its run reads. A load that fails instead fails the withdrawn
  event as a load that failed before dispatch does: deferred with the
  load's typed failure, no consequence written, later same-space
  arrivals held behind it. A run that reads the
  value of such a document, a user- or session-scoped document in
  another space reached through its declared event or its bound state,
  read an absence that is not the document's state: the run is withdrawn
  and the event fails as a permanent `protocol` verdict in
  `dispatch-load`, sealing its `needs-attention` notice at once, the same
  every time. A run that passes a link to such a document along reads
  only the document's CFC metadata and dispatches. So does a run whose
  refused documents only the preflight reaches: the preflight's
  dependency walk reads beyond the handler's declared schema, following a
  linked piece's own fields (a profile's view and per-user state, for
  example), and what it reads there decides nothing.
- A load of a document in a deleted space
  ([INV-15](../../memory-v2/09-invariants.md#inv-15--space-deletion)) settles
  as an absence, not as a failure of the load, however the runtime learns of
  the deletion: from the memory server's refusal of its open, marked
  `deleted` and carrying the deletion's ACL revision, or from the `deleted`
  revocation of a session it held on the space when the deletion committed,
  which carries no revision. The storage manager settles it so for every
  reader of the document, an event's preflight park and a withdrawn run's
  park among them, served or not. Deletion is the same for every principal
  and is never undone, so from then on the absence is the document's state,
  which no wait or retry changes. The event dispatches and is decided by what
  its run reads: the document absent, and `spaceDeleted()` for it `true`. A
  handler that does something about the deletion therefore does it, as the
  chat manager's `forget` archives a deleted room's entry and its
  `openDirect` replaces a deleted direct room. A failure would instead either
  hold the event, and every later same-space arrival behind it, for the
  failed-state budget above (the revocation, without a revision, is not
  permanent evidence), or seal a `needs-attention` notice at once (the
  refused open), and either way the notice discards an event whose Retry
  would fail the same way. A run whose argument does not resolve because what
  it reads is gone takes the handler-not-run arm above, and one that writes
  into the deleted space has its commit refused as
  [serving-loop.md](serving-loop.md#a-deleted-space) describes.
- An event held only behind an earlier failed head preserves arrival
  order but records no checkpoint and spends no budget. A load-park
  observation neither increments nor clears the independent cold-view
  T3 count.
- Terminal delivery failure writes `{ consequenced: true, status:
  "needs-attention", reason, attention }` on the event's own stream
  entry. `attention` contains the failure phase and class, a stable
  reason code, first and last failure times, accumulated failure time,
  failed-head count, and `recovery: "explicit-retry"`; it contains no
  payload, credential, document key, or raw backend error. The notice
  is a terminal kind beside T3 `dropped`, names the event in
  `consequenceOf`, and advances `eventWatermark` without claiming that
  the handler ran.
- An unresolved attention entry cannot compact. The same terminal
  contribution adds a safe summary to the per-space unresolved
  attention index, keyed first by prototype-safe encodings of the stream
  sidecar and then the immutable `(eventId, seq)` entry identity. Equal event
  IDs below one stream's watermark, or on different streams, remain separate
  notices and resolve independently, while the stream entry remains
  authoritative. Authored commits cannot
  mutate this server-owned index. The
  client retires the speculative echo, emits the complete safe
  `needs-attention` outcome, and keeps a persistent Retry/Dismiss
  surface for the active space; navigation clears the prior space's cards and
  stale refresh results cannot restore them. The live notice, discovery result,
  and resolution request carry the exact stamped sequence. Retry is one
  authenticated same-space CAS: resolve the
  original, append exactly one fresh event with `retryOf`, and remove
  the unresolved index item while recording the resolution in a durable
  server-owned tombstone. The server copies the exact captured stream, payload,
  `rendererTrusted`, and `runtimeInjectedEventKeys`, and stamps the
  original acting user's current session; a different user or a
  userless event cannot be retried. A current writer may Dismiss a userless
  event, resolving its otherwise permanent retention hold without inventing
  delegated replay authority. Dismiss resolves and removes the index item
  without appending. Concurrent or replayed resolution
  requests return the recorded winner and append nothing else, even after the
  original entry compacts. The original event identity never reopens; resolved
  entries may compact under the ordinary watermark rule.
- Client offline at fire time (RULED 2026-08-02): events accumulate
  client-side as unacked authored commits and discharge on reconnect
  in fired order — PER STREAM: a stream's sidecar carries only that
  stream's entries and nothing on the wire orders one stream against
  another, so the guarantee is each stream's own fired order (unpaced,
  the queue sends the fired-order head, which serializes the space in
  fired order as a consequence; under README §3.8's OW27 pacing streams
  are independent — a paced stream holds only its own later sends,
  never another stream's; ruled 2026-08-16 with the P7 review's
  finding 5). The queue is PROCESS-LIFETIME (LT9, RE-RULED
  2026-08-15 by the owner, superseding the 2026-08-03 "durable"
  ruling): queued-but-undischarged intents surviving a client RELOAD
  is a NON-GOAL this round — in the owner's words, *"the status quo
  doesn't survive client + server reload either"* — so reload loss is
  accepted; what the queue DOES survive is an in-process replica
  replacement (the manager-shared in-memory store hands a dead
  predecessor's intents to its successor — machinery loss, not reload
  loss). Sessions are per tab: one writer per session by construction,
  no leader election, no shared persisted session, no orphan adoption;
  the recorded future shape, if reload survival is ever wanted, is
  per-tab persistence + orphan adoption. A discharged
  event whose PRECONDITIONS are gone is
  DROPPED — no consequences commit — and the client MUST be signaled
  so the UI can react.

  **The DROP predicate, named once (T3).** An event drops iff its
  handler CANNOT RUN AT ALL against current state: the target stream
  or a doc the handler must write was deleted meanwhile, or the CAS
  base the append was minted against is unrecoverable. The test is
  "no runnable handler", never "the run raced". Do NOT confuse this
  with serving-loop.md §3d's REQUEUE, which is the opposite
  situation: there the event RAN and only its consequence commit lost
  a per-doc basis CAS, so the event is still valid and is rolled back
  to unconsequenced and retried. Drop = the event is unrunnable;
  requeue = the event is fine and the commit was raced. §3d cites
  this predicate rather than restating it.

  A piece reporting as STARTED does not settle the test on its own.
  The instantiation commit that built its graph settles after the
  start returns, and a refused one retires that graph: across the one
  recovery the registration stands while the piece instantiates
  again, and past that recovery the registration goes with it. Either
  way the piece serves no handler on any of its streams while it
  still reports as started. A send arriving in that window finds no
  handler because the commit was raced, so it takes the piece-start
  deferral of §4 — the durable entry stays pending and a later wave
  re-drains it — never this drop. The deferral budget above is what
  keeps that from wedging the stream: a piece that never regains a
  graph runs the budget out and its events harden into this drop,
  which is the honest outcome once the race window is long past. The
  test reads whether the piece has a graph installed, not what its
  start reported.

  A served event's piece can also be one that an EARLIER arrival's
  handler creates. A handler that instantiates a piece hands the
  sender's speculative echo the new piece's streams before the server
  has run that handler, so the sender's next event can target a stream
  no stored document holds yet. A not-started verdict for that event
  is then reached against state that §2's arrival order has not
  produced: the run raced the earlier event, and this predicate does
  not apply. So a deferral spends the deferral budget only when no
  entry that arrived earlier in the same space is still pending. Held
  behind one, the entry keeps the budget it had and arms no backstop:
  it is re-drained by input, or by the wave that commits the earlier
  entry's consequence while it is still pending. The earliest pending
  entry always spends the budget, so an event addressing a piece that
  nothing creates still hardens into this drop once the events ahead
  of it have their consequences.

  A served event's piece can also name a pattern whose program closure
  the space does not hold yet. A piece placed in a space of its own (an
  `inSpace` child, such as a FabriChat room or a Home profile) runs a
  program that the creating runtime replicates into that space after
  the run that creates the piece (module-loading.md). The space's own
  serving runtime cannot observe that replication, only its commit
  landing. A not-loadable verdict reached while the space's store lacks
  the closure's entry document is the run racing that replication, so
  this predicate does not apply to it, and the earliest pending entry
  does not spend the budget for it either. The wait has two phases:

  - For a grace of ten seconds (`PROGRAM_CLOSURE_GRACE_MS`) the deferral
    is settlement, like a replica load in flight: it spends no deferral
    budget, writes no checkpoint, and arms no backstop.
  - Past the grace, the absence is a typed delivery failure in
    `dispatch-load` of class `program-unavailable`, under the
    failed-state budget below. A closure that never arrives therefore
    ends in the `needs-attention` notice, never in this drop.

  In both phases the commit that writes the closure's entry document
  into the space wakes the event, and in the second it is the positive
  recovery evidence that wakes the failure's one retry. In both phases
  the event holds §2's arrival-order barrier, so later same-space
  arrivals wait behind it. The grace is an explicit exception to the
  repository's no-timeout rule. Nothing else can end a wait for a
  replication this runtime cannot see; the wait ends in the
  delivery-failure handling below rather than a drop; it cancels
  nothing in flight; and it is held in memory only, so a restart or a
  lease handoff starts it afresh. A store that holds the closure's
  entry when the load fails is not this case, and that deferral spends
  the budget as any other does.

  With server execution off, a CLIENT event — one with no served
  carriage, so no durable entry for a later pass to re-drain, and no
  server delivering it — whose piece cannot be started yet waits
  instead, holding its slot at the head of the event queue as
  the piece load it follows does. A send can reach a piece before the
  commit that creates it does: another participant's runtime has
  written the link the send follows and not yet the piece itself. The
  start is asked again when something could change its answer: a
  commit touching a document the start read, or a handler registering
  for the stream, which is how a piece standing between graphs
  returns. The head holds every later event in that runtime's queue,
  whatever stream it targets, so the wait is bounded twice: at the
  serving drain's deferral threshold in re-attempts, and at the retry
  window the commit backpressure policy gives a client re-delivery,
  which ends a wait nothing re-arms. A piece the start will never
  find — a document holding a value of its own and no pattern
  pointer, a start that throws, a chain that cycles, a pattern that
  cannot be loaded — does not wait. Every client drop on this path
  reaches the scheduler error channel as an `EventDroppedError` as
  well as settling the commit callback, since a send made from inside
  a handler has no callback to settle; its `pieceStartReason` names
  why the last start did not start the piece, the verdict's own
  reason or `start-failed` for a start that threw. A runtime being disposed ends
  every such wait, settling the event as dropped. With server
  execution on, such an event is the echo of a run the server makes
  and reports on itself, so it neither waits nor reports its drop.

  **Where the notice lives, and when it retires (T7).** The
  dropped-event notice — `{ status: "dropped", reason }` naming the
  eventId — is a FIELD ON THE STREAM DOC'S OWN ENTRY for that event,
  written as that event's consequence and advancing `eventWatermark`
  past it (the same non-wedging rule as the error case above). No new
  doc, no commit-metadata replay to depend on: the client re-reads
  the stream on reconnect, so the notice survives reconnect by
  construction. It RETIRES with its entry when the stream compacts
  below `eventWatermark` (§4's compaction allowance) — the notice
  never outlives the entry it annotates, and nothing accumulates.

  The UI treatment itself is a follow-up: components that send
  authored commits already handle conflict feedback gracefully
  today, and events reuse that posture. The speculative echo stands
  while offline; reconciliation is ordinary (speculation.md §4), and
  the notice retires the dropped event's overlay entries like any
  consequence.

  **Drops and errors ride `consequenceOf` (RULED 2026-08-18 — the
  stage-C design pass, item 7; landed with W2).** A dropped event's
  notice and an erroring handler's error surface ARE that event's
  consequence: the derived commit that writes them names the event in
  its `consequenceOf` and advances `eventWatermark` past it, exactly
  as a successful handling does — so "every eventId drained this wave
  is in `consequenceOf`" (§4) holds for drops and errors too, and the
  client's step-2 retirement (speculation.md §4) fires for them through
  the same carrier (the entry's own `status` / `error` mark).
- A client append rejected by a current-ACL `AuthorizationError` carrying
  `permanentEvidence: true` and a numeric `aclRevision` settles as refused
  and leaves the append queue. The client does not automatically replay that
  denied intent after a later access grant. A verdict marked `retriable`, or
  an authorization failure without the current ACL evidence, retains the
  queued intent for transport or session recovery.
- Duplicate submission (client retry after ambiguous network outcome):
  the append is CAS-guarded by `eventId` uniqueness above the dedupe
  horizon (§4) — a duplicate of a not-yet-consequenced event is
  rejected at admission; a duplicate of an already-consequenced one
  falls to the processing watermark and is skipped
  (`skippedIdempotent`).

## 6. UI-binding writes (for contrast, and to stop scope creep)

`$value` bindings and widget edits are authored doc writes under existing
ACL + CAS (README §1). They are NOT events, do not carry eventIds, do not
touch `eventWatermark`, and need no changes in v2. To the serving loop
they are pure dirtiness inputs. Do not "unify" them with events; the
unification is D-v2-1's non-goal — they may migrate someday as a product
choice.

## 7. What the client loses, explicitly

Under the flag, the client handler path commits **only the event**: the
append, together with whatever schema documents its payload's links
reference that the stream's space does not hold
(`docs/specs/content-addressed-schemas.md`, the write-side guarantee). The
handler's writes apply to the speculation overlay, never to a storage
transaction. The client's handler-write commit path was DELETED with
Phase 3 (D-v2-1): the overlay destination diverts event-handler runs
exactly like derivation runs, and its absence is what makes admission
target+principal-only. If some test needs a client handler write to
commit, the test is asserting v1 behavior — fix the test.
