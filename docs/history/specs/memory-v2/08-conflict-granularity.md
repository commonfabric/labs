---
status: historical
created: 2026-06-23
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/06-store-and-commit.md
---

# Commit-conflict granularity

This note describes how Memory v2 decides whether a committing transaction's
**reads** conflict with concurrent **writes**, the four refinements that make
distinct, non-interacting operations stop colliding, and how a client states a
subtree it read in full.

## The model

A commit carries a read-set (`confirmed` / `pending`) and a set of write
operations. On commit the server checks, for each read, whether any write with a
higher `seq` on the same entity invalidates it (`findConflictSeq`). The check is
two-tier:

- **Tier-1** (`set` / `delete`): path-**blind**. A whole-document set or delete
  conflicts with *any* read of that entity — the document the reader observed no
  longer exists in the form it saw.
- **Tier-2** (`patch`): path-**aware**. A patch conflicts with a read only if a
  touched path overlaps the read path.

The conflict a read reports is the newest `set` or `delete` after its basis,
whatever its path, when there is one, and otherwise the newest overlapping
patch.

The reads of one commit commonly share a document and a basis — a per-key write
of K keys reads K paths of one map — so a scan of the patches after a basis
indexes their touched paths, newest first, and a scan that reaches the last of
them serves every later read of the same document and exclusion at that basis
or a later one, which conflicts with the newest patch it matches exactly when
that patch is newer than its basis. Such a read is decided from the index in
time proportional to its path's depth, whatever the number of patches. A read that conflicts stops the scan at the
patch it conflicts with. The index decides exactly what the predicates the
sections below name, `patchOverlapsRead` and `patchOverlapsNonRecursiveRead`,
decide; they remain the definition of a Tier-2 conflict.

The bug this note addresses: two writers touching **different keys of the same
container** (e.g. `votes.alice` and `votes.bob`) collided at Tier-2 even though
neither logically depended on the other, exhausting the retry budget and dropping
writes under contention. Three independent sources of spurious dependencies
produced that collision; each is removed at its own seam.

## 1. Recursive reads use leaf-only touched paths

`touchedPathsForPatch` historically injected a patch's **parent** path for
`add`/`remove`/`move`, so a key add to `["value","map","k"]` also "touched"
`["value","map"]`. For a **recursive** read that parent path is:

- **redundant** — bidirectional `pathsOverlap` already matches a container reader
  (`["value","map"]`) against the leaf write (`["value","map","k"]`), because the
  container read is a *prefix of* the leaf; and
- **harmful** — the injected parent also prefix-matches every disjoint **sibling**
  reader (`["value","map","j"]`, a distinct-key writer's own-key/diff and
  link-resolution reads), whose value did not change.

`patchOverlapsRead` now uses **leaf-only** touched paths (`touchedLeafPathsForPatch`)
— the same discipline already applied to the scheduler reader-dirty index
(CT-1623). Same-key writes still conflict (the leaf exactly matches an own-key
read); whole-container and keyset readers still conflict (their read prefixes the
leaf). Only the spurious sibling match is dropped. The one shape where leaf-only could
miss a conflict — an array **index shift** — never arises from the runner; see
[Array writes and the leaf-only matcher](#array-writes-and-the-leaf-only-matcher)
below.

### Array writes and the leaf-only matcher

Leaf-only matching has exactly one blind spot: an `add`/`remove`/`move` whose
target is an **array index**. Such an op *shifts* sibling elements, but its leaf
path captures only the touched index — so a recursive reader of a shifted sibling
(`arr/5` after an insert at `arr/2`) would neither conflict on commit nor
re-trigger via the (also leaf-only) reader-dirty index. That would be a silent
stale read.

A segment is an index because the container above it is an array, not because
of how it is written. A plain object may be keyed by strings written as
non-negative integers — ids, counters, timestamps — and an `add` or a `remove`
at such a key shifts no sibling. Its leaf path is the whole of what it changed,
and the parent injection of §2 reports the key-set change to a shape reader as
it does for any other key, so leaf-only matching has no blind spot there.

This is safe because **the runner never emits an indexed-array
`add`/`remove`/`move`**. `buildArrayPatchCandidates`
(runner `storage/v2-transaction.ts`) encodes every array change as one of three
shapes, all of which both the leaf-only commit matcher and the leaf-only
reader-dirty index handle conservatively:

- **in-place element change** → `replace` at `arr/i` (leaf-exact; no shift).
  A change that keeps the array's length travels this way, a move included,
  unless it would replace more than 64 elements;
- **insertion, removal, or a long move anywhere in the array** → a `splice`
  whose path **is the array** (`arr`) for each run of a shortest edit script
  between the two arrays, which prefix-matches every index reader below it. A
  tail grow or shrink is the one-splice case. The runs come from a script of
  at most 64 edits, and the splices are sent where they carry fewer elements
  than the per-index shape would, none of them one that shape leaves in
  place; otherwise the change goes per index, a
  `replace` at each index whose element changed or shifted and a tail
  `splice`; and
- **messy cases** (an array with a hole in it) → a whole-array `replace` at
  `arr` (same conservative coverage).

A splice names positions, and the engine applies it to whatever array it
holds when the commit lands. So a change goes as edit-script splices only
where the commit carries a recursive read of the array or of a path above it
(the reads `commitReadActivities()` in runner
`storage/commit-read-activities.ts` keeps): that read makes the engine refuse
the commit where anything beneath the array moved since, so the splices land
on exactly the array they were diffed from and stand for the per-index writes
they replace. A commit without such a read, a blind UI-input write among
them, goes per index, which leaves each index it wrote holding its value
however the array moved. So does a transaction a serving loop runs in a wave,
a derivation's or an event handler's: the wave batch it is sealed into carries
no read set the engine checks, and the wave judges each patch of an event
handler's commit against the later writes of the session that fired the event,
dropping the ones they overwrote (server-side-execution serving-loop.md §3d),
which it cannot do to part of a splice.

Edit-script splices go marked (`pinned` on the `splice` op), and only over a
connection that is up to a server that advertises `markedSplicesV1`, as every
server of a build that reads the mark does; otherwise the change goes per index.
A server that predates the mark reads a stored marked splice as overwriting
nothing, so under server execution a deployment must not roll back to one. What a commit's marked splices overwrote
is read back by comparing the array's values before and after the commit, from
the first splice's index on (`overwrittenArrayElements()` in memory
`v2/engine.ts`, for server-side-execution serving-loop.md §3d). That is exact
because the engine admits a marked splice only under a recursive read covering
its array on the branch the commit writes (a confirmed read, or a pending one
naming its `basisSeq`), with its document in no other operation of the commit,
and alone on its array: nothing else in its patch operation touches the array at or past
the first splice's index, adds, removes or moves one of its elements, touches
the array or a value above it (save a splice of an outer array past the
element the array is in), or moves the array by adding, removing or moving an
element of an outer array at or before it (`refuseUnfoundedMarkedSplices()`).
So a document the commit also changes text in goes per index: the text change
travels as an `apply-op`, an operation of its own on the document. An unmarked
splice, such as the tail splice of the per-index form, is read as
overwriting nothing. The engine also refuses a splice whose index or count is
not a whole number.

A length change already puts a splice on the array's path, so sending it as
splices throughout costs no conflict precision; a change that keeps the length
gives up the per-element precision of its `replace`s only where they would be
many. An array a mergeable op's suppression reaches is diffed per index, the
shape the suppression is written against (see
[mergeable collection writes](../../../features/mergeable-collection-writes.md)).

`move` is never generated at all. So an array index shift always reaches the
engine as a `splice` or whole-array `replace` on the array path — never as an
indexed structural op.

Which array a write is diffed against is decided by `findArrayPatchPath`
(runner `storage/v2-transaction.ts`), from the document the commit started from
and the one it leaves. A write beneath an element both documents hold is diffed
against the deepest array above it. A write beneath an element one document
lacks is a change to the array that gains or loses that element, and is diffed
there: an element that arrives holding a nested array, or a record with an
array inside it, reaches the engine in one of the three shapes above, on the
array that holds the element. An array that arrives beneath a new key of a
plain object is sent whole, as an `add` at its own path.

With no array above it, a write is diffed at the path it was made at, and that
holds for a key written as an integer, inside the range of array indices or
past it, and for a key named `length`: beneath a plain object each is a key of
that object. So a record keyed by ids or counters keeps the per-key granularity
of §1, and a mergeable op at such a key (an `increment`, a first `append`)
travels alone, with no `replace` of the record beside it to undo it.

One case is sent coarser. The engine creates a container the stored document
lacks as it applies an `add` beneath it, and shapes it by the segment that
follows: an array for an index inside the range or for `-`, an object for
anything else (`01-data-model.md` §6.2). Where the commit holds a plain object
at a path the starting document lacks, and a segment that would make the
engine create an array follows it, the generator sends that object whole, as
one `add` at its path.

Because the safety of leaf-only matching *depends* on this — and it is a
whole-system property of the producer rather than something the engine enforces —
it is guarded two ways:

- a runtime assertion, `assertNoIndexedArrayStructuralOps`, runs at the sole
  patch-generator chokepoint (`buildPatchOperation`) and throws if a future
  regression ever emits an indexed-array `add`/`remove`/`move`. It reads the
  container off the two documents the patch was diffed between: an op is
  refused where its last segment is written as an index and the path above
  that segment holds an array in either document, and an op at a key of a
  plain object passes however the key is written; and
- a generator test (`runtime/runner/test/memory-v2-native-commit.test.ts`,
  "v2 patch generator never emits indexed-array add/remove/move") drives every
  array idiom through real cell writes and asserts the emitted ops.

The engine still *accepts* indexed-array structural ops — they remain
protocol-legal (the nonRecursive matcher handles them via parent injection, and
stacked-commit tests exercise committed `move`s). The guarantee is narrower and
lives on the producer side: the **runner** never emits one, which is what keeps
the recursive leaf-only matcher free of false-negatives in production.

## 2. Shape (nonRecursive) reads conflict only at-or-above the read path

A read can be **shape-only**: the reader observed a container's key-set /
existence but not the deep values beneath it (QueryResultProxy creation,
`ownKeys`, `getOwnPropertyDescriptor`, `has`, array `length`). Such reads are now
tagged `nonRecursive` and carried through to the engine (previously the flag was
stripped at the client boundary).

For a nonRecursive read, `patchOverlapsNonRecursiveRead` conflicts only with a
write touching the read path **itself or an ancestor** — `isPrefixPath(touched,
readPath)`. This keeps the **parent-injecting** `touchedPathsForPatch`, so a key
`add`/`remove` (which injects the container's path) still conflicts with a keyset
reader — the shape it observed changed. A disjoint deep-value `replace` strictly
*below* the read path does not conflict.

The shallow predicate is not a subset of the recursive one. The parent a key
`add` or `remove` injects lies above every sibling of that key, so a shallow
read of a sibling conflicts with it — an `add` at `/value/c` against a shallow
read of `/value/b` — where a recursive read of the sibling, matched on leaf
paths alone (§1), does not. The shape reader pays a retry for a key set it did
not observe.

What a shape read observed changes only by a write at or above its path, or by
a change to its path's key set, which a patch reports by injecting the path as a
parent: `add`, `remove` and `move` always, and a mergeable op when it carries
`createsKey` (below). Whether a patch changes a key set is decided by its
writer, from the writer's base — `add` rather than `replace` for a key the base
lacks, `createsKey` on a mergeable op whose path the base lacks — so the match
is exact where that base is current for the key. It is not where a key was
removed durably after the writer's base was taken and the writer, not reading
the key, writes it again: its `replace`, or its mergeable op without
`createsKey`, creates the key, and a shallow read of the parent taken after the
removal does not conflict with it. That is an under-approximation, of the kind
INV-2 in [09-invariants.md](09-invariants.md) rules out.

### Mergeable creates and parent shape readers

Parent injection is keyed off `patchOpChangesParentKeySet`, not the static
`structural` flag alone. `structural` (`add` / `remove` / `move`) marks ops that
restructure a container's key set on *every* apply. The mergeable ops `append` /
`add-unique` / `increment` are not structural, because on an existing target they
only change a value (an already-present array's contents, or a number), and
marking them structural would over-conflict every parent shape reader against an
ordinary append — the write-contention the mergeable ops exist to avoid.

But those three ops also change the parent's key set in one case: when their
apply **materializes a previously-absent path** (creating the array/scalar and
the path to it — e.g. a first `push` to a not-yet-existing list). Whether a
create happened is value-dependent, so the static op tag cannot express it. The
writer records it instead: the mergeable-op build stamps the wire op's
`createsKey` flag when its transaction base held no value at the path (see
`runner storage/mergeable-ops.ts` and the `createsKey` field in
`runtime/memory/v2.ts`), and `patchOpChangesParentKeySet` injects the parent for
a flagged op. So a cross-session shape-only reader of the parent now conflicts
with a create-from-absent mergeable op, but not with an append to an
already-present child.

The *first* commit to create a key necessarily saw it absent and sets the flag,
so a shape reader whose base predates the create always conflicts; a later
append to the now-present key does not carry the flag. A stale base can set the
flag when the key already existed durably, which over-conflicts a parent shape
reader conservatively (an extra retry). A stale base can also hold a key that
has since been removed, and an append re-creating it then carries no flag: the
under-approximation the section above describes.

(Recursive readers of the parent already conflict via the leaf-only matcher —
the read path prefixes the created leaf — independent of `createsKey`; the flag
only affects the shape/nonRecursive path.)

## 3. asCell reference-resolution reads are not value dependencies

Materializing an `asCell` argument **resolves a reference**: it follows the arg's
write-redirect and reads the target container's *shape* to construct the `Cell`.
That read does not consume a value — the holder depends on the referent only when
it reads **through** the cell in its body. Such reference-resolution reads are
tagged `excludeReadFromConflict` at the traversal seam
(`traverseObjectWithSchema`, gated on `hasAsCell(propSchema)`), and
`SpaceReplica.#buildReads()` drops them from the conflict set when they are
`nonRecursive`. They remain in the journal for reactivity. A **by-value**
argument (`hasAsCell` false) is a genuine dependency and is never marked; the
gate ensures by-value scalar reads — which are also recorded `nonRecursive` —
keep their dependency.

## 4. Runtime-internal CFC metadata reads are not value dependencies

Resolving a label reads the document's `["cfc"]` envelope. The runtime issues
that read itself, marked `internalVerifierRead`, and
`SpaceReplica.#buildReads()` drops it from
the conflict set. It stays in the journal, so reactivity still re-runs when the
envelope changes.

The CFC specification places these reads outside the attempt's consumed set
(§18.6.2, read exclusions for runtime-internal reads), and it makes a derived
label a record of the join the attempt observed rather than a subscription to
its sources (§8.9.4, point-in-time semantics). A label derived from a source
whose own label has since grown keeps the label it derived, which the
specification names as the intended outcome.

Persisting flow labels makes an append to a labeled collection rewrite that
collection's `["cfc"]` member alongside the appended element. The drop is what
lets a transaction resolve a label against a collection another session is
appending to, when the transaction only reads that label.

A transaction that writes the envelope beside a mergeable op is different. The
envelope's entries name positions in the array the transaction read, and an
envelope written whole also carries forward the entries the transaction read
there, while the op is placed by the store against the live array. For such a
document the envelope read and the reads under the op's path stay commit
dependencies (`SpaceReplica.#commitReadActivities`, the same method that
narrows them otherwise), whether the transaction writes the envelope whole or
by its members. A concurrent change to either conflicts, and the
writer re-derives its envelope against the list the store holds, so an entry
never describes an element at a position the store gave to another, and
another writer's entries are never dropped by a replace computed without them.
The op itself stays mergeable; what stops merging is a stale envelope. An
append that persists no labels keeps its zero-read merge.

A transaction that changes a stored version-3 label map in place is different
in a narrower way. It writes the rows that differ and leaves every other row
as the store holds it, so what its commit has to have seen is the rows it
writes. It reads each row it writes or removes, each node it removes, and the
node of each value path it wrote, marked `labelMemberWriteRead`, and those
reads stay commit dependencies
([cfc-stored-envelope.md](../cfc-stored-envelope.md), "Changing a tree in
place"). Two writers of one row conflict, and two writers of different rows
of one document do not. Such a transaction also reads the envelope's
`schemaHash` and `stampPlacement` members with the same mark, so it conflicts
with a writer that changes either. Where it changes one of the two itself, or
writes the envelope whole to drop the labels no row names any longer, it
reads the envelope at `["cfc"]` with the same mark, and that read stays a
commit dependency, so the write conflicts with every other writer of the
document's envelope. A read of the
envelope at `["cfc"]` without that mark is dropped, as it is for every
transaction with no mergeable op on the document.

Handler-initiated label introspection (`inspectConfLabel`) consumes through an
explicit observation record rather than through the raw read, so its result
carries a label independently of this drop.

## 5. A subtree read in full is stated at its root

A reader that walks a whole value, such as validation of a stored argument
following every link in it, reads each container's shape and each member below
it. Stated path by path, that read set grows with every member of every
document the walk reaches, and a large enough value makes the commit too large
to send.

`SpaceReplica.#buildReads()` therefore states the reads in such a subtree as
one recursive read at its root, plus one shallow read there when any of them
was shallow. Under a recursive ancestor, which already covers the subtree, only
the shallow read is sent. A path is read in full when a recursive read names
it, or when a read at the same basis names it and every member its value holds
is read in full, judged against the replica's confirmed document. A read with
no reads below it is sent as it is, and a shallow and a recursive read of one
path are both sent. Pending reads are not merged, though a recursive read among
them still covers the reads below it.

The two reads conflict with every write the reads they replace conflict with.
The recursive read conflicts with every write at, above, or below the root. A
shallow read below the root also conflicts, by §2, with a key added or removed
beside the root or one of its ancestors. Beside an array's element, such a write
shifts the element, so it matters to what the reads observed. The shallow read
at the root conflicts with all of those. This holds whatever document the
replica judges by, so a document that differs from the one the reads observed
can change only how much is merged.

The recursive read can conflict where the reads it replaces did not. It
conflicts with a write beneath a member nobody read, when the document it was
judged by lacks that member. It also conflicts with two writes a shallow read
misses: a mergeable op that creates missing members more than one level below
the root, and a `replace`, or a mergeable op without `createsKey`, that
re-creates a key removed after the writer's base was taken.

Every document the reader observed stays a commit dependency.

## Composition

Sections 1 to 4 are orthogonal and compose at one matcher:

| read kind | matched by | touched paths |
|---|---|---|
| recursive value read | `patchOverlapsRead` | leaf-only |
| nonRecursive shape read | `patchOverlapsNonRecursiveRead` | parent-injected |
| asCell reference-resolution read | excluded from conflict | — |
| runtime-internal `["cfc"]` read | excluded from conflict | — |
| read of a label-map member the transaction writes | `patchOverlapsRead` | leaf-only |

Section 5 changes how the client states its reads, not how they are matched.

Net effect: disjoint-key writers no longer collide; same-key RMW, whole-container
reads, keyset readers, and genuine value dependencies all still conflict.

## A further user: the currency index

A serving loop's currency index (server-side-execution/serving-loop.md §3b)
decides whether a stored revision is ahead of one of its rows by this match.
`revisionsTouchedSince()` in `v2/engine.ts` indexes what the revisions of
one instance above a seq wrote as the conflict scan indexes the patches
after a basis, leaf paths for a recursive read and parent-injected paths
for a shallow one, and returns that a `set`, a `delete`, the first revision
of an instance, an operation whose paths it cannot read, and a run past its
bound touched every path. A row's paths are matched as a recursive or a
shallow read is.

The index stores each path cut to its first component, the name of a root
field of the document, which is an object, and a shallow read of the
document's root as one. So no row it stores names a path beneath an array,
and the blind spot of the leaf-only matcher described above does not reach
it. The under-approximation of §2 would reach a shallow read of the root,
which does not see a root field that a writer with an older base re-created
(`09-invariants.md`, INV-2) or that an addition beneath it created. The
index closes it there: a revision that wrote beneath a root field the
instance did not hold before the revisions is ahead of such a row too.

## Related history

This supersedes / composes prior spike PRs:

- **#4199** (exclude a write's own machinery reads): superseded by §1 — fixing the
  matcher (no read deletion) avoids #4199's cross-space regression and preserves
  same-key RMW conflicts.
- **#4200** (honor nonRecursive shape reads): incorporated as §2.
- **#4210** (reactive computes don't immediately re-queue on conflict): orthogonal
  (reduces retry-storm cost rather than conflict count); lands independently.

Out of scope (separate lever): whole-document reads by output-derivation computes
that re-derive and replace a shared result document, and genuine shared-leaf
read-modify-write (array push) — neither is a granularity artifact.
