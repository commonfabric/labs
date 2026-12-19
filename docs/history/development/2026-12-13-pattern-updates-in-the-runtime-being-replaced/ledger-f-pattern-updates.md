---
status: historical
created: 2026-12-13
archived: 2026-12-13
reason: "Account of 2026-12-13 of how the runtime being replaced brings a running piece to a later version of its pattern and what fails there, read from labs main; kept as the evidence the failure tables of the compiled row runtime specification cite as F-NNN."
---

# Ledger F: how the runtime being replaced updates the instances of a pattern, and what fails

Subject: the paths by which a running piece comes to run newer source in
the runtime that the compiled row runtime replaces, who is the author of
each such update, what happens to grants that name the old code, and the
failures recorded for each. Module 25 of the specification under
`docs/specs/compiled-row-runtime/`, "Releases and following", was written
against these entries.

This ledger continues the numbering scheme of
[ledger E](../2026-12-12-compiled-row-runtime-replacement-contracts/ledger-e-replacement-contracts.md).
Entry numbers are grouped by area, and the numbers between groups are not
used: F-011 and F-012 the checks on an update, F-021 to F-023 when an
instance is updated, F-031 to F-034 authority and attribution, F-041 to
F-044 grants and trust, F-051 to F-053 refusals, F-061 and F-062 cost,
F-071 and F-072 hosts and the order of releases, F-081 to F-083 state,
F-091 the swap of a running graph, F-101 to F-103 other spaces and
replacement.

## Sources

One snapshot was read: `commonfabric/labs` main at `a546e4c22f`, through
`git show` and `git grep`. A path with no prefix is a path in that
snapshot. Nothing was run: no server, no test, and no build.

Each entry marks how its claim is known:

- "Read" means the code or the document at the cited path says it.
- "Inferred" means it follows from what was read and was not exercised.
- "From notes" means it comes from the team's working notes on earlier
  incidents and was not verified again in code at this commit. A note
  describes the tree as it was on the note's date, and several of the
  causes have since been fixed.

The design of record for this area on main is
`docs/specs/piece-source-lifecycle.md`,
`docs/specs/pattern-imports/pattern-updates.md`,
`docs/specs/pattern-update-testing.md`,
`docs/features/server-pattern-lifecycle.md`, section 3e of
`docs/specs/server-side-execution/serving-loop.md`, the section "Module
update delegation" of `docs/specs/module-loading.md`, and
`docs/specs/cfc-protected-initialization.md`. The code is mainly
`runtime/runner/src/source-reconciler.ts`, `runtime/runner/src/runner.ts`,
`runtime/piece/src/ops/piece-controller.ts`,
`runtime/piece/src/ops/pieces-controller.ts`, and
`runtime/runner/src/executor/space-server.ts`.

## How an update reaches a piece

A piece records, on its result document, the pattern it runs
(`patternIdentity`: the entry module's content hash and an export name),
the version whose setup was staged (`patternSetupIdentity`), an origin
string (`patternSource`: a `system:` reference to a pattern the host
serves, a fabric URL of another piece or of a pinned identity, or
nothing), an append-only history of source revisions, and the result of
the last attempt to follow the origin (`pieceReconciliation`). The fields
are listed in `runtime/runner/src/meta-seam.ts`.

One automatic path exists. `SourceReconciler.reconcile` runs when a client
opens a piece, and on a serving runtime before the first start of each
piece in a process's tenure. For a `system:` origin it asks the host for
the identity the host now serves, compiles the source locally, requires
the compiled identity to equal the advertised one, and, in one
transaction, moves the pointer and stages the new version's setup over the
stored argument. For a fabric origin it reads the followed piece's pointer
and copies the source across spaces on the same host.

The other paths are explicit: `cf piece setsrc` and its served form, `cf
piece follow` and the shell's repoint actions, a batch lane that retargets
many pieces in series, the restage of a nested instance when its parent's
code changes, a repair that rolls a root that cannot start forward to the
official source, and a watcher that swaps the running graph when another
writer moves the pointer.

## Summary by area

| Area | What the runtime being replaced does | What fails |
| --- | --- | --- |
| Checks on an update | A `system:` candidate is compared against no schema. A fabric candidate needs byte-equal argument and result schemas | A changed contract reaches every reader. A pattern followed from another space can never change its contract |
| When | On open, and once in a serving process's tenure | An instance nobody opens stays on old code, and two instances of one pattern in one space run two versions |
| Authority | The reconciler makes no authorization check. The commit is the opener's, or a run that acts for no one | The first principal to open decides who is the author. A reader's update is refused and that reader runs old code |
| Grants | Write authority is keyed by module hash and carried by a delegation registry keyed by space and module | One piece's update gives its successor authority over every field in the space that names the predecessor. Nothing else re-points a grant |
| Refusals | A stored argument the new schema refuses fails the whole update, and the origin offers it again at each open | A piece that never opens again. A refused update that looks like a following piece |
| Cost | The update's setup transaction reads in proportion to the stored data, on the path that opens the piece | A refusal for size that no retry lifts |
| Hosts | Content identity does not order releases, so a release time was added | Two hosts move a piece back and forth. A host that states no time leaves pieces on old source and reports nothing |
| State | Cells are addressed by cause, and the schema comparison does not cover causes | Data becomes unreachable with no error |

## Entries

### F-011 An automatic update from a `system:` origin is compared against no schema
- Found: Read. `SourceReconciler.#adopt` applies its schema refusal only to
  origins that are not `system:`. The lifecycle specification's
  compatibility policy says a `system:` candidate is compared "to nothing",
  and `docs/specs/pattern-update-testing.md` gives the release gates in CI
  as the only check. A reader of the piece's result is not consulted, so a
  change to a result contract reaches every reader at the next open.
- Answered by: LIFE-12, FOLLOW-24.

### F-012 An update from a fabric origin needs byte-equal argument and result schemas
- Found: Read. `#refusal` in `source-reconciler.ts` compares the argument
  schema and the result schema of the candidate with the running pattern's
  by `deepEqual`. Inferred: because a compiled write claim holds its
  module's identity inside the schema, any fabric candidate whose writer
  modules changed is refused, so a pattern followed from another piece
  cannot change in a way that matters. The lifecycle specification lists
  the relation of an acceptable replacement as not built.
- Answered by: FOLLOW-24, FOLLOW-31 to FOLLOW-34.

### F-021 A piece that nobody opens and no serving runtime starts is never updated
- Found: Read. Reconciliation runs when a client opens a piece
  (`PiecesController.openPiece`, `getPieceCell` with `open.reconcile`),
  and on a serving runtime before a piece's first start in a tenure
  (F-023). It runs nowhere on a schedule. The header of
  `source-reconciler.ts` and the "Status" section of the lifecycle
  specification both state it. Two pieces of one pattern in one space run
  two versions for as long as only one of them is opened or started.
- Answered by: LIFE-15, FOLLOW-15, FOLLOW-21, FOLLOW-23.

### F-022 A client event that starts a piece does not follow its origin
- Found: Read. `startEventPiece` in `runtime/runner/src/scheduler/events.ts`
  passes `runtime.pieceOriginFollowed`, which `runtime.ts` documents as
  undefined off the serving loop. `cf piece new` starts a root without
  following. A client whose view is scoped to a server follows nothing,
  the root included (`getPieceCell`: `if (reconcile && !viewScoped)`).
- Answered by: FOLLOW-16, FOLLOW-21.

### F-023 A serving runtime follows each piece once in a tenure, and detached children stay on the code that made them
- Found: Read. `SpaceServer.#startOriginFollow` runs the reconciler before
  the tenure's first start of a piece. Section 3e of the serving-loop
  specification says a release served during a tenure reaches a piece the
  tenure already started only after the process restarts. A child that
  outlives its parent's program claims an origin only where the parent
  follows a `system:` origin, and every other such child is detached
  (lifecycle specification, "Terms").
- Answered by: LIFE-15, FOLLOW-15, FOLLOW-17.

### F-031 The reconciler makes no authorization check, and the opener commits the update
- Found: Read. `source-reconciler.ts` holds no check of an access-control
  entry, an owner, or a principal. The update is an ordinary transaction
  of the runtime that opened the piece, so any principal who can commit to
  the space and opens a piece moves it to its origin's current release.
  Invariant 9 of the lifecycle specification says every transition uses
  the ordinary authorization for the piece's space.
- Answered by: FOLLOW-21, FOLLOW-27, LIFE-59.

### F-032 The update's writes are attributed to the opener, or to a run that acts for no one
- Found: Read. On a client the commit is the opener's session. On a
  serving runtime `#commit` stamps the transaction as a `bookkeeping` run,
  which acts for no principal, and makes it a direct commit when it carries
  a writer delegation. No record states which principal chose to follow
  the origin, and nothing ties the update to that choice.
- Answered by: FOLLOW-9, FOLLOW-27, FOLLOW-29, FOLLOW-30.

### F-033 A principal who may read and not write keeps the old source
- Found: Inferred, not exercised. A reader's update transaction is refused
  by the space's access control, the piece starts on its stored source in
  that reader's runtime, and the write of `pieceReconciliation` fails for
  the same reason, so nothing records the attempt.
- Answered by: FOLLOW-21.

### F-034 A field an update adds is owned by the creator, or by whoever writes first
- Found: Read. `docs/specs/cfc-protected-initialization.md`, "Attribution
  of an initialized value": an update's default for a new field mints no
  claim about the current principal. Where the piece records a `creator`,
  an owner field that an update adds is bound to the creator. Where it
  records none, the first principal to write through the field's writer
  becomes its owner. A client records only its own identity as creator.
  The creator record is marked `SPEC-PENDING`.
- Answered by: FOLLOW-28, LIFE-6, LIFE-7.

### F-041 Module delegations are keyed by space and module, so one piece's update grants authority across the space
- Found: Read. `setsrc` and an unattended `system:` update derive a
  delegation from each predecessor module to its successor
  (`deriveModuleDelegations`). The registry in
  `runtime/runner/src/module-delegations.ts` maps an attesting space and a
  successor module to every predecessor, so a delegation that one piece's
  update creates holds for every field in that space whose claim names the
  predecessor module. `docs/specs/cfc-custody-seal.md` says write authority
  is keyed by code and not by piece, and lists binding authority to a piece
  as an open question.
- Answered by: FOLLOW-28, FOLLOW-37, LABEL-97.

### F-042 The authority to register a successor is the authority to update one piece
- Found: Inferred from F-031 and F-041, not tested. No decision apart from
  the update's own authorization settles that one module succeeds another.
  `docs/specs/cfc-custody-seal.md` lists binding write authority to a piece
  as an open question of the CFC specification. What this permits in a
  space with several writers was not exercised. It was reported to the
  owner apart from this ledger.
- Answered by: LIFE-59, FOLLOW-10, FOLLOW-13, FOLLOW-37.

### F-043 Nothing else re-points a grant that names the old code
- Found: Read. Delegation chains, access-control entries, and connector
  and agent grants name principals and spaces, not patterns
  (`runtime/runner/src/storage/delegation-store.ts`). The harness's
  trusted-pattern record names an identifier in a published index, not a
  running piece. No code issues again, revokes, or re-points a grant or a
  trust decision keyed by a code hash when a piece is updated. A module
  renamed below the entry gets no delegation, and a runtime whose table of
  moved pattern keys lacks a move loses the authority for good, which is
  why the reconciler refuses a host that states more moves.
- Answered by: FOLLOW-36, FOLLOW-37, FOLLOW-38.

### F-044 A later version runs with the following piece's authority, and nothing checks what it adds
- Found: Read. The lifecycle specification's trust model says that
  choosing a mutable origin is an ongoing trust decision and that later
  programs run with the following piece's authority. No check compares
  what a new version sends out, admits, or writes through with what the
  version before it did, and no principal is asked.
- Answered by: FOLLOW-31 to FOLLOW-35.

### F-051 An update the stored argument cannot pass is refused for good and offered again at every open
- Found: Read. A root's setup validates the stored argument against the
  new schema, and a refusal fails the whole transition
  (`runtime/runner/src/stored-argument-refusal.ts`: a root pinned to a
  version whose schema cannot read its own document never opens again).
  The lifecycle specification says such a refusal does not resolve
  itself. No migration of data across a contract change is built.
- Answered by: LIFE-2 to LIFE-9, LIFE-12, FOLLOW-24.

### F-052 Two instances of that refusal in practice
- Found: From notes. An optional property stored as `undefined` failed a
  schema of type `object` in a Topics comment. A chat room's stored
  nanosecond timestamps failed a schema of type `integer`, every row start
  was refused, and loads took 110 to 170 seconds. On main at this commit
  `typeMatches("integer")` accepts a `bigint`. Whether the stored room
  still fails was not verified.
- Answered by: LIFE-12, FOLLOW-18, FOLLOW-24.

### F-053 A refused update looks like a piece that follows
- Found: Read. A piece whose update was refused keeps its origin string,
  so it reads as following while it runs old source. `pieceReconciliation`
  records the last outcome and covers part of this (lifecycle
  specification, "Saying when a piece has stopped following its origin").
- Answered by: FOLLOW-24, FOLLOW-51.

### F-061 The update's read set grows with the stored data
- Found: From notes, with the code path read. The setup transaction of an
  update reads the stored argument and what it links to. A forced update of
  a large Topics board was refused at any source with
  `MessageTooLargeError` after a 21.7 MB transaction with 183,777
  confirmed reads. `source-reconciler.ts` remembers a `too-large` refusal
  in process until the space's session is replaced.
- Answered by: FOLLOW-18, LIFE-8, LIFE-10.

### F-062 Every open pays for every followed piece
- Found: Read. Each open makes one conditional request for each followed
  piece, and each enclosing piece of a nested instance is followed too
  (`startEnclosingFollowingOrigins`). A changed release adds a fetch of
  the source closure, a compile, the loads before setup, and the setup
  transaction, all before the piece starts. Nothing batches across pieces.
- Answered by: FOLLOW-17, FOLLOW-18, FOLLOW-19.

### F-071 Two hosts that serve two releases move a piece back and forth
- Found: Read. Content identity does not order releases. `isEarlierRelease`
  and the `CF-Released-At` header were added so that a piece refuses a
  release earlier than the one it runs
  (`docs/specs/pattern-imports/pattern-updates.md`, "End-to-end identity
  check"). One exception is kept: where the runtime cannot load the source
  the piece runs, and the piece's history records no move from the offer
  to that source, the earlier release is taken as a rescue
  (`keepsRunningSource` in `source-reconciler.ts`).
- Answered by: FOLLOW-3, FOLLOW-20.

### F-072 A host that states no release time cannot move a piece that runs a release with a stated time, and nothing reports it
- Found: Read. `isEarlierRelease` orders an offer only where the running
  source has a known release time. An offer with no time is then earlier
  than the running release and is refused, so the piece stays on its old
  source. Where the running source has no known time, offers are not
  ordered and any is taken, until a release that offers that same source
  confirms it at a stated time, which the piece keeps from then on.
  `docs/development/space-clone-rehearsal.md` says nothing reports the
  refusal. The time is a setting of the host's deployment.
- Answered by: FOLLOW-5, FOLLOW-44, FOLLOW-51.

### F-081 Data under a moved key or cause becomes unreachable, and nothing throws
- Found: Read. Cells are addressed by cause, and the schema comparison
  does not cover causes. `pattern-updates.md`, "In-place apply", lists
  what can become unreachable, and the second tier of
  `pattern-update-testing.md` exists to find this class.
- Answered by: LIFE-1 to LIFE-5, LIFE-11.

### F-082 A stateful cell moved between pattern levels starts empty
- Found: From notes. A cell moved from a pattern to a sub-pattern, or
  back, has another positional cause, so pieces already placed read fresh
  empty state while the schema check reports the versions compatible.
- Answered by: LIFE-1, LIFE-11.

### F-083 A compiler build that numbers anonymous cells differently moves state
- Found: Read. `runtime/runner/src/stored-setup-build.ts` records which
  compiler build numbered a piece's anonymous cells, and a start refuses a
  piece whose stateful cells another build numbered differently
  (`PieceStateMovedError`). The gate `check-cause-assignments` fails a
  compiler change that renumbers an unchanged pattern.
- Answered by: LIFE-1, LIFE-61.

### F-091 A refused swap leaves the old graph running under a pointer that names the new version
- Found: Read. `swapToPattern` in `runner.ts` stages the new version's
  setup in its own transaction after another writer moved the pointer. On
  refusal `keepRunningPattern` leaves the old graph running and logs
  `pattern-swap-setup-error`. The pointer and what runs disagree until the
  next start.
- Answered by: LIFE-13, FOLLOW-26.

### F-101 An origin in another space is followed on the same host only
- Found: Read. `#followFabric` resolves an origin in another space, reads
  the source closure there, and copies it into the following space, and
  the copy is refused where a source document's CFC metadata prohibits it.
  An origin whose host is not the route of the following space is
  `unavailable`. Origins on another host, stored routes from a space to a
  host, and a check for a cycle of origins are listed as not built. A
  mutable fabric origin is watched while the follower runs, a `system:`
  origin is checked at the next open or when the space's session is
  replaced, and a pinned origin never moves.
- Answered by: FOLLOW-39 to FOLLOW-44.

### F-102 No practice of replacing a pattern and leaving a forward behind was found
- Found: Read. What exists in its place: state upgrades that a pattern
  owns and runs in its own handlers (`patterns/apps/topics/state-upgrades.md`),
  fields that tolerate writers on an older module, declared breaks in
  `tasks/pattern-compat-accepted-breaks.ts`, export-and-recreate scripts
  where an update in place is refused, a permanent table of moved file
  keys that forwards names and not behavior, and the batch lane of
  `docs/features/piece-bulk-operations.md`. No pattern retires in favor of
  another with a pointer that its instances or their readers follow.
- Answered by: FOLLOW-49, FOLLOW-50.

### F-103 What the design of record lists as not built
- Found: Read. From the "Current implementation" and "Work required"
  sections of the lifecycle specification: a runtime fingerprint in the
  pattern identity, migration of data across a contract change, the
  relation of an acceptable replacement for origins with no release gate,
  a check on the reader's side for a result contract, creation revisions
  for detached children, stored routes across hosts, and a check for a
  cycle of origins.
- Answered by: LIFE-2 to LIFE-17, FOLLOW-19, FOLLOW-24, FOLLOW-40.
