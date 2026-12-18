# v2 detail: the serving loop

Normative spec for Phase 1 of
[the plan](../../plans/server-execution-v2.md). Read
[README.md](README.md) first; this document assumes its vocabulary.
MUST/NEVER language is binding on implementers.

## Anchors

- Scheduler: `runtime/runner/src/scheduler/` (`execution.ts`,
  `dependency-graph.ts`, `events.ts`, `event-identity.ts`). The scheduler
  already runs graphs to fixpoint on a client runtime; the serving loop
  hosts THAT scheduler server-side. Do not write a new scheduler.
- Runtime construction: `runtime/runner/src/runtime.ts` (`new Runtime`),
  builtin registration `runtime/runner/src/builtins/index.ts`
  (`registerBuiltins(runtime)`).
- Store: engine-v3 sqlite per space DID (the on-disk layout is
  composed by `resolveMemoryEngineStoreRootUrl` and
  `resolveSpaceStoreUrl` in `runtime/memory/v2/storage-path.ts`),
  tables `commit`, `revision`, `head` and `branch`
  (`runtime/memory/v2/engine.ts` schema). The lease (§2) is held in the
  memory server's memory (`runtime/memory/v2/execution-lease.ts`), so
  nothing about it is stored.
- Memory server + protocol: `runtime/memory/v2.ts`, mounted in toolshed
  at `/api/storage/memory`
  (`runtime/toolshed/routes/storage/memory/memory.routes.ts`).

## 1. Components

```
toolshed process
├─ serving-worker pool (placement: which worker serves which space)
└─ serving worker (one per placed space, up to a cap)
   └─ ExecutorHost (one per worker)
      ├─ SpaceServer (one per ACTIVE space the worker serves)
      │  ├─ lease        (an entry in the memory server's map, §2)
      │  ├─ runtime      (ordinary Runtime, flag ON, server posture)
      │  ├─ subscription (accepted-commit feed for the space, from the
      │  │                activation scan's head — §3, §6)
      │  └─ outbox       (post-commit external effects, at-least-once)
      └─ activation policy (which of its spaces are active)
```

*(AMENDED 2026-10-11, and 2026-11-11 for one worker per space: under
`SERVER_EXECUTION_WORKER` an `ExecutorHost` and everything under it run in a
Web Worker of the toolshed process, and
the memory server, the HTTP routes and the commits the server fans out
stay on the main thread. A worker reads the store through SQLite
connections of its own and reaches the memory server over a port: its wave
commits cross to a sink on the main thread (plane (a)'s commits, applied
where the server sees each one land), its serving runtimes' storage
sessions cross as frames, the server's observer crosses as events, and the
three session questions the loop asks synchronously are answered from a
mirror the server's session lifecycle keeps current. Lease acquire and
release (plane (c)) cross the port as requests, since the map is the memory
server's, and so does the outbox's notice of a refused append, a derived commit
admitted against that map. The outbox's retirement of a delivered row stays the
worker's own write. The lease holder's process component is minted by the main
thread per worker start, so no two workers share a holder, and a worker that
serves a space after one that died never shares its predecessor's.
[`docs/plans/serving-loop-worker.md`](../../plans/serving-loop-worker.md)
places each crossing. A host with the loop on its main thread
(`SERVER_EXECUTION_WORKER=false`) is the one host of its process and does the
same work without the port.
Either way, the loop's crossings into other spaces go to those spaces'
owners over the deployment's route
([owner routing](#2-the-lease-single-deriver-operationally), on by
default); a host given no route keeps them on its own memory server.)*

**Workers.** The main thread's serving-worker pool
(`ServingWorkerPool`, `serving-worker-host.ts`) holds the memory server's one
execution observer and decides which worker serves which space:

- A space is PLACED on a worker when it first meets the ACTIVE criteria
  below, or is named by a pattern-lifecycle verb, while no worker serves it.
  The pool applies the admission-side criteria itself (`admissionActivates`
  in `host.ts`, the function the host applies too), so an authored write into
  a space with nothing to serve starts no worker. A placed space's commits,
  session changes, demand changes and view changes go to its worker and to no
  other, and that worker's host decides what to activate as a host on the
  main thread does.
- A space gets a worker of its own while fewer than `maxWorkers` workers are
  placed on (default 16; 4 in the toolshed, `SERVER_EXECUTION_MAX_WORKERS`
  in its bootstrap). At the cap a space joins the placed-on worker that serves the
  fewest spaces, one holding only parked runtimes first, and that worker's
  host serves several spaces as the diagram allows. `1` serves every space
  from one worker.
- The pool keeps `spareWorkers` workers started with no space placed on them
  (default none; one in the toolshed, `SERVER_EXECUTION_SPARE_WORKERS`), so
  that a placement finds a worker whose modules have loaded. Spares do not
  count toward the cap.
- Given `heapLimitMb` (2048 in the toolshed,
  `SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB`, whose literal `0` sets none), the
  pool starts each worker as a `node:worker_threads` thread whose old
  generation the limit bounds (`serving-thread.ts`), since a Deno `Worker`
  takes no limit and one that reaches the isolate's limit aborts the process.
  Reaching the limit stops what was growing the heap, and what happens next
  depends on where the thread was. While it evaluated its modules, or in a
  timer's callback, it ends and reports an error. In a message's handler,
  Deno ends the handler: the thread reports nothing, takes no further
  message, and keeps running its timers. In a promise's continuation, Deno
  ends the continuation, whose promise never settles, and the thread goes on
  serving. In the last two Deno also raises the thread's limit, which is how
  the thread knows (`watchHeapLimit()`): its heartbeat says that its heap
  reached the limit, and the pool takes it out as a failed worker. The heap's
  size is not the signal, since a handler ends with the heap just short of
  the limit, and the heap shrinks once the handler is gone. The limit does
  not bound buffers outside the heap, so the pool also takes out a worker
  whose heartbeat reports as many megabytes of those as the limit. Both
  checks run at the heartbeat, so a worker can pass the limit for up to one
  heartbeat interval before it is ended.

  A process-wide `--max-old-space-size`, which the toolshed's binary, tasks
  and `start-local-dev.sh` set to 16384 for the main thread, replaces the
  limit V8 gives each worker. The pool sees that from the `heap_size_limit` a
  worker's init reports (`heap-limit-overridden`) and holds such a worker to
  `heapLimitMb` itself. A heartbeat's heap includes garbage V8 has not
  collected yet, so at a heartbeat that reports a heap of `heapLimitMb` or
  more the pool asks the worker to collect its garbage (`host.collectedMemory`,
  one request at a time), and takes it out as one that reached its limit only
  if its heap is still that large once collected. A worker whose collected
  heap is under the limit goes on serving. One that refuses the request, or
  does not answer it while its heartbeats go on, is taken out at six
  heartbeats in a row past the limit. The toolshed exposes V8's collector at
  startup for this (`EXPOSE_GC` decides only whether
  `/api/health/collected-memory` answers); a pool without it
  (`collectBeforeEnding` unset) takes the worker out at two heartbeats in a
  row past the limit. Pattern code cannot reach the collector: V8 gives
  `gc()` only to contexts created by `vm`, not to a worker's own realm or to
  a SES compartment. This check needs the worker's heartbeats, which its timers send between tasks,
  so a worker that allocates without yielding is bounded only by the process
  flag and by the watchdog, which ends it after `watchdogLimitMs` of silence.
  Either way
  the process goes on. The worker's spaces are not placed again as a failed
  worker's are, since a program that grew one heap to the limit grows the
  next, and the limit is the worker's, so the pool learns which space grew
  by where it was:
  - A space that was alone on the worker is left unplaced, whatever session
    it has and whatever events its store holds. A commit admitted afterwards
    that would start a tenure places it again, as does a pattern-lifecycle
    verb that names it: those are what can change its program or its input.
    The commits the worker had taken or was owed place nothing. Each such
    placement waits out the failure-park backoff, counted across the workers
    the space has had ended at the limit; a committed wave does not clear
    that count. Until a placement is owed, the pool has the memory server
    record that no serving loop serves the space (`Server.setSpaceUnserved()`,
    reason `heap-limit`), and every view on it is told so in its plan
    ([protocol.md §3](protocol.md#3-subscription-and-push)): a `read` view
    registered then gets the mark in the plan its registration returns, and
    one registered before the worker failed gets it in a plan-only frame. A
    one-shot read therefore ends with what the store holds, marked as
    possibly stale, rather than waiting for a settle no loop will make. The
    mark is cleared when a commit owes the space a placement, when a placement
    places it, and when the pool closes; no demand, view or session places
    it.
  - Spaces that shared the worker are each placed again on a worker of
    their own, past `maxWorkers` if need be, and no other space joins those
    workers. The one that grows then ends a worker nothing else is on, and
    is left unplaced as above. The first kill counts as no failure of
    theirs, and their placement waits out the base backoff.

  A space stays on workers of its own until one of them closes with nothing
  left to serve, which also clears its count. Spaces whose heaps reach the
  limit only taken together are separated the same way and stay separate
  until then.

  A thread with a heap limit that runs out of memory in a served handler's
  run has that run's event failed as a watchdog kill fails one (§2, "The
  watchdog"): its run beacon shows the run it ended in, and the worker the
  space is placed on next writes the error as the event's consequence. The
  event would otherwise be the earliest pending one in its space, and run
  first on every placement. A worker the pool ends for the heap its
  heartbeat reports fails no event, since the heartbeat's timer runs only
  between runs, and whatever run the beacon shows then started after it.
- The workers' runtimes compile in compile workers the process holds, not
  each worker its own: `SERVER_EXECUTION_COMPILE_WORKERS` of them in the
  toolshed (default 1), each started at its first compile. They read and put
  compiled modules in the directory every toolshed on the host shares
  (`SERVER_EXECUTION_COMPILE_CACHE_DIR`, default `compiled-modules` under
  `CACHE_DIR`).
- A host reports what it holds (`ExecutorHost.occupancy`): `busy` while it
  serves, starts, ends or re-evaluates a tenure or holds a notice for a
  tenure to come, `parked` while it holds nothing but runtimes kept from
  idle parks (Parking below), and `vacant` while it holds nothing. The pool
  asks a worker whose host reports `vacant` to close. The host decides again
  as it handles the request, after every message sent ahead of it, so a
  trigger already on its way keeps the worker; a commit that would start a
  tenure, sent while the request is in flight, is kept for the space's next
  placement, and so is a client session that opened then. Once the host has
  closed, the worker is terminated, the space is placed nowhere, and its
  next trigger places it on a fresh worker. A client session that was live
  when its space's host closed holding nothing places nothing by itself: the
  host turned that session's tenure down, as it does for a deleted space.
- A space whose lease another holder on the memory server has is placed on
  no worker and its lifecycle verbs are refused as not served, since that
  holder serves it (§2) and a worker's acquire would be refused. The pool
  finds a lease only on a space it has placed nowhere, where its own
  workers' leases are released, so any holder there is a rival.
- The pool keeps at most `maxParkedRuntimes` workers whose hosts report
  `parked`, closing the longest-parked beyond that, and with a heap budget
  (`heapBudgetBytes`; `SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB`, default none)
  it closes such workers, the longest-parked first, while the JavaScript
  heaps the workers' heartbeats report exceed the budget together. A worker
  that serves a space is never closed for either.
- A commit that writes a space's access-list document is announced to every
  worker but the space's own, which hears of the commit itself: another
  worker's tenure may hold a session on that space as a cross-space replica
  ("A deleted space" below).
- A worker that reports an error, cannot start, or is killed by the watchdog
  (§2) is taken out of the pool alone, as is one whose host's close throws
  part way. Its leases are released once it is
  gone, and each of its spaces is placed again, if it still has a client
  session, its store holds undelivered events, the worker had taken a warm
  request for it and committed no wave in it since, or a commit that would
  start a tenure arrived meanwhile, after the
  failure-park backoff below counted per space across its workers'
  consecutive failures; a wave committed for the space clears the count, as
  does a worker of its own closing with nothing left to serve. A
  pattern-lifecycle verb for a space waiting out that backoff is refused as
  not served.

A space stays placed on its worker for as long as the worker runs. Counted:
`workers` (§7).

A space is ACTIVE when it has ≥1 live client session or undelivered
events; otherwise it MAY be parked (lease released, loop stopped, and
the runtime disposed or kept for the space's next tenure — Parking
below). A client session is any session except a serving loop's own
and one that declared that it is not demand. A serving loop's own is a
session of the delegating class (the identities of the deployment's serving
processes, memory-v2 04-protocol.md §4.3.12) that reached the memory
server from the process holding it, or declared the serving binding
(`actingAs: "space-owner"`, a serving runtime of another process). A
session of any identity declares that it is not demand with
`demand: false`: the toolshed's own webhook runtime does, since it keeps
a session on every space it touched for as long as it runs and no one
waits on it, and so does a client that only copies documents, such as
the Topics command-line tool's mirror, whose watches would otherwise
make the server start every piece whose documents it holds.
The connection and the session's declaration decide, not the key: a local
toolshed that runs under the identity its operator's client also signs
with still counts that client's sessions as client sessions, for
activation, parking and demand alike.
A session stops being a client session when its client closes it with
`session.close` (memory-v2 04-protocol.md §4.3.7), which a client does for
each session it ends on purpose, where the memory server advertises
`sessionClose`: a runtime's `dispose()`, a command-line process that exits,
a space the runtime released. A memory server that does not advertise it,
or that predates this rule, keeps such a session a client session for its
detach grace, as below. The memory server keeps
such a session resumable for its detach grace, read ceiling included, and an
open that resumes it decides again whether it is demand. A session whose
connection closes with no `session.close`, as when the network drops or a
process ends without disposing its runtime, stays a client session for that
grace, since its client may come back to it.
Activation on: session open, event append, or explicit warm request.
*(AMENDED 2026-09-09: a fourth trigger — a pattern-lifecycle verb
request, which the host queues on the space's serving loop; the loop
runs it ahead of a cycle's event drain, its seals joining that cycle's
wave, and once the wave has committed re-announces the documents the
verb staged to itself as a warm-marked notice — the same carrier as the
provisioning path's — so the next cycle loads and derives the staged
piece; the request settles at the verb's own wave commit —
[docs/features/server-pattern-lifecycle.md](../../features/server-pattern-lifecycle.md).
AMENDED 2026-09-11: a verb's transaction stamped `directCommit` commits
to the store on its own instead of sealing, ahead of the wave; the source
update's setup transaction is one, per §3e.)*

A park can leave a space that still meets the ACTIVE criteria: a serving
loop that throws and an initialization that fails each park the space
whatever its demand. So when any park completes, the host re-evaluates the
criteria — live client sessions, undelivered events, and outstanding warm
requests (below) — and re-activates a space that meets them without waiting
for another trigger. The exception is a park caused by another holder's lease
refusing an acquire (§2): that holder serves the space, and an activation here
would be refused again. Every park other than an idle one or one on a
rival's lease extends the space's failure-park backoff, which delays its
next activation by base·2^(n−1) for the nth consecutive such park, up
to a cap. An idle park or a committed wave clears the backoff. An
activation that fails before anything parks, such as one whose store
fails to open, counts as a failure park: it extends the backoff, and the
host re-evaluates the criteria once that activation has finished. When
the store cannot be read to look for undelivered events, the host
activates the space anyway: the activation opens the store itself, and
if that fails too, it counts as a failure park like any other. A
space whose serving fails every time is therefore rebuilt at a widening
interval rather than in a tight loop. Impl: `host.ts`'s park handler,
the failure arm of `#activateInner`, and `#reactivateAfterPark`; pinned
in `runtime/runner/test/executor-serving-loop.test.ts`,
`runtime/runner/test/executor-events-down.test.ts`, and
`runtime/runner/test/executor/activation-lease.test.ts`.

What activation LOADS (RULED 2026-08-02): there is NO piece-start
policy in v2. The space is ONE lazy reactive graph, and activation
loads graph structure sufficient to resolve the demanded values and
the queued events — never "instantiate the pieces" as a step of its
own. Demand is value-granular client pull: a subscription to a value
recomputes that value and its upstream FOR THE SUBSCRIBER'S INSTANCES,
nothing else — a principal's subscription at a broad address is demand
for that principal's instance of every node that narrows beneath it
(scopes.md §2, RULED 2026-08-16; fan-out stage B), at space and user
depth, and at session depth only for a session that tracks a document
at its own scope or one the node writes (scopes.md §2, RULED
2026-11-30), so the demand
registry keeps the demanding (user, session) pair on every INSTANCE a
client session TRACKS — memory v2's schema-narrowed closure of that
session's watches (the roots, every doc the selectors' schemas reach —
absent targets included — and the schema document a delivered document's
`cfc` label names; the `pattern`, `argument`, `result`, and `internal`
metadata of a document is data on it and puts nothing in the closure,
05-queries.md "Metadata / Provenance Resolution"), instance-keyed,
accumulated across its overlapping watches, space-scoped instances
included. Demand is that union over the space's client sessions; there
is no demand walk.
*(AMENDED 2026-09-09 (descriptive; the RULED semantics — the tracked
set — unchanged): a piece's own computeds are in a session's closure
exactly where a watch's schema crosses to them — a result read under the
pattern's result schema reaches the computed behind each result
property — so a client that wants a derived value names it by reading
under a schema that reaches it, and a schema-less root watch demands the
root document alone, which includes none of the piece's per-session
instances (scopes.md §2, RULED 2026-11-30). The one-push-late
structural-growth path is what
carries a piece's computeds into demand once the result document holds
the link a schema crosses (protocol.md §4's later demand).)*
The serving loop runs the STALE writers of demanded instances — a
writer whose instance for a demanding pair never ran at its ratchet,
or was dirtied since (§3b's per-instance clean bit; the basis index is
the same predicate at activation) — and those runs' own logged reads
make their inputs live and current in turn (§3b, one-run-late); a
demanded instance's writers hold demand (a demand root, §8's liveness
bracket) while any session tracks the instance and release it when
none does — a session's tracked set shrinks only on a full
re-evaluation or close (coarse, RULED 2026-08-18; fine-grained is
future). A derivation that becomes reachable through a wave's own
write becomes demand when the tracker's push-time re-traversal reaches
it and lands in a later derived commit (protocol.md §4's later
demand); a value-only change re-derives the demanded instances through
the trigger index alone. Nothing about structure versus value is
decided anywhere. *(RULED 2026-08-18 — the (d′) demand model; the
owner accepted the stage-C design's ruling set, item 1 as recommended:
the demand-WALK sentence this paragraph replaces — "the demand WALK
(the live reader per demanded root that pulls the value's subtree)
runs once per demanding pair, each run following THAT demander's
redirects" — described the fan-out stage-B mechanism and was amendable,
not a rule. The text is the design's §2.10, verbatim
([`stage-c-design.md`](../../plans/server-execution-v2/stage-c-design.md)).
IMPLEMENTED by the design build's W1 (2026-08-19): the per-demander
demand walk is deleted; the serving loop marks the writers of demanded
instances as standing demand roots (§8's liveness bracket) and runs the
stale ones. verification-coverage.md OW39 — the row that tracked "spec
ahead of code" — is CLOSED by W1's landing.)*
Events run
their handlers eagerly — after preflight makes any dirty state
inputs current (D-v2-2). Undemanded derivations stay
dirty-unmaterialized indefinitely — `idle()` already excludes them
(§3b's pull-based laziness). Per-piece start/stop, root-piece
bootstrap, and auto-start-on-event are client-era framings with no
server analog (runtime-mapping.md N22/N31).

Activation mechanics: the memory server notifies the ExecutorHost on
any AUTHORED admission into a space with no lease holder — an
admission-side hook, not a poll (prior art: the no-handler auto-load
path in `queueSchedulerEvent`, `scheduler/events.ts`). Host boot
discovery is a per-space check: stream head past `eventWatermark`
means undelivered events, so activate. A park racing an incoming
commit self-heals: the hook re-fires on the next admission.

The EXPLICIT WARM REQUEST *(RULED 2026-08-21 — the owner adopted the
recommendation set for the home-profile setup-after-park residual;
implemented the same day)*: the SERVING-SIDE PROVISIONING PATH issues
it — the wave commit step reports every durably committed foreign
provisioning batch (§2b's sanctioned authored crossing: a served
`.inSpace()` create's scaffolding, the delegated program-
materialization writeback) to the co-hosted memory server as a
warm-marked admission notice carrying the staged doc instances. The
host activates a parked target on it even with NO live session and NO
events (the carries-events arm's sibling), and the target's tenure
takes the staged instances as identity-less WARM DEMAND — the
anonymous-session shape, a demand key with no demanding pair, unioned
into the demand pass for that tenure — so the staged piece
structure-loads and derives. This is one of two deliberate extensions of
the demand union beyond a space's own client sessions (the other is the
demand another space's loop carries for a client session of its own,
§3b): the issuer is the
provisioning run that KNOWS it staged setup needing derivation — a
scoped signal, never a blanket write-trigger — so T11.Q7 stays as
designed (the admission hook alone still notifies without activating;
a provisioning write ALONE still parks). Lifecycle: idempotent
against an active target (the union is a no-op under standing client
demand); a request stays outstanding until a tenure that received it
parks idle, which is the tenure's own verdict that nothing is left to
serve. A request racing a park is carried into the successor
activation. Any other end of a tenure that received one — a refused or
failed activation, a loop failure — hands the request
back to the host. Where the re-evaluation after a park (above) follows,
it counts the request, and the successor captures it again. A park on
a rival's lease has no re-evaluation, so there the request waits for
this process's next activation of the space. The captured warm demand
is TENURE-scoped, and the request itself is a one-shot in-process
signal, not a durable row — loss across a process crash in the
staged-but-underived window is the OW46 silent-park observability
family. Impl: `host.ts`'s `#endTenure`; pinned in
`runtime/runner/test/executor-warm-request.test.ts`. One deliberate
side effect, stated: the warm notice rides `noteExecutorCommit`, whose
dirtiness marking means a foreign provisioning batch's staged writes
now also PUSH to any client session subscribed to those docs in the
target space — previously those engine-direct commits produced no
notice at all, so a subscribed client saw them only on its next own
sync. Beneficial (staleness removed), never load-bearing: no client in
the ruled flows subscribes to setup docs before activation.

**A root the store can serve.** *(AMENDED 2026-11-19, and 2026-12-06 for
a root narrower than the space; behind
`SpaceServerPolicy.currencyIndex`, which a toolshed sets to `skip` unless
SERVER_EXECUTION_CURRENCY_INDEX says otherwise.)* The policy keeps the
currency index (§3b) in one of three modes: `record`, `skip`, and
`start-upstream`, which does what `skip` does and what "A root stale
upstream" below adds. Where the mode is `skip` or `start-upstream`, the
demand pass asks the memory server, for each root awaiting its first structure load whose piece is not
running, whether the store can serve it as it stands. A root that is no
result document is judged as the piece its `result` back-links lead to,
which is the piece a load of it would start, and a `computed:` root that
one recorded piece writes is judged as that piece with no back-link read.
A space-scoped root that is no `computed:` document, and whose stored
document is absent or carries neither a `result` field nor a pattern
pointer (tested as the load tests it, `asPatternIdentityRef()`), starts no
piece when loaded, whatever writes it, and is **plain**. Under `skip` and
`start-upstream` a plain root is parked as its load would park it, terminal
and watching the document (a commit to it re-arms it, §3), without the
load, unless a commit to the document was admitted while the judgment ran.
Its document is still synced into the serving replica, as the load's first
step syncs it, and a root whose sync fails is loaded in the same pass.
Whether a plain root's stored value is current is not judged, since a load
would not change it: a document a recorded piece maintains is current once
that piece runs, and one written by something the index cannot account
for, a client or a lift's write through `Writable.for(...).set()`, is read
as the store holds it until its writer runs for another reason. That
staleness is accepted in preference to starting a writer for each such
document. A root demanded at a narrower scope is never plain.

A root demanded at an instance narrower than the space, a user's or a
session's, that is no `computed:` document is judged as the one piece the
index records as writing it or as owning it as a cell owed a default (the
rows of `currency_write` for its id), with no document read. A structure
load of such a root reads the serving identity's own instance of it and
then the space's (`#attemptStructureLoad()` in
`runtime/runner/src/executor/space-server.ts`), and neither is the instance
demanded, so no back-link the load would follow says which piece keeps the
demanded instance. The record does. Where the records of no piece or of
several name the id, the root is judged as no piece, counted as `no-record`
and loaded, as a result document that is itself narrower than the space is.
The root's instance for each viewer who demands it is among the demand
rows, so the piece passes on the terms below and no others: a written
instance needs a vouch row in that viewer's own slice, which only a run
made for that viewer leaves, and an owned one needs a live document at that
viewer's key unless its default is a scalar. A user who has not visited, and
a session that is new, hold no vouch row, so a root that names a written
instance of theirs is refused as `unvouched-instance` and loaded. A row a
run under the serving identity left, as a run with no demander leaves at
`user:<serving identity>`, is in that identity's slice and vouches for no
viewer's instance. The judgment reads rows of the index and whether an owned
instance is live, and reads no document's value under any identity. A root
that passes is left unloaded under `skip` and `start-upstream`, as any other
is, so the serving identity's instance and the space's are not read for it
either; under `record` it is counted and loaded. A loop names the roots
demanded narrower than the space to the memory server
(`judgeCurrencyRoots()`, `scoped`). One finding is returned for an id, so
the loop leaves such a root out of the request, and loads it, while a root
of the same id is judged at the space's scope.

The store can serve a root
when the piece's `space` slice is clean and of the current epoch, and every
demand row of every session whose id the piece writes or owns, or a recorded
piece beneath it does, is vouched for: each slice of the owner the row's
instance is resolved under, the one at its scope key and each broader one,
is clean and of the epoch, with a vouch row in the slice at that key for a
written id, and a live document for an owned cell whose default is not a
scalar. A reader of an owned cell's absent instance reads its schema
default, which is what the arrival seed writes there, and a write to a
scalar replaces it whole, so an absent instance of a cell with a scalar
default needs no seed to be current. An object or array default is not
taken so, since a first write into part of an absent instance creates it
without the rest of the default. A written instance that a
run at another key wrote, as the redirect a viewer's run leaves at the
space's key is, is answered for by the slice of that run. For each session
that demands the instance, each row a slice of the session's own chain holds
for it is to stand at the instance's head, and each such slice is to be clean
and of the epoch, with the slices above it. An instance only another viewer's
slice holds a row for, or that another run wrote since, is not vouched for.
The rows are those of the
sessions demanding then, and a slice none of them is resolved under is not
read: a marked slice of a viewer who is not present refuses nothing, and a
present viewer whose own slice is marked has the root loaded, for every
session. Such a root is neither
loaded nor started, and neither the arrival seed nor the arrival re-arm runs
for it. It stays among the roots awaiting a first load and is judged again
when demand changes, when it is found running, and when a commit marks its
piece or one beneath it. That last case re-arms the root at the marking
seq, as a commit re-arms a parked root, so W stays below that input until
the piece has started and derived. A root that rests on a piece recording
a source origin, its own or one beneath it, is left unstarted on the same
terms, and the loop follows that origin where the tenure has not (§3e): a
piece that adopted new source has the root loaded at the next pass. A warm
request's root and a root with no
record are loaded as before. A `computed:` root narrower than the space is
judged as a space-scoped one is: its instance is one of the demand rows the
piece that writes it has to vouch for. In the
`record` mode the same judgment is made and counted, and every root is
loaded. A root the judgment does not pass is loaded in every mode but one
case: `start-upstream` holds a root that is stale only upstream, as the
next paragraphs say. The epoch is the one the loop's policy names
(`SpaceServerPolicy.currencyEpoch`), and one fixed value shared by every
build where it names none, so a record is trusted by a later build until an
input marks it or the policy names another epoch. Impl: `StoreCurrency` in `runtime/runner/src/executor/store-currency.ts`,
`judgeCurrencyRoots()` and `selectCurrencySoleOwner()` in
`runtime/memory/v2/currency-index.ts`, `Server.judgeCurrencyRoots()` in
`runtime/memory/v2/server.ts`; pinned in
`runtime/runner/test/executor/space-server-currency.test.ts`,
`runtime/runner/test/executor/space-server-currency-wish.test.ts` and
`runtime/memory/test/v2-server-currency.test.ts`.

**A piece a handler starts.** A handler's result pattern runs on the serving
runtime so that its setup stages into the wave, and each pattern it starts
registers its nodes there. Nothing demands those nodes, so once the handler's
transaction commits and the scheduler is idle after it, the result is released
(`#releaseServedHandlerResult` in `runner.ts`), and what remains is what the
store holds, with the basis rows of any of its actions that ran. The wait for
idle is what puts the piece's derived values in the store for the derivations
that read them: the commit sets off every derivation that reads what a new
piece derives, as a board's index reads what each of its topics derives, and
each of those runs before the scheduler is idle, so it reads the value from a
piece that still runs. A piece released at the commit itself would have written
none of those values, and a derivation reading one through a link starts
nothing. A demand for one of its values, or an event to one
of its streams, starts the piece as either starts a piece on a fresh runtime.
A session demands one of its values when it is sent a document the piece's
setup wrote, other than its argument, which holds inputs current without it,
and other than a `computed:` document that holds a value, which the store
serves as it stands. A `computed:` document the piece has not written holds
none, so a read that reaches one through a link starts the piece until it has
derived it, and releases it again ("A computed document a demand names"
below). A read that stops at a link to the piece is sent only its result
document, and starts nothing (`carriesPieceMeta` in
`runtime/memory/v2/server-sync.ts`). A piece whose document a client session
tracks at the release keeps running,
because that session's demand has already made its attempt to load it. The result
pattern's index entry goes with the release, and so do the watches of the
documents only the stopped pieces read: the release asks for the pass a stop
asks for (`docs/features/document-release.md`).

**A root stale upstream.** *(Behind `SpaceServerPolicy.currencyIndex`, and
acted on in its `start-upstream` and `record` modes.)* A
root whose piece is stale only through what is upstream of it is not made
current by starting that piece: the piece would derive from what the store
holds. The judgment tells such a root apart. A slice marked `1` is stale only
upstream when each read that keeps it stale is of an instance another recorded
piece is to bring up to date: one a piece that is behind on its own rows
decides, through any number of slices marked `1` between, or one a recorded
piece writes and none vouches for, as a viewer's own instance is before that
piece has run for the viewer. A piece whose record was stored not vouched for
is neither: it has run, and a further run is recorded the same way, so a
slice that read its output is stale for a reason no start clears
(`currency_slice.unvouched`). A root that passes but for such slices is held,
whether they are slices of its own piece or of a piece beneath it that a
demanded instance is resolved under, and the judgment names the pieces whose
slices hold it. That judgment is the same in every mode. Under `skip` the
loop acts on none of it: the root is loaded and its piece started, as a root
the judgment refuses is, so the piece derives from what the store holds of
the pieces upstream, as it does where no index is kept. The loop counts the
root under the reason `stale-upstream` (§7), demands no instance for it,
holds W for nothing, and leaves a piece that runs and is stale upstream as it
is; the record of the started piece is stored marked, so the store serves no
root that rests on it. A `skip` loop carries no demand at all (§3b), so a run
withdrawn for a scoped instance its writer has not produced for the run's
viewer (§3d) demands nothing either: as where no index is kept, the writer
produces the instance only for a demand of its own, and until it does the
run stays withdrawn and the viewer reads what the store holds of the run's
output. The rest of this paragraph is what a `start-upstream`
loop does, and a `record` loop for a piece that runs. Under `start-upstream`
the root is neither loaded nor started, and stays
among the roots awaiting a first load; under `record` it is loaded, and each
of those pieces is then one that runs and is stale upstream. The loop demands the instances those reads
name, in its own space, for the pairs the reads were made for, as demand it
carries into itself (§3b): each stands as a root, with a row for the piece
that writes it, so the demand pass loads and starts that piece as it does any
demanded one, and its runs are supplied the reader's demanders. A piece that
runs here and reads the output of one that does not is found stale the same
way: the loop brings the index's marks up to the store's head on each cycle
that drained input while one does, and asks about each such piece a commit or
a stored record marked. One that each stored record leaves stale, with
nothing upstream to start, is asked about once, until a slice of it is newly
marked. A change from outside the loop, or a record that expires, wakes
the loop for a piece that is stale upstream already, and reaches one that is
not at the space's next input. A run withdrawn for a scoped
instance its writer has not produced for the run's viewer (§3d) demands that
instance the same way.
While a root is held, or a running piece is stale, upstream, W does not
advance: what a session reads of it is not derived through the inputs above W
until the pieces upstream have run, their records are stored, and the judgment
that follows finds the root servable or finds its own piece behind and loads
it. The loop gives up on what is upstream of a root or a running piece when
none of the pieces named for it can change that: one whose load ended without
a start, one that ran and was recorded with the reader stale still, and one
that ran in a cycle that ended where no record could be taken. Once the loop
has given up on what is upstream of each piece whose slices hold a root, that
root is loaded, as a refused one is. A hold ends at a judgment, which follows
a change in demand, a stored record or a mark, so the loop checks before it
rests: with something stale upstream and no judgment, load, commit, run or
record under way, the first such rest has the next cycle judge again, and the
second in a row gives up on everything stale upstream
(`#releaseStalledUpstream()`). Impl: `judgeCurrencyRoots()` and
`upstreamReadsOf()` in `runtime/memory/v2/currency-index.ts`,
`StoreCurrency.judge()` in `runtime/runner/src/executor/store-currency.ts`,
`#releaseStuckUpstream()` in `runtime/runner/src/executor/space-server.ts`;
pinned in
`runtime/runner/test/executor/space-server-currency-upstream.test.ts`.

**A computed document a demand names.** *(RULED 2026-11-21; AMENDED
2026-11-25.)* A `computed:`
document holds what a derivation wrote, with a `result` back-link to the piece
that derives it and no pattern pointer of its own. A demand that names one as
a root, as a session's watch of it or a row carried from another space (§3b)
does, is a demand for a value of that piece: its structure load follows the
back-link and starts the piece, as a load of an argument does, and the demand's
pair counts among the piece's demanders. Where the root is an instance
narrower than the space, the back-link is read from the instance as a pair
that demands it: the serving identity's own instance is not the one
demanded, and the space may hold none. An instance that does not exist yet
has no back-link to read, so a demand carried from another space brings the
piece with it (§3b). A `computed:` document a session was
only sent, because a document it names links to it, is no root while it holds
a value or a node of the serving runtime writes it. One that holds a value is
the store's to serve as it stands, whether or not its piece runs. One a node
writes belongs to a running piece, and the session's demand of it has that node
derive it: a session watching a piece is sent every document the piece derives,
and the piece starts from the root that reached them. One that holds no value
and that no node writes is a root. Its piece is stopped and has not written
it, as a piece a handler started is once the loop releases it before it runs
("A piece a handler starts" above), and only a run of the piece can answer the
read. The memory server marks the session's row for such a document
`valueless` (`trackedAndPieceKeysFromEntries()` in
`runtime/memory/v2/server-sync.ts`), and the demand pass structure-loads the
row's key as it does a root a demand names, so where the loop keeps a currency
index the root is judged first ("A root the store can serve" above). The load
starts each piece it starts as a read's start (`RunnerStartOptions.forRead`),
and releases it again (`Runner.releaseReadStart()`) once it has settled
(`Runtime.settledFor()`): its derivations have run, and so has the async work
its builtins began, a fetch's answer and what it derives included, which the
runtime's idle does not wait for. The store then holds what the read reached.
The pieces one pass started for reads are released together, once all of them
have settled, so the document release they ask for is one pass. A piece something else has asked for since,
another root's load, an event, a run, or an enclosing pattern, keeps running,
and so does the piece of a key that a demand other than a read has made a root
since. The row loses the mark
once the piece writes the document, and its key stops being a root. A
derivation that produced `undefined` leaves its document holding no value, as
one that never ran does, so a read that reaches such a document of a stopped
piece starts the piece again, briefly, each time the document's key is newly
demanded. A list read whose items are
links to pieces, with a schema that reaches only what each piece stores or
derived before it stopped, starts none of them. A `computed:` root that holds
no back-link parks as any root that is no piece's does. Impl: `isComputedId()`,
`#rowRootReason()` and `#releaseReadStarts()` in the demand pass in
`runtime/runner/src/executor/space-server.ts`, and `Runner.releaseReadStart()`;
pinned in `runtime/runner/test/executor/space-server-computed-root.test.ts`,
`runtime/piece/test/served-handler-child.test.ts` and
`runtime/runner/test/runner-event-starts.test.ts`.

**A nested piece a demand reaches.** A demand that reaches a nested instance's
values starts the instances that enclose it first, whether or not it reaches
any of theirs (runtime-mapping.md, N22): the documents of an enclosing
instance's that a demand reaches may all be ones the demand pass starts nothing
from, such as its argument and a `computed:` document it was sent that holds
a link to the nested instance. The walk does not reach past a piece a handler made to the
piece whose handler made it.

**A nested piece started before the piece that encloses it.** A nested piece
whose root a load starts alone, because the walk finds no piece that encloses
it, runs with its own root as its only demand root. When a piece that
encloses it starts later in the same tenure, that start finds the nested
piece running and leaves its registration as it is, and the nested piece's
demand roots gain the enclosing piece's: a piece's computations and handlers
read their demand roots as the chain stands, not as it stood when they were
instantiated. The same holds for every piece beneath the nested one. From
then on the nested piece's computations run for the demanders of the
enclosing roots, a demand arriving at one of those roots re-arms them, a
served event for one of its handlers counts its actor as a demander of them,
and the piece's currency record names the enclosing pieces. The scheduler
re-arms the nested piece's computations when the chain grows, as it does for
an arriving demand (scopes.md, the arrival re-arm), where one of the roots
gained has a demander; where none has, the computations stay as they are, and
the demand that arrives later re-arms them. A chain only grows within
a tenure, so a piece stays beneath an enclosing piece that has since stopped.

The chain is extended when the enclosing piece's instantiation reaches the
nested piece, ahead of that instantiation's commit, as the chain of a piece
the instantiation starts is recorded. An instantiation that is refused or
withdrawn therefore leaves the nested piece beneath that enclosing piece for
the tenure. Two things follow, and neither serves a stale value. The nested
piece's computations run for the demanders of that root, each writing the
demander's own instance of what the nested piece derives. And the nested
piece's currency record names that piece as enclosing it, in an index that
keeps every enclosing piece a record has named
(`docs/plans/stored-output-currency.md`, "What is recorded"): where the
instantiation that lands in its place does not reach the nested piece, the
link is one more than the structure holds, and costs a start of the piece it
names where the nested piece is stale and demanded.
Impl: `Runner.#demandRootChainFor()` in `runtime/runner/src/runner.ts` and
`Scheduler.noteDemandRootsExtended()` in
`runtime/runner/src/scheduler/facade.ts`; pinned in
`runtime/runner/test/demand-root-chain.test.ts` and
`runtime/runner/test/executor/space-server-currency.test.ts`.

**Parking.** A park releases the lease and stops the loop. A park for a
failed loop, a failed initialization or a closing host disposes the runtime. An IDLE park (§3's "on idle") that abandoned no
open wave and left no effect unretired in its outbox (§4: an effect
dispatched or held when the park closes the outbox is recovered by a
fresh runtime's memo re-miss, and its completion carries identity only
that outbox holds) offers it to the host instead, which keeps it for the
space's next tenure — for `SpaceServerPolicy.parkedRuntimeRetentionMs` (default
10 minutes; `SERVER_EXECUTION_PARKED_RUNTIME_RETENTION_MS` in the
toolshed bootstrap, where the literal `0` disposes at every park), and
at most `maxParkedRuntimes` (default 8) across the host, the
longest-kept disposed first. Where each space has a worker of its own, a
kept runtime is what keeps that worker running once its space has parked,
and the pool bounds such workers by the same number (Workers above). A tenure that takes a kept runtime serves
with it as it stands: no compile, no module evaluation, no piece
restart and no pre-sync, where a fresh runtime pays all four for every
demanded piece. It takes one only when the runtime holds exactly the
idle state the parked tenure left over exactly the store that tenure
last saw:

- The parked tenure leaves every demanded entity it entered, warm
  demand included, so what the runtime serves next is the successor's
  demand alone.
- A kept runtime NEVER commits. Its seal destination refuses every
  transaction it closes, and the parked tenure's own destination refuses
  a transaction the tenure opened and closed after the park (§2's
  stop-committing MUST, carried past the park). A refusal TAINTS the
  runtime: something in it moved while nothing could land. One that
  lands while the park is still under way keeps the runtime from being
  offered at all.
- A storage subscription taints it on any change its replica takes in —
  a delivered frame, a load, a retraction, a reset — for its home space
  or any other.
- The successor, holding the lease, takes it only while the space's
  store head is the head recorded at the park. A commit that reached the
  store by any route fails this, including one this process's memory
  server never admitted and so never delivered (a second process on the
  same store), and the successor builds fresh.

A tainted runtime is disposed at once, and one turned down at activation
then, each under the same deadline as a park's own dispose
(`parkDisposeTimeoutMs`), past which the dispose is abandoned. Kept
state is process memory only; recovery (§6) is unchanged, and a fresh
runtime is what every other activation builds. The cost is
the memory the kept runtimes hold, which is what their tenures held
while active: measured on 30 small pieces, about 3 MB of post-GC heap
per kept runtime (1.2 MB on 10), so the defaults bound the extra at
eight such runtimes for ten minutes each. A worker kept for its runtime
also holds its isolate's own module graph. A visit after the window
closes pays the fresh build. Counted: `parkedRuntimes` (§7).

Wiring, by plane. Every byte between these components travels on
exactly ONE of two planes; the split is what keeps bookkeeping off
the commit stream (README §3.3):

```
loopback-runtime plane               direct-engine plane
(storage protocol — carries every    (raw engine-table access —
commit the host produces)            carries no commit, ever)

SpaceServer runtime ◄──────────┐     ExecutorHost
  │ (a)                    (d) │       │ (c)
  ▼                            │       ▼
IStorageManager                │     the memory server's lease map,
  │ (a)                        │     engine-v3 store (outbox rows)
  ▼                            │
memory server ─────────────────┘
  │ (b)
  ▼
ExecutorHost ── activate ──► SpaceServer

SpaceServer outbox ──(e)──► network; results re-enter via (a)
```

- **(a) runtime → IStorageManager → memory server**: the ONLY
  commit path — each wave's one derived commit (final values,
  watermark doc — §3) and the outbox's AUTHORED commits
  (cross-space event appends, `.inSpace` provisioning —
  protocol.md §2b) all enter the store here. Basis-index rows (§3b)
  travel on this plane too, but as part of the store TRANSACTION —
  never as part of the commit REPRESENTATION: they are engine table
  rows, they are not pushed to any subscriber (protocol.md §3), and
  admission never reads them (protocol.md §7). "On the storage
  protocol" must not be read as "on the wire".
  READS take this plane too by default: the serving runtime's home
  session watches its roots under their selectors, and the memory
  server's schema walk delivers the closure. Under the store
  read-through posture (`SpaceServerPolicy.storeReadThrough`;
  `SERVER_EXECUTION_STORE_READ_THROUGH=true` in the toolshed bootstrap,
  default OFF) the home space's reads leave the session instead: a
  document the replica does not hold is read synchronously from the
  engine on first access and a `sync()` of that document resolves from
  the engine with no watch registered, while a `sync()` of a held
  document is answered from the replica, and the feed's admitted
  commits (plane (d)) re-read the documents the replica holds — so the
  runtime walks the schema once, over what it actually reads, and the
  memory server never walks it for the serving session at all. Of the
  loop's own commits the feed re-reads only the stream sidecars:
  admission stamps each appended entry's seq and `firedAt` and advances
  the stream's `eventWatermark` in the sidecar the store keeps, and the
  event drain queues an entry only once the replica's view holds it at
  that seq. Admission also stamps `issuedIn` into the effects doc's
  intents and drops an intent whose nonce the store already holds, but
  the loop reads neither from the replica: retirement scans the store,
  and an intent is a tail append the store resolves. Every other write
  of the loop's own the replica already holds as sealed. The
  read-through preserves the frame validator's delivery guarantee: it
  reads the `cid:` schema documents referenced by an accessed document's
  link positions or schema metadata, and follows the schema documents'
  own references to a fixpoint, just as a session's frame carries them.
  This applies to content-addressed documents as well. Reads
  run at the engine's head, as delivered frames do; writes and
  foreign-space reads stay on the session. Two rules a session frame
  follows hold here in the read-through's own form. Protocol.md §3's
  lease-holder delivery rule — another principal's instance reaches
  only the holder of the space's lease — is applied per read: a read of such
  an instance is withheld once the tenure has ended, from a runtime that
  outlived its tenure. Space-scoped
  documents and the service's own instances are delivered to any
  session, so they are read without consulting the tenure. And an address
  the store holds nothing at leaves no record, as a pull that delivered
  nothing leaves none: a transaction's read of it stays an unexamined
  absence for commit to reconcile, and the store is asked again only
  when the feed reports a write to it, or when a piece's start finds the
  argument document reported absent while the result that links to it is
  present. Counted: `storeReads`, `storeRefreshes` (§7).
- **(b) memory server → ExecutorHost**, in-process: the
  admission-hook activation feed — an authored admission into a
  space with no lease holder NOTIFIES the host, and activation then
  follows this section's ACTIVE criteria (≥1 live session or
  undelivered events; never a poll). The distinction matters for
  provisioning: an `.inSpace` write is an authored admission into
  a lease-less space, but alone it meets neither criterion, so the
  minted space stays parked until its first session or event —
  reconciling protocol.md §2b's "activates later" with this hook
  (trace finding T11.Q7).
- **(c) ExecutorHost → memory server's lease map and engine tables**: lease
  acquire and release on the map (§2), and — since Phase 1 stage G — the
  outbox's delivery-acked row retirement by direct table update (§5's
  deleted-on-delivery-ack; the rows were WRITTEN inside the wave's own
  plane-(a) transaction, so only the delete rides here) — the plane's ONLY
  traffic, none of it ever a commit (§2).
- **(d) memory server → runtime**: the space subscription delivers
  accepted commits from the activation scan's head (§3, §6); the
  loop's own derived commits return here too and are skipped by
  class + holder (self-echo, §3).
- **(e) outbox → network**: post-commit external effects,
  at-least-once under memo-key dedupe (§4–§5); completions re-enter
  as derived commits on (a), dirtiness injected in-process (§4).

## 2. The lease (single-deriver, operationally)

The invariant "derived state has exactly one deriving committer" holds by
construction against *clients* (no code path). Against *other serving loops*
it holds through two things: each space's owner, and the lease.

- **Precondition: one owner.** A deployment's route assigns each space to one
  process, its owner: the process a socket to `MEMORY_URL` with `?space=<did>`
  reaches. A toolshed never computes the owner; it dials the route, and in a
  single-process deployment the route names the process itself. Under owner
  routing (`SERVER_EXECUTION_OWNER_ROUTING`, on by default) a serving loop
  reaches every space other than its home through that space's owner: event
  appends (§5), foreign wave batches and access-list changes (protocol.md §2b),
  the genesis of a space it creates, and reads (§3b). Production clients always
  name the space, and a loop never activates a space it reached through the
  route, so everything that activates a space reaches its owner, a space is
  served only by its owner, and two processes never contend for one space. The
  route never moves a space between running processes: a change to
  the set of processes behind it drains and restarts them all. A space its
  owner's site table places on their own toolshed is reached there instead of
  through the route, for reads alone
  ([below](#a-space-hosted-by-the-owners-own-toolshed)). With the lease
  in memory, nothing stored stops an old owner from serving a space a new owner
  starts to serve, so this is what the invariant rests on across processes.
- Each memory server keeps a map from space to holder in memory, and no more
  than that. Nothing about the lease is stored or rides the commit stream, and
  an acquire or a release is never a commit. Impl:
  `runtime/memory/v2/execution-lease.ts`.
- **`holder` is a PER-START identity (DR1, RULED 2026-08-03):**
  the SpaceServer's service identity plus a process-instance
  component minted at process start, or at each serving worker's start
  when the loop runs in workers. A worker's realm adopts its component before
  it acquires a lease, and the worker's loopback connections name the
  component to the memory server, which is how the server tells a space's
  serving session from another worker's session of the same principal
  (protocol.md §2's read row). A space placed again after its worker failed
  is served under a fresh component, after
  waiting for its predecessor's teardown and lease release unless the watchdog
  below killed that predecessor. Within one worker's
  life it is stable across every reacquire (it stays a nameable,
  attestable identity, so protocol.md §1's "the envelope principal
  IS the lease holder" reads literally). The component keys commit replay, and
  the equality check below fences the in-flight commits of a replaced worker.
  The one residue — a same-process reacquire after a park, with work still in
  flight that sealed under the tenure the park ended — is covered by the
  stop-committing-immediately MUST below, enforced IN-PROCESS by the tenure
  counter (an in-memory generation counter suffices; co-hosting makes the
  abort-before-reacquire sequencing local and cheap). This is also why the
  FORBIDDEN list bans per-commit fencing tokens: v1's `lease_generation` is not
  needed — not because fencing is unwanted, but because the holder's component
  already fences across workers and the in-process residue is a local
  obligation, not wire machinery.
- **Acquire and release** are calls on the memory server's thread. A loop in a
  worker makes them across the port as requests, so `SpaceServer.activate()`
  awaits its acquire. An acquire takes a free space and keeps the holder's own;
  another holder's lease refuses it. A second `ExecutorHost` on the same memory
  server that tries a space another holds is a rival refused this way, and the
  host leaves a space parked on a rival's lease to the rival rather than
  retrying. The workers of one pool are several hosts on one memory server
  and never rivals: the pool routes a space's triggers to the one worker it
  is placed on.
- **Holding has no expiry and no renewal.** A tenure ends at a park, and only
  there. Nothing reads a clock to keep one or end one, so a settle, a compile or
  a stall of any length costs the lease nothing. The worker's watchdog below is
  the one exception, and it replaces the worker rather than ending a tenure in
  it.
- **Restart.** A process starts with an empty map. Nothing an earlier process
  held is consulted or waited for, so a restarted owner serves its spaces at
  once.
- The lease covers initialization, which remains distinct from an active
  serving loop: runtime creation, foreign basis reads, and delegated append
  recovery run under it. A failed initialization disposes its runtime and then
  releases its lease. Observer cleanup failures cannot skip the factory
  disposer; observer cleanup and disposer failures cannot skip lease release.
  Host shutdown waits for this lifecycle before returning. §1's re-evaluation
  after a park follows once that activation has finished: matching demand starts
  a fresh tenure after the failure-park backoff. Warm notices arriving during
  initialization or its cleanup remain obligations of the successor. Initial
  acquisition refusal on a rival's lease does not schedule another attempt, and
  host shutdown cancels a pending backoff. A lifecycle-verb request whose
  activation fails receives the not-served error; the request alone is not a
  persistent reactivation criterion. These boundaries are covered by
  `test/executor/activation-lease.test.ts`.
- When a tenure ends, the SpaceServer MUST stop committing immediately: the
  release ends the tenure before it reaches the memory server, and an in-flight
  wave aborts at its commit step. A wave aborted this way parks the tenure. §1's
  re-evaluation after a park then starts a new tenure for a space that still has
  demand, and that tenure's fresh runtime recomputes the withdrawn derivations
  (§6 step 2). A park that disposes its runtime rather than keeping it first
  installs the parked tenure's own seal destination on it. The dispose runs the
  runtime's scheduler to idle, and that destination refuses every transaction
  the work closes, which would otherwise commit straight to the store. Pinned:
  `test/executor/parked-runtime.test.ts`.
- The memory server rejects a derived-class commit whose `holder` is not the one
  its map names for the space. This is one equality check, not admission
  machinery. It binds fresh commits: an exact replay of an already-accepted
  commit answers from the store first (replay detection precedes
  current-authority admission), so a network retry of an accepted commit is
  never re-admitted against current authority. (Stage F adds the
  envelope-session half of the same check — protocol.md §2's
  derived-envelope defense-in-depth, RULED 2026-08-05.)

**The watchdog.** A loop in a worker has one wait the design keeps, because a
thread that has stopped cannot report that it has stopped, and a stalled worker
holds its leases with nothing else to take them back. It is the only timer in
the lease:

- The worker posts a heartbeat every 10 s from a timer of its own.
- The main thread checks each worker every 10 s. After six consecutive
  intervals with no message of any kind from a worker, which is at least 60 s
  of silence (`watchdogLimitMs` sets another limit, in whole intervals;
  `SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS` in the toolshed), it terminates
  that worker and releases its leases, then places
  its spaces again under a fresh component through the path a worker failure
  takes (§1, Workers). The other workers are not affected.
- The check counts its own firings rather than reading a clock, so nothing but
  the worker's silence moves the count: a main thread that itself stalled, or a
  process that was suspended, fires it once on waking.
- The count starts at the worker's first message. Until its modules have loaded
  a worker has no timer to post from and no lease to release.
- Each worker has a run beacon, which the pool hands it at its start: three
  slots of a `SharedArrayBuffer` that its thread shares with the main thread
  (`run-beacon.ts`). The worker's schedulers write it around the body of
  every action run, a derivation's and a handler's alike: `epoch` counts the
  starts and ends of runs, so it is odd while a run's body holds the thread
  (a body that returns a promise has let go of the thread once it returns);
  `run` holds the number the worker gave the run; and `reads` counts the
  reads the run has made at the read sites (`read-stats.ts`), so a count that
  moves tells a run doing work from one in a loop of its own. Only the
  outermost of runs started inside one another is marked. The worker numbers
  an action the first time it runs it, and a served handler's run for an
  event afresh for each run, and posts what a number stands for once, before
  the run's body starts: the space, the scheduler's id for the action (the key
  §7's `actions` lists it under), its module or pattern name and its piece
  where known, and for a handler's run the event's stream entry. The post
  reaches the main thread without the worker's thread yielding, so it arrives
  while the run holds the thread, and a post per run, which would make every
  run a message the watchdog counts, is not made. Once the worker's realm has collected an
  action, the worker posts its number as forgotten, with the others collected
  in the same turn (`worker.runsForgotten`), and the pool drops what it kept
  for it, so that what the pool keeps of a worker's numbers is bounded by the
  actions the worker can still run. Each of the watchdog's checks reads the
  beacon (`Atomics.load`), reading `epoch` again after the run's number and
  discarding a reading whose `epoch` moved, since the run may have ended and
  another started while the slots were read. It counts the checks in a row
  that find the same odd `epoch`; `workers.running` reports that, with the
  run's name, without asking the worker (§7). Pattern code cannot reach the
  buffer: `SharedArrayBuffer` and `Atomics` are withheld from pattern
  compartments.
- A kill names, in its log line, the run its worker's beacon showed. When
  that run is a served handler's run for an event, the event is failed and
  not run again: the pool hands it to the worker the space is placed on
  next, ahead of anything else it sends that worker for the space
  (`host.failEvent`), and that worker's drain writes the error as the event's
  consequence in place of running the handler (events.md §5), at the event's
  arrival position: an earlier event that is still pending, including one the
  same drain pass has just queued, holds it (events.md §2, "Terminal
  positions"). The error says
  that the handler held its worker's thread until the watchdog ended the
  worker, and it is the outcome the event's sender reads. Like every terminal
  notice it holds the space's later arrivals until its wave commits. Every
  other pending event, and the space's placement, go on as for any failed
  worker. The pool hands the event to that one worker, which holds it until
  the wave carrying the error commits; a worker that fails before then
  leaves the event pending for the next, which runs it, and so does a process
  restarted between the kill and that commit. A kill whose worker was in a
  derivation's run, or in no run, fails no event.
- A long stretch of work on the worker's thread silences the heartbeat too, since
  the heartbeat is a timer on that thread. So a serving runtime runs the
  type-check, transform and emit step of a compile in the compile workers its
  process holds on the memory server's thread (`ModuleCompilerPool`, reached
  over the serving port), and yields between the steps it
  keeps: the security check of each emitted module and the evaluation of each
  module of a graph (`EngineOptions.interleaveCompile`), as its settle loop
  yields between actions. The longest stretch a pattern load holds the thread is
  then one module's check, one module's evaluation, or one write of the compile
  cache, and a thread that does that work is not silent for the length of a
  whole program. Every runtime on the host takes a turn at a cold compile of a
  set of modules, keyed by that set, on the shared compiled-module cache's lock
  (`openSharedCompileCache()`), so one program compiles once on the host however
  many workers and processes load it at the same time, and the others read what
  it put. A turn whose holder ends, however it ends, passes to the next. A
  compile that fails puts nothing, and the next turn compiles again. A reload
  from stored source puts its modules once their evaluation has verified them,
  under a version of its own that a compile of fresh source never reads: it
  reports as warnings some of what a fresh compile refuses, and a fresh
  compile that took its modules for a hit would skip those checks. A module
  file that does not hold its module, as one cut short when its host lost
  power, is removed and compiled again, and a module that cannot be written
  is logged and fails no compile. A compile
  worker that dies fails the compiles
  it held as failures of where they ran, never as deterministic compile
  failures, and the next compile starts a fresh one.
- Nothing waits for a killed worker's teardown. `terminate()` takes effect when
  its thread next reaches its event loop, which a stalled thread may never do, and
  such a thread keeps whatever core it was spinning on until the process restarts.
  A thread that does wake has lost its port to the memory server, so no commit of
  its own reaches the store.
- The pool closes the SQLite connections a worker leaves open once the worker's
  thread has been torn down, whatever ended it: the watchdog, the heap limit,
  or an error. `@db/sqlite` holds a connection as raw memory rather than as a
  resource of the thread's runtime, so ending the thread closes none of them,
  and each would keep its page cache (up to the `cache_size` of
  memory-v2/02-storage.md §2), its file descriptors, and any read transaction
  it was in, which stops every WAL checkpoint of the store from completing.
  The worker's engines record each connection in a shared ledger the pool
  hands the worker (`sqlite/connection-ledger.ts`), and clear the record just
  before closing the connection themselves. The worker holds a loopback
  connection to the pool's teardown watch (`thread-teardown.ts`), whose end
  is the thread's teardown: `terminate()` and the `exit` event of a
  `node:worker_threads` thread come while the thread may still run, and so
  does the release of its Web Locks. On that end the pool finalizes and
  closes what the ledger still names. A thread that stalls for good is never
  torn down, and its connections stay open with it; so are those of a thread
  torn down only after the pool has closed, since closing stops the watch.
  Nor does the pool close the connections of a worker that could not connect
  to the watch, a connection the ledger had no free slot for, or any
  connection at all where the libsqlite3 file `@db/sqlite` loaded cannot be
  bound again; each of these logs a warning.
- Each lease a kill releases counts in `lease.lost` (§7), summed across every
  worker killed. A commit the killed worker left in flight reaches
  admission naming a holder the map no longer holds, and is refused.
- A stalled worker's spaces wait up to the watchdog's limit to be placed
  again, and no two workers serve one space in between.
- The in-process arrangement has no watchdog: the thread that would watch is the
  thread that stopped.

FORBIDDEN: per-action leases, lease fencing tokens per commit, lease
renewal via the commit stream, more than one lease shape, a stored lease.

### A deleted space

A deleted space
([INV-15](../memory-v2/09-invariants.md#inv-15--space-deletion)) is not served,
in any ACL mode. The memory server refuses every commit to one, a derived
commit and every commit carrying delegated carriage included, with a
`ProtocolError` naming the deletion, and that refusal is deterministic: no
successor tenure could have it admitted.

- Activation reads the space's access list before it acquires a lease. When it
  finds a deletion tombstone there, it starts no tenure, and §1's re-evaluation
  starts none for that space again, whatever demand it sees.
- A tenure reads and commits its own space engine-direct, and holds no session
  on it, so no session revocation tells it of the deletion. What tells it is the
  host's notice that an admitted commit wrote the space's ACL document
  (`noteSpaceAclChanged()`), which the host fans out to every tenure it runs,
  and which the serving-worker pool sends to every worker but the one that
  hears of the commit itself. On
  that notice for its own space the SpaceServer reads the ACL document, and when
  it holds a deletion tombstone it ends the tenure for good. It stops committing
  at once, as on a lease loss, disposes of the runtime, releases the lease, and
  does not re-acquire it. A refused commit naming the deletion ends it the same
  way, which is the backstop for a deletion committed through another process,
  whose commit the host does not see.
- A tenure serving another space that holds a session on the deleted one, as a
  cross-space replica, learns of the deletion from that session's `deleted`
  revocation. It goes on serving its own space. From then on its loads of the
  deleted space's documents settle as absences, as do those of a tenure whose
  open of the space is refused, so an event of its own space whose run reaches
  one dispatches and reads it as absent
  ([events.md §5](events.md#5-failure-semantics)).
- An outbox row whose target space is deleted is refused at delivery like any
  other deterministic admission refusal (§5), and is deleted with the
  source-side notice written first.
- An outbox drain reads its own space's ACL document before it starts each
  row, and stops at the first row it finds the space deleted before, leaving
  that row and every later one in place for a reap to remove with the rest of
  the store. So once a drain has read the deletion it starts no further row.
  The window that remains is one row: a row whose read found the space live
  may still be admitted at its target, even when the deletion commits while
  that row's delivery is under way. A drain's own commits after the deletion,
  such as a failure notice or a row's retirement, are refused like any other
  commit to the space, and the drain stops there too.

The serving loop does all of this. A cross-space replica's session is revoked
with the reason `deleted` as every session on the space is.

### A space hosted by the owner's own toolshed

A user may keep some of their spaces on a toolshed of their own, outside the
deployment: one with a store of its own, which the deployment's route does not
reach. That toolshed counts the deployment's serving identities as peers that
only read (memory-v2
[04-protocol.md §4.3.13](../memory-v2/04-protocol.md)). A serving loop reads
such a space at that toolshed, and writes nothing into it.

- **Where the space lives.** The user's home space site table
  (`siteTableSchema` in `base/home-schemas/spaces.ts`, the document at
  `siteTableCause(userDid)` in the home) records each space's host, the same
  table a browser's runtime reads to find a space. For each space the last row
  that names an HTTP or HTTPS origin decides. Whoever the home's access list
  lets write may write it: the user, and code running as the user. That code
  can steer where a space is read is an open problem the table's own
  documentation records; here a row reaches only the owner's own spaces' reads,
  at an allowed origin whose toolshed answers as the owner.
- **Whose table counts.** At the start of each tenure, before anything runs,
  the serving runtime reads the site table in the home of its space's owner,
  the owner the space's access list resolves (`resolveSpaceOwner`). It reads no
  other home, so a row in someone else's home redirects nothing of this
  space's. A space with no owner, or one that owns itself, whose own site table
  its members may write, reads none. A table that cannot be read fails the
  tenure, as any failed activation does, rather than sending the space's reads
  through the route. A change to the table takes effect at the space's next
  tenure: a tenure that read a space at the owner's own toolshed keeps no
  runtime across an idle park, and one that finds a newly placed space already
  opened by a runtime it took up fails its activation. A row placing the
  owner's home itself is passed over, since the table is read there first.
- **What the deployment allows.** `SERVER_EXECUTION_SPACE_HOST_ORIGINS` lists
  the origins at which the serving loop reads a space, each exact or with a
  first label of `*`; unset, no table is read. A space whose deciding row names
  any other origin, the deployment's own or another deployment's, is read where
  it would be without the row, through the route. The setting requires owner
  routing.
- **Reads.** Every session the serving runtime opens in a space at an allowed
  origin, other than in the space it serves, dials the toolshed there instead
  of the route, signed as the serving identity with `actingAs: "space-owner"`,
  as a routed session opens. The first dial is made once; a connection that
  drops later reconnects as any memory client's does. Cell reads, watches and
  SQLite queries ride that session, a query carrying its reader as any served
  foreign query does
  ([sqlite-builtin 04](../sqlite-builtin/04-server-execution-and-transactions.md)).
  A toolshed that cannot be reached fails the open, and a query on it fails
  with that reason. A cell read stays absent, which a pattern cannot tell from
  an empty document.
- **The toolshed answers as the owner.** A session open names as its audience
  the identity of the server that sent its challenge, which a server at a
  recorded origin could take from another server it relays to. The serving
  runtime signs such an open only when that audience is the DID of the owner
  whose home records it, so the toolshed hosting a user's spaces runs under
  that user's own identity, and a relay can reach no toolshed but the owner's
  own.
- **No writes, no store.** The tenure's routed scope refuses every foreign
  wave batch, event append, access-list change and watch in such a space, as
  an owner's `refused` answer, before it leaves the process; neither the
  owner's toolshed nor the route is sent one. Since no session in such a space
  reaches the route, the deployment creates no store for it, and the owner's
  toolshed refuses a peer that only reads an open of a space it does not keep.
- **What the deployment trusts.** Nothing about the owner's toolshed: what it
  returns is the owner's own statement about the space, which reaches the
  runtimes serving the owner's spaces, and the members of those spaces, and no
  one else's. The toolshed learns which of its spaces are read, the queries run
  there, and the reader each carries.
- **What this does not do.** It writes nothing into such a space, reads no
  scoped instance there (the grant-scoped read of
  [protocol.md §2](protocol.md) resolves on the reading process's own server),
  serves no social space a member reads through another member's table, and
  leaves the route and the memory router as they are. The route with a
  registry of space hosts is the end state, and replaces only how the origin
  is found.

### A space at a host the launch names

A process's own key may own spaces another server holds: a person's own
toolshed runs under that person's key, and the deployment the person also uses
holds their home. The toolshed's route is its own memory, which does not hold
the home, so a served piece reading the home through it would read an empty
one, and a write would make a copy of the home on the toolshed.

- **Where the space lives.** `SERVER_EXECUTION_SPACE_HOSTS` names such spaces,
  each a well-formed space DID, `=`, and an HTTPS origin, or an HTTP one on
  this machine, since the process signs its sessions there with its own key;
  unset, it names none.
  The operator sets it when the process starts, as it sets the route, since
  the process's own key already speaks for these spaces. Every serving
  runtime's storage manager seeds its `spaceHostMap` with them, and these
  are its seeded spaces ([pattern-imports](../pattern-imports/README.md), "Cross-host references").
  The setting requires owner routing.
- **Reads.** Every session the serving runtime opens in such a space dials
  that host, and is an ordinary
  authenticated session signed by the process's own key, with no `actingAs`.
  That binding is admitted only for the host's delegating class (OW31,
  [protocol.md](protocol.md)), and a person's toolshed is in no other
  server's class (memory-v2 [04-protocol.md §4.3.13](../memory-v2/04-protocol.md)).
  The host's own access list decides what the key reads. A host that cannot
  be reached is not dialed again by that session. A scoped read
  there is refused, since this process holds no access list of the space to
  resolve its grant on, and an instance that read such a space is stale when
  its space activates again, since its head is not in this process's store.
- **A failed host fails the load, not the tenure.** A host that refuses the
  process's key, or cannot be reached, fails each load of a document there
  with that reason (`documentLoad()`), which a wish into the space reports as
  its error, so a pattern that finds the person's data through a wish can say
  that it cannot be reached. A document the reached host does not hold loads
  as absent. The tenure runs either way, and pieces that read no such space
  are unaffected. A cell read that waits on no load stays absent, as in a
  space at the owner's own toolshed. A runtime kept from an earlier tenure
  asks a host that failed it again. A process does not serve such a space
  itself: its activation fails rather than serve a copy of its own.
- **No writes, no store.** The tenure's routed scope refuses every foreign
  wave batch, event append, access-list change and watch in such a space, as
  an owner's `refused` answer, before it leaves the process. A served write
  crosses only from the host's delegating class
  ([04-protocol.md §4.3.12](../memory-v2/04-protocol.md)), and no session in
  such a space reaches the route, so the process makes no copy of it, and a
  stale copy it kept from before is written no more.
- **What this does not do.** It is right only where the process's key owns
  the spaces it names, as a person's own toolshed's does; on a deployment
  serving many people the sessions would read as the service identity. It
  writes nothing into such a space. A registry of space hosts, once the route has one, replaces
  this setting.

## 3. The loop, normatively

State per SpaceServer: `W` = watermark, the highest space seq whose
derived consequences are fully committed. Persisted in the space (one
well-known doc, updated in the same transaction as derived commits — never
its own commit).

An event whose sidecar synchronization fails or whose replica view does not
hold its stored `(eventId, seq)` has not entered the scheduler. A quiet scheduler
therefore cannot establish coverage for it. The drain retains the earliest such
sequence across cycles, clamping both input-head and quiescent-tail advancement
below it. A fresh scan re-evaluates this floor; ending the serving tenure clears
it. This composes with the foreign-write shadow floor and does not wait for
sealed-write durability. [Event visibility](events.md#2-lifecycle-end-to-end)
defines the ordered publication/response barrier before deferral.

A terminal demanded root that a commit re-arms owes a structure-load retry
once frame application makes the re-arming metadata readable, and a settle
does not end while such a retry is owed. While the foreign-write shadow floor
defers the retry to a later cycle, the loop retains the lowest seq of an input
that may have re-armed the root and clamps every advance of W below it, since
that input can sit below the shadow floor. The retry clears it.

```
on activate(space):
  acquire lease (else park)
  runtime = new Runtime(serverPosture)   // flag ON, egress allow,
                                         // builtins registered
  load graph structure for demanded values + queued events (§1 —
    no piece-start step; undemanded nodes stay unmaterialized)
  W = read watermark doc (0 if absent)
  re-mark the dirty frontier from the basis index (§3b, §6):
    a node is dirty iff a recorded input seq is behind that doc's head
  subscribe(space, from = the head the index scan ran against)
  verify the initialization tenure remains live (else dispose and park)

on commits [s..n] arriving (the wave's input batch; commits arriving
mid-wave belong to the NEXT wave — natural double-buffering, no timers):
  for each commit c:
    if c.class == derived and c.holder == self: continue   // own echo
    mark dirty: resolve c's written docs/paths against the dependency
    graph's input links (the scheduler's existing dirtiness path)
    if c.class == event-append: enqueue for handler processing (events.md)
  // The wave is THE REGULAR SCHEDULER run to idle — no phase split,
  // no event handling outside it (D-v2-2, ruled 2026-08-02). Events
  // enter the scheduler's ordinary queue; idle() does not resolve
  // until every queued event is processed, same as a client today.
  // Handlers run eagerly — but only after preflight makes any dirty
  // state inputs current (D-v2-2): the scheduler's existing rule
  // recomputes a dirty computed input ON DEMAND before the handler
  // that reads it runs, and only then (anchor:
  // scheduler/event-preflight-dependencies.ts). Pull-based laziness
  // therefore still skips derived work nothing demands. Under the
  // serving posture a scheduler pass takes every READY event behind
  // the head as well, each through the same preflight, before the one
  // settle that follows (anchor: facade.ts #processExecuteEventPhases):
  // the demanded derivations several events invalidate run once over
  // all of them, which is where a wave of several events coalesces;
  // a head waiting on loads behind events the pass ran, parked on its
  // closure's by the preflight or held for its handler's input presync,
  // ends the pass without its settle, which the pass the wait's end
  // queues runs behind it (the wait ends on its loads' release, on a
  // failed load, on the presync's settlement, or on a drop of the
  // waiting head; events.md §2 says what a deadline that comes first
  // commits), and an event the
  // preflight holds for an invalid input ends the run of handlers, so
  // the settle runs that input first.
  run scheduler to QUIESCENCE — scheduler.idle()
  (Scheduler.idle() in runtime/runner/src/scheduler/facade.ts)
  resolves; it
  awaits queued AND parked events, running actions, and demanded pull
  work — the eager/idle-scheduled actions and their cascades included.
  It does NOT await undemanded dirty computeds (pull-based laziness,
  §3b), commit durability, or post-commit async builtin work
  (finalizeReactiveActionCommit in scheduler/run.ts rides
  runtime.settled(), which maps to the outbox here). There is no
  separate commit for idle-time work.
  commit one derived-class transaction containing:
    - all derived cell changes of this wave (final values only)
    - consequenceOf: every eventId drained this wave
    - watermark doc := n
  hand external effects to the outbox (post-commit; see §5)

on wave budget exhaustion — EITHER trigger (deadline RULED, owner
2026-08-04): (a) a cascade that will not quiesce within the
scheduler's pass budget, or (b) the CONSEQUENCE-FLUSH DEADLINE — a
wave still running at T_flush commits what is sealed so far. ONE
mechanism for both: close a wave when it has sealed contributions, pending
effects, or a PREFIX-COVERAGE advance (below), count `wavesBudgetExhausted`,
and otherwise keep W unchanged. A zero-delta cycle with no pending effects
and no such advance closes no wave and makes no durable commit, but still
increments the exhaustion counter. A committed exhausted wave contains a
consistent sealed snapshot; its `derivedThrough` is the prefix-coverage
head it proved, or the current W when it proved none. Continuation waves
carry the cascade as dirtiness; W jumps to the top of the pending input
batch at true quiescence. Crash recovery stays sound because the basis
index re-marks the truncated dirty frontier (§3b, §6) and memo hits
suppress effect re-fires.

PREFIX COVERAGE — how an exhausted cycle still moves W: input arriving
while a settle runs lands through the settle's own input barrier, so under
sustained input every exit probe can find the scheduler busy with the
NEWER input and the settle reaches T_flush without observing quiescence,
although the batch it drained was long done. The loop therefore records a
batch head H once a settle's input barrier has completed with every input
at or below H applied — the moment at which an idle scheduler would have
ended the settle — and carries H across cycles until W covers it,
lowering it to a later cycle's batch head when that drain holds a record
back. The barrier is the one the posture gives the home space: with its
reads on the session, it is the settle's frame barrier, which drains the
co-hosted server's refresh queue and waits for the loopback transport to
hand every frame over; under the store read-through posture (§1 plane
(a)) it is the drain itself, which re-reads each record's writes into the
replica as it consumes the record, so H is the batch head at the drain,
and the settle waits on neither the server's idle nor a home-space frame.
A foreign space's session still delivers that space's writes as frames,
and the settle keeps waiting for the frames it has handed over. Any later moment at which the scheduler is idle and the
demanded-structure load the settle awaits has completed proves H covered:
everything the scheduler ran after the barrier, it ran to completion. The
proof is clamped by the shadow floor, the event-visibility floor and the
re-armed roots' floor read at that moment, as the quiescent advance is. A
root an input re-armed holds the proof below that input until its retry
starts, and no lower: input that re-arms a root at every barrier does not
keep the inputs below it from being proven. The retry starts at the first
frame barrier a settle completes after the re-arm, on either side of
T_flush, since frame application is all it waits for. A retry that starts
as its settle ends at T_flush outlives that settle; the next cycle joins
it, and runs for it even with no input behind it. A floor read with the
proof may lift before the cycle ends, over input the proof never saw
applied, so the floors read at the cycle's end do not replace it. The
advance is clamped again
by the cycle's own batch head and those floors at its end. An exhausted cycle advances W to the highest head
proved before its wave closed, sealing the advance into that wave as any
other. A wave commit that aborts discards the carried H
(the abort withdrew consequences the proof would count), as does the end
of the tenure. A cycle whose settle proved nothing keeps W unchanged.
Counted: exhaustedAdvances.

on drain-settle (TRUE quiescence: a settled non-exhausted cycle, no
contributions, no pending events, the drain empty — S1, RULED
2026-08-19; protocol.md §4's quiescence-advance amendment):
  additionally advance W over the space's own committed derived tail
  (own waves and standalone effect completions contiguously above the
  input coverage point),
  sealed as an advance-only wave and pushed through the ordinary
  watermark-doc channel — client retirement floors that include a
  pushed derived commit's seq become reachable on a quiet space (the
  swatch-stall class fix). At most once per quiescence transition
  (latched by content-carrying own derived commits, consumed on seal); a
  completion arriving after an advance chose its target keeps a later advance
  owed. Each successful advance-only commit is counted even when that newer
  completion keeps the latch armed. The advance's own bookkeeping commit
  is never chased; any non-own seq
  above the coverage point stops the advance below it (fail-closed —
  its coverage arrives input-driven). Counted: settleAdvances.

on idle (no dirty work, no queued events) for IDLE_PARK_MS:
  park per activation policy
```

**The deadline is the MULTI-USER LATENCY bound.** Without it, one
user's heavy demanded fan-out delays every other user's consequence
visibility in the same batch — head-of-line blocking ACROSS users,
because the whole input batch commits once at the batch's derived
closure. With it, a consequence is visible within roughly
2·T_flush + push even while the wave behind it keeps deriving.
**The deadline is HONEST only if the settle yields (stage C tuning T3,
2026-08-18):** the scheduler's settle loop ran a whole wave's actions
on one microtask chain, so the deadline timer could fire only after the
last one — the stage-C attribution measured chat event waves late by
2.5–8.3 s with `wavesBudgetExhausted` a symptom, not a bound. A SERVING
runtime's scheduler now yields one macrotask between ACTIONS in the
settle loop whenever its slice of continuous work (16 ms) is spent
(`scheduler/cooperative-yield.ts`; the OFF arm and clients construct no
yielder and keep their exact microtask shape), so the deadline fires
within one action + a slice of its time (measured live: lateness p50
25 ms, p90 152 ms, max 399 ms — one action's instance runs and its
resubscribe still run to their end; the WORK is the design half's).
NOT inside the per-demander fan-out loop (considered and rejected): a
macrotask there let a run's own asynchronous seal refusal land mid-pass,
and the loop re-ran the dirtied instance in the same pass while the
refusal's queued retry ran it again — two durable emissions of one
served event; the retry machinery's contract is that a failed run's
retry lands on the QUEUED pass, never the current one. Its companion, the DRAIN'S IN-FLIGHT GUARD: with cycles
routinely cut before a just-drained event has run, the post-commit
re-arm re-drains the still-pending entry every cycle and used to queue
a SECOND copy each time (4× dispatch of the lockdown toggle on the
two-browsers gate); the drain now skips an entry whose earlier drain
copy has not yet reached its commit callback (`events.drainInFlightSkips`;
events.md §4). Pinned: `executor-cooperative-yield.test.ts` (i) and
`executor-events-down.test.ts` (exactly-once under an honest deadline).
Light waves never reach the deadline and stay single-commit — the
zero-delta case, which is why this is a trigger on the EXISTING
exhaustion machinery rather than a new commit topology. T_flush is
a policy knob (order 50–100 ms), tuned in Phase 6 with the other
budgets. The configured default is 100 ms. A settle the deadline cut hands
the next cycle a deadline twice as long, up to the policy's
`flushDeadlineMaxMs` (`SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS`); a settle that
reaches quiescence, or a loop that finds no work, hands it the base again. So
a burst's first consequence is visible within the base, the cascade behind it
is cut less often as it goes, and the events arriving while a longer settle
runs wait for the next cycle's drain and share the wave it opens, which is
what spares the sessions a flush pass, a walk and a frame per event. With no
cap set, every settle takes the base. `wavesBudgetExhausted` counts
exhausted cycles, including those with no wave closure or durable commit;
`waves` counts closures, including vacuous or aborted outcomes. Their ratio
is not a committed-wave exhaustion fraction. The amplification budget's
inspection rule treats deadline flushes under load as a reason to inspect
and, with the required evidence, re-baseline (testing.md §4). The deadline
allows sealed consequences to become visible under sustained multi-user
input, and prefix coverage lets input coverage follow them without waiting
for the input to pause; coverage of the batch a cut settle drained still
waits for an idle scheduler after its barrier. Pinned:
`executor-sustained-input.test.ts`.

**Sealing order makes the first flush worth flushing**: events and
their handler consequences MUST seal ahead of deep demanded
recomputes. The loop already behaves this way — events run eagerly,
derivations are demanded pulls — this sentence pins it so an
implementation does not reorder. Per-stream `eventWatermark` still
advances for events fully processed in an exhausted wave, and
`consequenceOf` carries them, so overlay echoes retire on the FIRST
flush (speculation.md §4) even when W lags behind them.

**Considered and RECORDED as the fallback, not built** (owner,
2026-08-04): the two-tier WRITE-CLASS split — every wave committing
its non-re-derivable tier (handler consequences, `eventWatermark`
advances, effect intents, cascade entries) ahead of a re-derivable
tier. It buys constant consequence latency at a CONSTANT 2×
amplification floor plus a steady-state consistency seam between
consequences and their derived views; the deadline buys the same
latency bound load-adaptively on machinery that already exists and
is model-verified (C10). Adopt the split ONLY if Phase 3's
propagation gate (≤300 ms p50, testing.md §5) fails under realistic
fan-out with the deadline alone — and if adopting, split by WRITE
CLASS (the §3d conflict seam, which makes the second tier
drop-only and keeps the watermark-with-consequences atomicity),
never by "handlers vs reactive".

Rules:

- **One derived commit per wave.** If the wave's changes exceed a
  transaction-size bound, split by piece: every split carries the same
  final `derivedThrough` metadata AND the same full `consequenceOf`
  list (bounded by wave input, so repetition is cheap — and
  required: push is per-recipient filtered by `scope_key`, so the
  split a client happens to receive must itself carry the eventIds
  its overlay reconciliation matches — speculation.md §4), the
  watermark DOC write rides ONLY
  the last split, and all splits land before the loop takes new input.
  The amplification budget (README §3.3) is enforced here as ONE
  metric: `derivedCommits / (authoredSeen − effect-channel acks)` MUST
  stay ≤ 2 on pure workloads and ≤ 3 on workloads with effectful nodes
  (their completion commits are derived-class) — a logical write is one
  authored commit excluding effect-channel acks (testing.md §4).
- **The loop never awaits the network.** Effectful built-ins resolve from
  memo (§4) or yield a pending marker; the network call runs in the
  outbox, and its completion re-enters the loop as a new dirty input
  (result cell write). This is the v1 `compileAndRun` outbox lesson,
  generalized.
- **Self-echo is a no-op**: the subscription will deliver the loop's own
  derived commits back; they are identified by commit class + holder and
  skipped before dirtiness marking. Outbox completion commits (§4) are
  self-echoes too: their dirtiness is injected IN-PROCESS post-commit,
  so the subscription copy is skipped like any other.
- Waves are processed in seq order; there is no concurrency per space.
  Cross-space concurrency is free (separate SpaceServers).

## 3b. Reading state: discovery by running (D11)

There is no static read analysis anywhere in v2. Reads are discovered by
executing:

- Every run (handler, computed, eager action) executes in a transaction
  that logs each read — doc, path, version (the reactivity log,
  `runtime/runner/src/storage/reactivity-log.ts`). The scheduler
  subscribes the node to exactly its LAST run's read set.
- **Dynamic dependencies are one-run-late, and that is sound**: a node
  cannot newly read C except as a consequence of a change in something
  it already read — the branch that reaches C is conditioned on prior
  inputs. Run k's read set decides the wake for k+1; dependencies
  discovered in k+1 take effect for k+2.
- **Whether a node runs at all** is the equality cutoff on the same
  machinery: an unchanged upstream output never dirties downstream, so
  conditional secondary inputs are never read and never subscribed.
  Pull-based laziness composes: undemanded computeds do not run;
  dirtiness travels last-known edges as a flag until demand pulls a
  recompute.
- **Snapshot discipline**: a wave reads the store at its input batch's
  seq (mid-wave commits are next wave's input), so a mid-run discovered
  read cannot tear.
- **Cross-space**: the first foreign read (executed under the piece's
  granted authority — concretely, on the loopback plane over a session
  whose READ capability resolves as the foreign space's OWNER through
  the `actingAs: "space-owner"` delegated binding, OW31 RULED
  2026-08-18/19; protocol.md §2b's free-read row carries the full
  mechanism) registers, by being logged, a
  server-internal wake on that doc for the home SpaceServer. Same one-run-late soundness.
  That session reaches the foreign space's owner from the home's
  process over the deployment's route (owner routing, §2, on by default), and
  the owner's commits wake the home loop over it; a host given no route
  opens the session on its own memory server, which v2 then assumes
  holds every space. *(Phase 5 pinned the wake end to end and added NO machinery
  for it — survival-tested: the foreign read's loopback session IS
  the registration; a foreign commit's frames arrive on that session,
  the scheduler runs autonomously off storage notifications, and the
  re-run's SEAL wakes the loop — with chained-not-yet-applied seals
  counted as WORK by the idle check (a seal chained in a cycle's
  last microtasks is otherwise invisible to it; the level keeps the
  wake deterministic instead of falling back to the idle timeout,
  which the removed fan-out had covered incidentally). The foreign
  commit is never home input — W and the input batch stay per home
  space.
  A foreign SCOPED read is admitted on the reading actor's own READ
  grant in the foreign space's access list and refused otherwise —
  protocol.md §2's grant-scoped read.)*
- **Scope discovery is part of read discovery**: a run's scope is the
  narrowest scope of anything it read, so it too is discovered by
  running. A narrowing discovery writes the broad-slot redirect AND
  the discovering run's own instance; SIBLING instances materialize
  on their own demand like any other undemanded derivation
  (scopes.md §2, ruled 2026-08-02 batch 4, corrected by the S3
  review). The redirect write dirties the broad slot's readers in
  the same wave, and demanded siblings are ordinary demanded work
  under §3's budget rule. **The instance set is derived by the
  scheduler from what the node has LEARNED (fan-out stage B, RULED
  2026-08-16):** per node, a KNOWN-SCOPE RATCHET — the top hop a
  node-level bit, the session depth PER PRINCIPAL (ragged, scopes.md
  §2), only ever narrowing, forgotten with the node — written only by
  run outcomes (the transaction's read-scope ratchet — logged reads,
  the write path's diff-base read at the narrower instance, and
  identity consumption: resolving whose home space a run targets is
  a user-scoped read); the demand registry supplies the DEMANDERS,
  and `instances(ratchet, demanders)` is one probe run (the smallest
  pair) while unnarrowed, one run per demanding principal at user
  depth, one per demanding session for a session-deep principal,
  counting only a session whose demand reaches a document at its own
  scope or one the node writes (scopes.md §2, RULED 2026-11-30); the
  probe and a principal's
  representative are taken from those sessions where there are any. The
  ratchet has three sources and no fourth: no schema or code
  inspection decides instance sets (D11). Discovery RE-ARM: a run
  that moves the ratchet has its new siblings run in the same pass,
  before the wave settles. Arrival RE-ARM: a new demanding pair on a
  root re-arms every NARROWED node beneath it on which the pair has an
  instance that is not current, for that pair only; a pair whose demand
  comes to reach its own session's scope arrives again on every root it
  holds.
  Precise per-instance dirtiness (B7): the node is singular (C11b) but
  its record keeps, per instance, the last committed reactivity log
  and a clean bit — a change dirties exactly the instances whose reads
  covered it (a keyed notification address names the instance; a
  space doc dirties all), the node's ONE subscription is the union of
  the instance logs (a pass that skips clean instances keeps their
  reads registered), and an N-user space costs O(affected instances)
  per change, not O(N) per node — the load-bearing property that keeps
  waves draining under sustained multi-user input (an exhausted wave
  holds W; a pinned W stalls the client's coverage-of-basis
  retirement).
- Read sets are authoritative IN MEMORY. Two persisted forms are
  distinguished, and confusing them is how v1 died:
  1. **The basis index (CORRECTNESS-BEARING for recovery)**: compact
     rows `(action, entity, seq)` — "output current iff these inputs
     unchanged since these seqs" — written INSIDE the wave's derived
     transaction (never own commits; amplification untouched). In-wave
     reads share the wave's own commit seq. Purpose: recovery and warm
     start are the SAME move — activation re-marks the dirty frontier
     by comparing recorded input seqs against current heads (§6), and
     skips still-current nodes instead of recomputing the world.
     §6 step 2 says how much of this is built.
     Recovery DEPENDS on this index (own derived commits are echo-
     skipped live, so commit replay cannot re-mark the frontier); what
     keeps it on the right side of the no-payload lesson is its shape:
     ids + seqs only, overwritten in place per (action, instance) —
     never payloads,
     never per-run history — and admission never reads it. It is NOT
     the evidence log (§8's exception says the same). Prior art being
     REDUCED, not a kept shape: main's `persistentSchedulerState`
     persisted form (`scheduler_observation` full-JSON payloads with
     replay/snapshot/context-floor machinery, OFF by default on main)
     fails this section's own test; the v2 index is a NEW schema of
     standalone `(action, entity, seq)` rows replacing those payload
     tables (deletion + reduction tracked in plan Phase 1; pre-arc
     #3646 is the scope precedent).
  2. **The evidence log (FORBIDDEN — tripwires §8)**: per-run link
     payloads, certificates, replay records — 130 KB per map run in v1.
     The test between the two: payloads or per-run history ⇒ evidence;
     ids + seqs, overwritten in place per (action, instance) ⇒ basis
     index.
  W, `eventWatermark`, and the basis index are the correctness-bearing
  persisted forms; commit REPLAY bears nothing — recovery never replays
  (§6). Client reload needs none of this: every derived value is
  committed, so client reload is read-and-render.
- **The currency index** *(AMENDED 2026-11-19, and 2026-11-20 for slices;
  kept only where `SpaceServerPolicy.currencyIndex` is set)* is a third
  persisted form. A piece is recorded in slices, one per scope key its
  computations ran at: `space` for a run every viewer shares, and a user's
  or a session's key for a run made for that viewer (scopes.md §2's
  instances). Per slice it holds the document instances its live
  computations read, each with the paths read in it, the instances its
  clean computations vouch for, each with the paths they declare they
  write in it, and a mark; per piece, the declared write surface of every
  computation registered under it. It passes the test above, ids, seqs and
  paths overwritten in place, a path being an address and no payload, with
  the slice as the overwrite unit in place of the (action, instance), and
  the slice leads every key, so reading one viewer's slices reads no other
  viewer's rows. Three things set it apart from the basis index:
  - It records WRITE links. A piece's write rows are what carry a mark to
    the slices that read what it writes, through documents no session
    demands, and what say which absent document a piece would write.
  - Its rows are written by the memory server on the serving loop's
    request, in a transaction of their own after the wave's commit has
    landed, never inside it and never at admission. A record lost between
    the two leaves its slices marked by the wave's own commit.
  - It has a reader. A commit to an instance marks `2` each slice with a
    read row for that instance that the commit is ahead of, and the slice
    at the instance's own key of each piece whose vouch row for it the
    commit is ahead of. A row holds its paths cut to their first component,
    the name of a root field of the document, each read with everything
    beneath it, and holds a shallow read of the document's root, which a
    test of whether the document is there makes, as a read of the root's
    keys. The serving loop cuts the paths before it sends a record to the
    memory server. A row that holds none, as one stored before rows held
    paths does or one that read the document's root deep, covers the whole
    document. A commit above a row is ahead
    of it where it touched every path, where the row holds no paths, or
    where it wrote a path the row names, matched as a commit's read is
    matched against a stored patch (memory-v2/08-conflict-granularity.md).
    A `set`, a `delete`, the first revision of an instance, an operation
    whose paths are not read, more than 64 revisions or 256 KiB of patch
    data of one instance above the cursor, and a write to any root field
    other than `value` and the record-only fields touch every path: the
    pattern pointer, the argument and result links, the stored schema,
    `cfc` and a field no build has classified decide how a document is
    read or what its piece runs. A record-only field holds a record about
    the piece that no start and no computation reads to decide what it
    computes or writes; `pieceReconciliation` is the one. A slice's read of
    its piece's own result document is a deep read of `value`, so a write
    inside the reconciliation record marks no slice of the piece and no
    slice that read its result, and a write that can change what a start
    derives marks them all. A write that adds or removes a root field, the
    reconciliation record among them, marks a slice that read the
    document's root shallow. A read row that names no one instance is decided
    against each instance of its document that changed. A row no commit is
    ahead of keeps its seq. Each clean slice
    of another piece that reads an instance a marked slice writes, at that
    slice's key or narrower beneath it, is marked `1`, whatever paths
    either names, so a walk stops at a slice already marked. A slice an advance marks is reported at the
    lowest seq of a commit that reaches it, directly or through a marked
    slice it reads. The marks are brought up to the store's head by a
    cursor the serving loop advances; storing a new record of a slice is
    all that clears its mark, and it clears the slices marked `1`
    downstream that are left with no stale input.

  The loop records at the end of a cycle whose settle did not exhaust its
  deadline, with the scheduler idle and no effect outstanding, for the
  pieces a computation of which changed and the pieces whose program was
  installed, once the wave has committed every contribution. A piece whose
  program registers no computation under it, handlers alone or pieces it
  instantiates, has no computation to change: it is recorded when its
  program is installed, and its record names no slice and no write, so the
  index holds a `space` slice of it whose only read is the piece's result
  document. A start of such a piece writes nothing but what setup writes,
  so a root that leads to it is served from the store while that slice is
  clean, its owned cells pass and the pieces beneath it pass, and an event
  to one of its streams starts it as it starts any piece left unstarted. Its
  cells are ones setup wrote, so a slice that reads one is not stale for
  it. Three such pieces are not recorded this way, and where the scheduler
  holds no node of one, a root that leads to it is loaded: a piece whose
  result document is narrower than the space,
  a piece whose program has a `passthrough` node, and a piece while the
  program installed for it is not the one its pattern pointer names, as
  while a swap is under way. A record names the slices a live computation of
  the piece ran at, which are those of the viewers demanding the piece then,
  and replaces them; a viewer's slice it does not name keeps its rows and its
  mark. A record that names no `space` slice was taken while nothing live
  ran at the space's key, as a runtime takes of a piece an enclosing start
  instantiated while no session demands what it writes. Where the record
  is vouched for, it leaves a `space` slice that is clean and of the
  recording epoch with its rows, which a later change to an instance they
  name marks as it marks an absent viewer's. It replaces any other, the
  held slice of a record that is not vouched for among them, or the missing
  one of a piece with no record, with a slice that read nothing: a slice that passes no judgment
  would otherwise stand until a session demands what its computations
  wrote. A
  slice is stored marked when a live computation that ran at its key is not
  clean, or read a document in another space at no one instance or at a
  seq its replica cannot name, or one whose writer names
  no piece and is not live, not clean, or runs once for each viewer. A
  slice that read a document a clock writes (the interval cell of a `#now/N`
  wish) is current until the tick after the one that document holds, which
  no commit reports while no runtime holds the clock: its record names that
  time, each call that brings the marks up to date marks `2` a slice whose
  time has come, at a seq above the store's head, and a loop that left a
  root unstarted asks for a judgment at the earliest such time. A read of
  an instance of another space is registered with that space's index when
  the record is stored, where one memory server holds both stores. A
  user's or a session's own instance is registered at its own key, and
  only where the actor the key names holds READ on that space (protocol.md
  §2); one that is not registered leaves its slice marked. The grant is
  looked up at each record and at each pull, an instance whose actor holds
  none any longer is forgotten, which marks `2` each slice that read it,
  and a change to a space's access list disarms every space armed with
  it. A registration names the paths the reading space's slices read in
  the instance, taken together, and the lowest seq of the source any of
  them read it at, or neither for a read of the whole document. That index
  keeps, for each registered instance, the spaces that read it and what it
  last told them: whether a piece there computes the instance and does
  not answer for it at present, the same for every reader, and the
  instance's head, which a reader that registered paths is told as the
  seq of the newest revision that wrote one of them or touched every path,
  so a revision beside them moves nothing that reader is told and sends it
  no trigger. At registration the source decides over the revisions above
  the seq named, below its cursor too, and tells the head past the bound
  on what is read of them. A second cursor says how far those readers'
  seqs are complete, so an advance by a build that keeps none leaves them
  to the next advance that does. The reading index keeps what it was last
  told. A document no recorded piece writes is an input
  to its readers, in the space and across spaces, marking them only when
  it changes, unless no computation may have produced it yet: a derived
  document the store holds no instance of, or a cell of a piece (its
  `result` back-link names the piece) the index holds no record of. A
  slice is stored marked `2` where its read is behind that head or the space cannot be
  asked, and `1` where the instance is stale there. A judgment that may rest
  on such a slice first pulls, from each space the slices its demand rows
  are resolved under read, what changed since its last pull, and the space
  pulled from first pulls from the spaces it reads itself. A pull arms the
  reading space: the memory server tells it, once, of the next change to an
  instance it registered, and until then a judgment asks that space
  nothing. A commit admitted into a space with an armed reader queues an
  advance of its cursor, which is what finds the change. A space that is
  told passes the word to each space armed with it, pulling nothing, and
  its loop judges again each root it left unstarted. Which spaces are armed
  is held in the memory server's memory, so after a restart every space
  pulls before it rests on another. An arming lasts only until the earliest
  time a slice of the space pulled from expires at, or that space's own
  arming with a space it reads runs out: a judgment after that time pulls
  again, the time a judgment returns for its loop to judge again at is that
  one for its own space, and a record that makes the time earlier shortens
  the arming of each space armed for longer to that time and tells it,
  which leaves it armed. A trigger carries the number of the
  change it leads back to, one with no trigger behind it, and how many
  triggers lead from that change. The same change reaching a space through
  more triggers than before has come round a circle of spaces, and at
  eight such laps the space is held: no space rests on it, so a slice that
  read it is marked `2` and its piece starts. A hold ends by itself, the
  first after a second and each further one after twice as long as the
  last, up to five minutes, and at once when a change the space has not
  been sent reaches it. A read of an instance of another space by a run
  under an actor is that actor's demand in that space (RULED 2026-11-21,
  verification-coverage.md OW35 (b)). The loop sends the memory server,
  for each space its started pieces' runs read, the instances read, each
  with the client session of a pair the run was made for: every pair
  demanding in the loop's space for a run in the `space` slice, a user's
  pairs for one in that user's slice, and the one pair for one in a
  session's slice. It finds the reads in the records it takes, so a loop
  that keeps no index carries nothing. A loop in the `skip` mode (§1)
  carries nothing either: its pieces derive from what the source holds,
  and its judgment holds a slice that read an instance there stale until
  the source's index proves the instance current. The set is replaced when
  it changes and withdrawn at a park. The memory server admits a row only for a live
  client session on it that names an actor. Where that actor holds READ on
  the space carried into, by the check a named scoped read passes
  (protocol.md §2), the row is the actor's pair's. Where the actor does
  not, a row for the actor's own instance is refused, and one for a shared
  instance, which a serving loop reads whoever it runs for (protocol.md
  §2b), stands with no pair, as an anonymous session's row does. The
  server holds what it admitted as offered. An offered row stands as
  demand unless that space's index proves the instance current: the
  reading space registered the instance, shared or an actor's own, and is
  armed with the space for no limited time, and the
  index holds the instance as one no piece there is behind on. Which rows
  stand is worked out again whenever that index or the arming changes. A
  reading space that offers rows pulls from the space when it is not armed
  with it, and again when the space tells it of a change, so it is armed
  whenever a row could be proven. With a row that stands, stands a row for
  each piece the index records as writing its document, for the same pair:
  a loop finds the piece of a computed document through the document's
  back-link (§1), and an instance that is an actor's own may not exist yet
  for it to find the piece from. A row
  that stands is a row of the
  space's demand set, a root with the origin session's pair where it has
  one, held under an id of its own among the space's sessions, so the
  space's loop loads and judges it as it does a client's:
  the host activates a parked space that receives one and does not park it
  idle while one stands. It is not a connected session for an intent that
  needs a channel to its actor (builtins.md §4). A pair that reached a
  space carried is carried on with the origin it came with, a demand that
  reached it with no pair is carried on with its origin for the reads made
  in the `space` slice, and the memory
  server drops every row of an origin session when that session ends. A
  space's own loop offers rows the same way, in every mode but `skip`, for
  what keeps one of its roots
  or running pieces stale upstream (§1, "A root stale upstream"): each of
  those rows stands, since its own index named the instance, and a session
  of the space is carried as a pair without the access list being asked. A
  slice that read what a live, clean writer
  that names no piece wrote, such as a wish's shared hashtag resolver, takes
  over that writer's reads as its own. A piece whose result document is
  declared narrower than the space is recorded as any other: each viewer
  holds an instance of the document, the piece's computations run for each
  at that viewer's key, and what the record says of the piece itself is
  taken over the programs those instances point at. A record says
  whether its piece records a source origin (§3e), and a judgment names,
  with each root the store can serve, the pieces it rests on that record
  one: the loop follows their origins before it leaves the root unstarted.
  A piece that holds an instance of its result document for each viewer,
  one of which records an origin, is stored marked instead: an origin is
  followed through one result document.
  A clean computation vouches for
  the instances its runs wrote: for a run at a fan-out instance, the
  narrower of that instance and the write's declared scope as the run's
  identity resolves it, and each broader slot up to the declared scope,
  which holds the redirect. Each is filed under the slice of the run: the
  instance at the run's own key as one the slice vouches for, and each
  instance at another key as a slot the slice decides, with the key it is
  at. What such a slot holds was decided by the run's reads, which are in
  that slice. A record names such a slot only while it holds what the
  slice's run left there. The scheduler keeps, for each node that runs once
  for each viewer, the latest change to each instance of a document the node
  writes, with the run that made it, as its replica reports changes. A slot
  holds a run's write where that run made the latest change to it, or where
  nothing has changed it since that run handed its writes over, as when the
  run wrote what the slot already held. A slot another viewer's run changed
  since is that run's: the earlier slice's records name it as one that holds
  a later write, and its row is stored behind the slot's head until the
  slice's computation runs again. Another run's write of the slot leaves the
  row behind as well, and a row behind the slot's head answers for nothing,
  marks no slice, and refuses a root to a viewer of its slice who demands
  the slot. Such a row holds no paths: any commit to the slot leaves it
  behind, whatever the commit wrote. A slice of another piece that read the slot at a viewer's key is
  stale through the slices of that viewer's chain that hold it, and one that
  read it at the slot's own key through whichever slice holds it.
  The records of one quiescent point reach the memory server in requests of
  bounded size, and the last names the pieces the earlier ones stored, so
  pieces that read each other's writes are judged clean together. Each row
  takes its instance's head seq where every commit to it above the settle's
  visible input head, or above the watermark where that is higher, is the
  loop's own, and that seq otherwise, which leaves the slice marked. The
  serving runtime can hold a frame above that
  head, so the loop takes such a piece's record again at its next settle
  that covers more, and a stored record that leaves one owed wakes the loop
  for it. A vouch row does not move up to a head a commit other than a
  derivation put there: the piece's writer reads nothing it writes, so an
  overwrite does not wake it, and the slice stays marked until it writes
  the instance again. The head tested is the newest commit since the
  piece last answered for the instance that is ahead of the vouch row, so
  a write inside a record-only field of the instance is no overwrite. A vouch row a record no longer names is released and
  kept, so the seq the piece last answered for the instance at survives a
  record taken while its writer was not running. A record taken below a
  commit to an instance answers for it at no seq: its vouch row keeps the
  seq the piece last answered at, and is not written for a piece that never
  did, so a client's first write of an instance is not read as an overwrite
  once a later record covers it. An instance a recorded
  piece computes is a current input only while some piece vouches for it: a
  slice that read one the latest record of its writer's slice no longer
  vouches for is marked `1`, a slice of the same piece included, until the
  writer runs clean again. Nothing is recorded while an effect is outstanding,
  because a start is what re-fires an effect whose result never landed (§6
  step 3). The tables are `currency_slice`, `currency_under`,
  `currency_read`, `currency_write`, `currency_vouch`, `currency_decide`,
  `currency_origin`,
  `currency_expiry` and `currency_cursor`, and for reads across spaces
  `currency_slice_source`,
  `currency_import` and `currency_source` on the reading side and
  `currency_reader` and `currency_export` on the side read;
  `runtime/memory/v2/currency-index.ts` is their only writer and reader,
  pinned in `runtime/memory/test/v2-currency-index.test.ts`, and what
  passes between two spaces' indexes in
  `runtime/memory/test/v2-server-currency-across-spaces.test.ts`.

The index's DDL, authored (closes scopes.md §8 item 1). This is the
engine-v3 migration Phase 1 stage C reduces the observation tables
to. The NORMATIVE content is the columns, the keys, and the drops;
SQL types and secondary indexes (e.g. an entity-keyed lookup mirror
of today's `idx_scheduler_read_index_lookup`) are implementation
detail:

```sql
-- One standalone table. No FOREIGN KEY clauses anywhere: v1's
-- satellites all hung off scheduler_observation; the v2 index
-- references nothing and nothing references it.
CREATE TABLE scheduler_basis (
  branch           TEXT,    -- engine-v3 branch, as on every table
  action           TEXT,    -- durable action identity/fingerprint;
                            --   restart-stable (a per-process
                            --   component would empty the index
                            --   exactly when recovery reads it)
  action_scope_key TEXT,    -- the INSTANCE that ran (scopes.md §7
                            --   M2 re-keying; scope_key vocabulary
                            --   is the shared `resolveScopeKey` in
                            --   the wire-shape module —
                            --   runtime/memory/v2.ts — per
                            --   LD3, key-vocabulary.md §3)
  entity_space     TEXT,    -- the input doc's space: foreign reads
                            --   are logged reads too (cross-space
                            --   bullet above)
  entity           TEXT,    -- the input doc id
  entity_scope_key TEXT,    -- the input INSTANCE read
  seq              INTEGER, -- the input's seq at read time, in the
                            --   entity's own space's sequence;
                            --   in-wave reads share the wave's
                            --   commit seq
  PRIMARY KEY (branch, action, action_scope_key,
               entity_space, entity, entity_scope_key)
);
```

Rules the shape carries, binding:

- **Overwrite in place, per (action, instance)**: a run of
  (`action`, `action_scope_key`) — scopes.md §8's overwrite unit —
  REPLACES that instance's rows as a set. Never append beside a
  previous run's rows: per-run history is the evidence log's
  signature (§8).
- **Doc-granular, ids + seqs ONLY**: no path column, no payloads.
  Path precision stays in-memory in the reactivity log; a JSON path
  column is the first step back toward evidence.
- **Carriage**: rows are written INSIDE the wave's derived store
  TRANSACTION (above — never own commits). protocol.md §3 and §7
  carry the matching sanctions, so the closed metadata list stays
  closed: basis rows are engine table rows on the loopback store
  transaction, never commit metadata, never pushed, never read at
  admission.
- **Narrowing DELETES the rows it stranded** (S4, binding; AMENDED
  2026-08-16 with scopes.md §2's ragged ruling — fan-out stage A): a
  run's rows are recorded under its FULL instance address — its
  DISCOVERED scope resolved against its identity (`space`,
  `user:<p>`, `session:<p>:<s>`), the instance it actually served —
  never under the demand's stamp alone; and every key the run's
  address STRANDS — the stamp when it differs (a user-scoped watch's
  `user:<p>` on a node that discovered `space`; a session-scoped
  watch's `session:<p>:<s>` on a node that discovered `user`, the
  ragged case) and every strictly-broader key on the run's own chain
  (`space`; `user:<p>` under a session address) — MUST be cleared for
  that action in the SAME wave transaction, in both directions
  (narrower-than-stamp and broader-than-stamp), a real row set already
  recorded in the wave under a key never being overwritten by a
  clearance. Without this the stranded key's rows survive forever and
  §6's re-mark rule re-dirties a zombie at every activation — a
  `space`-key zombie has no runnable identity, so it can never
  overwrite its own rows and never stops being dirty; a departed
  session's over-keyed rows have none either. Sound by monotonicity at
  the top hop and within one principal (scopes.md §2 as amended), and
  for the same reason overwriting is: the rows are a basis cache, not
  history.
- **Interim retention is UNBOUNDED, and that is accepted** (S8).
  Rows at `space` and `user:<p>` keys are touched by no session
  retirement, and no execution-context bound exists —
  `scheduler_basis` specifies none. The
  narrowing rule above removes the one case that would grow without
  a run to overwrite it; everything else is bounded in practice by
  overwrite-in-place per (action, instance). A real bound is the
  session-data GC design's job — OPEN, and it must cover
  non-session keys too (scopes.md §8 item 2).

Dropped WHOLE in the same migration — the payload/history tables,
the two the new schema replaces, and the write index:

```sql
DROP TABLE scheduler_observation;         -- payload evidence (§8)
DROP TABLE scheduler_action_snapshot;     -- per-run history
DROP TABLE scheduler_observation_replay;  -- replay FORBIDDEN (§6)
DROP TABLE scheduler_context_floor;       -- nothing left to floor:
                                          --   it gated SHARED
                                          --   snapshots across
                                          --   principals; the v2
                                          --   index shares nothing
                                          --   (scopes.md §7, ruled)
DROP TABLE scheduler_read_index;          -- REPLACED (below)
DROP TABLE scheduler_action_state;        -- REPLACED (below)
DROP TABLE scheduler_write_index;         -- write links are
                                          --   evidence, not basis:
                                          --   staleness is decided
                                          --   by READS alone
```

`scheduler_read_index` and `scheduler_action_state` are REPLACED,
not reshaped — this section's NEW-schema ruling above. Both FK into
`scheduler_observation` (dropped, so the spine is gone) and both
key by `process_generation`, which accumulates per-process history
where v2 overwrites in place; reshaping would rewrite every column
and both keys — a replacement wearing an ALTER costume. The plan's
stage-C criterion is the backstop: after this migration the basis
index is the ONLY persisted scheduler state besides W and
`eventWatermark`.

**WARNING — the drop list is SEVEN tables, and an enumeration of the
observation tables yields SIX** (D6). `scheduler_context_floor` is
the one such an enumeration misses: it hangs off no observation
spine. A migration driven off the six-table enumeration leaves the
floor table behind and fails the plan's stage-C criterion for a
reason that reads like a mystery.
`migrateSchedulerObservationTablesToBasis` in
`runtime/memory/v2/engine.ts` drives the drop from the seven-table
list above; anything that re-derives that list must too.

**NO BACKFILL** (D10). `scheduler_read_index` and
`scheduler_action_state` rows are NOT migrated into
`scheduler_basis`. The new table starts empty. A store that had
opted into `persistentSchedulerState` therefore loses warm start
ONCE, at the migration — acceptable because the index is a cache:
the first activation after the migration re-marks everything dirty
and recomputes, which is exactly what an absent index means (§6). A
migration that reads old rows would have to reinterpret
`process_generation` history as overwrite-in-place state, which is
the reshaping this section already rejected.

**Old client / new server compat is already answered** (D11): a
migrated server advertises no `persistentSchedulerState` capability
at hello, and a client from before the migration reads that as absent
state and runs fresh — the same path it takes against any server that
does not advertise it. No version handshake is needed.

**Protocol-layer deletions ride the same migration** (D7). With the
persisted form gone the flag gates nothing, so the following delete
WITH the machinery — this is derivable, not a fork, and is listed
here so no one re-derives it mid-PR:

- the `persistentSchedulerState` experimental flag and its ambient
  control point (`setPersistentSchedulerStateConfig`);
- its `serverFlags` capability negotiation at hello (both sides);
- the `scheduler.snapshot.list` RPC and its client wrapper;
- `CommitData.schedulerObservation` — the commit-carried
  observation payload.

**Collateral that "byte-identical" gates do NOT cover** (D9, S7).
Dev tooling and live docs read these tables directly and break
silently, since no product test exercises them:

- `runtime/state-inspector` — `hasSchedulerBasisTable` in `db.ts`
  and the basis-row count in `queries.ts` name the table directly, so
  the inspector follows any change to it by hand;
- the `cf inspect` CLI surface that renders that output;
- `runtime/memory/v2/sqlite/guard.ts` — the `CORE_TABLE_NAMES`
  blocklist that a pattern statement may never reference lists
  `scheduler_basis` and none of the dropped names; a table added to
  the engine goes IN, or pattern SQL gains a reachable engine table;
- the specs that described the persisted form — archived by stage C.3:
  `docs/history/specs/persistent-scheduler-state.md`,
  `docs/history/specs/scheduler-v2/per-doc-rehydration-persisted-form.md`
  (extracted from the still-live `per-doc-rehydration.md`), and
  `docs/history/specs/scheduler-v2/incremental-observation-adoption.md`.

The stage-C TRAIN carries both halves (the plan cuts it as three
PRs): C.2 carries this migration; C.1 deletes the certificate
surface it ships beside (`completeSchedulerScopeSummary`
/ `completeActionScopeSummary` — README §5), and that half is NOT a
hand edit: ~110 fixture files under
`base/ts-transformers/test/fixtures/` embed the emitted marker,
so the GOLDEN-REGENERATION procedure is a required step of the
change, not a follow-up. Plan Phase 1 stage C sizes the full
surface. (The OFF-arm observation-adoption path, the one certificate
consumer outside the transformer, is gone with the observation
machinery — runtime-mapping.md N62.)

## 3c. CFC: the enforcement boundary is the action run

Batching commits MUST NOT coarsen CFC granularity. If flow control
evaluated at the wave commit, the wave's read-union would taint every
write in it — one action reading a secret would overtaint an unrelated
action's public write. Therefore, normatively:

- CFC evaluates at the END OF EACH ACTION RUN, against that action's own
  logged read set (§3b) — the same Runtime code path as a client today,
  including the existing rejected-write drop
  (`reportDroppedCfcRejectedWrite`, `scheduler/events.ts`).
- **The unit is the RUN, and a run is `action × instance`** (S5). Say
  "per action run", never "per action": under scope fan-out ONE
  action runs N times as N principals inside ONE wave (scopes.md
  §2), so an action-granular unit would merge N principals'
  provenance inside the load-bearing enforcement — the same
  over-tainting this section exists to prevent, one level down.
  Labels evaluate PER INSTANCE RUN.
- The wave transaction carries only writes that individually passed
  their action run's check; each write keeps per-action-run
  provenance for label purposes (the `cfcFlowLabels` ladder applies
  unchanged), and protocol.md §1/§7 carries attribution at exactly
  this granularity. The commit is transport; enforcement already
  happened per action run, in memory. The carried provenance's
  READER is main's existing read-time label derivation, unchanged
  (FP6, RULED 2026-08-03): a later run reading the cell — same
  wave or a later one — seeds its own ladder from the cell's
  labels; the carriage is what makes that input available
  server-side across waves, and no new enforcement point exists.
- Handler runs are actions: a server-side handler run gets per-run CFC
  exactly as its client run did. D-v2-1 moves WHERE handlers run, never
  the enforcement unit.
- **The run reads under the READ CEILING of the session it acts as.**
  The ceiling is the one the client declared in its signed
  `session.open` descriptor (protocol.md §1), or one the server
  assigned to the session; the memory server records it and
  `Server.sessionReadCeiling` returns it. The stamp looks it up for the
  session the run's scoped addresses resolve to (its
  `scopeKeyIdentity.sessionId`) and carries it as
  `WaveRunContext.sessionReadCeiling`. That session is not always the
  one the run acts as: a space or user instance resolves against one of
  its demanders, but it is shared by all of them and acts as none. So
  the stamp carries a second field, `WaveRunContext.readCeiling`, the
  ceiling cell reads are bounded by, set when
  - the run is a handler acting as a session, or
  - the run is a derivation whose instance is that session's, or
  - the serving runtime's writes do not carry labels (flow labels not
    persisted, or enforcement disabled). A shared result then would not
    carry its inputs' labels to its readers, so the run reads under the
    ceiling of the session it resolves against.

  A shared instance's derivation, on a runtime whose writes carry
  labels, reads without the ceiling: its result carries its inputs'
  labels, and each reader's own read of it meets that reader's ceiling.
  A query whose result is materialized for the session alone reads
  under `sessionReadCeiling` whatever the run, since only that session
  sees it. The sqlite builtin meets that ceiling with the serving
  runtime's own option, `onExceed` meeting toward `fail`, and reads
  under it exactly as a client's own run reads under its option
  (06-cfc.md, "Runtime read ceiling"): the meet joins the request hash
  and filters the rows. A shared result materializes under its query
  contract and carries labels on its array shape and rows.

  The stamp decides before the run's first read, from the instance it
  was demanded as. A derivation stamped as a shared instance that
  discovers session scope as it runs has read without the session's
  ceiling, so its seal refuses it, the same way the early-emit guard
  refuses a run that outgrew its stamp. The rerun is stamped as the
  session's instance and reads under the ceiling, and
  `sessionCeilingRefusals` counts the refusal.
  No ceiling binds a bookkeeping run, which acts as no session; a run
  acting as a session that declared none reads under the serving
  runtime's option alone. Verification-coverage.md OW64 is the coverage
  row.
- **The run's CFC trust snapshot carries the run's ACTING principal** —
  the event's server-stamped actor, the demanded instance's principal,
  or the delegated carriage's actor — never the serving runtime's
  ambient identity; a run with no acting principal keeps the service
  snapshot and cannot mint USER-NAMED current-principal claims. A
  transaction under the service snapshot is refused a write that would
  resolve a current-principal placeholder or an owner binding to the
  SERVICE, initialization included (`currentPrincipalIntegrityReason`),
  and so is a demanded derivation with no actor under its demander's
  snapshot, which is attached for its reads and names no actor.
  A bookkeeping run the loop attaches a principal's snapshot to — the
  space-root ensure's resolved owner — hands that snapshot to the piece
  starts it defers, so their initializations resolve to the owner.
  (OW34-family,
  RULED 2026-08-21. The snapshot attaches at the SpaceServer's run
  stamp, before the run's first read, so the mid-run grant writes and
  the commit-prep label mints of one run read one value. SC-38 in
  `docs/specs/cfc-spec-changes.md` records the current-principal
  family's served-execution reading; verification-coverage.md OW59 is
  the coverage row.)

FORBIDDEN: wave-level label unions; deferring any CFC check to commit
or admission time; a server bypass ("the server is trusted") — the
server is trusted with AUTHORITY, not with skipping flow control over
user data.

## 3d. Transactions: the action tx seals into the wave

Today 1 action run = 1 `IExtendedStorageTransaction`, and the per-action
bookkeeping (reactivity log, CFC at close, basis capture, failure
isolation) hangs off it. v2 KEEPS that object and interface — `action(tx)`
is unchanged — and changes only the destination: server-side, an action
tx SEALS into the wave accumulator instead of committing to the store.
Sealing fires everything commit fires today: the read log feeds the graph
and basis rows (§3b), CFC evaluates against this action's reads (§3c),
and the action's passed writes join the wave — carrying the run's
identity annotations with them: the acting identity, the id of the
action and, on scoped writes, the explicit `scope_key` (protocol.md
§1's transaction identity model). Attach at SEAL time, when the run still knows who
it ran as (the demand's instance or the event's stamped actor); the
wave commit step only batches what sealing attached — by then no
single "current user" exists to consult, which is the model, not a
gap.

**Unstamped seals are FORBIDDEN (RULED 2026-08-05).** Sealing an
unstamped transaction under the flag is REFUSED with a loud error —
never an anonymous fallback: every server-side commit path MUST
declare its run context (the run's kind and durable action identity)
before it seals. The refusal lives at the seal destination and only
there — with no destination installed (the OFF arm, and ON-arm
client speculation) seal == commit as today, and nothing is checked.
(The completion-commit path never seals at all; §4 clarifies why it
opens no unstamped gap.) A transaction that sealed NOTHING (a
read-only probe — piece structure loads, pattern-identity reads)
contributes nothing and needs no context: the refusal guards writes
entering the wave.

**The sanctioned internal stamp kinds (stage F, discharging the
ruling's naming duty): exactly one — `bookkeeping`.** It marks the
serving loop's OWN writes — the watermark-doc advance today, the
pattern-swap setup write (§3e), and the acked-effect retirement
write when Phase 4 lands the client-effect channel (protocol.md §5
— a bookkeeping-stamped wave WRITE, one of protocol.md §1's
service-identity writes; earlier drafts mis-attributed it to
stage G). Stage G's own retirement — the outbox's delivery-acked
ROW delete — is no stamped write at all: it rides the direct-engine
plane (c) as an engine-table delete, never a commit (§1). Declared
at the stamping choke points the scheduler and runner own: the
reactive-action run, the event dispatch, the pattern swap, and — the
PIECE-START site (RULED 2026-08-13, the F1 fold-in) — the
demanded-piece startup path's setup/instantiation writes
(`ensurePieceRunning` → start → `Runner.#startCore()`: the self-minted
instantiation tx, the missing-stream-marker setup REPAIR, the
deferred piece-start/run transactions, and the runtime-internal
pattern-update/rollforward writes — the same `applySetupState`
output the pattern-swap choke point already stamps). A deferred
start minted on behalf of a run that carries an instance identity
— the start a demanded run defers until the piece's execution
family lands — carries that identity in its `bookkeeping` stamp as
ADDRESSING: the start reads that principal's instances, and the
seal resolves its scoped writes (the defaults setup seeds in the
start's own transaction among them) against the same instances
rather than the wave-level service identity. The stamp still
carries no acting principal (protocol.md §1's "The SpaceServer's
own writes"). A builtin's ending for a request that never
went out (builtins.md §2) is stamped `bookkeeping` the same way,
with the staging run's identity, when it has one, as its
addressing, and seals into the open wave behind the writes that
run's predecessors left pending there. A piece-start
commit that FAILS after start() resolved (the path is
fire-and-forget by design) must SURFACE — loudly logged in every
arm and counted into §7's `structureLoadFailures` on a serving
runtime via the installed observer — never be swallowed: a
swallowed refusal leaves the piece silently running against setup
writes that never landed. The runner stops the piece whose start
failed, and the demand pass had already taken each of its demanded
documents as started, so the observer also PARKS them: every demand
key that resolves to the piece parks as a terminal one watching its
own document and the piece's result doc, and the piece is held as
one whose last start failed, so a key demanded later declines to
start it (`ensurePieceRunning`'s `start-declined` verdict parks that
key the same way) rather than fail the same way once per key. A
commit to the piece's result doc releases the hold and re-arms the
parked keys, as it re-arms a refused root (§7); one that a wave
drained while the pass ran re-arms the key at once instead of
parking it. Its conflict class: bookkeeping writes
are advances that commute, so they REBASE like other
non-re-derivable writes; a rebase that conflicts semantically DROPS
the contribution whole — there is no event to requeue, and the loop
re-derives its bookkeeping next wave (a raced watermark advance is
re-advanced; watermark forgery is the open problem protocol.md §1's
threat model records). Bookkeeping writes conflict when their
document moves past the wave's basis. A scoped-default seed also conflicts
with another tenure's or a client's write that its replica had yet to see
at seal. It can find a
viewer's instance absent because the replica has not taken the viewer's
first write, and seal its create of the instance into a wave opened after
that write was admitted, where the write sits at or below the basis. The
create cannot rebase, so it is dropped rather than landing over the
write, and the seed runs once more against the viewer's instance loaded
fresh, filling the default's missing fields under what the viewer wrote
(scopes.md §2). A fourth kind is a spec edit here first.

The runner retries a dropped piece start once in place. The settlement of a
bookkeeping contribution dropped whole over a concurrent write it cannot
rebase over names every document it wrote, each with the store's head
when it was dropped, as the settlement of a superseded derivation write
does (below). The retry waits until the
replica has taken each of those commits
(`Runtime.awaitCommitRetryReadiness`). A retry started sooner writes
every document again over what the replica holds, past a commit the
replica has not taken. A client's start that stored a computed document
then loses that document's `value`, and a send that resolves its target
through the document addresses a place no handler is registered for.

**The flag-ON client's speculative-consequence deferred start
(RULED 2026-08-13; the Phase-4 P1-5 flag).** A flag-ON CLIENT's
deferred piece-start transaction minted as a SPECULATIVE
CONSEQUENCE — the start a speculative handler echo's commit
callback mints, carrying the create-only receipt + result wrapper
of that echo — is SANCTIONED to stamp `event-handler` kind with
the firing event's `eventId`, so the speculation overlay diverts
it as the handler consequence it is. Committing it authored (or
stamping it `bookkeeping`, which the overlay does not divert)
would race the SERVING side's own deferred start for the
create-only receipt; a client win suppresses the served navigateTo
entirely — no intent is ever computed — where a handler fire's one
authored act is the event (protocol.md §1's `authored` row; the
MINOR-3 receipt-race pin fails that mutation deterministically).
Scope, not exception: this section's refusal machinery and the
sole-`bookkeeping` rule above govern internal writes at the WAVE
SEAL destination, and the client's start tx never seals into a
wave (no destination is installed client-side — the refusal
paragraph above), so this sentence names the boundary rather than
carving an exception. The serving side's and the OFF arm's
deferred starts keep `bookkeeping`; the rule for wave-seal
internal writes is unchanged.

What decides the stamp is the run the start came FROM, not the
call site that minted the transaction, so every deferred start a
flag-ON client mints carries its originating run's context. The
NAMED-FAMILY start is the one that makes the difference visible:
it sets a piece up once the execution family it waited for lands,
and it mints its transaction afresh rather than from a commit
callback, so under the narrower reading it took `bookkeeping` and
COMMITTED. What it writes is the argument the originating run
computed, which for a speculative run is a value only the echo
holds — a collection whose create allocates a name and stores it
in the member it creates has the served member's stored name
replaced by the client's next allocation, while the collection's
map still records that member under the name the server gave it.
Both speculable kinds reach that start: a handler's echo, and a
derivation instantiating a pattern, which protocol.md §1's
ratified no-creation-carve-out holds to the same rule with no
exception for a transaction a start mints for itself. The whole
run context travels, so the entry retires under the originating
event and a cascade child stays reachable from its root, and the
lookup that finds it walks a transaction's wrappers to the
nearest stamp, as the serving side's wave-context lookup does.

**The bookkeeping-stamped deferred start's refusal arm: catch up
and start (RULED 2026-08-24).** A deferred start that keeps the
`bookkeeping` stamp — the one that commits to the store — can be
REFUSED for a stale confirmed read when the serving side
materialized the piece first (the first-hydration race,
verification-coverage.md OW45 arm B). Under the flag that refusal
is the expected outcome of losing the race, not a failure: the
client treats it as "the server won", waits for the conflicting
documents to arrive (the conflict's catch-up gate plus the named
document's pull), and STARTS the piece from the served documents
through the ordinary load walk — the reactive flow that catches
up with the server. The recovery arm COMMITS NOTHING: it neither
re-commits the refused materialization nor mints a start
transaction of its own, so the speculative-consequence sanction
above — written for the deferred-start transaction — has nothing
to govern there; the load walk's own setup/instantiation writes
keep the sanctioned `bookkeeping` stamp of the piece-start site,
exactly as a reload's do. The OFF arm recovers the same way:
there the participant that set the piece up first is another
client, a second tab of the same user among them, and the client
that lost needs the piece's context as much as under the flag. The
load walk's own instantiation can then be refused in turn, for
reading through a commit of the lost start's run that was refused
or dropped meanwhile; that refusal is retried like a stale read.

- The accumulator is a layered view: store snapshot at the wave's input
  seq + previously sealed writes. Actions run serially per space, so a
  later action reads earlier ones' sealed writes; intra-wave ordering is
  the scheduler's ordering. The input seq is the serverSeq the wave was
  opened at, and any seal opens one when none is open. A wave nothing
  sealed into is discarded at the next cycle's start and again ahead of
  the cycle's own watermark write, so the wave a cycle commits was opened
  at or after its predecessor's commit landed: a seal arriving while that
  commit is in flight (a read probe against the serving runtime) would
  otherwise leave a wave whose basis the loop's own commit has already
  passed, and the next cycle's writes to the documents it touched — the
  watermark advance among them — would be dropped against it. A wave a
  seal did open while the commit was in flight keeps that basis, and the
  commit is noted to it as it lands (AMENDED 2026-10-11): a document the
  wave writes that sits exactly at the commit's seq is rebased to that
  head, which the sink re-verifies, rather than counted as conflicting.
  The wave's contributions read the replica with the commit's writes
  applied, since a run that read them stale is refused at its own commit
  and never seals. With the loop on another thread from the store's
  writer, a commit is in flight for a round trip and seals arrive during
  it as a matter of course. That input
  seq is what the wave CLAIMS its view covers, and the view its
  runs read is the replica's, which can sit below it: a commit admitted
  between a run's reads and the seal that opens the wave is counted in
  the basis and absent from the view. The concurrency rule below is
  what covers the gap: its pure-derivation arm holds a written doc to
  the replica's view at the seal, and its non-re-derivable arm holds
  the run's recorded reads to the store's heads.
- Failure isolation is per action: an aborted tx discards only its own
  writes; the wave keeps the rest.
- A derivation run that read the value of a document its runtime refuses
  (protocol.md §2's grant-scoped read), or one whose actor's grant it is
  still asking for, aborts its tx rather than sealing it. What it derived
  came from an absence that is not the document's state, and sealing it
  would overwrite the instance a runtime that can read the document
  derives. A refusal is the same on every run until the foreign space's
  access list changes, so the abort takes no retry; the run's reads stay
  subscribed, and a change to any other input, or the admitted instance
  landing, runs it again.
- A derivation run that read, through a link, an absent user- or
  session-scoped instance of a document another derivation registered in
  this runtime declares as a write (a builtin's stores included), and that
  writer has not yet run for that instance, aborts its tx the same way: the
  serving loop has not produced that instance yet, so the absence is not
  its state (speculation.md §2's serving-runtime corollary to the scoped
  first-write carve-out). A JavaScript derivation whose run for the
  instance finished without being withdrawn and left it absent, as a run
  whose result is `undefined` does, has produced it, and the read commits.
  "For the instance" is per instance key on a fanned-out writer and any
  run on one that is not; a withdrawn run produced nothing, and a builtin
  writer is owed until it writes. Its read of the instance
  stays subscribed, so it runs again once the instance is produced. A run
  that threw after such a read is withdrawn the same way and its error is
  not reported: the throw came from the same absence its writes did. A
  throw from the run once the instance is produced is reported as any
  other.
- A run that kept the result its output already held, because a document
  it read is still in transit (speculation.md §2, "A served run that read
  a document in transit keeps a result its node already holds"), is not
  withdrawn: it wrote nothing, and its tx commits. The runner marks that
  tx, and the currency index (§3b) is told the run is not clean until a run of the
  node, or the fanned-out instance, commits a result.
- On a client (OFF arm, and speculation in the ON arm) seal == commit /
  overlay-apply as today — one abstraction, two destinations. Anchor:
  `runtime/runner/src/storage/extended-storage-transaction.ts`.

**Mid-wave concurrency rule**: the wave commit CASes PER DOC against
the wave's read basis, and conflict handling is PER WRITE CLASS.
A write's class is determined by the producing RUN's kind — every
write of an event-handler run is non-re-derivable; every write of a
derivation run is a pure derivation write (RULED 2026-08-05).
Re-derivable names who re-arms a withdrawn write, not whether it can be
recovered: the dependency graph re-runs a derivation on its own when an
input it recorded moves, while nothing in the graph points back at an
event, so the wave re-arms a handler's write itself by withholding the
event's mark and watermark advance along with the write, and the drain
replays the event. Both arms recover by running code again; only the
first does so for free. The classes:

- **Pure derivation writes**: a doc whose head advanced past the basis
  (a concurrent authored commit landed mid-wave) has its derived write
  DROPPED from the wave commit. Dropping is sound exactly because
  derived values are re-derivable, and the drop RE-ARMS NOTHING
  (RULED 2026-08-05): the concurrent commit is the next wave's input,
  and it recomputes exactly the runs whose recorded reads it dirties —
  the ordinary dependency path, with no superseded-write mark (the
  ruling note below, which also states the one exception, a commit that
  leaves the doc with no value). Count drops as `supersededWrites`
  (exposed in §7's counters). This class CASes against a second basis
  as well: the
  seq the replica stood at for the doc when the contribution SEALED. The
  replica gap above is when the two differ, and a doc the replica had not
  taken the head of holds a value the derivation that wrote it never saw,
  so committing that write would be the blind derived write this section
  forbids — even where the head sits at or below the wave's basis.
  Recovery is the same as for any other drop: a derivation that read the
  doc carries it in its basis rows, so the arrival of the commit it
  missed re-runs it. A derivation that only writes the doc depends on it
  the same way when its replica held no instance of the doc: such a
  write records a read at the document's root, not recursive, so the
  instance's arrival re-runs the derivation while its own later writes
  beneath the root do not.

  An INTRUSION is what makes that second basis a conflict. A serving
  tenure's own derived commits advance a document under runs still in
  flight as a matter of course, so a view older than the head means
  nothing by itself; the drop needs a commit after that view which the
  tenure's own derived commits do not account for — a client's authored
  write, another holder's derived write, a system commit. A document only
  this tenure writes therefore never reaches the drop, which is this
  section's own reading of a derived document: there are no other writers
  on one.

  The seal is the moment to read the replica at, and the replica is what
  to read rather than the run's own recorded read seqs. Later is a
  different view — the commit step runs after the heads query, by which
  time a frame may have landed and the replica no longer says what the
  run derived from. And the recorded seqs are not that view: a sealed
  transaction has passed its commit-time claim check, which re-reads
  every document it snapshotted, so a run whose replica is current on a
  doc read the content the store holds however old the seq it recorded.
- **Non-re-derivable writes** — `eventWatermark` advances,
  handler-consequence writes, effect intents — are REBASED AND RETRIED:
  re-CAS against the new head, merging at field level (these are
  advances and appends that commute with concurrent authored appends).
  If the rebase conflicts semantically, roll the affected events back
  to unconsequenced (requeue) rather than lose them. events.md §4's
  atomicity survives the retry: the watermark advance and its
  consequences move TOGETHER into the rebased commit, never
  separately. This class CASes against the wave's basis, and an
  `event-handler` contribution is held to its recorded reads as well
  (PROPOSED 2026-10-23, awaiting ruling). Each confirmed read in its
  sealed transaction is held to the store's head at the read's path,
  under the intrusion exemption above: a commit after the read's seq
  that wrote the path and that the tenure's own derived commits do not
  account for makes the read STALE. The check is made again inside the
  store transaction that commits the wave, as every written document's
  head is: the batch carries each contribution's reads, a commit admitted
  between the wave's own check and that transaction stales a read there,
  and the refusal names the read, so that the event requeues alone and
  the wave re-attempts. The reads held are the home space's, as a
  client commit's are: a client's transaction commits once per space it
  wrote, each commit carrying that space's reads, and a space it only
  read gets no commit and no validation, so a read in another space is
  held to nothing on either arm. The reads are what the client arm
  validates, and the replica gap above is why the basis cannot stand in
  for them here: a commit admitted before the seal opened the wave sits
  at or below the basis while the run that read the doc never saw it,
  and the write landing anyway is a blind write computed from state the
  store had already replaced — the shape that lands a handler's
  `set(read + 1)` over a peer's value the serving replica had not taken.
  The pure-derivation arm's view check does not carry here, because it
  is taken on the docs a run WROTE; a handler's reads are what decide
  its writes, and the two need not be the same docs.

  A stale read requeues the event WHOLE, ahead of every per-doc
  disposition — supersession, the basis CAS, and the rebase never run
  for it. The run's output as a whole rests on what it read, and the
  wave cannot tell which write a read decided: a write the firing
  session later overwrote may be the one a fresh read would not have
  made, in favor of one it would, and a patch that commutes with the
  concurrent write on paths may carry a value computed from the path
  that moved. Rebase keeps its place for a contribution whose reads are
  all current and whose written doc moved under it — a blind append or
  increment on a doc the run never read, a bookkeeping advance. Reads
  are recorded per path and checked per path, so a concurrent write to
  a path the run did not read conflicts with nothing.

  A requeued event re-drains once the replica's confirmed seq for every
  doc a stale read named has reached the seq of the commit that made
  the read stale — the catch-up gate. Replaying it earlier would read
  the same replica state, seal the same write, and conflict the same
  way, which is the sustained-traffic livelock this section forbids;
  gated, each lap waits for the delivery of one frame and no longer.
  Nothing bounds the laps themselves: a document written faster than
  the loop replays conflicts on every lap, and `events.staleReadRequeues`
  (§7) is where that shows. A requeue decided at the commit step, for a
  stale read, a semantic rebase conflict, or a write to another database
  alike, carries the order events.md §2 promises: every `event-handler`
  contribution in the wave whose durable entry sits later in the same
  stream requeues with it, an entry the wave appends sitting behind every
  stored one, and the drain holds those entries behind the requeued head
  (events.md §5's arrival-order barrier) until its replay commits. Derivations
  downstream of the withdrawn writes need no fold beyond the read
  closure: the replay's commit dirties the runs whose recorded reads it
  touches, and a replay that writes what the store already holds
  commits nothing, leaving values computed from exactly that state in
  place.

  A run sealed into a later wave can read a pending write of an earlier
  wave that is still to commit. When the earlier wave withdraws that
  write, the replica rejects the later run on its own (a dependency
  cascade): its sealed writes in that space, or, in a space where it
  wrote nothing, the reads its seal handed over. The later wave
  withdraws the run when it commits, as it withdraws one that read a
  withdrawn contribution of its own: an `event-handler` contribution
  requeues and anything else drops, a derivation being re-armed by the
  replica's rollback. Committing it would put writes in the store
  computed from a write that never landed.

**A consequence write the firing session overwrote is SUPERSEDED.** An
event's consequence takes effect at the event's place in the order of
the session that fired it, wherever its commit lands. That session
committed the event and rendered the handler's speculative echo
(speculation.md), so whatever it wrote afterward it wrote over that
echo. After the stale-read check and before the CAS above, each write of
an `event-handler` contribution delivering a durable entry, its reads all
current, is checked against the authored commits of
the entry's firing session — the `firedAt` user and session the run acts
as — after the entry's seq. A patch at or below a path one of those
commits overwrote is DROPPED from the consequence, and so is a whole-doc
`set` or `delete` that one of them rewrote whole. A commit overwrites a
path with a `set` or `delete` (the root) or with a `replace`, `add` or
`remove` patch. The marked splices a commit makes to an array (`pinned`)
overwrite each index the array holds both before and after them whose value
differs, from the first splice's index on: they stand for the per-index
writes of the same change (memory-v2 08-conflict-granularity.md, "Array
writes and the leaf-only matcher"), which replace exactly those indices, and
the store admits them only where that reading is exact. An unmarked splice,
such as the tail splice of the per-index form, overwrites nothing. An element
a splice only appends past the old end, or only drops off the new end, is
overwritten by nothing. A served handler's own array changes go index by
index, as every served wave run's do (its wave batch carries no read set that
could pin an array), so a patch this rule drops is never part of a splice that
also carries a write it keeps. A write that
merges into existing content (`append`, `increment`, and the like)
overwrites nothing. The rule holds
wherever the session's write fell: below the wave's basis, which is
where a requeued or late-drained handler finds it — a run that read the
doc before the write reached its replica is requeued on the stale read,
and its replay meets the write here — or mid-wave, for a doc the run
wrote without reading, where the overlap would otherwise requeue the
event. The event still completes: its other writes, its
consequence mark and its watermark advance ride the wave commit, and
`consequenceOf` names it, so a wave whose consequence lost every domain
write still commits that entry's consequence, and an entry held behind
it (events.md §5) re-drains at that wave as it would behind any other
consequence. The patches it keeps on a doc go through this
class's CAS without the dropped ones. The serving replica settles the
consequence's sealed commit to match: the writes the wave commit carried
promote at its seq, and only the dropped ones roll back. The store ends
where applying the dropped writes at the event's position and the
session's writes on top would have left it, and nothing can have read
a dropped value in between, since it would have committed after the
write that overwrites it. Whatever in the wave read a doc the
consequence lost writes on folds into the withdrawal closure, as a
reader of a superseded derivation write does.

Two cases keep commit order. Both are OPEN, awaiting @seefeldb's
ruling:

- a later write of ANOTHER session, which is concurrent with the event
  rather than after it in any one session's order;
- a consequence write to a path ABOVE the one the firing session
  overwrote — a whole-object replace against the session's write to one
  field — where superseding would take a value merge. It keeps the
  rebase-or-requeue arm above.

An event-delivery processing checkpoint is an internal
`bookkeeping`-stamped write. A terminal error, drop, or
`needs-attention` notice is an `event-handler`-stamped
non-re-derivable contribution carrying that event's consequence and
watermark advance. Sealing a terminal contribution is not durable
success: the serving loop keeps the event's arrival barrier closed
until the closing wave confirms that the complete contribution
committed. A rejected, resolved-error, rebased-out, or refused-wave
notice leaves the entry pending, records its checkpoint or notice-write
failure, and cannot release later events. This contract adds no
same-wave dependent-withdrawal mechanism. A failed processing-state write
re-derives on a later input, activation, or typed recovery wake. A quiet space
does not add a timer solely to retry that write: it remains loudly pending
through the failure counter and warning until one of those valid wakes arrives.

Dropping would be unsound for authored values, which is one more reason
the classes never share a commit. Whole-wave CAS failure is FORBIDDEN
(livelock under sustained authored traffic), as are blind derived
writes (clobber).

A failed commit precondition resolves per owner too. The store checks
a batch's preconditions one at a time inside the wave's transaction and
names each failure by its index; the commit step maps the index to the
contribution that carried it, requeues that contribution when it is an
event handler and drops it whole otherwise, and commits the rest. A
create-only receipt that already exists fails this way, and so does a
value pin (`entity-value-hash`), such as the one CFC commit preparation
takes over a policy manifest it consulted, for any kind of contribution.
The batch carries no confirmed reads, so a value pin is how a
contribution brings a document it read and did not write into the wave's
concurrency check.

A refusal naming nothing the commit step can resolve per owner (no
conflicted document, failed precondition or stale read, and no refused
operation whose writer is a served event) is isolated rather than
retried whole. The commit step groups the surviving contributions into
units, an event with its same-wave cascade as one unit and every other
run as one of its own, withdraws the later half of the units in seal
order, and attempts the rest again: a withdrawn event requeues, and any
other withdrawn run drops and is rearmed after rollback, as a database
deferral's is. Each attempt withdraws at least one unit, so the halving
ends in a commit of what survives or in one unit the store refuses on
its own. The wave then withdraws everything, as for any refused wave,
and reports that unit's served event, which the serving loop holds to
the failed-state budget of events.md §5 as a `commit-finalization`
failure of class `unknown` rather than replaying it in every wave. A
foreign provisioning batch the sink refuses is isolated the same way
among the units whose writes it carries, and a batch that has landed is
not sent again. Once the refused batch carries one unit's writes, that
unit withdraws whole, its home writes included, and the rest of the wave
goes on to the home commit: its served event is held to the failed-state
budget the same way, or ends at once when the refusal is a deterministic
one naming its operation, as a home refusal does.

A home wave commit writes at most one physical SQLite database. After
conflict resolution, the databases the surviving contributions write take
turns: the one that has waited longest goes first, or the first one sealed
when none has waited. Contributions writing only other databases requeue when
they are event handlers and drop whole otherwise, and those databases wait for
a later wave. A derivation deferred this way is rearmed after rollback, whether
or not its inputs changed. The maintenance of an indexed collection makes a
deferred transaction again without counting it as a withdrawal. The withdrawal
closure also removes the readers, same-event siblings, and cascade children of
a deferred contribution before any foreign or home batch commits. Database
instances are distinguished by the database id and the run's resolved scope
key. Multiple writes to the selected instance stay together. A single run or
event writing multiple instances is invalid. A wave holding it with the
selected instance remains subject to the store's transaction refusal.

**Recomputation after a drop arrives by DEPENDENCY ONLY (Q1, RULED
2026-08-05).** A dropped superseded write has no recompute trigger of
its own: basis rows are reads-only, so an intrusion on a producer's
OUTPUT doc that the producer never read re-arms nothing — and the
ruling keeps it that way, with the one exception ruled below. In the
owner's words:

> if it's truly a derived doc, there can't be other writers anyway.
> if it's shared state (which derives can update as well), then it's
> either a non-conflicting operation (push) or more likely it'll
> read the value first and so it will be recomputed because it's in
> the read list — owner, 2026-08-05

Unpacked for implementers: (i) a genuinely derived doc has no
authored writers, so the superseding race does not arise for it;
(ii) shared state that derivations also update either uses
non-conflicting operations or is read-modify-write — and a
read-first derivation carries that doc in its READ LIST, hence in
its basis rows, hence the authored intrusion re-runs it through the
normal affected-graph path; (iii) a dropped superseded write is
therefore NOT re-armed by the drop itself — if a blind-writing
derivation races an authored writer on shared state, the derived
output waits for the next input change (accepted). The corollary is
deliberate: a survivor whose writes were dropped per-doc still lands
its BASIS ROWS — its reads are true, and no recompute-owed mark
exists.

**A drop that leaves the document with no value re-arms its run**
(RULED 2026-11-03). The reasoning above takes the
superseding commit to be the fresh state readers reconverge from. A
client's piece start is an authored commit to a genuinely derived
document that holds no such state: it stores a computed document's
structure, a `result` link and no `value`, and leaves the value to the
serving runtime. When it lands above the view a served run of the
computed sealed on, the run's write is dropped. The run never read its
output, so the commit's arrival wakes nothing, and W moves past a
demanded derivation whose document holds no value. A client previewing
that value keeps its echo for good, since speculation.md §4's arrival
gate has no derived cover to witness, and a writer waiting out the echo
(`speculationSettledFor()`) does not return.

So the settlement of a run whose write was dropped as superseded names
the documents it lost, each with the store's head when it was dropped.
The scheduler waits for the replica to take those commits, because a
run started sooner could read past a value that had not arrived, and
re-arms the run if every one of those documents then exists with no
value (`scheduler/superseded-output.ts`). A commit that wrote a value
keeps the disposition above: the derived output waits for the next
input change. A run writes all its outputs again, so one document
holding a value keeps the whole run from re-arming, and its other
outputs wait with it. Writes of the run that were not dropped commit and
promote in the serving replica as any committed write does, so such a
settlement succeeds and still names the documents the run lost.

The wait does not hold the scheduler's `idle()` open, since a frame may
never arrive and `idle()` must still resolve. So a replica that had not
taken the commit can report idle, and W can pass the commit, before the
run re-arms. A replica that had taken it re-arms the run as the
settlement resolves.

A contribution whose **read dependency is withdrawn** has a separate
invalidation obligation. The accumulator records when its withdrawn-read
closure discards an entire reactive run. Once the replica finishes rolling
that run back, the scheduler re-arms its current, still-registered instance
against the next wave's basis. This covers a read of an unchanged field through
a pending document whose sibling field was discarded: rollback leaves the
read's value equal, so a value-change notification alone cannot recover the
withdrawn result. The retry preserves the run's consumed CFC trigger reads and
does not dirty accepted sibling instances. Removing the action or its scoped
instance invalidates that registration's obligation, including a run whose body
or seal is still pending. A newer sealed publication makes the old withdrawal
inert. A run with no new contribution preserves the outstanding publication's
recovery obligation and keeps its refreshed subscriptions. This settlement
observer is outside the pending-commit barrier that the serving loop drains before committing its wave.

An ordinary write elided against pending state retains internal commit
provenance for that dependency. This applies to raw storage writes, normalized
result values, and preserved output links. Normalization records the actual
compared target, including descendants reached through scoped links and write
redirects. A later run that elides one pending output and
writes another must withdraw if the elided value is discarded. Read-only foreign
spaces carry the same internal dependency into the wave. A derivation that only
elides pending outputs automatically contributes a write-free acceptance
obligation, so a replacement registration can recover the outputs it reused
without inheriting its predecessor's registration. Ordinary read probes,
confirmed-only no-ops, and non-derivation runs do not acquire this obligation.
The basis is conservative at document granularity:
when an older pending layer exists, repeating the transaction's own replacement
can retain that layer's dependency too. Its withdrawal can require one fresh run
even when the replacement did not need the old value. These reads do not create
scheduling subscriptions or CFC value taint. UI-blind writes retain their existing
blind-write behavior;
this provenance does not extend the raw API's CFC attempted-target coverage.

This dependency invalidation does not re-arm a direct output supersession, a
failed foreign writer, or a failed commit precondition. Those dispositions
retain their existing dependency and demand rules. A reader of a failed
contribution can recompute from the rolled-back state without retrying its
failed producer.

**The event REQUEUE above is not events.md §5's event DROP** (T3).
Two different conflict notions share the vocabulary of this section
and must not be collapsed:

| | when it applies | consequence |
| --- | --- | --- |
| REQUEUE (this section) | the handler RAN and its consequence commit lost a per-doc basis CAS — the event is valid, only raced | rolled back to unconsequenced and retried in a later wave |
| DROP (events.md §5) | the handler CANNOT RUN AT ALL — its preconditions are gone (target stream/doc deleted, CAS base unrecoverable) | no consequences; a dropped-event notice on the stream entry, `eventWatermark` advances past it |

(The per-doc DROP of a superseded DERIVED WRITE, first bullet above,
is a third thing again — a write, not an event.) The event-drop
predicate is stated once, in events.md §5; this section cites it and
never restates it. A raced event is never dropped, and an unrunnable
event is never requeued — requeueing one would wedge the stream,
which is the failure `eventWatermark` advancement exists to prevent.

**Multi-space seals** (`.inSpace(...)` provisioning): one tx writes one
space by DEFAULT; a tx crosses only via the explicit opt-in chain —
`.inSpace()` → `optIntoInSpaceMultiSpaceCommit`
(`builder/pattern.ts`) → `Runner.enableCrossSpaceChildCommit()`
(`runner.ts`, commit order `[children..., parent]`) →
`enableMultiSpaceWrites` (`interface.ts`). Opted-in writes are
sequenced at the commit step — foreign authored commits first, home
derived commit after success — per protocol.md §2b (today's
`V2StorageTransaction.#commitMultiSpace()`/`#runSplitCommits()` in
`v2-transaction.ts`: sequential, stop at first failure). The wave does
not close until the
split completes or fails as a unit (same-host store sequencing, not a
network await). Each space after the first is checked again once the
earlier ones are sealed, and an event appended meanwhile to the stream
whose entry the run marks passes that check, as it commutes with the mark
at the wave commit (memory-v2 03-commit-model.md §3.3.4).

Phase 5 SANCTIONED the crossing, and the accumulation gate (RULED
2026-08-14 (c)) survives as its AUTHORIZATION seat: a serving wave
ADMITS a foreign-space write at ACCUMULATION iff BOTH hold —

- the sealing run's context carries the §2b delegated carriage
  (acting identity AND `capabilityRef`, the provisioning shape
  protocol.md §2's server-produced authored row requires on EVERY
  foreign commit); and
- the ACTING identity holds a **structural write grant for the
  TARGET space**, probed against the co-hosted memory server
  (`foreignWriteAuthorityFor`; the wave REFUSES the accept posture
  at construction without an authority probe, so the gate cannot be
  configured vacuous — carriage alone is minted for every acting
  run and authorizes nothing). The one structural grant is the
  target's own ACL document granting the actor WRITE — checked
  mode-independently: this is the serving plane's normative
  fail-closed interim, not the client ACL rollout, so neither the
  service-DID blanket nor the missing-ACL-populated-legacy compat
  arm applies. The actor's home space (the wish bootstrap's target)
  is granted by the OWNER entry its genesis ACL names; the space DID
  equaling the actor's grants nothing by itself. A space no store
  holds grants nothing either: a space exists once its genesis ACL
  commit lands, and a served `.inSpace()` creates its target before
  the handler re-runs, so a write aimed at a DID with no store names a
  space nobody created. The probe checks the space NAME is a
  well-formed DID and never materializes a store itself, so a
  carriage-bearing write to a garbage or uncreated space refuses here
  rather than provisioning one. Per-DOC grant RESOLUTION stays the
  OW13 owed hardening.

A carriage-less foreign write — the lunch-wall class: a run resolving
against the SERVICE identity's ambient state — and an UNGRANTED one —
an actor reaching for a space it holds no authority over — both
refuse at the seal sink, action-scoped (that action's tx fails loudly
and is counted into §7's `foreignWriteRefusals`; its already-sealed
spaces withdraw per this section's failure isolation) while the wave
commits everything else. The commit-step foreign-engine resolution
(the serving loop resolves the wave's foreign co-hosted engines ahead
of the commit step) keeps the sink's delegated validation as
backstop, and is itself failure-ISOLATED per space: a foreign engine
that cannot resolve fails exactly the contributions targeting it
(events requeue and replay; derivations drop to recompute-on-demand;
counted into §7's `foreignEngineFailures`) while the wave commits the
rest — never a loop failure, so one misdirected crossing can never
park the HOME space. The producers the gate admits: `.inSpace`
provisioning handlers (the event's acting principal + grant), and
per-demanding-identity wish resolution — a demanded run acting as its
demander (scopes.md §5) whose home-space bootstrap writes ride the
same crossing (builtins.md §5 carries the register row; RULED
2026-08-14). Some bookkeeping writes are made once the run that
triggered them has ended. Each crosses on that run's carriage, which
its caller passes explicitly. They are the compile-cache and program
writeback into a piece's own space, and the `agent` effect's index
entry in the requester's home space (builtins.md).

A commit precondition is part of the write it gates. A foreign seal
that carries only preconditions still lands a commit in the foreign
store, which takes a seq and a commit row and wakes that space's
subscribers, so the gate holds it to the same carriage and grant as
any other foreign write. A run that only observes a foreign document
does not seal one. The CFC boundary's consultation of a module-policy
manifest is such an observation: it adds no precondition to the commit
(CFC spec §4.4.1 as commonfabric/specs#109 proposes; the ruling is
pending), so a run that reads a policy-labeled value in another
space commits to its own space alone.

**No run writes an access list.** The wave commits engine-direct, past
the memory server's INV-12 check (`09-invariants.md`), and nothing on
this plane checks an ACL write's shape or the acting user's level, so
the seal sink refuses a transaction that writes a space's ACL document
(`of:<space>`), home or foreign, in every memory ACL mode. The refusal
is action-scoped like the foreign-write gate's, and deterministic. For a
run delivering a durable entry, the scheduler seals it as the entry's
error consequence and the wave requeues nothing for it, so the entry
carries the error and the stream moves on. An in-process run (an LT1
copy) has no entry to carry the error, so its event requeues as for any
failed seal, and the durable entry, drained later, meets the same
refusal. Two backstops sit behind the seal for a batch
that reaches the commit step anyway. The engine's `derived` admission
refuses a commit carrying such an operation (protocol.md §2), and the
sink refuses a foreign batch carrying one, each naming the operation.
The wave attributes a named refusal of its home batch to the one event
that wrote it, as it does a row-label refusal; a foreign batch's
refusal is isolated to the event whose crossing it refuses, which
withdraws whole and ends as the home refusal's event does, while the
rest of the wave commits. A served `.inSpace()` target's genesis is untouched by
all of this: `Runtime.createSpace` signs it as the new space's own key
over an ordinary session of its own, which reaches the space's owner
where the host has a route (protocol.md §2b), never through a wave.

**A handler changes an access list through the memory server.** The
one sanctioned path from a served run to an access list is
`grantSpaceAccess()` and `revokeSpaceAccess()`
(`docs/features/space-access-changes.md`). The run stages its changes
on its transaction rather than writing the document. The seal asks the
co-hosted memory server to decide them (`checkServedAclChange()`):
the memory server applies them to the list it holds and admits the
result as it admits a session's commit of the list, with the event's
actor as the principal (INV-12's shape, the genesis rule, the actor's
`OWNER`), and resolves the run's grant, `event-consequence:<eventId>`,
against the entry the run delivers, which the actor must have fired.
Only a handler run delivering a durable entry, carrying the delegated
carriage of the actor each change was made as, passes. A refusal is
deterministic and takes the path of the refused write above: the
entry carries the error, and nothing of the run reaches the wave. At
the commit step each surviving contribution's changes commit FIRST,
in seal order, before the foreign provisioning batches and the home
batch, so the outbox rows the home batch writes are delivered after
the change. Each is an authored commit of the list alone under the
run's delegated carriage, enveloped by the holder session and checked
again by the memory server (`commitServedAclChange()`, through the
sink's `commitSpaceAccessChange()`): the host's own, or, with a route
and a space other than the home, the owner of that space, as a
`served` `acl` (04-protocol.md §4.3.12). A change refused there, for a
list changed since the seal, requeues its event, and the replay's seal
decides it afresh. A change that landed stands whatever the wave does
next, as a landed foreign provisioning commit does; the replay finds
nothing left to change. A speculation-stamped run, a flag-ON client's
echo, stages its changes and commits none (events.md §7: an echo
commits only the event).

## 3e. Pattern updates

The SpaceServer owns the pattern-source watcher and the hot-swap. The
two halves have different owners. FOLLOWING a piece's source origin
belongs to whoever STARTS the piece (piece-source-lifecycle.md): a client
that runs the piece follows the origin when it opens it, and the serving
runtime follows it before its first start of the piece in a tenure — the
demand pass's structure load and a served event's auto-start alike — and
before it first leaves unstarted a demanded root the store can serve that
rests on the piece (§1, "A root the store can serve"). Such a root stays
unstarted while the follow runs and after it where the origin has not
moved; where the piece adopted new source (`updated`) the root is loaded,
and the piece starts on that source. Both
start through `ensurePieceRunning`, whose `originFollowed` option the loop
answers: a piece that records an origin the tenure has not followed is not
started, its demand key stays pending and its served event defers, and the
loop runs the follow BESIDE its cycles rather than inside one. The pieces
an event's piece takes its inputs from, which its auto-start starts first
(runtime-mapping.md), are answered the same way, and a follow still owed
for one of them defers the event as the piece's own would. So are the
pieces enclosing a piece the demand pass starts, which it starts first, and
a follow still owed for one of them leaves the demanded root pending. The
reconciler's compile seals the candidate's closure into whatever wave is
open when it finishes, and its adopting write is a direct commit (below)
that would read that closure, so the reconciler waits for every wave open
at that point to commit (`Runtime.sealsCommitted`, which the SpaceServer
installs) before it commits; a cycle awaiting the follow would wait on its
own commit. A follow that completes counts from the next cycle's head, so
every start a cycle asks about gets the same answer, and that cycle starts
the piece on the adopted source: a first start is deferred by at least one
cycle, and by the compile when the origin moved. A terminal root a commit
re-armed, whose retry is declined for the follow, holds W below that commit
until then, and a settle does not wait to retry it meanwhile, since every such
retry would be declined the same way. A served event deferred for
the follow spends none of the drain's deferral budget and arms no backstop;
the follow's completion owes the re-scan. A follow that fails, or an origin
that cannot be reached, leaves the piece to start on its stored source, as a
client's open does. The tenure follows each piece once; a release the
deployment serves during a tenure reaches a piece the tenure already started
only as it reaches a client's running pieces, and a deployment restarts the
process, so a release's tenures begin after it. A client that replicates
views under server execution runs no piece and follows nothing, the space
root included; the serving runtime is the opener of every piece it serves.
Tenure activation owes its space the EXISTENCE of a root, without following
that root's source; the root's origin is followed on the first start of the
root, as any piece's is. A root the activation creates is recorded as
following its origin, since creating it ran what the origin offered
(piece-source-lifecycle.md), so that first follow writes nothing where the
origin still offers the same source. A served wish explicitly opens the runtime-supplied
sidecars it needs through `openSidecarSurface` and `SourceReconciler.open`;
existing sidecars follow their origins on that open. The SWAP is the
server's: a pattern-pointer
write is an ordinary authored input that dirties the piece, the swap is
the server reacting to it, and the swap's setup write stamps the
`bookkeeping` kind and enters the wave
(§3d). Because a sealed setup can still be WITHDRAWN at the wave
commit, the swap replaces the running graph only after DURABLE
acceptance — on withdrawal the old graph stays (old-graph-plus-new-
pointer is a coherent not-yet-swapped state; the reverse is the
broken-setup class). The pointer write itself stays authored-class
under the writing principal. A served source update (the `setsrc`
lifecycle verb, [server-pattern-lifecycle.md](../../features/server-pattern-lifecycle.md))
moves the pointer in a setup transaction that COMMITS DIRECTLY to the
store rather than sealing — the serving loop's own derived-class commit,
serialized with the wave's seals, its own read set validated by the
store as a client commit's — because module-loading.md lets update
authority publish only from a transaction that commits to storage
itself. A wave open at that commit takes a contribution sealed AFTER it,
whose reads of the docs it wrote saw the commit, as having observed them
(§3d's conflict set exempts them for that contribution, and the sink
holds the store to that exact head), so the swap's first derivation
under the new pattern lands in the same cycle. Root creation and explicit wish-sidecar opens
fetch system source through the serving runtime's API URL, the deployment's
public origin, over the runtime's fetch, which a toolshed with
`API_INTERNAL_URL` set points at its own listener (verification-coverage.md
OW55); root ensuring adds no source-following probe for an existing root,
whose origin the first start of the root follows.

## 4. Effectful nodes: memoization contract

For `fetch*`, `generate*`, `sqlite*` (the §3.5 effectful class):

- **Memo key** = stable hash of (builtin id, canonical JSON of the
  resolved request inputs — after cell dereference, before any network
  activity). Canonicalization: sorted keys, no undefined, links by entity
  id + path.
- **Storage**: the result is an ordinary cell commit; the memo key is
  written alongside the result (same doc, `requestHash` field). A builtin
  may also write this field with `pending: true` to select the current
  request; that marker alone is not a stored result. No new tables.
- **Hit rule**: if the recomputed key equals the stored key and a settled
  result or error is present, the stored result IS the node's value — no effect fires. This is what makes
  restart-recovery safe: recompute pure nodes, re-derive keys, reuse
  results.
- **Miss rule**: enqueue the effect on the outbox with the key AND
  the run's identity carriage — the result-cell address including
  its instance `scope_key`, plus the run's acting identity where it
  had one, plus the run's CFC LABEL BASIS (FP6, RULED 2026-08-03;
  RULED 2026-08-05 STRUCTURAL: the carriage carries the basis
  reference, and the completion's writeback re-reads the request
  inputs so labels derive from the basis AS IT STANDS at writeback,
  never from a frozen at-seal snapshot).
  The completion commit is derived-class, so it carries
  protocol.md §1's annotations like any other — but it never passes
  through §3d's sealing (the run is long over when the response
  arrives), and the memo key cannot supply them (the instance is
  hashed in, not recoverable), so the outbox entry is the only
  carrier. No unstamped gap opens here: the completion commit's
  identity annotations are sourced from the carriage captured at
  the ORIGINAL run's seal — necessarily stamped, per §3d's refusal
  — so completion commits inherit stamped provenance transitively,
  and no unstamped derived path exists (clarification, adjudicated
  2026-08-05, vetoable). The completion WRITE's labels derive from
  the carried request basis — an external result inherits its
  request's confidentiality; results are never default-unlabeled. On
  completion, commit result + key in one derived-class commit and
  inject the result-cell dirtiness IN-PROCESS, post-commit — the next
  wave consumes it directly. The subscription's copy of the completion
  commit is an ordinary self-echo and is skipped (§3). A crash between
  completion commit and consumption is covered by recovery: the basis
  index shows the consumers stale against the result doc's head (§6).
- **In-flight dedupe**: one outstanding effect per (key, result
  target) per space; the target includes its resolved user/session instance.
  A second miss on the same (key, target) attaches to the in-flight effect.
  Before dispatch, each accepted attachment retains its own release check.
  A synchronous release refusal selects the next attachment under that
  attachment's captured run context. Once an attachment dispatches, the key
  deduplicates until its work and readable completion retire; a thrown error
  or rejected work promise does not select another attachment.
  Completion acceptance follows the currently selected request in that
  instance, so A→B→A may reuse the original A without accepting a stale B. Two DISTINCT result targets
  carrying byte-identical inputs are two distinct requests, and
  each egresses (RULED 2026-08-13; the earlier per-key-only
  wording promised a cross-target sharing that §4's own miss
  rule — exactly one result-cell address per entry — could not
  deliver). A response-sharing layer (one egress fanned to N
  per-target writebacks, restricted to idempotent-marked
  effects) remains a possible future optimization, not an owed
  item.
- Failures commit an error-shaped result (the existing builtin error cell
  conventions) with the key, so retries are input-driven (inputs change →
  new key), never timer-driven loops.

FORBIDDEN: re-firing an effect whose settled stored result has a matching key; effect retry
timers inside the loop; a "pending effects" table (the EFFECT half of
the outbox is
process-local; on crash, missing results are re-missed from keys —
the durable rows of §5 carry APPENDS, never effect state).

## 5. The outbox

- EFFECT requests: a process-local queue of (space, memo key,
  request, authority
  handle, label basis + identity carriage — §4's miss rule: the
  result-cell
  address with its `scope_key`, the acting identity where the
  run had one, and the run's CFC label basis (FP6, RULED
  2026-08-03; structural per the 2026-08-05 ruling — the basis
  reference rides the entry and labels re-derive at writeback)
  so the completion write's labels derive from its
  request's — an external result inherits its request's
  confidentiality. Process-local is SOUND here: a crash re-misses
  the effect from memo keys (§4, §6; at-least-once, already ruled).
- **Cross-space event appends are DURABLE (FP1, RULED
  2026-08-03).** Their entries are engine-table rows written INSIDE
  the emitting wave's own store transaction — the basis-row
  carriage pattern, sanctioned in protocol.md §7 — and DELETED on
  delivery-ack: a queue that empties, never history, so the
  no-per-run-persistence lesson holds. A row carries the event
  (payload bounded by the event, never graph-scaled) plus the
  acting
  identity (`actingPrincipal` + `actingSession`) + `capabilityRef`
  that the target's admission validates and stamps `firedAt` from —
  actor inheritance crosses spaces through exactly this carriage
  (events.md §2). Activation re-sends pending rows (§6 step 5);
  the target's `eventId` horizon keeps processing exactly-once.
  This closes the crash window between wave commit and delivery
  that a process-local append queue could not survive.
  **Delivery path.** A row is delivered as a `served` `append` on
  the target's routed session (04-protocol.md §4.3.12) over the
  host's route to each space's owner
  (`SERVER_EXECUTION_OWNER_ROUTING`, on by default,
  [owner routing](#2-the-lease-single-deriver-operationally)),
  which the owner admits exactly as its own host's delegated
  append; the host keeps one such session per target space for as
  long as a tenure uses it, and replaces one the owner ends, so a
  session an access-list change revokes is opened again for the
  next attempt and admitted against the list as it then stands. A
  host given no route delivers the row as a delegated append on its
  own memory server. The owner's `refused` answer is LT4's
  deterministic rejection, which writes the failure notice in the
  source, and so is a deleted target, whether the owner refuses the
  session's open for it or revokes the open session with it;
  `unavailable`, `internal`, a transport failure, the close of a
  session revoked for any other reason, and a refusal of the open
  under the target's access list, which a later grant can lift, are
  transient, and the row is kept for the next attempt. The pattern-lifecycle handler's
  registration delivery into a space the verb did not run in takes
  the same path, and watches the stream document on that session
  for the event's outcome where it watched its own server's
  admitted commits.
- `.inSpace` provisioning rides NEITHER queue today: its foreign
  commits are SEQUENCED at the wave commit step — foreign-first,
  home-after-success, stop-at-first-failure (protocol.md §2b) — so
  a crash between the halves leaves the event unconsequenced and
  the deterministic replay converges. With a route, each foreign
  commit is a `served` `commit` the target's owner applies and
  reports (§2b), awaited at that same step. Outbox carriage is its
  sharded-future form only (§2b's closing note).
- At-least-once; for effects, idempotence comes from the builtins'
  request-hash guards — the claim-time completed-request check (a
  stored hash matching with a result/error present is never
  re-claimed) and the write-time hash re-check — plus the completion
  committer's all-no-op short-circuit (RULED 2026-08-05; the earlier
  "a duplicate completion writes an identical key and is a CAS
  no-op" wording described a mechanism the completion path does not
  have). Completion commits deliberately carry `basisSeq = NOW` — no
  per-doc CAS re-verification; a concurrent intrusion on the result
  docs surfaces through the hash guards re-reading current state —
  and the outbox's READABILITY-GATED in-flight retirement closes the
  race the guards alone cannot see: the effect's key retires only
  when every completion commit's writes are readable by the serving
  runtime, so a stale re-admit of the key dedupes instead of
  re-claiming against unabsorbed state. Readability is IMMEDIATE:
  sealed commits — waves and completions alike — confirm on the
  serving replica at verdict time, never parked (an engine-plane
  commit's catch-up marker can never arrive, so parking one wedges
  retirement permanently — the completion-visibility wedge; the
  retirement barrier stays as the belt over that structural
  guarantee). And completion writebacks commit AUTHORITATIVELY:
  their memo-state writes go through even where the replica's
  optimistic view — possibly a doomed sealed overlay a later wave
  supersede-drops (§3d) — calls them no-ops, so a drop can never
  tear the stored hash from the result it serves; the all-no-op
  short-circuit above accordingly fires only for genuinely
  write-free writebacks, and identical re-asserts are idempotent at
  the store. For appends, idempotence is the `eventId` dedupe
  horizon.
- When several accepted contributions to one document share a
  wave sequence, their settled local value includes every contribution in
  local sealing order. Local promotion also preserves that order between
  verdicts, including in the view that excludes speculative pending layers.
  An authoritative frame at the same sequence already
  contains the wave's value and prevents replay of accepted contributions;
  a newer frame also takes
  precedence. `memory-v2-wave-promotion.test.ts` covers this boundary across
  space, user, and session instances, including reordered verdict delivery,
  withdrawal, and noncommutative appends. Foreign provisioning groups
  contributions by actor and grant, so one wave can commit several batches
  to a foreign space in a different order from local sealing. Accepted verdicts
  for each space follow that space's server sequence, retaining sealing order
  within each batch. The settled replica therefore matches the engine when
  nonadjacent contributions share a foreign batch.
- Authority: the capability handle bound at wiring time (README §3.8);
  the outbox holds provider credentials via the existing broker; the
  SpaceServer's runtime never sees raw secrets.
- Per-space budget hooks live here (Phase 6 — LANDED): a cap on
  DISPATCHED-but-unsettled network effects (`maxOutstandingEffects` —
  README §3.8's "outstanding LLM calls") and an egress-rate token
  bucket (`egressRatePerSecond`, burst = one second's tokens), both
  `SpaceServerPolicy` knobs threaded from the toolshed bootstrap's env
  (`SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS`, default 16 — the
  LITERAL `0` is the only opt-out to unbounded; an unparseable or
  negative value falls back to the default with a warning, so a typo
  can never disable the production bound — FAIL-CLOSED;
  `SERVER_EXECUTION_EGRESS_RATE_PER_S`, default unpaced;
  `SERVER_EXECUTION_FLUSH_DEADLINE_MS` tunes §3's T_flush the same
  way, and `SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS` the cap it grows to
  after a cut settle). The gate holds DISPATCH only: the in-flight dedupe entry exists
  from admission, so a re-admit during a hold attaches instead of
  double-firing. LOCAL kinds (sqlite-query — no egress) bypass the
  gate. On park/close, held dispatches DROP — the crash-equivalent
  posture (memo re-miss re-fires on re-activation); firing them would
  egress work for a dead runtime. Holds are counted
  (`outbox.budgetDeferrals`, §7) — growth under load is the budget
  working, not a failure.

## 6. Recovery, precisely

On activate after crash or deploy:

1. Acquire lease, read watermark W.
2. Re-mark the dirty frontier from the BASIS INDEX (§3b): a node is
   dirty iff a recorded input seq is behind that doc's current head.
   Recovery is index-guided re-marking, NOT commit replay — own derived
   commits are echo-skipped live (§3), so replay could not re-mark the
   frontier anyway. Subscribe from the head the index scan ran against;
   later commits arrive as ordinary input. Rows whose `entity_space` is
   FOREIGN (§3b's cross-space reads) are judged against that space's
   own co-hosted engine's head (Phase 5); a failed foreign resolution
   degrades to surfacing, never a wedge — correctness rides
   recompute-on-demand either way.
   *What is built:* the activation scan reads the basis rows to count and
   log the stale instances, and seeds no scheduler state from them. A
   serving runtime registers every computation it materializes as never
   run, so each demanded computation of a piece that starts runs. What a
   tenure leaves unrun is decided by the currency index (§3b): a root the
   store can serve is not loaded (§1), and
   `docs/plans/stored-output-currency-clean-slice.md` plans the same for the
   computations of a piece that does start.
3. The first wave recomputes the dirty frontier; memo hits suppress
   re-firing completed effects; memo misses re-fire effects whose
   results never landed. External effects are therefore at-least-once
   across crash or restart (the request may have left the process
   before the crash) — RULED and accepted (owner, 2026-08-02). A
   fired-marker (a durable "request left" write ahead of each effect)
   was considered and REJECTED: it costs a commit per effect yet
   cannot close the window — the marker write and the request can
   still straddle a crash.
4. Undelivered events — stream head past `eventWatermark`, the §1 boot
   check — reprocess (events.md §5); events at/below the watermark are
   skipped by the idempotency rule.
5. Pending durable outbound-append rows (§5, FP1) RE-SEND; a
   duplicate of an already-delivered append dedupes at the target's
   `eventId` horizon. Nothing regenerates an EFFECT request from
   here — those re-miss from memo keys in step 3, by design.

There is NO replay log, NO persisted run observations, NO snapshot of
scheduler state beyond W, `eventWatermark`, the basis index's
ids + seqs rows, and, where the policy keeps it, the currency index's
(§3b — payloads stay FORBIDDEN). Recovery reads the currency index only
to decide which demanded roots it need not load (§1); a store without it
recovers as above. If recovery seems to need more than these, the design
is wrong somewhere else — stop and escalate.

## 7. Counters (implement with the loop, not after)

`events.visibilityBarriers` counts attempts to bring a lagging event view
current: an ordered publication/response, or under the store read-through a read
of the entries document from the store. `visibilityRecoveries` counts matching
identities after those attempts, and `visibilityDeferrals` counts scans that
still stop at a mismatched identity. `deferredRescansArmed` and `deferredRescansFired` count
the backstops an active tenure scheduled and the callbacks that ran, across all
transient drain outcomes. Only a serving tenure arms one: a park clears the
armed backstop, and a deferral reaching a parked tenure arms none, so the
pending entries wait for the next activation's own scan.
`deliveryFailureWakesArmed` and `deliveryFailureWakesFired` are the
delivery-failure backstop's pair — the wake a failed checkpoint arms at its
budget boundary — and that same tenure discipline holds for it. The two `Armed`
counters read differently, because the two backstops re-arm differently: a
deferred rescan with a timer standing arms nothing further, so
`deferredRescansArmed` counts distinct backstops, while a re-derived delivery
checkpoint cancels the wake it replaces and arms another, so
`deliveryFailureWakesArmed` counts the passes that reached the entry rather than
the one wake standing for it. An armed timer can be unnecessary if input wakes
the drain first; these counters do not equate each deferral with an elapsed
timer interval or each cycle with a durable commit.

Exposed via the existing `/api/health/stats` shape, replacing v1's pool block:
`servingLoop: { activeSpaces, waves, wavesBudgetExhausted, exhaustedAdvances,
supersededWrites, authoredSeen, effectAcks, derivedCommits, structureLoadFailures,
structureLoadRefused, structureLoadDeferred, structureLoadStuck, structureLoadTerminal,
structureLoadConfirmationsSkipped, structureLoadRearmed, originFollows,
watermarkClamped,
storeReads, storeRefreshes, unstampedSealRefusals, foreignWriteRefusals,
foreignEngineFailures, warmRequests, watermarkLag, demandArrivals,
undemandedNarrowingRuns, earlyEmitRefusals, routed: {appends, batches,
aclChanges}, demand: {demandedRows,
demandedInstances, demandedInstancesMax, demandedPairs, demandedWriters,
demandedWritersMax, demandRootEnters, demandRootLeaves, notCurrentRearms,
demandPasses, demandPassMs, demandKeysReconciled, ownedDefaultSeeds,
structureRootsPreloaded, pushGrowthWakes, watchWakes, warmWakes}, currency:
{recordsStored, unvouched, judged, servable, refused, servedFromStore,
plainRoots, rearmed, indexWakes, expiryWakes, falseClean, falseCleanUndecided,
pathSpared, pathWhole, pathRowsWhole, pathRowsShortened, pathBytes,
advancePathMicros, carried, carriedRefused, heldUpstream, upstreamAbandoned},
settle:
{series, dropped}, settleAdvances: {count, lastDelta, series, dropped}, events:
{appended, processed, coalescedPerWaveMax, skippedIdempotent,
drainInFlightSkips, failedWithWorker, visibilityBarriers, visibilityRecoveries,
visibilityDeferrals, deferredRescansArmed, deferredRescansFired,
lt1LeftoversPurged, lt1LateSealsRefused, orphanDeliveriesRefused,
handlerNotRunDeferrals, handlerNotRunWaits, staleReadRequeues,
streamOrderRequeues, arrivalHeldDeferrals, originPendingDeferrals,
programWaitDeferrals, loadParkDeferrals,
loadParkFailures, deliveryDeferralsActive, deliveryFailuresActive,
maxAccumulatedDeliveryFailureMs, deliveryFailureWakesArmed,
deliveryFailureWakesFired, needsAttention: {total, byPhase},
needsAttentionSealFailures, deliveryCheckpointWriteFailures, explicitRetries,
dropped}, memo: {hits, misses, inflight}, outbox: {queued, completed, failed,
budgetDeferrals}, lease: {held, lost}, parkedRuntimes: {retained, reused,
discarded, held}, workers: {serving, spare, parked, heapUsed, heapStopped,
running, started, retired, evicted, failed, shared, heapLimited}, actions:
{entries, dropped, droppedMs}, push: {prioritizedSessions,
followerSessions, mixedFlushes} }`
(where the loop runs in workers, the block is every worker's counters taken
together with the last counters of each worker that has closed
(`stats-merge.ts`): counters add, a count of what hosts hold now adds across
the running workers and is nothing for a closed one, a peak is the largest
any worker reached, and the rows of a bounded series are joined worker by
worker and bounded again, so their order is not one clock's;
`workers` is the pool's own, all zero where the loop runs on the main
thread: `serving`, `spare` and `parked` are the workers a space is placed
on, those started ahead of a placement, and, among the serving ones, those
whose hosts hold only parked runtimes; `heapUsed` adds the JavaScript heaps
the workers' heartbeats last reported, in bytes; `started`, `retired`,
`evicted` and `failed` count workers spawned, closed once vacant, closed
while parked for the parked-worker cap or the heap budget, and failed or
killed; `shared` counts placements that joined a worker already serving
another space at the cap; `heapLimited` counts the workers, among the
failed, that reached their heap limit, and `heapStopped` is how many spaces
are on no worker now because a worker they were alone on did; `running` lists
each worker whose run beacon showed a run holding its thread at the
watchdog's last check: its spaces; where the worker has named the run, the
run's space, its action id (the key `actions` lists the action under), its
name and piece, and the event of a served handler's run; how many checks in
a row found it; and the reads it had made (§2, "The watchdog"). A run still
going, which `actions` has no row for yet, shows there; §1's Workers;
`actions` lists up to 50 of the actions the serving runtimes spent the most
wall time on, fed from each completed run's `scheduler.run.complete` marker and
ranked by total time: a host tracks at most 512, a run of an action with no row
takes the cheapest action's row only if it alone took longer than that
action's total, an action that loses its row starts a new one when it runs
again, and each host reports every row it tracks, so the bound of 50 applies
once, to the process, after the rows of one action of one space from several
workers are taken together; `dropped` counts the rows given up and the rows
past the bound, and `droppedMs` their time and that of runs no row took
(`action-costs.ts`); a run is counted when it ends, so an action whose run is
still going has no row;
`parkedRuntimes` counts the runtimes idle parks kept, those a successor
tenure served with, and those disposed unused — expired, evicted, tainted,
or turned down at activation because the store head moved — with `held`
the number kept now; §1's Parking;
`structureLoadFailures`/`structureLoadDeferred` count demanded-structure loads
that threw / could not land yet — never-a-piece id classes are EXCLUDED from
piece demand and count nothing, RULED 2026-08-07; `structureLoadFailures` also
counts a piece-start commit that failed AFTER its start resolved (the §3d
piece-start site's surfaced fire-and-forget failure, stage P2-F), whose
demanded documents then park until a commit to the piece re-arms them, each
counted in `structureLoadRearmed`, and no start of it is tried for another
demanded document meanwhile;
`structureLoadRefused` counts the loads a start refused because the piece's
stored setup is a record of another build that numbered its cells holding state
differently (`PieceStateMovedError`, `docs/specs/computed-cell-identity.md`), on
the start's first commit or a retry. A root the demand cycle refused parks as a
terminal one does, until a commit to it re-arms it, and is re-armed at once
where such a commit landed while the refusing pass ran;
`structureLoadStuck` counts roots whose CONSECUTIVE-deferral streak crossed the
space server's stuck threshold — once per crossing, with a WARN naming the space
and root at the crossing and at each doubling of the streak — so a
forever-parked root (a demanded piece whose program docs never materialized,
verification-coverage.md OW46) is a health-stats fact instead of an
undifferentiated share of the per-attempt `structureLoadDeferred` aggregate; the
streak clears when the root starts or terminalizes;
`originFollows` counts the origins the tenure followed before a first start
(§3e), completed follows whatever their outcome, so a demanded root whose
`structureLoadDeferred` grows while this does not is waiting on a follow that
has not completed; a deferral for the follow adds nothing to the root's stuck
streak, since every demanded root of a cold space waits so while a release
compiles;
`structureLoadTerminal`/`structureLoadRearmed` carry the demand-cycle terminal
state. A root with no pattern metadata is confirmed before it parks, and the
co-hosted engine — the authority the serving replica syncs from — answers first.
It is read at the chain termini the attempt resolved, the demanded instance's
and the scoped-to-space fallback's alike, at the instance the replica itself
resolves their scope to. A pattern pointer it holds at none of them is one a
second traversal could not read either, so the attempt's verdict stands and
`structureLoadConfirmationsSkipped` counts the traversal not taken. A pointer it
holds means the replica read behind the store, and a terminus it cannot be
addressed for from here — another space, a scope the tenure's session cannot
key, a closed database — is a question it does not answer: both confirm by a
second owning-result traversal, including the scoped-to-space fallback. Each
traversal syncs the complete addresses it reads; cycle detection distinguishes
scopes. Confirmation does not subscribe to additional addresses formed by
combining observed IDs with other scopes. A confirmed root parks terminal,
counted once, and a commit touching an observed document re-arms it. Admissions
racing either traversal invalidate a no-metadata verdict when they touch an
observed document; pending foreign novelty hidden by a sealed write also
prevents terminalization. These invalidated attempts count as deferrals.

The retry follows frame application within the settle loop. Its structure load
and demanded derivations finish before the watermark covers the triggering
input. A shadowed retry waits for the replica's shadow-flip signal, allowing
the wave to commit the sealed writes that make its input visible. The load pass
runs under §3's flush deadline and is single-flighted across cycles of one
tenure. Demand departure drops terminal decisions; a new tenure starts its own
pass. Park cancels structure loading at its next asynchronous boundary, before
any subsequent piece start. Completion from a parked tenure cannot publish a
terminal decision; park does not wait for unresolved pattern loading.
`exhaustedAdvances` counts exhausted cycles whose committed wave still
advanced W by §3's prefix coverage, a subset of `wavesBudgetExhausted`: an
exhausted cycle outside it carried no watermark movement. `watermarkClamped`
counts
non-exhausted cycles whose foreign-write shadow floor is below an input batch
head above W. An event-visibility floor can constrain the same cycle, so the
counter does not isolate the marginal effect of the shadow floor. The shadow
clamp covers inbound foreign novelty still hidden by a parked own write; it
is honesty, not failure,
and lifts by itself; `events.staleReadRequeues` counts events requeued at
the wave commit for a stale recorded read (§3d), once per requeue, the
later entries of the stream folded in behind one included — a count that
climbs on one stream names a document written faster than the loop
replays the handler reading it, which the catch-up gate bounds per lap
and nothing bounds in total; `events.streamOrderRequeues` counts events
requeued at the wave commit because an earlier entry of their stream has
its consequence neither in the store nor in a contribution the wave sealed
before theirs (events.md §2, "Ordering"), each of which is delivered
again, the later entries such a requeue takes with it not included;
`storeReads` counts the engine reads that the store
read-through posture (§1 plane (a)) performs for serving replicas, and
`storeRefreshes` counts the held documents it re-reads off the feed, both
zero while the posture is off; `unstampedSealRefusals` counts write-carrying
transactions refused at the seal by §3d's unstamped refusal —
structurally ZERO when every server-side commit path declares its
run context, so any non-zero count names an undeclared commit path,
the class that wedged the resumed list builtins' recovery seeds
until they stamped `bookkeeping`; `foreignWriteRefusals` counts §3d's
accept-gate refusals — carriage-less AND ungranted foreign writes,
both action-scoped; `foreignEngineFailures` counts commit-step
foreign-engine resolutions that failed and were isolated per space —
a growing count names a foreign store that persistently cannot open,
never a home-space outage; `warmRequests` counts explicit warm
requests issued — one per foreign provisioning batch a wave durably
committed (§1's third activation trigger, RULED 2026-08-21) — so a
provisioning flow whose target never derives its staged setup is
diagnosable from the issue count against the target's activity;
`routed` counts the crossings sent to another space's owner through
the deployment's route (§2), by kind and
once the owner answered — the outbox's event appends, the wave's
foreign batches and its access-list changes into other spaces — so a
deployment reads there whether routing carries its crossings: zero
with the route off, and on a process every crossing of which stays
home) (`effectAcks` counts
effect-channel ack writes, so the
§3 amplification metric is computable from counters alone —
`settleAdvances` counts S1's drain-settle quiescence advances (RULED
2026-08-19, protocol.md §4; count, lastDelta, bounded series of
{space, from, to, at}) and is what amplification/settle arithmetic
subtracts, since each advance mints one designed advance-only wave at
a quiescence transition, split from the per-input `settle` series so
W4's settle metric can exclude those waves;
`outbox.budgetDeferrals` counts Phase-6 budget dispatch holds — §5;
the `push` block is the memory server's Phase-6 push-priority
counters (protocol.md §3), nested under `servingLoop` in the health
route so the OFF-arm response never changes shape —
`push.prioritizedSessions`/`push.followerSessions` count sessions
EVALUATED per group in mixed batches, frame or no frame: an ordering
witness, not a delivered-frame metric). Every
Phase gate in the plan reads these counters; tests MUST assert on
counters, not logs.

The (d′) `demand` block (stage-C design build W1, 2026-08-19) is the
demand-model accounting after the demand walk was deleted — so there is
NO `walkRuns` counter, and its absence is the structural witness (a
`demand-walk:*` action anywhere in the graph fails the T9′ pin).
`demandedRows` is the closure the last pass saw (rows =
⋃ `session.trackedIds` over the space's client sessions, service
excluded); `demandedInstances`/`Max` the distinct registry keys and
their peak; `demandedPairs` the total (instance key, demanding pair)
entries; `demandedWriters`/`Max` the standing demand-root set (the
`isDemandRoot` disjunct, §8's bracket) and its peak; `demandRootEnters`/
`demandRootLeaves` the ACCUMULATED root transitions across the space's
whole life (they are held on the space's stats, not read from the
current runtime's counters, which zero on a reactivation);
`notCurrentRearms` the per-key not-current-for-pair re-arms (B7's clean
bit); `demandRootEnters`/`Leaves` fold the delta SINCE THE LAST FOLD, so
a transition the registration/unregistration hook fires BETWEEN passes is
counted, not lost to a pass-start snapshot (W1 review MINOR-2);
`demandPasses` the pass count and `demandPassMs` the pass's total WALL
time — which INCLUDES the awaited structure-load segments
(`ensurePieceRunning`) for first-demand/pending root keys, NOT only the
reconcile (the reconcile does no per-row engine read; the label is wall
time, review MINOR-3);
`demandKeysReconciled` the instance keys the passes reconciled, accumulated
over the passes whose reconcile completed, so a pass that throws partway adds
nothing.
`currency` counts the currency index (§3b), and is all zero where the
policy keeps none: `recordsStored` the piece records the loops sent to the
store; `unvouched` how many of those were of a piece the loop could not
vouch for, by reason (§3b); `judged` the roots put to a judgment; `servable`
the roots a judgment found the store could serve (§1), and `refused` the
ones it could not, by the first reason found;
`refused` holds one reason the judgment does not return, `stale-upstream`:
the roots a `skip` loop loaded that a judgment found stale only upstream,
which a `start-upstream` loop would have held (§1), counted under no other
mode;
`servedFromStore` the roots the `skip` and `start-upstream` modes left
unloaded on it, once each time a root is first left; `rearmed` the roots so left that were then
loaded, because an input marked the piece or a session's demand reached an
instance it does not vouch for; `plainRoots` the roots a judgment found
plain (§1), under every mode, which the `skip` and `start-upstream` modes
park without a load and `record` loads; `falseClean` the pieces the index held
clean that wrote an instance they answered for again, to a value other than
the one it held, with no input of theirs changed, each one a judgment that
would have served a stale value. An instance a slice vouches for at its own
key counts whichever derivation wrote it, and a slot it decides at another
key counts where each revision of the slot since is attributed
(protocol.md §1) to a run at the slice's key and the record being stored
names the slot as one the slice decides. An input changed where a commit
above its read row is ahead of the row (§3b), and a commit no derivation
made to an instance the slice vouched for prompted the write where it is
ahead of the vouch row. `falseCleanUndecided` the pieces that would have
been counted in `falseClean` but for an input whose revisions above its row
pass the bound on what is read of them, which the count cannot decide.
`pathSpared` the rows an advance found a revision above that it was not
ahead of; `pathWhole` the instances an advance found with revisions above
the cursor that touched every path, counted where a row behind them names
paths, by the reason of the newest such revision: `set`, `delete`, `first`,
`root-field`, `unreadable` or `revisions`; `pathRowsWhole` the read rows
stored with no paths, `root` for a deep read of the document's root, a row
whose deep paths the bounds shortened to it among them, and `none` for one
the record named no paths for; `pathRowsShortened` the read rows
stored with a path shortened to fit the bound of 8 paths and 256 bytes a
row; `pathBytes` the bytes of paths stored in read and vouch rows; and
`advancePathMicros` the time advances spent reading what revisions wrote
and deciding rows by it. The memory server hands each of these to the
space's loop with the next answer to its advance, store or judgment, for
the advances made on any request for the space; `indexWakes` and `expiryWakes` the times
the loop was woken to judge a root it had left unloaded, or a piece that
runs and is stale upstream, because the index changed from outside the loop
or a slice's record expired; `carried` the
rows of demand the loops offer to carry into other spaces now, and
`carriedRefused` the rows a space they were sent to refused (§3b), both
zero under `skip`;
`heldUpstream` the roots a `start-upstream` loop left unloaded because what
the store held of them was stale only upstream, once each time a root is
first held, and `upstreamAbandoned` the pieces, each one whose slices hold a
root or one that runs, that the loop gave up waiting on what is upstream of
(§1); both stay zero under `skip`.
`ownedDefaultSeeds` the (piece root, demanding pair) seedings the passes
completed — the ARRIVAL SEED: a pattern-owned cell declaring a default at a
scope narrower than its result (scoped-cell-instances.md, "A pattern-owned
cell narrower than its result starts from its declared default for each
actor instance") is seeded in a demanding pair's instance when the pair's
demand for a loaded root arrives and reaches that instance, as the piece's
start seeds it for the identity the start runs under. A viewer whose runtime
runs none of the pattern never starts the piece; without the seed its first
write into such a cell would create the instance holding that one field
alone. A view writes only a cell it renders, and rendering one watches the
viewer's instance of it, absent or not, so the instance is in the pair's
demand before the first write. A piece the pair reaches only for its values,
as a list card's link reaches the piece it shows, is seeded nothing for it.
A node run for the pair that reads an instance the seed passed over reads the
default the cell declares: a derivation through its argument schema, and a
SQLite query through the schema its parameter's link carries
(sqlite-builtin/01-api.md).
A pair whose demand later reaches a cell an earlier seeding passed over has
the root seeded again, which counts as another seeding. The pass awaits the
seeds ahead of the arrival re-arm, so a node re-run for the arriving demander
reads the seeded instance.
The pass reads the demand set per session (`demandForSpace`): the memory
server keeps each session's share and hands back the same object until a
write to that session's watches, views, delivered entities, graph misses, or
tracked set replaces it, and the SpaceServer keeps the shares it last read.
A session whose share is the one held costs the pass one comparison, a
replaced share is compared row by row, and only the keys whose rows changed,
with the warm keys captured since the last pass, are reconciled against the
registry — so a pass over unchanged demand with no new warm key reconciles
nothing and adds nothing here, and the transitions a pass makes are the ones
reconciling every key would make. The first pass of a tenure, and the pass
after one whose reconcile threw partway, reconcile every key;
`structureRootsPreloaded` counts the root-document addresses the pass requests
TOGETHER before those segments run — the instance a demand names and, for
every scoped demand, the space instance as well. A segment syncs that space
instance only when the scoped read finds no pattern pointer and starts
nothing, which the pull cannot know in advance, so a scoped root whose own
instance resolves has one address requested that its segment never syncs.
Issuing them in one pull is what lets the replica's refresh queue coalesce
them into a single `session.watch.add` rather than one per address inside the
settle. It is counted per address requested per pass, and most requested
addresses are already watched and cost no round trip, so it runs well above
the adds the pull saves. The pull is also where the pass opens the
changed-document collection its terminal arm invalidates against, because a
root's reading is taken over the span from that pull to the root's own
segment;
`pushGrowthWakes`/`watchWakes`/`warmWakes` count NOTIFIES (the push-time
`demandChanged`, the `session.watch.set`/`.add` notifies, and the warm
request's staged-instance captures — the third kept apart so
`watchWakes` keeps meaning exactly the session-watch notifies). Each
notification latches a cycle and wakes a loop waiting on input; the
notifications that arrive before that cycle's demand pass share it. Each
also advances the demand generation, so a notification racing a pass
requires another pass after it completes. Count notifications, passes, wave
closures, and durable commits separately. The service (loopback) session's
notifies are DROPPED — its tracked-set growth is the serving
graph's own reads, not client demand (review MINOR-4). `demandArrivals`
(top-level) the root-level arrival re-arm's count. The `settle` block is
SERVER SETTLE per authored input — admission (the feed's admitted-commit
notice, the append's seq) to W COVERING it (the wave whose
`derivedThrough` ≥ seq); each series entry carries `ms`, `waves`/`cycles`
(the T2′/T3′ cycle count), and `class`, which is `value-only` at coverage
and promoted to `structural-growth` by ADJACENCY — a push-growth wake
that fires AFTER this input was covered (the most recently covered input),
plus the next derived commit as its landing. It is NOT a wake "between
admission and coverage" (such a wake does not change the class), and a
growth from an unrelated later input can land on this row: the split is an
attribution heuristic, not a causal proof (review MINOR-4). W4's
acceptance run reads p50/p95 off it (with that caveat, and net of the
now-dropped service-session growth). `undemandedNarrowingRuns` and
`earlyEmitRefusals` are pre-existing top-level counters the earlier §7
list omitted (folded in here).

The `events` block's dedupe counters (events.md §4's one-entry-one-
completed-run sentence; stage C tuning + stage-C design build W3,
2026-08-19): `drainInFlightSkips` — re-drains that found the entry's
earlier drain copy still queued, held, running, or marked into an
uncommitted wave and did not queue it again (the drain against itself);
`failedWithWorker` — entries whose handler's run held the thread of a worker
the pool ended, which the drain sealed with the error as their consequence
in place of running the handler (§2, "The watchdog"; events.md §5), counted
at the decision, so a seal whose wave is refused counts again;
`lt1LeftoversPurged` — LT1 same-space in-process copies the flush
deadline found still QUEUED and purged synchronously at the deadline
decision (their durable entry stays pending; the next drain delivers it
with a `streamEntry`); `lt1LateSealsRefused` — LT1 copies that were
RUNNING at the deadline and sealed after their appending wave closed,
refused at the seal destination before entering any wave (the drain's
copy is the one completed run) — it also grows for the shaper-HELD LT1
class (a copy forwarding a renderer-trusted event object is held by the
scheduler's wake shaper, out of the purge's `eventQueue` reach, and
released into a later wave where the refusal catches it; exactly-once
holds, at one refused run + one extra cycle per such cascade — W3
review m3, recorded, the shaper-held pin still a follow-on);
`orphanDeliveriesRefused` — LT1 copies the wave withdrew because no
surviving contribution of that wave appended their entry (a derivation
emitter's superseded sidecar write, a withdrawn or never-sealed
emitter), their same-eventId siblings folded with them — counted once
per EVENT (W3 review M1). All four are the invariant WORKING, routine
under short waves; `events.processed > events.appended` is the drain
delivering server-emitted entries, never the double's signature —
per-event run counts are (and a store-side per-event consequence-commit
count is not one either: it reads 1 for a same-wave double and 2 for a
late-seal split with a surviving intent sibling — W3 review B1).

The `events` block's DISPOSITION counters:

- `loadParkDeferrals` counts every load-park decision, including the
  failed head and each same-space arrival-barrier follower — and a
  barrier follower may also have been swept behind a handler-not-run
  withdrawal or a piece-start deferral (events.md §5: every deferral
  arm carries §2's barrier); `loadParkFailures` counts only heads
  whose required load actually failed.
- `arrivalHeldDeferrals` counts the drain deferrals that spent none of
  the deferral budget because an earlier arrival in the space was still
  pending (events.md §5). Growing while `processed` does not, it names
  an earlier event that is not completing and the events held behind
  it.
- `originPendingDeferrals` counts the drain deferrals that spent none of
  the deferral budget because the event's piece waited on the loop's own
  follow of its origin (§3e), once per scan the follow outlasts. Growing
  while `originFollows` does not, it names a follow that is not
  completing.
- `programWaitDeferrals` counts the drain deferrals that spent none of
  the deferral budget because the event's piece names a pattern whose
  program closure the space does not hold yet, within the grace for its
  arrival (events.md §5). Growing while `processed` does not, it names a
  closure that is not arriving; past the grace the event is a
  `program-unavailable` delivery failure.
- `deliveryDeferralsActive`, `deliveryFailuresActive`, and
  `maxAccumulatedDeliveryFailureMs` expose the current durable
  checkpoint population without treating settlement as failure.
- `needsAttention` counts terminal attention notices only after their
  carrying wave commits, split under `byPhase` into `dispatch-load`,
  `commit-preparation`, and `commit-finalization`.
  `needsAttentionSealFailures` counts failed attempts to persist that
  cover, and `deliveryCheckpointWriteFailures` counts failed
  processing-checkpoint writes.
- `explicitRetries` counts accepted new-ID retry appends carrying
  `retryOf`.
- `dropped` remains exclusive to events.md §5's T3 disposition and
  retains its legacy decision-time counting point. Unlike
  `needsAttention`, a refused T3 notice can therefore be decided and
  counted again.

Repeated failure attempts remain measurable in counters. Logs report
the first deferral, class changes, positive recovery, committed
attention, failed checkpoint/attention writes, and explicit retry
transitions rather than every retry. `loadParkDeferrals` growing while
`processed` does not names a load that is not healing; a rising
`dropped` on a space whose pieces all start names a T3 disposition bug
rather than routine delivery failure.

## 8. Tripwires (grep-able FORBIDDEN list)

If any of these identifiers (or obvious synonyms) appear in NEW v2
code, the survival test was skipped — reject the diff:

`claim`, `candidate`, `settlement`, `fence`, `rank`, `contextKey`,
`completeSchedulerScopeSummary`, `completeActionScopeSummary`,
`scopeSummary`, `evidence`, `observationReplay`, `shadowRun`,
`admissionCertificate`, `lease_generation`, `fencingToken` (§2's
FORBIDDEN lease shapes, greppable — DR1's per-process holder is the
fence; a reappearing generation/token field is v1 revival).

Scope: the tripwires bind ALL v2-era code. The pre-existing
`completeSchedulerScopeSummary` / `completeActionScopeSummary`
observation surface — the certificate had TWO identifiers, and naming
only the first let inventories undercount it — was deleted from main
by plan Phase 1 stage C, so a reappearing identifier is a revival, not
a leftover.

The intentional exception: the basis index tables (§3b — a NEW reduced
schema of ids + seqs only, overwritten in place; correctness-bearing for
recovery but never payloads, so NOT the evidence log), and the currency
index tables (§3b — ids + seqs only, overwritten in place per slice of a
piece).

One tripwire is positive rather than lexical (labs #5569): scheduler
liveness is maintained incrementally, and NO global rebuild runs on
the maintenance path to repair a missed transition —
`recomputeLiveRefs` survives only as the reference definition. Any
future demand-root kind (a new `isDemandRoot` disjunct), and any new
site that flips effect status, materializer envelopes, provisional
demand, or registration, MUST bracket the transition with the
liveness notifications: capture `wasLive` before the flip, call
`notifyNodeLivenessChange` after it (the
`updateMaterializerRegistration` / `updateSchedulerActionType`
shape), or route through `setNodeProvisionalDemand`. An unbracketed
flip is SILENT — nothing repairs it anymore, and the node serves (or
starves) work against a stale liveness answer. Review test for a diff
that adds such a site without the bracket: reject it. Verification:
run the runner suite with `SCHEDULER_LIVENESS_EQUIVALENCE=1` (the
every-mutation equivalence hook in
`runtime/runner/src/scheduler/dependency-graph.ts` checks the
incremental state against the full rebuild at each mutator exit).
