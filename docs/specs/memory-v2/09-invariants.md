# 9. Consistency Invariants

This document is the normative catalog of end-to-end consistency invariants for
Memory v2. The other chapters state requirements per mechanism (the commit
model, the conflict matcher, the protocol); this chapter states the properties
those mechanisms exist to uphold, as a checkable list with stable identifiers.

Why it exists: optimizations to conflict detection and commit admission almost
always work by *narrowing an approximation* — fewer recorded dependencies, a
more precise overlap matcher, a later staleness basis. Each such change must be
argued against the invariant it narrows toward, not against the previous
implementation's behavior. A change that satisfies the letter of one
mechanism's MUST can still break a property nobody restated; this catalog is
where those properties are stated once.

## How to use this catalog

- **Reference invariants by ID** (e.g. `INV-1`) in PR descriptions, review
  comments, code comments, and tickets whenever a change touches commit
  admission (including ACL admission), conflict detection, dependency
  recording, or client replay.
- **Every entry names its soundness direction.** Most invariants are
  asymmetric: one direction of approximation is safe (costs a retry), the
  other is corruption. An optimization is admissible only if it moves
  *within* the safe direction.
- **Known deviations are listed, not hidden.** An invariant with an open
  violation stays in the catalog with the ticket attached; the catalog
  describes the contract, not the current score.

Checkers referenced below:

- the **durable-history oracle**: `readCoherence` in
  `runtime/state-inspector/oracle.ts`, which replays the engine's own
  admission predicate over a space DB's commit history
  (`runtime/state-inspector/test/engine-oracle.test.ts` proves it detects
  seeded corruption). It also counts the commits whose reads it cannot
  replay — stored with a digest in their place (02-storage.md §3.3),
  hollowed by compaction, held in a payload that does not show them, or
  reading an instance at a basis older than what compaction kept of it —
  so it certifies a store only when that count
  is 0;
- the **differential harness**:
  `runtime/memory/test/v2-differential-consistency.test.ts`, which runs
  seeded random commit schedules against the engine and a naive reference
  validator (`runtime/memory/test/naive-admission.ts`);
- the **TLA+ model**: `docs/specs/memory-v2/tla/PendingStacks.tla`, which
  model-checks INV-1/INV-3/INV-4/INV-5 over all small interleavings for each
  dependency-recording, staleness-basis, and identity-acceptance variant,
  and — in its delayed-verdict-delivery mode (the `PendingStacks_Channel*.cfg`
  configs) — INV-6 over the decided-but-not-yet-processed window.
- the **local-session model**:
  `docs/specs/memory-v2/tla/LocalSessionDocuments.tla`, which extends the
  TLA+ model with a client that keeps its own session-scoped document to
  itself and admits commits in the order they were sent rather than in
  `localSeq` order, and model-checks INV-1, INV-4, INV-5, INV-6 and INV-8
  under that client's hold and under the hold with each clause removed
  (`LocalSessionDocuments_*.cfg`).
- the **delivery model**: `docs/specs/memory-v2/tla/SessionDelivery.tla`,
  which model-checks INV-14 over one session's watch delivery across lost
  pushes, a wiped replica, and both reconnect paths (resumed and
  re-established), for each diff-base design (`SessionDelivery_*.cfg`).

## The invariants

### INV-1 — Read coherence (no phantom, no missed write)

> Every read recorded by an **accepted** commit observed exactly the durable
> state at the commit's resolution point: the set of writes that produced the
> observed value equals the set of accepted overlapping writes with
> `seq < commit.seq` (restricted to the read's path, branch, and scope).

This is the master invariant. It forbids both failure directions at once:

- **Phantom read** (observed ⊃ durable): the observation includes a write
  that was never durably accepted — e.g. a rejected pending layer whose
  optimistic value leaked into a dependent commit's observation. This is the
  CT-1872 "1c corruption" shape.
- **Missed write** (observed ⊂ durable): a concurrent accepted write
  overlapping the read landed before the reader's commit but after its
  recorded basis, and admission did not scan it. This is the CT-1910 shape.

Layer: server admission (`validateConfirmedReads`, `resolvePendingReads` in
`runtime/memory/v2/engine.ts`) together with client dependency recording
(`runtime/runner/src/storage/v2.ts`, `v2-transaction.ts`).

Soundness direction: admission MAY reject a commit whose observation is in
fact coherent (over-rejection costs a retry). It MUST NOT accept a commit
whose observation is incoherent.

Checked by: the durable-history oracle (any hit is by construction a
violation); the TLA+ model's `ReadCoherence` invariant; the differential
harness's replay comparison.

Known deviations: **CT-1910** (pending-read basis over-advance), repaired
for readers that declare `basisSeq` and RETAINED for legacy readers that do
not: a pending read without `basisSeq` is scanned from the highest
dependency's resolution seq, so overlapping foreign writes landing between
the reader's confirmed basis and that seq are not scanned. A read declaring
`basisSeq` is scanned over the full interval from that basis, excluding
only the own-session layers its dependency array NAMES — the accepted
layers whose inclusion in the reader's view the array attests; an own
write the array does not name conflicts like a foreign one, whether
admitted out of submission order or omitted while durably integrated
(03-commit-model.md §3.6.3) — the shape current clients always emit. The TLA+ config
`PendingStacks_Current.cfg` reproduces the legacy-shape violation (kept as a
regression witness, alongside the legacy-shape engine test in
`runtime/memory/test/v2-pending-read-basis-overadvance.test.ts`) and
`PendingStacks_Repaired.cfg` certifies the repaired shape in the bounded
model. The residual deviation retires when clients that omit `basisSeq`
fall below the support floor.

What a client SHOWS for a pending layer is bound by this invariant too,
because a later commit's observation is whatever view it read. A positional
`splice` shown as the array its writer computed (`03-commit-model.md`
§3.3.3) is sound only where the commit read the array, since that read is
what gets the layer refused once the array moves. Shown for a layer that
read nothing, a reader over it observes a list the server, replaying the
layer's ops, never reconstructs, and is accepted having missed the foreign
write the substitution hid. The TLA+ model's `ViewMode` dial states this:
`PendingStacks_ChannelIntended.cfg` is the witness, violating
`ReadCoherence` within seconds, and the `*IntendedRead.cfg` configs certify
the read-conditioned form.

A second deviation is deliberate: an **identity commit**
(`03-commit-model.md` §3.6.1), which leaves every document it writes as the
space already holds it, is accepted without a staleness check. Its
observation may be stale in this invariant's terms, but it produced no
write, so the durable state at its resolution point is unchanged by it and
the phantom and missed-write failures both have nothing to act on. What
makes the acceptance sound is that the server proves the identity itself,
inside the commit's transaction: per document, the commit's ordered `set`
and `patch` operations replayed on the view the reader saw yield the stored
document, and replayed on the stored document leave it unchanged, where a
pending read's view is its declared confirmed basis with exactly the own
layers it names replayed on it; a client claim would not do. The second
condition is waived for a session whose client advertised `elidedVerdicts`,
since its replica promotes an elided layer to the document its transaction
computed rather than folding it, and the first condition alone is what this
invariant needs. The
differential harness's reference model applies the idempotence half alone,
so it admits a superset of what the engine admits. The TLA+ model's `IdentityMode = "elide"`
(`PendingStacks_Identity.cfg`, `PendingStacks_ChannelIdentity.cfg`) certifies
the rule in the bounded model under this invariant's content form,
`ContentCoherence`: the writer-set form `ReadCoherence` is not the statement
once a layer can be accepted without a revision, because the elided layer is
observed by its own session as a contributor while durable history holds the
foreign write that carried the same value, so the writer sets differ where
the content does not (`PendingStacks_IdentityWriterForm.cfg` is the witness,
on the writer-set form restricted to commits that wrote). `ElidedUnchanged`
pins the exemption's premise: every path an elided commit would have written
already held its value at its resolution point. A later own commit whose
pending read names such a layer is scanned from the layer's seq where its view
through the layer is the one the identity was proved against
(`03-commit-model.md` §3.6.3): the document at that seq is the reader's view,
so the writes at or below it are already in what the reader saw.

### INV-2 — Overlap over-approximation only

> Write/read overlap detection MAY over-approximate (report overlap where
> none exists) and MUST NOT under-approximate (miss a real overlap). A real
> overlap is: the write changed a value the read's result depends on.

This is `03-commit-model.md` §3.6.2 restated as the standing rule for every
matcher refinement. The three granularity refinements in
`08-conflict-granularity.md` (leaf-only touched paths, nonRecursive shape
reads, asCell reference-resolution exclusion) are each an argument that a
narrowing stays on the safe side; any future refinement owes the same
argument, including its whole-system preconditions (e.g. leaf-only matching
is sound only because the runner never emits indexed-array structural ops —
guarded by `assertNoIndexedArrayStructuralOps`).

Layer: `patchOverlapsRead`, `patchOverlapsNonRecursiveRead`,
`touchedLeafPathsForPatch`, `touchedPathsForPatch` (engine), and the
`TouchedPathIndex` from which `findConflictSeq` decides the first two;
read tagging and exclusion at the client boundary (`reactivity-log.ts`,
`SpaceReplica.#buildReads()`).

Soundness direction: toward precision only from above; never below exact.

Checked by: the differential harness (engine-accept must imply
naive-accept, where the naive validator implements exact overlap); the
generator test asserting the runner's array-op discipline
(`runtime/runner/test/memory-v2-native-commit.test.ts`); the tests holding
`TouchedPathIndex` to `isPrefixPath` and `pathsOverlap`, and the engine's
check to `patchOverlapsRead` and `patchOverlapsNonRecursiveRead`
(`runtime/memory/test/v2/TouchedPathIndex.test.ts` and
`runtime/memory/test/v2/engine-conflicts.test.ts` respectively).

Known deviations: **Topic 544** on the team's Topics board
(`of:fid1:mccA4KBv8PYXLwRiqvDu51Bcm1CP57iy9z0Aosa7Y64`), a shallow read that
misses a key re-created by a writer with an older base. Whether a patch changes
a container's key set is recorded by its writer, from the writer's base (`add`
rather than `replace`, `createsKey` on a mergeable op), and the shallow matcher
injects the container's path only for a patch recorded that way. A writer whose
base still holds a key since removed durably, and that does not read the key,
writes it back as a `replace` or an unflagged mergeable op; the engine creates
the key, and a shallow read of the container taken after the removal is
accepted (`08-conflict-granularity.md` §2). The engine test "accepts a shallow
read of a container whose key a writer with an older base re-created" in
`runtime/memory/test/v2/engine-conflicts.test.ts` records the accept. The
deviation retires when the engine records, at apply time, whether an op created
a key.

### INV-3 — Dependency completeness and staleness-basis selection

> A commit that reads a document through a pending stack records a dependency
> set that (a) includes every pending layer whose acceptance or rejection can
> change the observed value, and (b) includes the top-of-stack layer of the
> reader's materialized view. For a read declaring its true confirmed basis
> (`basisSeq`), the staleness scan runs from that basis with declared-set
> own-session exclusion; for a legacy read, the top-of-stack layer's
> resolution is the staleness basis. Narrowing may drop only non-top layers
> that provably cannot influence the observed value: a layer whose write
> footprint misses the read path, or a layer the overlay removed before the
> view was built (a processed rejection — see below).

Clause (a) is what makes rejection cascades reach every semantically
dependent commit (see INV-4); recording fewer layers than the value's true
contributors is how phantoms are born (CT-1872 1c: the pre-#4606 scalar shape
named only the top writer of the read path and missed a rejected lower layer
that also wrote it). Clause (b) anchors the cascade at the stack top; for a
LEGACY read it is also `03-commit-model.md` §3.5's basis rule — basing that
scan below the top of stack without own-session exclusion is unsound, not
merely conservative, which is exactly why the `basisSeq` shape pairs its
lower basis with the exclusion (§3.6.3).

The current full-stack recording (every layer of the document, no overlap
filtering) over-approximates clause (a) — safe direction, costs false dooms
(the CT-1872 over-coupling). The proposed overlap-filtered refinement must
keep every layer overlapping the read path *and* the top-of-stack layer; the
TLA+ config `PendingStacks_Filtered.cfg` certifies that shape in the bounded
model. Dropping a layer that overlaps the read path instead re-creates the
CT-1872 phantom — an INV-1 violation.

Completeness is relative to the reader's VIEW, not to the session's commit
history (`03-commit-model.md` §3.5): a layer the overlay removed before the
view was built — a rejection verdict honored, the view rebuilt without it —
is not a contributor under clause (a), so its absence is a sound narrowing
and the recorded array may be non-contiguous in the session's `localSeq`
space. The server verifies the durable half of the completeness claim: the
declared-set exclusion (§3.6.3) makes an omitted own layer's durable
overlapping write conflict like a foreign one, so an accepted omission is
one whose omitted layers contributed nothing durable — which a processed
rejection never does. Only the never-durable half stays on the client's
honor: an omitted REJECTED contributor's optimistic value never crossed the
wire, so that omission is unverifiable and sits in the same trust class as
a fabricated read. The interleaving this
permits — rejections honored eagerly while an accept's promotion is still
parked — is reachable in the TLA+ model's `fullstack` recording mode:
rejection removes the doomed layers from the pending stack, an accepted
layer stays pending until `Integrate`, and a later `Build` records only the
survivors — a sparse set relative to session history. The delayed-delivery
mode (the `PendingStacks_Channel*.cfg` configs) additionally certifies the
window where a rejection is decided but not yet processed: a commit built
there still names the dead layer and is refused by the dead-dependency
admission rule, while a commit built after the processed drop records the
sparse survivor set and is admitted.

Layer: client dependency recording (`runtime/runner/src/storage/v2.ts`
pending-stack bookkeeping); server resolution (`resolvePendingReads`).

Soundness direction: MAY record more layers than semantically necessary;
MAY omit a layer the overlay dropped before the view was built (a processed
rejection is no longer a contributor); MUST NOT omit a layer of the view
that overlaps the read path, and MUST NOT omit the view's top-of-stack
layer. A legacy read MUST NOT base its staleness scan below
the top of stack; a `basisSeq` read scans from its declared basis and MUST
exclude only the own-session layers its array names — an own write it does
not name conflicts like a foreign write, whether accepted out of
submission order or omitted while durably integrated. The declared-set
exclusion is what lets the server VERIFY the completeness claim against
durable history instead of trusting it; the phantom direction (an omitted
rejected contributor) remains unverifiable, as recorded in §3.5.

Checked by: the TLA+ model (both recording modes, under atomic and
delayed-delivery configs) for recording completeness and sparse-omission
reachability — its `Build` always names the view's full layer set, so the
declared-set scan's VALIDATION half (a buggy omission of a durably
integrated layer) is outside its reach and is checked instead by the
engine unit tests (`runtime/memory/test/v2-sparse-pending-dependencies.test.ts`),
the differential harness's sparse mutation, and stacked-commit unit
tests (`runtime/runner/test/memory-v2-stacked-commit.test.ts`); see the
TLA README's "Canonical dependency arrays" note for the coincidence
argument and the `SkipLayers` refinement that would bring it in scope.

### INV-4 — Cascade totality

> If a pending commit is rejected, every commit whose recorded dependency set
> names it is also rejected (server side), and no commit naming it is left
> standing on the client: one already queued or in flight is dropped before
> its verdict arrives, and one minted after the rejection is refused before
> it is sent. Combined with INV-3(a), no commit built on a rejected layer's
> optimistic value is ever durably accepted.

The client mirror has to cover both halves because a rejected layer outlives
its verdict: the drop waits for the conflict's read repair, and the layer is
visible to dependency recording for that whole window. Covering only the
drop leaves every commit minted during the repair to be sent and refused by
the server, one round trip each.

Note the division of labor: the cascade mechanism is only as good as the
dependency sets it walks (INV-3). A complete cascade over incomplete
dependencies still admits phantoms.

Layer: server (`resolvePendingReads` rejection path); client drop cascade
and pre-send refusal (`runtime/runner/src/storage/v2.ts`).

Soundness direction: MAY drop commits that name a rejected layer they did
not semantically depend on (over-coupling, a wasted retry); MUST NOT leave a
dependent commit standing.

Checked by: the TLA+ model; stacked-commit tests; the differential harness.

### INV-5 — Per-session monotonic resolution

> Within a logical session, commits resolve (accept or reject) in increasing
> `localSeq` order. A held commit is never leapfrogged by a later
> same-session commit. Consequently a commit's resolution seq is monotonic in
> its `localSeq`.

This ordering is what makes the top-of-stack staleness basis sound (INV-3(b)
depends on it): every own-session layer below a reader resolves at or before
the basis layer's seq, so the scan interval past the basis contains no
own-session commits.

Layer: server session queueing (`03-commit-model.md` §3.6.3 — the current
implementation rejects rather than holds, which preserves the ordering
trivially).

Soundness direction: none — this is an exact ordering requirement, not an
approximation. Any reordering optimization (parallel admission, speculative
holds) must re-establish it.

Checked by: the TLA+ model (FIFO processing is load-bearing there; any
future relaxation should be modeled first); reconnect/race unit tests.

Known deviations: **Topic 1104** on the team's Topics board
(`of:fid1:2hILY1ucojRmGBaJpmxXZVP6Sem-balOUzWMhAaw5Ic`), a client's hold
under `localSessionDocuments` (`03-commit-model.md` §3.2). The server
neither holds nor reorders anything there; the order is lost at submission.
A commit that read or wrote the client's own session document waits, before
it is sent, for the pending layers of that document beneath it, and later
commits of its session that touched no session document are sent meanwhile,
against `04-protocol.md` §4.11.1. The server then resolves the later
`localSeq` first. INV-1, INV-4 and INV-6 do not lean on the order for a
reader that declares `basisSeq`, which every such client does: its scan
excludes only the own layers it names, so an own commit that overtook it
conflicts like a foreign one (`03-commit-model.md` §3.6.3). The
local-session model certifies those three with the reordering in play, and
keeps `LocalSessionDocuments_Monotonic.cfg` as the witness of this one.
What does lean on the order is the catch-up marker, which the server and
the client each keep as a high-water mark over `localSeq`
(`04-protocol.md` §4.11.2): a commit resolved after a later commit of its
session is covered by a marker sent before its verdict was decided. The
flag is off by default. The deviation retires when a held commit is no
longer overtaken at submission.

### INV-6 — Accepted-versus-dropped agreement

> The server and the client never disagree about a commit's fate: a commit
> the client has locally cascade-dropped is never durably accepted, and a
> commit the server has durably accepted is never treated by the client as
> dropped.

This is why the scalar downgrade rule exists (`03-commit-model.md` §3.5): a
client talking to a server without `pendingReadStacks` MUST hold a commit
whose omitted lower dependencies are unsettled, because the server could
durably accept what the client is about to cascade-reject.

Layer: client send gating and replay (`v2.ts`, reconnect paths); server
dedup by `(sessionId, localSeq)`.

Soundness direction: MAY hold a send longer than necessary; MUST NOT send a
commit whose local doom is still possible, and MUST NOT locally drop a
commit whose acceptance is still possible without confirming its fate.

Checked by: the TLA+ model's delayed-delivery mode
(the `PendingStacks_Channel*.cfg` configs, invariant
`AcceptedVersusDropped`), which splits the server's decision from the
client's processing, runs the rejection drop-and-cascade at the
processing point, and checks that a locally
cascade-dropped commit is never durably accepted — the guarantee rests on
FIFO admission plus the dead-dependency rule, and the model checks that
composition rather than assuming it. The CT-1927 parking window is in
scope (promotion waits for `Integrate`, and a covering frame cannot
precede its verdict). What the model still does NOT cover is connection
loss and replay — the scalar-downgrade hold and reconnect races remain
covered only by example-based tests (reconnect-race,
pending-commit-durability); extending the channel with loss and re-send is
the remaining refinement.

### INV-7 — Committed writes are never silently dropped

> A write that reached `.commit()` successfully either becomes durable or its
> failure is surfaced to the caller (rejection, revert notification, retry
> exhaustion). There is no path on which it silently vanishes.

Stated in
[Committed-write backpressure](../../features/committed-write-backpressure.md);
listed here because retry-loop and backpressure optimizations are the changes
most likely to violate it.

Layer: client retry/backpressure (`scheduler/backpressure.ts`, storage
rejection taxonomy in `rejection.ts`).

Soundness direction: MAY surface a failure for a write that would have
eventually succeeded; MUST NOT drop one without surfacing.

Checked by: backpressure and convergence-storm tests
(`patterns/integration/convergence-storm.test.ts` asserts all 2K
contended writes land).

### INV-8 — Transaction atomicity

> All material state changes of an accepted transaction land at one seq, or
> none do. No partial visibility, on the server or in any client's
> integrated view.

An operation the engine PROVES changes nothing — a `set` of a
content-addressed (`cid:`) document whose stored content is value-equal to
the operation's — applies as a no-op: no revision row, no head update, no
dirty mark. The commit row and the space sequence still advance, and the
verdict reports the elided operation indexes. Atomicity is therefore
phrased over material changes, not over one revision per submitted
operation: every operation that changes state lands at the commit's seq,
and a no-op operation is exact by proof, not a torn apply.

Layer: engine (`applyCommitTransaction` runs in one database transaction);
client integrate path.

Soundness direction: none — exact.

Checked by: engine unit tests; the differential harness's value-replay
comparison (a torn apply diverges from the naive fold).

### INV-9 — Log determinism and convergence

> An entity's value is a deterministic function of the accepted commit log
> prefix: `value = fold(apply, genesis, log[1..n])`. Any two replicas that
> have integrated the same prefix compute identical values, and a stored
> snapshot equals the replay of its prefix (`01-data-model.md` §7.3).

Layer: patch application (`runtime/memory/v2/patch.ts` server-side, the
client apply path in `v2-document.ts`); snapshot materialization.

Soundness direction: none — exact. Note this requires client and server
apply semantics to be identical; a "fast path" on one side that reorders or
coalesces ops differently is a violation even if each side is internally
consistent.

Checked by: the differential harness (engine `read` versus naive fold);
`runtime/state-inspector` convergence verdicts
(`multispace.ts`) and `reconstruct-parity.test.ts`.

### INV-10 — Single-snapshot reads

> A transaction's recorded read set describes one coherent local snapshot:
> confirmed bases from one integrated prefix plus the session's own pending
> stack, never a mixture of states observed across an integration boundary
> (`03-commit-model.md` §3.3.4).

Layer: client, in either of the forms `03-commit-model.md` §3.3.4 admits:
sync-frame buffering while a transaction builds, or the runner's commit-time
claim check, which re-reads every document the transaction snapshotted from
the state the read set is built from and rejects the transaction locally when
a value differs.

Soundness direction: MAY reject a transaction whose reads are in fact coherent
(a local rejection costs a re-run); MUST NOT export a read set that mixes two
prefixes.

Checked by: `runtime/runner/test/commit-read-basis.test.ts` for the claim
check (a document that lands under an open transaction rejects the commit
locally); the durable-history oracle would surface a resulting incoherent
acceptance as an INV-1 hit.

### INV-11 — Idempotent replay

> Replaying a commit after reconnect is idempotent: the server deduplicates
> by `(sessionId, localSeq)`; an identical payload returns the original
> result, a differing payload is a protocol error, and replay never produces
> a second durable commit.

Layer: server dedup (`03-commit-model.md` §3.7.4); client retained-commit
replay.

Soundness direction: none — exact.

Checked by: engine and reconnect unit tests.

### INV-12 — ACL mutation commit shape

> A commit that touches a space's ACL document (entity id `of:<space>`) is
> admitted only if it is, all at once: the **only** operation in the commit; an
> `op: "set"` on exactly that id, with `scope` `"space"` or absent; on the
> default branch (`branch` absent or `""`); and carrying a value that satisfies
> `isACL` and retains at least one **concrete** (non-`"*"`) OWNER, or a deleted
> space's deletion tombstone, which INV-15 holds to its own rule. Every other
> shape — a patch, a document `delete`, a different scope, a mixed ACL/data
> commit, a non-default branch, an ownerless or malformed result — is a
> `ProtocolError`.

This is `04-protocol.md` §4.5.1's normative sentence ("A valid ACL mutation is
a whole-document, space-scoped replacement on the default branch and must
retain at least one concrete OWNER") restated as a checkable entry, because it
is the invariant a client is most likely to violate without knowing the rule
exists.

The generic invitation service commits its private admission records and unique
redemption receipts in the same engine transaction as its public system commits.
That internal operation reads current authority under the SQLite write lock and
publishes cache and watch changes only after durable commit. It has two public
document operations, each a commit of its own: the whole-document ACL `set`
described here, which stays an ACL-only commit, and the `set` of its revision
document, `of:space-invites-revision`, which counts the ledger's changes and
which the store refuses in any commit but a system one. Private invitation
metadata is not part of `ClientCommit` and cannot be submitted through
`session.transact`. See the
[invitation service contract](../../../runtime/toolshed/README.md#space-invitations).

The clauses are checked in this order, each rejecting with a `ProtocolError`
carrying a distinct message (so a message identifies the clause):

| Clause | Rejection message |
| --- | --- |
| default branch | `ACL mutations are only valid on the default branch` |
| exactly one operation | `ACL mutations must be an ACL-only commit` |
| whole-document `set` on `of:<space>`, scope space-or-absent | `ACL mutations must replace the space-scoped ACL document` |
| result is a valid ACL with a concrete OWNER | `ACL must be valid and retain at least one concrete OWNER` |

A commit whose ACL document's value claims to be a deletion tombstone, a value
with a `deleted` field, is held to INV-15's clauses in place of the last one.
None of these clauses is reached for a space that is already deleted: INV-15
refuses every commit to one first.

It holds in **both** `observe` and `enforce`, and is skipped only when
`MEMORY_ACL_MODE` is `off`, except for a commit that writes a deletion tombstone
or one to a deleted space, which INV-15 holds to its rules in `off` as well. The
code states its own reason for keeping it outside the mode dial: it is a
*storage* invariant, not an access decision — "an invalid ACL or an ordinary
first write would make later enforcement ambiguous or impossible"
(`#validateAclCommit`'s doc comment). The shape check also runs *before* the
OWNER capability check on the same commit, so a malformed ACL write reports
`ProtocolError` even from a principal that has no OWNER capability at all.

The capability check that follows requires OWNER for an ACL mutation, with one
exception: a member may remove its own entry. A session principal without OWNER
is admitted for a mutation whose document is exactly the stored ACL document
less that principal's own entry, every other entry and every other document
field as stored. Nothing else passes under it: not an added entry, not a change
to another entry's level, not a promotion, not a removal of anyone else's
entry. It is refused when the stored list has a `"*"` entry, under which the
principal would keep what that entry grants, and when the stored list has no
entry for the principal. The exception is computed from the server's own
state, never from anything the client supplies, and holds in `observe` and
`enforce` alike; a refused one is an `AuthorizationError`, like any other
shortfall of OWNER. A space's last concrete OWNER cannot leave this way, since
the result must keep a concrete OWNER; it holds OWNER, so it may instead make
another member OWNER, and then leave, through the ordinary check.

On the whole-document clause specifically, one mechanical observation is
available and no stated rationale is: the validity clause inspects
`operation.value?.value` — the document the operation itself carries — and of
the four operation shapes only `SetOperation` carries one (`patch` carries
patch ops, `delete` and `sqlite` carry no document). So under whole-document
replacement the value the server validates *is* the document the commit
produces. That is an observation about the current check, not recovered
intent: the rule arrived with ACL enforcement in #4670 (`4eb3026d1`) with no
separately stated motivation, and no spec gives one. Anyone proposing to relax
it owes the argument #4670 did not record.

Layer: server admission (`#validateAclCommit` in
`runtime/memory/v2/server.ts`, for a session's transact and, with the carried
actor as the principal, for a served run's change through
`commitServedAclChange()` and `checkServedAclChange()`); client emission
(`writeAcl()` in
`runtime/runner/src/acl-manager.ts`, which `ACLManager` and a handler's
`grantSpaceAccess()` and `revokeSpaceAccess()` both write through, and which
satisfies the rule by addressing the whole document at path `[]` — a write
through the ordinary value surface decomposes into per-key `op: "patch"`
details and is refused). The self-removal exception to the capability check
is `#isSelfRemoval` in `runtime/memory/v2/server.ts`, and `cf acl leave` is
the client that sends one.

The served plane writes the ACL document only through the memory server. A
serving wave commits engine-direct, so `#validateAclCommit` never sees its
commits, and neither its `derived` lease admission nor its foreign batches'
delegated admission checks this rule or the acting user's level. So no run
writes the document itself, in any mode, `off` included: a served handler's
`grantSpaceAccess()` or `revokeSpaceAccess()` stages its change instead, and
the memory server commits it as an ACL-only authored commit, admitted by
`#validateAclCommit` and the capability check with the event's actor as the
principal
([`space-access-changes.md`](../../features/space-access-changes.md#serving-runtimes)).
The wave's seal refuses a run that writes `of:<space>` of any space, failing
that run alone
(`runtime/runner/src/executor/wave.ts`); the engine's `derived` admission
refuses a commit carrying such an operation (`runtime/memory/v2/engine.ts`);
and the wave sink refuses a foreign batch carrying one
(`runtime/runner/src/executor/engine-wave-sink.ts`). What the refusal does to
the run is in
[`serving-loop.md` §3d](../server-side-execution/serving-loop.md#3d-transactions-the-action-tx-seals-into-the-wave).

Soundness direction: none — an exact admission predicate, with a real cost on
each side. Over-rejection is not merely a retry: a client that cannot produce
the accepted shape has no route to change the ACL at all, which is what
happened while `ACLManager` wrote through the value surface — every
post-genesis grant and revoke failed, and the wildcard a legacy named space
carries could not be removed. Over-acceptance lets the ACL document reach a state
no admission check ever validated.

Checked by: example-based server tests only — no oracle, TLA+, or differential
coverage. `runtime/memory/test/v2-server-acl.test.ts`: "ACL mutations must
preserve a concrete owner" (rejects `delete`, `patch`, `scope: "user"`, and
empty / wildcard-only-owner / downgraded-owner / invalid-capability values) and
"ACL mutations are default-branch ACL-only commits" (rejects a non-default
branch and a mixed ACL+data commit, asserting the data operation did not land).
The self-removal exception: "a principal without `OWNER` removing its own
entry" in the same file (admits a READ or WRITE member's own removal, in
`observe` too; refuses one that also removes, changes or adds another entry,
adds a document field, keeps its own entry at another level, removes someone
else's entry, or is sent under a `"*"` entry).
Client side, `runtime/runner/test/memory-v2-acl-mutation.test.ts` asserts the
emitted operation *shape and count* against a real server, not just the
resulting value. Served plane,
`runtime/runner/test/executor-acl-document-write.test.ts` drives a served
handler's cell-shaped and whole-document writes under `off` and `enforce`,
and `runtime/runner/test/executor-wave.test.ts` hands the engine and the
sink batches built directly, past the seal. The served change's admission is
"checkServedAclChange() and commitServedAclChange()" in
`runtime/memory/test/v2-server-acl.test.ts`, and
`runtime/runner/test/executor-space-access-change.test.ts` drives served
handlers' grants and revokes, and their refusals, under `off` and `enforce`.

### INV-13 — ACL genesis precedence and authority

> A space's ACL document must exist before any ordinary write is admitted, and
> the commit that creates it must come from the space's own identity or from an
> identity the deployment has designated. Concretely:
> with ACL state missing and server sequence 0, a commit that does **not**
> touch `of:<space>` is refused; and a commit that **does** touch it while ACL
> state is missing is refused unless the session's principal is the space DID
> itself or a configured service DID (`acl.serviceDids` /
> `MEMORY_SERVICE_DIDS`).

Genesis is the one commit with no prior ACL to authorize it, so its authority
is derived rather than granted. Both clauses reject with an
`AuthorizationError`: `Space <space> requires an ACL genesis commit before
ordinary writes` for the precedence clause, and `Only the space identity or a
service DID may initialize <space>` for the authority clause. Like INV-12 this
is enforced in `observe` as well as `enforce`, for the reason quoted there.

The space DID's authority is exactly this one commit. Genesis also passes the
ordinary capability check, which requires OWNER for a commit that touches the
ACL document, and the server grants the space DID OWNER only while the space has
no ACL document and is at server sequence 0. Once genesis lands, the space DID
holds what the ACL grants it and nothing more, so it cannot repair a malformed
ACL or claim a populated space afterwards. A space created under
[random space identities](../random-space-identities.md) signs its genesis with
a key generated for that one commit, which no one holds afterwards.

The precedence clause binds only at server sequence 0. A *populated* space that
never had an ACL is not forced through genesis; it falls under the temporary
pre-launch compatibility rule in `04-protocol.md` §4.5.1 (authenticated
READ/WRITE, never OWNER). Retracted, malformed, and ownerless ACL state is not
equivalent to missing state — it fails closed rather than reopening genesis,
and so does a deleted space's deletion tombstone.

Layer: server admission (`#validateAclCommit`). The operator `writeDocument`
path enforces the same precedence separately and additionally refuses *any*
direct write to the ACL document, so genesis cannot be performed off-protocol.

Soundness direction: none — exact.

Checked by: example-based server tests only.
`runtime/memory/test/v2-server-acl.test.ts`: "an ordinary opener cannot claim
or write a new space", "the space identity initializes a private space",
"service DIDs have implicit OWNER and do not claim spaces", "acl observe:
fresh-space genesis remains a hard invariant", "direct writes cannot create or
mutate ACL state", "a retracted ACL fails closed instead of becoming public",
"a genesis ACL without a concrete OWNER is refused and the space stays
uninitialized".

### INV-14 — Reconnect convergence

> A reconnect brings a session's replica to the current state of its watch
> union: after the reconnect's frame, every document the union covers is
> held at its current seq (a tombstone as a tombstone, an uncovered document
> removed), whatever the replica lost, was wiped of, or missed while away.

This is the mandatory clause. Its efficiency companion — **no redundant
delivery**: the frame delivers nothing the replica already holds at its
current seq — is NOT part of the correctness contract. A redundant delivery
is a wasted frame the replica's monotonic seq guard drops as a no-op, so
convergence never depends on it; it is stated as `NoRedundantDelivery` in
the delivery model, and certified there, precisely so it can be checked
without being conflated with the safety property. Where the two pull apart
— a client that under-declares — convergence wins: the omitted document is
re-delivered.

The diff base is the client's DECLARED holdings (`04-protocol.md` §4.1.2,
§4.3.5), on a resumed session and a re-established one alike. The server's
own memory of what it delivered is a claim about the client the client cannot
contradict — a push it recorded and the client failed to absorb, or a replica
wiped under a surviving session, left the memory asserting a document the
replica did not hold, and the resumed catch-up elided it for the session's
life. A declaration is the diff's own vocabulary; its trustworthiness is a
property of how the CLIENT builds it, not a given (see the soundness
direction) — the runtime derives it from the last frame each document was
DELIVERED at, never from a locally promoted confirmed seq the server never
sent.

Layer: server (`holdingsToCacheEntries` and the resumed-open reconcile in
`runtime/memory/v2/server.ts`; `buildDiffSync` against the declaration in
`watchSet`); client (`SpaceSession.holdingsProvider`, `reopen`/`restore` in
`runtime/memory/v2/client.ts`; `SpaceReplica.holdings()` in
`runtime/runner/src/storage/v2.ts`).

Soundness direction: the server MAY deliver a document the replica already
holds (a redundant frame is tolerated — the replica's monotonic seq guard makes
an equal or older re-delivery a no-op) and MUST NOT elide a document the
replica does not hold at its current seq. The client MAY under-declare (a
document it holds but omits is re-delivered) and MUST NOT over-declare: a
claim to hold a document at a seq it does not is the one input that makes the
server elide a real gap. The declaration is therefore derived from DELIVERED
state only — the seq and deletedness of the last `SessionSync` the replica
absorbed for each watched document — and never from `record.confirmed`,
which a local promotion (`confirmPending`: an own accepted write extrapolated
over the pending base) can advance to a seq carrying a value the server never
delivered. An own write the server elided as this session's echo declares the
older delivered seq and is re-delivered — redundant, never a gap. Pending and
never-seen keys are excluded for the same reason.

Checked by: the delivery model (`SessionDelivery_Holdings.cfg` certifies it
with loss, a wipe, union shrink, and the zero-watch reconcile in play;
`SessionDelivery_Memory.cfg` is the violation witness for the server-memory
base — the schema-doc quarantine residual; `SessionDelivery_MemoryFull.cfg`
witnesses the full re-download of a lapsed session under the old base). The
model certifies the SERVER's diff rule against a truthful declaration —
`tla/README.md` states the assumption set — and each CLIENT construction
obligation is pinned by a unit test instead: delivered-not-promoted seqs and
the end-to-end declaration by
`runtime/runner/test/memory-v2-reconnect-holdings.test.ts`; branch identity,
the wire-boundary parse, and the zero-watch retraction by
`runtime/memory/test/v2-session-holdings.test.ts`; the declaration on both
reconnect paths and the terminal restore against a server that cannot take
one by `runtime/memory/test/v2-client-holdings.test.ts`.

### INV-15 — Space deletion

> A commit that replaces a space's ACL document with a deletion tombstone,
> `{ "deleted": { "by": <principal> } }`, is admitted only if it satisfies
> INV-12's shape clauses; the deletion tombstone holds nothing else and its `by`
> is the committing principal; if the space is a Home, that is, a space whose
> stored list grants its own DID OWNER and that declares no kind, the committing
> principal is the space's own DID; and the stored ACL is valid and its one
> entry is at OWNER and is either the committing principal or the principal the
> session's capability resolves to through a proof chain. `by` names the
> committing principal in both cases. Once one is admitted the space is deleted:
> every command any principal sends it, a service DID's included, is refused,
> and no commit to it is admitted again on any write path, an ACL commit
> included. It holds in every ACL mode, `off` included.

Deleting a space ends it for everyone. It writes the space's ACL document and
never removes it: a document `delete` of the ACL stays refused under INV-12. The
sole-member clause asks no authority an OWNER lacks, since an OWNER may already
remove every other entry, one ordinary ACL commit at a time. What it adds is
that each other member's loss of access is a commit of its own, made before the
space is deleted, rather than a side effect of deleting it. A service DID's
implicit OWNER does not satisfy it: the stored list has to name the principal.
The Home clause admits a deletion tombstone, while the stored list has a Home's
shape, only from the space's own DID acting as itself. Nothing could replace a
Home, since its DID is its user's identity, so the deletion is the identity's
own act, made with its key, and is how an identity whose user is leaving takes
its Home with it, last, after the spaces the Home records ([retiring an
identity](../random-space-identities.md#retiring-an-identity)). A Home's DID is
its user's own, so its list grants its own DID OWNER, and it declares no kind;
that is the test the server already applies when it resolves the `actingAs`
binding, which takes a space that owns itself and declares no kind for a home. A
self-owned space that declares a kind, such as a profile's space, which declares
`profile`, is not a Home, and the chain clause below admits deleting it. A
self-owned space that declares no kind is Home-shaped by this test, so its
deletion tombstone is admitted only from its own key, which a space created to
own itself does not keep; a self-owned space meant to be deletable through a
chain declares a kind. The kind is read from the space's genesis receipt, which
never changes once written ([`space-kinds.md`](../../features/space-kinds.md)).

What the clause guarantees is bounded by what it reads, which is the list. A
deployment's service identity may rewrite any list, as it may repair one
([`04-protocol.md`](04-protocol.md#451-current-pass) §4.5.1), and so may any
OWNER the list names, the Home's own key among them, as may a session acting
for that key through a chain. A Home whose list no longer grants its own DID
OWNER is no longer Home-shaped, so whoever can replace the list can then delete
the space as its sole member, the deletion tombstone naming them rather than
the Home. A Home with no
access-control document has no list to test, and the clause does not protect
it; every Home has one before deletion is deployed
([the order deletion lands in](../../plans/random-space-identities.md#deleting-a-space)).
A test that a list rewrite cannot defeat would have to read something the
rewrite does not touch, such as whether the DID is a user's identity, of which
the server keeps no record. Whether to have one is an open design question for
the Memory server's owners.

The chain clause serves a self-owned space, whose list names the space's own DID
at OWNER and whose owner acts through a delegation the space issued. A session
presenting a verified proof chain
([`04-protocol.md`](04-protocol.md#proof-chains) §4.5.1, "Proof chains")
resolves its capability from the chain's root issuer, and that is the test the
server applies to every OWNER act on such a space, replacing its list included;
deleting it takes the same test and no detour through a list naming the deleting
principal. It is a different rule from the sole-member clause, and deliberately
so. A delegation is a proof the owner hands out, not an entry in the list, so
the server cannot see whether the owner also delegated to other identities, and
a clause that required it to would leave any such space impossible to delete.
Those other holders lose access with no commit of their own first, as they do
when an owner replaces the list. `by` names the committing principal, not the
root issuer, so for such a space the deletion tombstone is the one place the
identity that acted for the space appears. The clause counts a `"*"` entry like
any other, so a self-owned profile's space, whose list also grants `"*"` WRITE,
is deleted after one ordinary list replacement through the chain removes that
entry.

The clauses are checked after INV-12's shape clauses, in this order:

| Clause | Rejection |
| --- | --- |
| the deletion tombstone holds `by` alone, naming the committing principal | `ProtocolError`: `A deletion tombstone must name the deleting principal and nothing else` |
| the space is not a Home (its stored list does not grant its own DID OWNER, or it declares a kind), or the committing principal is its own DID | `AuthorizationError`: `A Home space is deleted only by its own identity` |
| the stored ACL is valid, and its one entry is at OWNER and is the committing principal or the principal its capability resolves to through a proof chain | `AuthorizationError`: `Only the sole member of <space> may delete it` |

The first clause constrains the document's `value`, which is the deletion
tombstone. The fields beside it, such as the persisted label map, are held to
nothing more than they are on any other ACL write, so a client that writes the
whole document by carrying the stored one forward, as `writeAcl()` does, deletes
the space without dropping them.

"Nothing else" excludes a successor: a deletion tombstone does not name a space
that replaces the deleted one, and no reader follows a deleted space anywhere. A
redirect would need more than a field. Every command to a deleted space is
refused, so a successor named in the deletion tombstone would reach a reader
only as a new marker on the refusal, which each client would have to read and
decide whether to follow, and the space it names would be trusted on the word of
whoever deleted the old one. A redirect is a later change to this specification,
and a server that admits one then refuses nothing a client before it reads,
since a client ignores a marker it does not know. A space deleted before that
change has no successor, and keeps none.

A command sent to a deleted space is refused with an `AuthorizationError`,
`Space <space> is deleted`, carrying `deleted: true`, `permanentEvidence`, and
`aclRevision`, which on this refusal as on every ACL refusal is the `seq` at
which the ACL document is stored
([`04-protocol.md`](04-protocol.md#451-current-pass) §4.5.1), here the deletion
commit's. The server checks for deletion once it has routed the command to a
space it serves and, for a command that names a session, found that session
open. Every command on a session that the deletion revoked, on the connection
that held it, is refused this way too, whether it was in flight at the
revocation or arrived after it. Every other check comes after it: the access
check, INV-12's shape clauses
and these clauses, INV-13's genesis rules, and the checks of the facts a genesis
commit declares. So a second deletion tombstone, a malformed ACL write and an
ordinary write to a deleted space are all refused as a deleted space's, and none
of them reports a shape, capability or genesis failure.

No write path admits a commit to a deleted space. The server's checks above run
before the commit's write transaction starts, and another connection to the same
store can commit a deletion in between, so they are an early refusal and not the
guarantee. The guarantee is the engine's own: inside the SQLite write
transaction that applies a fresh commit, before it applies anything, the engine
reads the space's ACL document and refuses the commit when that document holds a
deletion tombstone. That holds for every fresh commit whatever its class or
path: a session's authored commit, a served run's access-list change and every
other commit carrying delegated carriage, a serving wave's `derived` commit, the
invitation service's system commits, and the operator `writeDocument` path. An
exact replay of a commit accepted before the deletion still answers from the
store, since replay detection precedes admission. A commit that writes a
deletion tombstone is held to these clauses inside that transaction too, against
the ACL document as stored there, so a member added through another connection
after the server's check is never deleted along with the space.

When the engine's check refuses a commit that the server's earlier check
admitted, the refusal reaches the committer as the server's own would have: a
session's transact gets the `AuthorizationError` above, with the `aclRevision`
the engine read; a `derived` commit and a delegated commit get a
`ProtocolError` naming the deletion, the deterministic refusal a wave's commit
step and the outbox already handle
([`serving-loop.md`](../server-side-execution/serving-loop.md#a-deleted-space));
and an invitation operation gets `space-deleted`.

The invitation service decides `space-deleted` in `invite()`, the server's
invitation entry point, inside the write transaction it runs every operation in
(`applyInvite`), so a deletion committed through another
connection is seen there as it is by the engine. Over HTTP, the router reaches
`invite()` only once the request has passed rate limiting, its proof has
verified, and its body has validated
([invitation service contract](../../../runtime/toolshed/README.md#space-invitations)).
The memory-session forms never reach `invite()` for a deleted space. A
`session.open` carrying an invitation is refused with the deleted
`AuthorizationError` above before it redeems anything
([`04-protocol.md`](04-protocol.md#412-logical-sessions-and-resume) §4.1.2),
since the deletion check precedes every other part of an open. A `space.invite`
needs a session on the space, which deletion revokes and no reopen gets back
([`04-protocol.md`](04-protocol.md#4311-spaceinvite--administer-a-spaces-invitations)
§4.3.11). So on that transport the refusal is the deleted `AuthorizationError`,
marked `deleted: true`, not `space-deleted`.

What follows the deletion commit revokes every session open on the space with
the `session/revoked` reason `deleted`, and sends no `session/admissible`. It
does so in every mode, unlike what follows an access-list change that leaves
the space in place, which revokes only in `enforce`: a deleted space refuses
every principal in every mode, so a session left open would be one whose every
command is refused. The session that committed the deletion receives its
transact response first and its revocation after, as a member's session does
when it removes its own entry.

Unlike INV-12, it holds in every mode, `off` included. Deletion cannot be
undone, and a mode in which a deleted space took commits would let one replace
its deletion tombstone and so undo it, while a mode that admitted a deletion
tombstone unchecked would let any writer delete a space for good. So in `off`
too the server tests a deletion tombstone against INV-12's shape clauses and
these clauses, and refuses every command to a deleted space, before the checks
that `off` skips. The engine's check inside the write transaction and the
serving plane's foreign grant (`foreignWriteAuthorityFor()` and
`foreignReadAuthorityFor()`) consult no mode in any case. The foreign grant's
refusal of a deleted space carries `deleted: true`, so a serving runtime's
`spaceDeleted(target)` for a foreign space reads the deletion as a client's
does.

Deleting a space reclaims no storage by itself. An operator reclaims it by
reaping the space, which keeps the deletion commit and its deletion tombstone,
and so a server sequence no lower than that commit's `seq`, and removes every
earlier commit
([random space identities](../random-space-identities.md#reaping-a-deleted-space)).
A store removed outright leaves a DID with no history, and INV-13 lets that
DID's own key write a new genesis there. A space created under
[random space identities](../random-space-identities.md) has no such key left,
but a legacy space's key can be recomputed from its name.

Layer: server admission (`#validateAclCommit` and the capability check in
`runtime/memory/v2/server.ts`, with the ACL state a deletion tombstone gives in
`readAclState`, the home test `#resolveSpaceOwnerBinding` applies, over
`resolveSpaceOwnerOf()` and the declared kind `#spaceKindOf()` reads, and the
session's `capabilityPrincipal`, which
`verifySessionOpenProofs` in `runtime/memory/v2/session-open-auth.ts` sets to a
verified chain's root issuer); engine admission of every fresh commit, inside
its write transaction (`applyCommitTransaction` in
`runtime/memory/v2/engine.ts`); the foreign grant
(`#foreignGrantOn` in `runtime/memory/v2/server.ts`); invitation admission
(`invite()` and `applyInvite` in `runtime/memory/v2/server.ts` and
`runtime/memory/v2/invites.ts`); client emission (`writeAcl()` in
`runtime/runner/src/acl-manager.ts`). The chain clause applies only where the
server admits delegations (`acl.delegations`, which toolshed sets from
`MEMORY_ACL_DELEGATIONS`, on unless set false): a server that admits none
refuses every chain, and there the clause's other branch is the only one.

Soundness direction: none — exact. Over-acceptance destroys a space a member
the list names other than the deleting principal or its chain's root issuer
still holds, or lets a deleted space take writes again. Over-rejection leaves
the space's owner no way to delete it.

Checked by: the "a deleted space" cases of
`runtime/memory/test/v2-server-acl.test.ts`, for the refusal of a space whose
ACL document holds a deletion tombstone: at `session.open` in every mode; on
each command of an open session, ahead of the command's other checks, in `off`
and `enforce`; on an operator's direct write; on an invitation operation; on the
foreign grant; and on a fresh commit inside the engine's write transaction, with
an exact replay still answered. The same file's served-change cases cover a
served change to a deleted space's access list, and
`runtime/toolshed/test/space-invites.test.ts` the invitation route's
`space-deleted`. The same "a deleted space" cases cover admitting a deletion:
the sole OWNER's in every mode, answered before every session on the space is
revoked as `deleted`; the deletion tombstone's shape; another member; a Home, by
its own identity; a service identity; a patch in `off` mode; and an operator's
direct write. `runtime/memory/test/v2-server-session-open-proofs.test.ts` covers
the chain clause, and the refusal of a Home's deletion through a chain. The
clauses are decided again inside the transact's write transaction, which no test
reaches with a member added in between.

### INV-16 — Instance-naming admission

> A space marked as holding data a naming runtime wrote admits no open, and no
> commit, from a session that does not declare `instanceNames: true`. The
> first commit admitted to a space from a session that declares it, a genesis
> commit included, marks the space, and the mark is recorded in the same store
> transaction as that commit. A server admits a declaring session's open of an
> unmarked space only while its own posture names instances. Nothing removes a
> mark, except a reap of a deleted space.

A positional runtime, one with the `instanceNames` experimental flag off, binds
a parent's children by position, and a naming runtime binds a parent's named
instances by name ([`computed-cell-identity.md`](../computed-cell-identity.md),
"Sub-pattern instance identity"). Once a naming runtime has written a parent, a
positional runtime that runs it binds its children to other documents, and
nothing in the runtime refuses it. This invariant keeps the two from both
writing one space. Before the mark, every session a space admits writes what a
positional runtime would read the same way, since a naming session that never
commits leaves the stored data as it was. After it, only naming sessions are
admitted, and only their commits.

A session declares its mode in its signed `session.open` descriptor, and one
that declares nothing is positional, which is what every runtime of a build
older than the declaration sends ([`04-protocol.md`](04-protocol.md) §4.1.2).
The declaration is self-reported, which is enough for what it guards: a runtime
of the other mode that does what its code does. A writer that misdeclares its
mode already holds WRITE on the space.

The server records the mark in a row of the space's database, beside the commit
that set it, rather than in a document or a commit field. The toolshed owning
the space opens that database, so a change of owner keeps the mark. The server
reads the mark from the space's store when it admits an open and when it
admits a commit, as it reads the kind the space's genesis commit declares.

A reap of a deleted space removes the mark, and the commit it names unless
that commit is the deletion
([`random-space-identities.md`](../random-space-identities.md#reaping-a-deleted-space)).
A deleted space admits no session (INV-15), so nothing is left for the mark to
decide.

A server's posture is the deployment's value of the `instanceNames` flag, which
the toolshed hosting it publishes on `/api/meta`. A server whose posture names
no instances admits no naming session to an unmarked space, so no space is
marked before the toolshed owning it has turned the posture on, and a
deployment switched back to off marks no more spaces. It still admits naming
sessions to marked spaces, and still refuses positional ones there. The toolshed
gives the server its posture as an option, and a server given none has a
posture that names no instances, so it refuses every naming open of an
unmarked space.

The clauses are checked in this order, each condition being what an admitted
open or commit satisfies:

| Clause | Rejection |
| --- | --- |
| an open of a marked space declares `instanceNames: true` | `SessionRevokedError` with `clientUpdateRequired: true`: `Space <space> holds data written with instance names, which this runtime does not use` |
| an open of an unmarked space that declares `instanceNames: true` is made to a server whose posture names instances | `SessionRevokedError` with `clientUpdateRequired: true`: `The server of space <space> does not name instances, and this runtime does` |
| a commit to a marked space comes from a session that declares `instanceNames: true` | `SessionRevokedError` with `clientUpdateRequired: true`: `Space <space> holds data written with instance names, which this runtime does not use` |

A resume is an open, so a positional session's resume of a marked space is
refused like a fresh open. The open clauses are checked after authorization, so
a principal the space would refuse is refused for that and learns nothing of
the mark. They use the marker the expression-result identity check uses
(§4.1.1): a client keeps it across mounts and never retries it.

The commit clause is what keeps a positional commit out of a marked space.
Once a commit marks a space, the server also revokes the space's positional
sessions with the `session/revoked` reason `instance-names`, as it revokes the
sessions an ACL commit deauthorizes. The revocation tells their clients, which
make the message `Space <space> now holds data written with instance names,
which this runtime does not use` from it and keep it as they keep the open
refusal; a late or lost revocation admits nothing, since every commit a
session makes is checked against the mark as it arrives.

The commit clause and the marking cover the commits sessions make. The commits
the server makes itself, on a principal's behalf or its own (blob writes,
delegated appends, served access-list changes, invitations, and resolving an
event's attention), run no pattern and bind no parent's children, so they
neither check the mark nor set it.

The mark is not access control, so it holds in every ACL mode, `off` included:
a server that checks no access still keeps a positional runtime from a space a
naming runtime wrote. A server that does not advertise `instanceNameMark`
neither records nor enforces the mark, so a naming runtime opens no session on
it.

Layer: server admission and commit admission (`runtime/memory/v2/server.ts`, in
`session.open` admission after authorization and before session restoration,
since the mark is read from the space's store, and where a commit is
authorized); the server's posture
(`runtime/toolshed/lib/experimental-posture.ts`); client declaration and
refusal handling (`runtime/memory/v2/client.ts`, given the mode by the
runner's session factories in `runtime/runner/src/storage/v2-remote-session.ts`,
`runtime/runner/src/storage/v2-emulate.ts` and
`runtime/runner/src/executor/loopback-storage.ts`, which the storage manager
tells the mode a `Runtime` declares from its `instanceNames` experimental
flag, and by a serving host's routed plane in
`runtime/runner/src/executor/routed-plane.ts`).

Soundness direction: over-rejection is safe. Refusing a positional session to
an unmarked space, or a naming session to an unmarked space of a server whose
posture names instances, costs availability and loses no state.
Over-acceptance, a positional session or commit admitted to a marked space,
lets a positional runtime bind a named instance's children to other documents;
a naming session admitted to an unmarked space of a server whose posture names
none lets one client close the space to every positional runtime the
deployment serves.

Checked by: `runtime/memory/test/instance-naming-admission.test.ts`, one case
per clause: the mark a naming commit records in its own transaction, genesis
included; the positional commit and the positional open and resume a marked
space refuses; the revocation of its positional sessions; the posture an
unmarked space's naming open is admitted under; and the `off` ACL mode.
`runtime/memory/test/session-open-auth.test.ts` checks that the declaration is
bound to the signed descriptor. The client's handling of the `instance-names`
revocation is tested on its own: it ends the session with a
`SessionRevokedError` that carries `clientUpdateRequired: true` and the message
above, and the client keeps it
(`runtime/memory/test/v2-session-termination.test.ts`), as does the storage
manager (`runtime/runner/test/storage-retry-space-access.test.ts`). The same
memory test file checks the client's declaration: a client whose runtime names
instances declares it in each open it signs, a reopen included, and fails its
connection permanently, sending no open, to a server that does not advertise
`instanceNameMark`, while a positional client declares nothing and connects
there. `runtime/runner/test/instance-naming-modes.test.ts` checks the boundary
between runtimes of the two modes over one memory server: a positional runtime
is refused a space a naming runtime wrote, whether it reopens, updates, starts
or loads compiled code from a parent there, and the parent's children stay
where the naming runtime bound them. The same file checks that a runtime
declares its mode to its storage manager, which refuses a runtime of the other
mode, and the posture of an emulated memory server
(`runtime/runner/src/storage/v2-emulate.ts`), which follows the mode of the
runtime it serves, and of a loopback server given none, which follows the
runtime's default; `runtime/runner/test/experimental-options.test.ts` checks
that a `Runtime` declares its mode at construction. The `instanceNames` flag
stays off until deployments turn their posture on
([`../../plans/instance-names-on.md`](../../plans/instance-names-on.md)).

## Change discipline

When a change narrows dependency recording, overlap matching, staleness
scanning, cascade scope, or retry behavior:

1. Name the invariant(s) the narrowing approaches, by ID, in the PR.
2. State why the change stays on the safe side of each soundness direction,
   including any whole-system preconditions it newly relies on — and guard
   those preconditions (assertion + generator test, as
   `assertNoIndexedArrayStructuralOps` does for INV-2).
3. If the change touches pending-stack recording, resolution ordering, or
   staleness bases, run the corresponding TLA+ configs (see
   `docs/specs/memory-v2/tla/README.md`) — add a mode to the model if the
   change introduces a new recording/basis shape. The same holds on the
   delivery side: a change to the reconnect diff base, the holdings
   declaration, or removal semantics runs the `SessionDelivery` configs,
   and a new base or declaration shape becomes a `Mode` variant there.
4. Run the differential harness; if the change makes the engine accept
   strictly more histories, the naive validator must agree on every newly
   accepted one.

When an invariant is found violated in the field or by a checker: file a
ticket, add it to the invariant's "known deviations" with the ticket ID, and
where feasible reproduce it as a TLA+ config or a differential-harness seed
before fixing — the reproduction is what certifies the fix.
