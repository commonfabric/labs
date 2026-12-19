---
status: historical
created: 2026-07-16
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/04-core-execution.md
---

# Computed Cell Identity And Write Conflict Policy

## Status

Phase 1 (minting) is implemented behind `EXPERIMENTAL_COMPUTED_CELL_IDS` and
defaults on; an explicit `false` remains a temporary rollback override.
Redesigned in July 2026, computed ids are now `computed:fid1:<hash>`:
the kind rides the URI scheme, the `FabricHash` format tag stays `fid1`, and
the earlier kind-in-hash-tag format is retired without back-compat readers
(the flag never shipped, so no such ids exist). The classifier polarity
flipped in the same redesign: internals with a writer are computed BY
DEFAULT, with an exhaustive disqualifier list, instead of computed only
under a narrow provable-pure rule. Phase 2 (server policy: the memory-v2
engine acknowledges-and-drops stale all-computed commits, the storage client
reverts the optimistic pending value on a `droppedComputed` ack instead of
promoting it) and phase 3 (lineage verification) are SPLIT INTO THEIR OWN
follow-up PR so minting can land and be exercised under fully strict
conflict semantics first. Value-equality dedupe (phase 4) and the
server-side action runner (phase 5) are not started. Derived from a design
discussion on 2026-06-30/07-01 about avoiding needless commit conflicts when
multiple clients recompute the same derived values; redesigned 2026-07.

## Summary

When a pattern is instantiated, the runner materializes internal cells whose
contents are, in many cases, pure functions of the pattern's inputs: any
runtime holding the same inputs recomputes the same values. Today the memory
server treats writes to those cells exactly like writes to authoritative
state. When two clients recompute concurrently, or when one client commits a
recompute against inputs that another client has just advanced, the server
rejects the stale commit, the losing client's action re-runs, and it commits
again — protocol churn that exists purely to converge on a value both sides
would have derived anyway.

This proposal makes the derived/authoritative distinction visible to the
memory server by minting computed internal cells under a dedicated entity URI
scheme, and relaxes the server's conflict handling for writes that target
those entities: a computed write whose reads are stale is acknowledged and
dropped instead of rejected, because reactivity guarantees the writer
recomputes from the newer inputs once they sync down. Clients keep sending
every commit — the database stays current for tools like `cf inspect`,
`localSeq`-based read resolution keeps working, and speculation lineage
preconditions stay satisfiable. Only the server's *response* to staleness
changes, and only for entities whose ids carry the computed scheme.

## Goals

- Eliminate reject/re-run/recommit churn for concurrent or stale writes to
  derived internal cells, without weakening conflict detection for
  authoritative state.
- Make the derived/authoritative classification of an entity immutable,
  client-independent, and readable by the server (and by offline tools)
  without protocol shape changes or side-channel registries.
- Keep every commit flowing to the server so the durable store remains a
  complete, inspectable materialization of all values.
- Preserve the semantics of `PendingRead.localSeq` references and
  `origin-committed` commit preconditions.
- Lay the classification groundwork the future server-side action runner
  needs to know which entities it is licensed to regenerate.

## Non-goals

- Do not skip sending recompute commits from clients. (An earlier variant of
  this idea did; it was rejected because later commits' pending reads
  reference the `localSeq` of prior local commits, `origin-committed`
  preconditions name origin commits by `localSeq`, and non-runtime readers
  such as `cf inspect` would lose visibility.)
- Do not make the memory server execute pattern code. The server compares
  read watermarks; it never computes values. A server-side action runner is
  future work that this proposal feeds but does not include.
- Do not change conflict semantics for authoritative state cells, stream
  cells, or the result cells of non-replayable builtins (`fetch*`, `llm`,
  `generateText`, `llmDialog`, `sqliteQuery`, …). Their writes are not
  re-derivable and keep strict semantics. (Replayable sync builtins —
  `map`, `ifElse`, … — are deterministic derivations and DO qualify; see
  the classification section.)
- Do not retrofit visible kind markers onto existing kinds. Stream cells
  already carry `$kind: "stream"` in their id preimage but not in their
  visible form; adding a visible marker would re-identify every existing
  stream cell. Visible kind schemes apply to newly introduced kinds only.
- Do not treat the kind scheme as a security boundary. Conflict semantics
  are a convergence mechanism; authorization is unchanged.

## Current System Overview

### Internal cell identity

The pattern builder assigns each internal root cell a `partialCause` —
the cell's declared name, the instance name of a named sub-pattern instance,
or an anonymous `{ $generated: N }` counter, with `$kind: "stream"` mixed in
for stream cells (`runtime/runner/src/builder/pattern.ts`). The counter
numbers anonymous roots in the order the builder's walk reaches them, which
is the pattern's inputs and then its result, `[UI]` tree included, so a
`{ $generated: N }` cause moves when a cell is added ahead of it anywhere in
that walk. At instantiation the runner mints the entity id from the piece's
result cell and that partial cause:

```ts
// Shown for illustration only.
createRef({}, { parent, type: "internal", cause: descriptor.partialCause })
```

(`runtime/runner/src/derived-internal-cell-ids.ts`,
`DerivedInternalCellIds.idFor()`, which `getDerivedInternalCellLink` in
`runtime/runner/src/link-utils.ts` calls; a runtime keeps the ids it has
hashed, by result cell and partial cause). A partial cause that is an object is
kept by its identity and must be deep-frozen, as the builder leaves every cause
it assigns; `idFor()` throws for one that is not. The result is a
`FabricHash`: hash bytes plus an algorithm tag, stringified as
`<tag>:<base64urlHash>`, e.g.
`fid1:abc…`
(`base/data-model/src/fabric-primitives/FabricHash.ts`). The
hash is opaque: nothing about the preimage — including `type: "internal"` or the
partial cause — is recoverable from the id. `hashOf` mints the `fid1` tag at
a single chokepoint (`base/data-model/src/value-hash/ValueHasher.ts`). The URI layer
(`runtime/runner/src/uri-utils.ts`, `toURI`/`fromURI`) prefixes an entity
scheme onto the tagged hash — historically always `of:`.

The manifest of materialized internal cells is stored in result-cell metadata
and matched by partial cause plus kind (`runtime/runner/src/runner.ts`,
`materializeDerivedInternalCells`). Setup also stamps `patternSetupBuild`, a
record of the build it staged (`runtime/runner/src/stored-setup-build.ts`): the
pattern identity it describes, a digest of the level's positional cells by
number and description, the cells holding state by number and description, and a
digest of the projection map, each result path that links a positional cell with
the cell's number. A named instance counts as a positional cell at the number
of its `legacyPartialCause`, in the cells and in the projection map alike, so a
build's record is the same whether or not it names instances. The descriptions
are the schema-free ones of
`runtime/runner/src/cause-assignment.ts`, so a schema-generator change that
moves no cell changes no record. A sub-pattern child is described by its
pattern identity and the least of the names its module gives it, so a child
its module exports under several names is described alike whichever of them a
load registers first. A record of another version than the one setup writes
reads as no record. Because a positional cause is a place in the
build, two builds of one pattern source can name different cells by one cause,
and the result projection links each slot to the cell of the build that wrote
it. A start therefore holds the stored setup against the build it loads
(`Runner.#storedSetupVerdict`): where the manifest misses one of the build's
cells or names one the build lacks, or the record describes another build, it
re-stages the internal cells and the projection when every cell that moved is
one recomputing restores. Where the record says a cell holding state moved, or
that cells holding state of one description changed so that which went where
cannot be told (`ambiguousDescriptions`), the start refuses the piece with
`PieceStateMovedError`, which names those cells: running it would instantiate
its children, and read its other cells holding state, at the loaded build's
numbers, where another cell's state sits. The refusal comes before any of the
piece's nodes are installed and before any transaction is opened, so no child
runs and nothing is written, and it leaves no in-memory registration, so the
next start judges the piece again. The start rejects with the refusal, and
`startWithCommit()` does so whether the first round of its setup commit or a
retry's reached it. A setup of the version the record names
refuses the same way, before staging anything. A child's record is judged when
the child is set up, as part of instantiating its parent's graph, and a refused
child stops its parent's start, naming the child (`PieceStateMovedError`'s
`piece`). `runSynced()` and `runSyncedWithCommit()` start the piece after their
setup commits and report that refusal to their caller, the second as the cause
of a `PatternSetupPostCommitError`, which a source update's receipt reports as
a failed refresh. A bare `run(tx)` whose start comes only after its commit, with
the child's record not yet loaded, cannot judge the child before it returns: the
piece is left not running, and the refusal is logged. The stored setup and its
record stay as evidence of what moved, until a build that numbers those cells as
the record does, or a migration that moves their state and re-stamps the
record, lets the piece run. A serving runtime counts a refusal into its
`structureLoadRefused` stat and parks the refused root until a commit to it
(`docs/specs/server-side-execution/serving-loop.md`). A document with no record
of the pattern it runs is judged by its manifest alone: it is re-staged on a
disagreement only when the build has no cell holding state, and otherwise runs
over its stored setup as it stands, a hold that reports the disagreement,
since nothing says any cell moved.

A `{ $generated: N }` cause moves with the compiler as well as with the
source: a transformer change that adds or removes an anonymous cell ahead of
another renumbers it under a pattern identity that did not change, and a
deployed piece then reads the moved cell's state from the document another
cell wrote. `deno task check-cause-assignments` holds the compiler to the
base revision's numbering of every in-tree pattern whose source is unchanged
(`docs/development/automated-gates.md`). It matches the cells of one level
across the two builds by a description that holds across compilers, and by
their order among cells of one description
(`runtime/runner/src/cause-assignment.ts`). So where cells holding state share
a description and their count or their numbers change, which cell went where
cannot be told, and the gate fails on that as well.

### Sub-pattern instance identity

A sub-pattern instance runs under a child result cell minted from the
instance's output spot, `{ resultFor: <spot> }`, and the spot is the
parent's internal cell for the instance's partial cause. Everything the child
holds hangs off that result cell, so the partial cause is the child's
identity.

In a runtime with the `instanceNames` experimental flag on
(`docs/development/EXPERIMENTAL_OPTIONS.md`, off by default), an instance bound
to a `const` is a **named instance**. The transformer wraps it in
`__cfHelpers.nameInstance(Child(...), "child")`
(`docs/specs/ts-transformer/ts_transformers_current_behavior_spec.md` §13.2),
and the builder takes that name as the instance's partial cause,
`{ $instance: "child" }`, wherever no result key, node input or authored
`.for()` names it already. The name sits under the reserved `$instance` key,
so no authored cause can equal it, and the cause carries no `$generated`, the
key of the causes the builder mints for anonymous roots. An instance
name given to more than one root in a pattern names none of them, and each
keeps a positional cause. A stream root never takes an instance name, and a
name given to one does not count toward another root's. A named instance's
child stays where it is however its siblings are rearranged, and moves only
when the instance is renamed. A named instance stamps its name on the child it
sets up, in the child's `instanceName` meta.

A named instance also records, as its descriptor's `legacyPartialCause`, the
`{ $generated: N }` it would take without its name. It still consumes that
number, so every other anonymous root keeps the number it would have without
instance names.

A parent's `instanceChildren` meta lists, as `{ name, child }` entries, the
child a named instance runs in place of the one minted at its own spot, with
`child` a link (`{ space, id, scope }`). The name is a value rather than a
record key, since an instance may take any name a `const` can, among them
names a stored record may not use as a key, such as `constructor` and
`__proto__`; an entry repeating an earlier entry's name is ignored. Binding reads it on every setup and start: a named
instance it records a child for runs that child, and any other named instance
runs the child at its own spot. The record is how a deployed parent's
positional child becomes a named instance's child without moving to a new
document.

A sub-pattern instance with a positional cause moves to another child's state
when a cell is added ahead of it, since its child is the one minted from
whatever number it now takes. A parent's setup refuses
(`refuseDisplacedChildren` in `runtime/runner/src/runner.ts`), with an error
naming whichever of the two pattern identities it knows, to set up a child:

- at a positional spot or a named instance's spot, over a stored child stamped
  with another instance's name, whatever the two pattern identities, and
  whether or not the stored child records one;
- at a positional spot or a named instance's spot, over a stored child the
  parent's `instanceChildren` records for another named instance, whatever the
  two pattern identities;
- at a positional spot, over a stored child of another pattern identity, when a
  child of the incoming pattern identity runs at another positional spot of the
  parent; or
- at a positional spot, over a stored child of another pattern identity, when
  another positional spot of the pattern sets up the stored child's pattern
  identity.

The last two see the parent's positional children having moved spots. A stored
child of a different identity with no such sign is taken for the same child
under a newer version of its own source, since a child's identity changes
whenever its own source does, so none of the rules blocks an ordinary update of
a child's source. Only positional spots are judged by the last two: a spot a
result key, a node input, `.for()` or an instance name names does not shift. A
spot a result key, a node input or `.for()` names is not judged at all, since
only a named instance stamps a child or has one recorded for it. For a named
instance, the guard judges the child `instanceChildren` records for it, where it
records one, rather than the one at its own spot. No rule judges a child that
is its space's root, which its space's genesis places whatever its cause, or a
child managed independently in a space of its own, which its parent resumes
rather than sets up. A spot whose node sets up a space's root is not counted as
another positional spot either, since its child does not sit there.

Only a parent its updater has pointed at a new pattern is judged: its stored
`patternIdentity` already names the incoming pattern, while its setup marker,
`patternSetupIdentity`, names another pattern or none. An updater moves the
pointer before the setup it asks for, and a live update follows the pointer's
move. A parent that runs whichever pattern a computation returns, such as a
`computed` choosing among sub-pattern instances, is set up with a pattern its
pointer does not yet name, and an unrelated pattern there is no sign that its
children moved. The guard reads a child only at a positional spot or a named
instance's spot that the parent's stored manifest of internal cells records,
or a child the parent's `instanceChildren` records for a named instance, since
no child can be set up at any other, so a fresh parent's setup reads no child
at all.

A parent set up under a pattern that did not name an instance holds that
instance's child at the positional spot. The first setup under a pattern that
names it carries the child over (`planInstanceCarryOver`), taking the first of
these that applies:

1. Where the pattern the parent last set up is loaded and names the instance,
   the child is the one at the `legacyPartialCause` that pattern gives the same
   instance name. This is exact. The pattern last set up is the one the
   parent's setup record describes, or, with no record of the current version,
   the one `patternSetupIdentity` names: a start repair re-stamps the record
   and leaves the marker alone, and the children sit at the numbers of the
   build the record describes. That build was made by the runtime that set the
   parent up, and the cause is one this runtime's build of the same pattern
   gives, so the record is held against this runtime's build
   (`compareStoredSetupBuild`). Where it disagrees, a number this runtime's
   builds give may name another child: the numbers of a cell holding state
   the record shows at another number, and of every cell of a description
   whose cells the record cannot be matched with, are ones it cannot vouch
   for. An instance whose cell is at such a number goes to step 3, as does one
   step 2 would place at such a spot, and step 4 is skipped for every
   instance of the parent. With no record, this runtime's build places the
   instance.
2. Where that pattern is loaded and does not name the instance, which is new or
   positional there, the instance is matched by order. Counting the new
   pattern's positional nodes and such instances of one pattern identity in the
   order the builder numbered them, the i-th takes the child at the i-th
   positional spot the previous pattern sets up under that identity. So an
   instance bound to a `const` in place of an inline one takes the inline one's
   child, whatever is inserted around it, and so does a new instance of the same
   pattern added where an inline one was deleted. Reordering instances of one
   pattern in the same update hands each the state of the one whose place it
   takes. With no such spot, or no child set up there, the instance goes on to
   the next step. An instance whose own source changed in the same update goes
   on that way, since its pattern identity changed with it, and so does a new
   instance of a pattern the previous pattern does not set up, which step 4
   then hands the child at its own `legacyPartialCause` where no move shows, as
   a parent with no instance names does.
3. Without that pattern, or where step 2 places the instance at no set-up child,
   it is the one set-up child, among the positional spots the parent's manifest
   records, whose `patternIdentity` is the instance's own child pattern
   identity, leaving out a child that a positional node of the pattern still
   sets up at its own spot under that same identity. More than one such child,
   or one that two instances would each take, goes on to the next step.
4. Otherwise, it is the child at the instance's own `legacyPartialCause`, which
   is where the child runs with no instance names, unless the parent shows the
   children have moved spots: that child carries an instance name stamp, or it
   runs a pattern identity other than the instance's own while another
   sub-pattern node sets up the identity it runs, or a child of the instance's
   own identity runs at another positional spot the manifest records.
5. Otherwise nothing is carried over. The instance starts fresh, and the setup
   logs `instance-carry-over` naming it, its positional cause and the child set
   up there, if any, and whether another instance keeps that child.

A child is carried over by one instance at most. A start's pre-sync loads the
previous pattern by identity first, and syncs the children at the positional
spots the parent's manifest records and at the positional causes the previous
pattern gives the instances it names, so the steps above find them in a runtime
that has not read them yet. The carried child's link is recorded by instance
name in the parent's `instanceChildren` meta, and binding the instance reads it
there on every later start, so carrying a child over is a one-time transition
for each deployed parent.

Step 4 is what a parent does with no instance names at all, short of a sign that
its children moved, so carrying a child over is never worse than running
positionally. Two corners are left. Where the previous pattern builds, the order
match of step 2 is a guess for instances of one pattern reordered in the same
update. Steps 3 and 4 decide an instance without the previous pattern, in a
parent with no setup marker or whose stored source no longer compiles, and an
instance step 2 places at no set-up child. There a child can take another's
state where its parent's children moved in the same update and either their
pattern identities all changed or more than one of them shares the instance's
identity, as it does with no instance names. Where its schema refuses a stored
slot, setup drops the slot and logs `setup-stored-slot-dropped` rather than
refusing.

The refusal comes before anything the setup stages commits, so a refused
update changes none of the piece's state. A live update the guard refuses
leaves the previous pattern running. The piece's pattern pointer still names
the refused pattern, though, so a fresh start sets that pattern up, refuses
again, and does not start the piece until the pointer names a pattern the guard
accepts, such as the source the piece ran before.

What this leaves open:

- Where a child's own source changed in the same update that moved it, its
  identity changed with it, so the positional rules have nothing to judge by
  and let the setup through. A child can then take another's state.
- Anonymous roots other than named instances stay positional: an instance not
  bound to a `const`, every instance in a runtime with naming off, a `.map()`
  output and the element children under it.
  When such a root moves to a number nothing held, its children are minted
  afresh and the old ones are orphaned with no refusal, since nothing sets up
  over them.
- A parent set up as part of an update of an enclosing pattern, rather than
  pointed at its new pattern by an updater, is not judged, so its own
  positional children can move onto each other's state.
- A root its updater points at an unrelated pattern is judged as though it ran
  a newer version of its own, so it can be refused where the new pattern sets
  up a stored child's pattern at another positional spot. Pointing it back at
  the pattern it ran before lets it start again.
- A runtime change to how a pattern lowers, which adds or removes an
  anonymous root, renumbers positional roots with no change to the pattern's
  source. A named instance is immune to that; carrying its child over in step
  1 relies on the previous pattern compiling under today's runtime to the
  numbering it was deployed with.
- A runtime with naming off, or one that predates instance names, binds a
  parent's children positionally, even where a naming runtime carried them
  over to their names: reopening the parent, it would run whatever instance
  now takes a carried child's positional number on that child's document. The
  memory server keeps such a runtime away: a space is marked at the first
  commit from a naming runtime, which declares its mode in every open, and the
  server admits no runtime with naming off to a marked space (INV-16 in
  [`memory-v2/09-invariants.md`](memory-v2/09-invariants.md#inv-16--instance-naming-admission)),
  so its reopen or update of such a parent is refused
  (`runtime/runner/test/instance-naming-modes.test.ts`). A naming runtime of a
  build older than the declaration declares nothing, and is admitted as
  positional. The `instanceNames` flag stays off until deployments' posture
  names instances;
  [`../plans/instance-names-on.md`](../../plans/instance-names-on.md) sequences
  that and the flip.

### Transaction provenance

The runner already distinguishes recompute transactions from event-handler
transactions, but only in process memory:

- Reactive action runs open their transaction with a `changeGroup` and set
  `tx.tx.sourceAction` (`runtime/runner/src/scheduler/action-run.ts`).
- Event dispatch sets `tx.dispatchedEventId` and `tx.tx.immediate`
  (`runtime/runner/src/scheduler/events.ts`).

(A retired mechanism once attached a `SchedulerActionObservation` to
reactive runs' commits behind `EXPERIMENTAL_PERSISTENT_SCHEDULER_STATE`;
both were deleted by server-execution v2 Phase 1 stage C — see
[the archived spec](persistent-scheduler-state.md).)

### Commit conflict handling

`ClientCommit` (`runtime/memory/v2.ts`) carries `localSeq`, a read set
(confirmed reads with sequence watermarks, pending reads referencing prior
local commits by `localSeq`), operations, and optional preconditions. A
commit whose reads are stale relative to the space head is rejected; the
client's scheduler re-runs the action against the newer inputs and commits
again. The (since-deleted) persistent-scheduler-state work already performed per-entry
keep/drop decisions on exactly this read-watermark basis for no-op
observation batches, recording dropped replay rows rather than surfacing
conflicts.

## Problem Statement

For a derived internal cell, a conflict between two clients is never
meaningful: if their inputs matched, their values match; if their inputs
differed, one client was stale and will recompute when the newer input
arrives. The reject-and-retry cycle spends protocol round-trips and commit
log entries converging on a value the system was always going to reach.
Worse, as more clients share spaces, the probability of two runtimes
recomputing the same node concurrently grows, so the churn scales with
exactly the deployments we want to work well.

The server cannot currently tell derived writes from authoritative ones. The
in-process provenance markers do not cross the wire, the observation
`actionKind` is an optional blob behind an experimental flag and absent on
the event path (so absence is not a safe discriminator), and the entity id
is an opaque hash.

## Proposed Model

### Id grammar: the `computed:` URI scheme

A computed cell's id is a **kinded entity URI**:

```
computed:fid1:<base64urlHash>
```

The `computed:` scheme REPLACES `of:` for these entities — a computed id is
never written `of:…`. `of:fid1:<hash>` remains the unkinded form with
strict, authoritative semantics. The kind rides the URI scheme, NOT the
`FabricHash` format tag: the tag stays `fid1` (same bytes, same hashing,
same last-colon `FabricHash.fromString` parse), and no hash-layer parser
needs to learn anything.

Kind parsing is by scheme (`entityKindOfIdString`,
`base/data-model/src/entity-kind.ts`): the segment
before the FIRST colon. `computed:fid1:H` parses as kind `"computed"`;
`of:` URIs, bare tagged hashes (`fid1:H`), non-entity URIs (`data:`),
colon-free strings, and UNKNOWN schemes (e.g. `future:fid1:H`) all parse as
no kind, which callers must treat as strict/authoritative — never relaxed.

Rules:

- **The hash preimage is kind-free.** A computed cell and a state cell
  minted from the same cause share hash bytes; the URI scheme is the ONLY
  representation of the kind and the sole distinguisher. This is a
  deliberate relaxation: under the fail-open classifier the kind is a
  conflict-policy hint, not a purity guarantee, so hash-level separation
  buys nothing — but it makes the next rule load-bearing rather than
  advisory, and any keying done on stripped or bare hashes is unsound.
- **The URI string is the identity.** `fromURI` strips the scheme, and the
  bare hash no longer carries the kind, so a round-trip through the bare
  hash ALIASES the computed entity with its `of:` sibling of the same
  cause. Never rebuild a computed cell's URI from its bare hash, and never
  key subscriptions or caches on scheme-stripped ids. `toURI(value, kind)`
  throws when handed a kind alongside an already-schemed string — an
  existing identity is never re-schemed. The one sanctioned stripped form
  is `PieceHandle.id()` (runtime-client): a piece-root ROUTING/DISPLAY
  accessor whose consumers are shell URLs, `cf-piece` lookups, and
  favorites equality against URL-derived bare pieceIds. It strips `of:`
  only (a `computed:` scheme stays visible), and piece roots are minted
  unkinded, so it never launders a computed id into the bare world.
  `CellHandle.id()` returns the FULL schemed id and is safe as identity.
- **One mint site.** `getDerivedInternalCellLink`
  (`runtime/runner/src/link-utils.ts`) applies `descriptor.kind` as the
  URI scheme via `toURI`; a kind change names a different entity because
  the URI string differs, even though the hash bytes do not.
- **Absence means strict.** Unkinded ids — every existing entity — keep
  authoritative conflict semantics. There is no migration; only newly
  minted computed cells get the new scheme, and the server's conservative
  default covers everything it cannot classify.

Below the URI layer nothing routes on the scheme: storage and the memory
engine treat `URI` as an opaque string key (`snapshot:` and Fabric `data:` URIs are read locally), so computed docs flow as ordinary documents. The scheme is learned
only by the URI codecs (`uri-utils.ts`, `fabric-import-specifier.ts`,
`fabric-ref-resolution.ts`) and read by the engine's drop policy via
`entityKindOfIdString`.

Terminology: the entity KIND is the semantic property (re-derivability,
conflict policy); the URI SCHEME is its representation in the id string —
a "kinded scheme" encodes a kind, `of:` is the unkinded default. Two other
uses of "kind" in the runtime are related concepts under a shared word,
not entity kinds: stream cells' `$kind: "stream"` is the same
flavor-distinction implemented by the older, preimage-mixed mechanism
(invisible in the id string; a future migration to a visible `stream:`
scheme is left open but excluded by the Non-goals above), and `asCell`
kinds (`"cell"`, `"stream"`, `"opaque"`, …) are handle CAPABILITY kinds —
properties of a binding, unrelated to identity. The full delineation lives
at the definition site, `entity-kind.ts`.

### Builder-side classification

The classifier (`assignComputedCellKinds`,
`runtime/runner/src/builder/pattern.ts`) runs at pattern build time, gated
on the flag. Its polarity is **computed by default**: an internal cell with
a writer is tagged `computed` unless something disqualifies it — even when
its computation involves writes, because a replayable writer
deterministically reproduces every write it makes, so dropping one loses
nothing. (The authored escape hatches `safeDateNow()` / `nonPrivateRandom()`
can break this determinism inside an otherwise-qualifying compute; handling
is undecided — see Open Questions.) A cell is tagged iff:

- **It has at least one writer** — a node listing its root under
  `node.outputs`. Zero-writer cells are seeded state and are never tagged.
- **No writer disqualifies** (`writerDisqualifies`). Disqualifying writers
  are exactly:
  - handler wrappers (`wrapper === "handler"`);
  - effect modules (`isEffect === true`);
  - `raw`, `isolated`, unrecognized module types, and opaque non-module
    values;
  - `type: "ref"` builtins whose `implementation` name is not proven
    replayable (see the registry below) — unknown names fail STRICT.

  `javascript`, `pattern`, and `passthrough` writers qualify. Capture
  writes and `materializerWriteInputPaths` do NOT disqualify — those
  writes replay. (`captureWritesAnalyzed`, the transformer's
  exhaustive-write assertion, is still emitted but is pure provenance now;
  the classifier no longer consumes it.) `passthrough` is a one-shot
  deterministic copy of its input binding. `pattern` writers qualifying is
  a monitored bet: if dropped instantiation writes fail to converge in
  practice, the one-line fallback is to move `"pattern"` to the
  disqualifying set.
- **Its root is never handed WRITABLE into another node**
  (`collectInputDisqualifiedRoots`). The graph's input/output labeling is
  not a write-capability boundary: any node holding a writable handle can
  write through its *inputs* (handlers through their `$ctx` captures,
  `llmDialog` through its `messages` binding), and those writes never
  appear under `outputs`. So writes must be audited by capability — who
  holds a writable handle — not by writer labels alone. Per node type:
  - *Schema-carrying handlers*: the bound `$ctx` value is walked in
    parallel with `argumentSchema.properties.$ctx`
    (`collectWritablyBoundRoots`), collecting the roots at positions whose
    covering subschema may grant a non-read-only `asCell` handle
    (read-only kinds: `opaque`, `comparable`, `readonly`; everything else,
    including unrecognized kinds, counts as write-capable). Read-only
    captures collect nothing — in such a handler, write capability flows
    only through `asCell` handles — so a computed value captured read-only
    by a handler stays computed. Any subtree the walk cannot align falls
    back to collecting ALL roots in that value subtree: boolean or missing
    subschemas where a grant may exist, value/schema shape mismatches, and
    positions carrying unmodeled schema keywords. The provably-handle-free
    test is `$ref`-aware: a subschema containing `$ref`/`$dynamicRef` (or
    any composition keyword the walk does not model — `allOf`, `oneOf`,
    `if`/`then`/`else`, `patternProperties`, …) is treated as
    possibly-granting, because the writable grant could hide behind the
    reference. Under-collection here would silently drop user writes, so
    every structural doubt disqualifies.
  - *Schema-less handlers*: every input root disqualifies.
  - *Sub-pattern nodes* (`type: "pattern"`): every input root disqualifies
    — pattern arguments are writable-by-default aliases, and handlers
    inside the sub-pattern are invisible at this layer.
  - *Op-sub-pattern builtins* (`map`, `filter`, `flatMap`): outputs
    qualify (the mapping replays deterministically) but every input root
    disqualifies — the op sub-pattern may contain handlers that write the
    source elements.
  - *Non-replayable/unknown builtins, effects, raw/isolated modules*:
    every input root disqualifies. Non-replayable builtins may write
    through their inputs — the proof case is `llmDialog`, which pushes
    onto its `messages` input.
  - *Qualifying `javascript` computes and `passthrough`*: inputs do not
    disqualify; their (replayable) writes are covered on the writer side.
- **It is not a stream.**

The failure directions are asymmetric by design. SHAPE questions fail open
only where write capability is provably absent; any structural doubt
disqualifies. NAME questions fail strict: a builtin name not in the
registry disqualifies. The misclassification asymmetry drives both: tagging
a computed cell as state costs a missed optimization; tagging state as
computed means the server silently drops user writes.

#### The replayability registry

Builtins appear at classification time as `type: "ref"` modules whose
`implementation` is a string NAME — the runtime's module registrations are
invisible to the builder — so replayability is decided by name against
`REPLAYABLE_BUILTIN_REFS`
(`runtime/runner/src/builder/builtin-replayability.ts`): `map`, `filter`,
`flatMap`, `ifElse`, `when`, `unless`, `sqliteDatabase`. Every other name is
non-replayable, including the documented set `fetchBinary`, `fetchText`,
`fetchJson`, `fetchJsonUnchecked`, `fetchProgram`, `streamData`, `llm`,
`llmDialog`, `compileAndRun`, `generateObject`, `generateText`,
`navigateTo`, `wish`, and `sqliteQuery` (a server round-trip, even though
its name suggests a query). The registry is deliberately NOT derived from
the scheduler's `isEffect`, which carries scheduler semantics and says
nothing about replay; do not repurpose it. `isEffect` is one of the ways a node
becomes a standing demand root, and of these names only `navigateTo` carries
it. A node reaches the same standing demand by other routes too: `llmDialog`
holds it as a materializer, through the envelope it declares over the
`messages` cell it writes. A reciprocal comment at `registerBuiltins`
(`builtins/index.ts`) keeps the registry in sync when builtins are added.

#### Accepted consequence: result-surface exposure

Exposure of a computed cell on the pattern's result surface no longer
disqualifies it (the old classifier's result-surface machinery is deleted).
This scopes the conflict-policy invariant precisely: "a write to a
non-computed entity is never dropped" is a statement about the CELL's kind,
not about the writer. The cell is computed; the writer of a dropped write
may be foreign — an embedder holding a writable handle obtained through the
exposed result surface can have its stale write into the computed cell
acknowledged-and-dropped. That is accepted: the derivation re-establishes
the value, and writing non-derived data through another pattern's derived
output was never a supported contract.

### Server conflict policy

At commit-apply time the engine classifies each semantic operation by
parsing the kind from its entity id string (`entityKindOfIdString`; unknown
schemes parse as no kind and stay strict). Policy:

- **All-computed commits** (every semantic operation targets a
  computed-kind entity):
  - Reads current → accept normally. Optionally dedupe value-equal writes
    (see Open Questions).
  - Reads stale → **acknowledge and drop.** No rejection is signaled, no
    retry is expected. The client's own scheduler re-runs the action when
    the winning input syncs down; convergence is unchanged, churn is
    eliminated.
  - Two current commits racing on the same computed entity: first wins.
    Determinism says the values should be identical; if they differ, that is
    a nondeterminism bug surfacing, and first-wins still converges because
    the losing client is corrected on sync-down.
- **Mixed commits** (computed and non-computed operations together): strict
  semantics for the whole commit. Atomicity is preserved; partial
  application of a commit is never introduced. Pure recompute transactions
  write only their computed output cells, so the all-computed case is the
  common one.
- **Non-computed commits**: unchanged.

An acknowledged-and-dropped commit consumes its `localSeq` — replay dedupe
must keep working regardless of anything below. The REST of the dropped
commit's lineage semantics are **PROVISIONAL**, not settled. Treating a
dropped commit as accepted for `origin-committed` preconditions and
`PendingRead.localSeq` resolution makes the *bookkeeping* consistent
without making a descendant's *payload* consistent: a client can build
commit B from commit A's optimistic value before A's ack arrives, so B's
serialized operations already embed `g(X_v1)`; if A is dropped, resolving
B's pending read against the winning `X_v2` does not recompute that
payload — B would appear to read `X_v2` while writing `g(X_v1)`. For an
all-computed B, recompute eventually paves over the phantom; for a B that
writes authoritative state, the phantom persists. The follow-up
implementation must therefore ensure a descendant derived from a dropped
optimistic value is rejected, retried, recomputed, or proven independent
of the dropped value (e.g. cascade-dropping computed-only lineage and
strictly rejecting anything else) before these semantics can be considered
final.

### Client behavior

None required beyond minting. The drop is invisible: the client applied its
write optimistically, the server acks (the storage client reverts the
optimistic pending value on the `droppedComputed` ack rather than promoting
it), and the authoritative value arrives through the normal subscription
path exactly as a lost conflict does today — minus the rejection, the
action re-run, and the second commit.

### Version-skew rollout

New-form ids are a data-compatibility event, so
`EXPERIMENTAL_COMPUTED_CELL_IDS` gates MINTING only and defaults on; readers in
this codebase accept both forms unconditionally. An explicit `false` remains a
rollback override for version skew. The skew hazard is one-directional:

- **Old clients are the hard constraint.** A client predating the scheme
  THROWS in `fromURI` on a `computed:` id arriving via sync (`Invalid
  URI`). Enabling minting anywhere therefore poisons shared spaces for
  every stale client reading them. Do not graduate the flag until all
  syncing clients carry the `computed:`-aware readers.
- **Old servers are safe.** A server predating the scheme parses
  `computed:` as an unknown scheme ⇒ no kind ⇒ strict conflict semantics.
  The optimization is lost; correctness is not.

### Kind flips across pattern versions

A cell whose kind changes between pattern versions (e.g. a `computed(...)`
refactored into handler-managed state) mints a different id — same hash
bytes, different URI scheme, distinct identity. This is
semantically correct, not a migration problem: in the computed→state
direction the orphaned value was derived garbage; in the state→computed
direction the old value is superseded by derivation. Either way the old
contents are meaningless under the new kind, and the manifest's
partial-cause matching materializes the new cell and drops the stale entry
naturally.

Internal-cell identity is already refactor-fragile — anonymous cells re-mint
when a cell is added ahead of them in the builder's walk, named cells and
named sub-pattern instances on rename — so kind
flips add a trigger to an existing hazard class (durable cross-piece links
pointing at an orphaned entity), not a new class. The flipped classifier
polarity widens the set of cells that flip when a pattern edit adds or
removes a disqualifier (e.g. introducing a writable handler capture of a
previously computed cell), which is the same hazard at higher frequency.

### Trust model

The kind scheme is client-asserted; the server cannot verify purity without
executing code. What the design guarantees instead:

- **Immutability.** The kind is part of identity. There is no retag
  operation, no migration case, and no surface where a buggy or malicious
  client demotes an existing state cell to computed to get its writes
  stale-dropped: changing the scheme necessarily changes the id, i.e. names
  a different entity.
- **Blast-radius containment.** A client that mints a computed-schemed id
  and writes non-derived data through it only relaxes conflict semantics
  for entities it created itself. It gains no ability to affect the
  conflict handling of anyone else's data.
- **Honest tagging by construction.** The kind originates in the builder's
  structural analysis, never in pattern-author-controlled values.

## Relationship To Durable Scheduler State

This section originally leaned on the persistent-scheduler-state work,
which server-execution v2 Phase 1 stage C deleted (the archived account is
[persistent-scheduler-state.md](persistent-scheduler-state.md);
the durable successor is the basis index,
[serving-loop.md §3b](server-side-execution/v2/serving-loop.md)). What that
changes here:

- The server-side machinery this policy needs — comparing a payload's read
  watermarks against heads and making per-entry keep/drop decisions with
  dropped-replay bookkeeping — existed for no-op observation batches and was
  deleted with them. It is prior art now: implementing this policy means
  rebuilding that mechanism on the engine for semantic operations on
  computed-kind entities, not extending a live one.
- The rehydration-trust problem this proposal de-risked is moot in its old
  form (nothing rehydrates from persisted observations anymore); the same
  property — a wrong computed write degrades to a recompute, never a
  correctness cliff — is exactly what makes computed-kind entities safe for
  the serving loop's drop-on-stale wave commits (serving-loop.md §3d).
- The knowledge layer for the server-side action runner is now the
  server-execution v2 arc: the basis index supplies staleness, computed-kind
  ids supply the set of entities the server is licensed to regenerate;
  `ClientCommit.codeCID`
  supplies code identity. Execution remains the missing (and out-of-scope)
  half.

## Correctness Invariants

- A write to a non-computed entity is never dropped, deduped, or otherwise
  relaxed by this policy. (Scoped by the accepted consequence above: the
  invariant keys on the target CELL's kind. A foreign writer's write INTO a
  computed cell — e.g. through a result-surface handle — is a computed
  write and may be dropped.)
- A commit is either applied whole or dropped whole; mixed commits are never
  partially applied.
- An acknowledged-and-dropped commit consumes its `localSeq` (replay
  dedupe). PROVISIONAL — see Server conflict policy: whether it also
  satisfies `origin-committed` preconditions and resolves `PendingRead`
  references as if applied is NOT settled; the follow-up must first close
  the phantom-descendant hazard (a dependent commit whose payload embeds
  the dropped optimistic value must not apply unchanged).
- For deterministic computations, all clients converge on identical values
  and identical entity ids without any client observing a conflict on a
  computed entity.
- For a nondeterministic computation mistakenly tagged computed, the system
  still converges (first-wins plus sync-down correction); the failure mode
  is value flapping, never divergence or data loss.
- Existing entities and unkinded ids behave exactly as before the change.

## Phased Plan

1. **Minting** (implemented, redesigned). Kind applied as the URI scheme
   by `toURI` at the single mint site (the hash preimage is kind-free);
   computed-by-default classifier with the exhaustive disqualifier
   list and the name registry; kind-aware descriptor/manifest matching.
   Gated behind `EXPERIMENTAL_COMPUTED_CELL_IDS`: the flag controls id
   creation only, and readers accept both forms unconditionally from the
   start.
2. **Server policy, drop-on-stale** (split into its own follow-up PR).
   Engine-side kind parse at commit-apply; ack-and-drop for all-computed
   stale commits, with `droppedComputed` bookkeeping for inspectability,
   rebuilding the deleted persistent-scheduler-state keep/drop path as
   prior art. Backed out of
   the minting branch so phase 1 can land and be exercised under fully
   strict conflict semantics; ships gated behind its own flag.
3. **Lineage integration** (with phase 2; semantics provisional). Settle
   the dropped-origin semantics for `origin-committed` and
   `PendingRead.localSeq`: a descendant derived from a dropped optimistic
   value must be rejected, retried, recomputed, or proven independent of
   it — then validate lineage SAFETY (no phantom descendant payload
   applies) under the speculation test suites.
4. **Value-equality dedupe** for current-read computed commits, if the
   measured commit-log savings justify the comparison cost.
5. **Later:** server-side action runner consumes the kinds (separate spec).

## Test Strategy

- Unit: scheme-based kind parsing (`computed:fid1:H` ⇒ computed; `of:`,
  bare, `data:`, and unknown `future:fid1:H` forms ⇒ no kind);
  `toURI`/`fromURI` round-trips, including the kind-plus-schemed-string
  throw; the kind-free preimage (same cause ⇒ same hash bytes; the scheme
  is the sole distinguisher); import-specifier round-trip of computed
  refs.
- Builder: positive battery for the fail-open rule (capture-writes lift,
  handle-bearing lift without provenance, sync-builtin writers, read-only
  handler captures, result-surface exposure) and negative battery for every
  disqualifier (async-builtin writer, unknown ref name, write-capable
  `asCell` handler capture, stream, zero-writer cell, sub-pattern input,
  op-sub-pattern builtin input); a registry
  cross-check that every registered builtin name is either replayable or on
  the documented non-replayable list; a pattern refactor that flips a
  cell's kind mints a new id and re-materializes via the manifest.
- Engine: all-computed stale commit is acked, dropped, and recorded, and
  replay stays idempotent; lineage SAFETY for dependents (per the
  provisional semantics above): a descendant commit whose payload was
  derived from the dropped optimistic value must not apply unchanged —
  the tests validate whichever reject/retry/cascade resolution the
  follow-up settles on, rather than prescribing that every dropped origin
  satisfy downstream dependencies; mixed commit keeps strict semantics;
  race of two current computed commits is first-wins; unknown-scheme ids
  stay strict.
- Integration: two-client scenario where both recompute the same node —
  assert convergence with zero conflict-driven action re-runs; default-on
  instantiation syncs a manifest-linked `computed:fid1:` id through storage
  and reads it back (no special routing below the URI layer); `cf inspect`
  shows the computed value and the drop bookkeeping.

## Open Questions

- Should the engine cache per-entity kind or parse per operation? Parsing a
  string prefix is likely cheap enough to skip the cache.
- Is value-equality dedupe on current-read commits worth the comparison
  cost, or does drop-on-stale capture nearly all of the win?
- How should dropped commits surface in telemetry and `cf inspect` so that
  a misclassified cell (state writes being silently dropped) is diagnosable
  rather than mysterious? The flipped classifier polarity raises the
  stakes: the input-side `$ctx` walk is the code whose under-collection
  would produce exactly this failure.
- Do `type: "pattern"` writers stay qualifying? Instantiation writes are
  expected to converge on replay; if they do not in practice, `"pattern"`
  moves to the disqualifying writer set (a one-line change).
- Interaction with multi-space commits (`enableMultiSpaceWrites`): per-space
  commits classify independently, but the partial-failure contract needs
  re-reading against ack-and-drop.
- Whether CFC flow-label derivation needs to observe dropped writes, or is
  indifferent to them.
- Authored nondeterminism escape hatches: `safeDateNow()` and
  `nonPrivateRandom()` are callable inside `computed()`/`lift()` bodies, so
  a `javascript` compute can be nondeterministic while still qualifying as
  a computed writer — no layer scans callback source for these calls.
  Today this rests on the nondeterminism invariant (first-wins plus
  sync-down correction; the failure mode is value flapping, never
  divergence or data loss). Undecided how to handle them: keep that
  stance, or fail closed by tainting modules that call the escape hatches
  so their output cells stay strict — the transformer's capability
  analysis (`capability-analysis.ts`) is the natural place to detect the
  calls, including through module-scope helpers via its interprocedural
  summaries.
- Deferred tooling gap: `extractEntityId()` in the shell's
  `src/lib/scheduler-graph-layout.ts` groups debug graph nodes by their full
  schemed entity URI, so an `of:` doc and a `computed:` doc minted from the
  same cause fall into separate groups, but nothing in the graph view marks a
  group or a node as computed. The scheduler treats computed cells
  differently (ack-and-drop instead of conflict retry, recompute-on-sync
  convergence), so the kind is a scheduling-relevant property the graph view
  should surface as a first-class visual dimension, such as a distinct
  color or badge for computed nodes, so that drop-and-recompute behavior is
  legible when debugging settle waves.
