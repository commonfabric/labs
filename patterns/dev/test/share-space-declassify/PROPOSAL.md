# Proposal: `reclassify`, a lift that releases its installer's own data under a policy

## Why

People share looms that show their connector data: location, calendar. Connector
rows are labeled `User{owner}`, so a loom member who can read the loom's space
still cannot read them, and nothing a pattern can write today changes that
(README, finding 2).

Berni's direction (top/3599, comments 4 and 10) is the design this proposal
implements. A pattern the owner installed as trusted reads the owner's `User(A)`
data and derives new data labeled `anyOf(User(A), PolicyOf<rules>)`. Any pattern
code may do it, `lift`s included, not only handlers. A confirming gesture is the
pattern's own optional choice. No grants, and connector labels stay as they are.

What is missing is the syntax for that derivation, and a rule for whose clause a
computation with no acting user may release.

## The shape

One builder, `reclassify(rules, fn)`: a `lift` whose output carries
`anyOf(User(creator), PolicyOf<rules>)` in place of each clause that is the
piece creator's alone to release.

```tsx
// share-policy.tsx (exists): readers of the space the value is labeled in.
export const shareSpaceRules = exchangeRules([releaseToSpaceReader]);

// share-live.tsx: the owner installs this piece into the loom.
const sharedWindow = reclassify(
  shareSpaceRules,
  ({ fixes, now }: RecentInput): Fix[] => fixesWithin(fixes ?? [], now ?? 0),
);

export default pattern<ShareInput, ShareOutput>(({ fixes, now }) => ({
  [NAME]: "Shared location, last five minutes",
  window: sharedWindow({ fixes, now }),
}));
```

End to end:

1. `fixes` links to the owner's connector data in home space A, labeled
   `User(A)`.
2. The piece runs in loom B. `window` is stored in B labeled
   `anyOf(User(A), PolicyOf<shareSpaceRules>{subject: B})`, with the lift's
   `TransformedBy`. It recomputes when `fixes` or `now` changes.
3. A member R opens the loom. The display mints `HasRole(R, B, reader)` from B's
   access list (`runtime/runner/src/cfc/space-membership.ts:14-19`), the rule
   adds `User(R)`, and the window fits R's display. Removing R from B's access
   list ends that at the next read: the fact is minted per access.

## Semantics

**Authority: the piece's recorded creator.** A lift has no acting user:
`currentPrincipal()` throws outside a handler
(`runtime/runner/src/builder/current-principal.ts:26-36`), and a served
derivation "acts for no one" (`servedRunActsForNoOne`,
`runtime/runner/src/cfc/prepare.ts:6794`). The durable fact that matches "the
user installed a trusted pattern" is the `creator` meta field on the piece's
result document (`runtime/runner/src/meta-seam.ts:70`), written once by the
setup that creates the piece (`runtime/runner/src/runner.ts:5395-5418`,
`5690-5712`) and read for any of the piece's documents by
`pieceCreatorOfDocument` (`prepare.ts:2346`). It already binds an owner for a
run that acts for no one (`updateAddedOwnerCreator`, `prepare.ts:2320`). The
same principal is the authority in a handler, so a member who fires a handler of
the owner's piece releases nothing of their own.

**Which clauses.** The `User(creator)` clauses among those
`clauseReleasableBy(clause, creator)` admits
(`runtime/memory/v2/cfc-release-authority.ts:204`): every alternative stands for
the creator alone, with a cross-space `{digestOf}` commitment read as the DID.
This is §8.12.7's `canReleaseStoredClause`, unchanged.

**The transform.** At commit preparation, for a written target whose result
schema declares the reclassification, each such clause of the flow join becomes
`{anyOf: [User(creator), P]}`, the clause form the reviewed snapshot writes
(`runtime/runner/src/cfc/share-snapshot.ts:315-317`). `P` is the
compiler-lowered `PolicyOf` atom with its subject resolved to the target's space
by `resolvePolicyOfValue` (`prepare.ts:9409`), which also installs the manifest
there.

**The output is a copy.** A lift that keeps items of its input returns the
input's own values, which a write stores as references into the input, each
carrying the input's label. A read of such an item would follow the reference
and still be the creator's alone, so the reclassification would release the
container and not its contents. The runner therefore stores the result of a lift
whose result schema declares a reclassification as a snapshot of its value
(`snapshotQueryResult`), whatever the dial, and the transformed join labels
every path of it. A reference cannot be reclassified: the document it names
keeps its own label, which this rule never changes. A handler that `set`s input
values into a reclassified store gets no copy, so its references keep their
source labels and release nothing.

**What is kept.** Every other clause, as stored: another principal's, another
space's, a policy's, an `Expires`, a `Caveat` (§5.3.3). All integrity, including
the `TransformedBy` mint (`prepare.ts:6210-6228`). The source documents and
their labels.

**When nothing is released.** Dial off, no recorded creator, or no clause the
creator may release: the output keeps the plain flow join, as today, and a
diagnostic says why.

**Rules add readers.** Under `anyOf(User(A), P)` the policy's rules use
`addAlternatives`. `dropClause` removes only the matched alternative (§4.4.5)
and leaves `User(A)`.

**Optional gesture.** User-land, as Berni says. The pattern keeps a confirmation
in a store that only a trusted gesture writes, and types the reclassifier's
input for it with `RequiresIntegrity<…>`, or has `fn` return nothing until it is
set. Unsharing is clearing it or removing the piece.

## How it fits existing idioms

- **Owner release** (`cf cell set-label`, §8.12.7 route 2c): the same authority
  predicate, applied in place, once, by a host command. `reclassify` applies it
  to a new value (route 3), every time the lift runs.
- **Reviewed snapshot copy** (`share-snapshot.ts`): the same output clause. It
  avoids the source label by copying a value the host reviewed, so only its
  clause check (`:186-194`) and clause form are reusable, not a write hook. It
  adds a review of the exact value and a receipt, which `reclassify` does not. A
  snapshot could later be a gesture-gated `reclassify`; not proposed here.
- **Custody seal**: the other direction. It moves a value into a policy's
  custody so that only blessed outputs leave. Not absorbed.
- **Replica shared copies** (top/3483): they write
  `anyOf(User{owner}, Space(loom))` from outside the pattern language.
  `reclassify` produces the same audience from inside it and could replace that
  labeling step. It does not replace the transport that brings rows off the
  owner's machine.
- **Exchange rules, `PolicyOf`, `lift`**: unchanged. The policy is an ordinary
  module policy. `THIS_POLICY.subject` is the loom, so "readers of B" needs no
  `Space(B)` syntax.

## Implementation plan

Classification under `docs/development/cfc-spec-correspondence.md`: a semantic
gap. §3.1.8 requirement 1 forbids an authored clause from substituting for an
input-derived one, and §5.3.2 limits an owner-self rule to an attested
deployment. The specs pull request states the rule as a route 3 derivation in
§8.12.7, with pseudocode reusing `canReleaseStoredClause` and the Lean delta.
Code lands behind a dial and one marker.

1. **API** (`base/api/cfc.ts`, `base/api/index.ts`, mirrored in
   `base/static/assets/types/`): `reclassify(rules, fn)` beside `lift`, and a
   result alias `Reclassified<T, Rules>` added to `CFC_CANONICAL_ALIAS_NAMES`
   (`base/api/cfc.ts:893`). The function is exported from `commonfabric`, not
   `commonfabric/cfc`: that module holds inert declarations
   (`base/api/cfc.ts:422`), and this builds a node.
2. **Transformer**
   (`base/ts-transformers/src/core/commonfabric-runtime-registry.ts`): a
   `builder` entry, and a pass that rewrites the call to `lift(fn)` with the
   result type wrapped in `Reclassified<R, typeof rules>`, the way `assert` is
   lowered onto `computed` (`:66-74`). Later stages then see an ordinary lift.
   The schema generator emits `ifc.reclassify` holding the `PolicyOf` marker it
   already emits
   (`base/schema-generator/src/formatters/common-fabric-formatter.ts:4402`).
3. **Admission** (`runtime/runner/src/cfc/prepare.ts`): one substitution on the
   flow join, after `deriveFlowJoin` (`:12928-12945`) and before writer-fit and
   the stamps, per target that declares `ifc.reclassify`. `// SPEC-PENDING` sits
   here.
4. **Dial**: `cfcPatternReclassification`, `"off"` by default, in
   `RuntimeOptions` beside `cfcPolicyEvaluation`
   (`runtime/runner/src/runtime.ts:862`) and in
   `docs/development/EXPERIMENTAL_OPTIONS.md`. It needs `pieceCreatorRecord` on,
   which is itself off by default pending specs pull request 87.
5. **Creator record, two repairs.**
   - A child names its parent's creator, but the parent's record is read in the
     child's space (`runner.ts:5400-5407`). A share placed with `inSpace()`
     therefore records none. Read the parent where it lives. (Read from the
     code, not run.)
   - The record is checked only at commit preparation
     (`pieceCreatorRecordReasons`, `prepare.ts:6983`); nothing under
     `runtime/memory/` checks it. The store must admit a `creator` only when it
     names the commit's authenticated actor. See Risks. (Landed.)
   - **5c, the creator pin.** What a reclassifying piece releases from is pinned
     at its creator's setup, and a reclassification is honored only while the
     piece matches it (Decisions, 5).
6. **Tests.**
   - `runtime/runner/test/cfc-reclassify.test.ts`: dial off stores `User(A)`;
     dial on stores the `anyOf` clause; another principal's clause is kept; a
     piece with no creator, or another creator, releases nothing.
   - Fixture: a `share-live.tsx` case in `main.test.tsx`. The connector source,
     today refused, lands in a store whose ceiling is
     `anyOf(User(owner), PolicyOf<shareSpaceRules>)` with the dial on, and is
     still refused with it off.
   - A two-identity browser test for the reader's display. `cf test` runs one
     identity (`runtime/cli/lib/test-runner.ts:1419`), so owner, installer and
     reader have been the same principal in every result so far; the three DIDs
     the fixture checks are spaces.
7. **Docs**: a section in `docs/specs/cfc-persisted-declassification.md` citing
   the ruled section.

## Dropped from earlier plans

- `ShareGrant` and any use of `cfc/grants.ts`.
- A gesture-gated handler builtin as the only route.
- `PolicyOf` in connector labels, the pinned system policy, and policy
  resolution in SQLite row rules. README finding 6 stays as a record that such a
  row rule is inert.
- Host-reviewed surfaces for this flow.

## Decisions

Taken from Berni's comments 4 and 10, choosing the narrower reading where they
leave room:

1. **Authority is the piece's recorded creator**, for lifts and handlers alike:
   "the user installed a trusted pattern".
2. **Only `User(creator)` clauses are released**, not the rest of
   `standsForActor` (`Context`, `Resource`, the home `Space`, `PersonalSpace`).
   Connector data needs only `User`, and widening later breaks nothing.
3. **Across a source update, the authority follows the creator record** as that
   record already defines it; this proposal adds no rule of its own.
4. **The record is enforced at commit preparation and at the store.** The store
   (repair 5b) admits a session's record only when it names the principal the
   session authenticated, and refuses a change or removal of a stored one
   (`runtime/memory/v2/cfc-creator-record.ts`).
5. **What a piece releases from is pinned by its creator's setup, and anyone
   else's change releases nothing.** The setup that creates a reclassifying
   piece, and a source transition its creator asks for, record a `creatorPin` on
   it: its pattern pointer, argument link, a hash of each document of its space
   the argument reaches (keyed by document, so neither link order nor a copy of
   the creator's values is in the pin)
   (`runtime/runner/src/cfc/creator-pin.ts`). A reclassification is honored only
   while the piece matches its pin, only for its result document or one its
   manifest names, only in a run that acts for no one or for the creator, and
   only where every document the transaction read is in the creator's own space
   with no other writer on its access list, is one the pin names, or is the
   document written. So a release reads only what its creator fixed: data in the
   creator's space, through an argument the creator set up. An intermediate
   output, a clock or a document an event names in the share space is something
   a member can write, and a release that reads one releases nothing; so does a
   handler a member fires. The store admits a pin only from a session of the
   creator, and commit preparation only where the runtime marked it. A
   non-creator's `setsrc`, argument rewire or pattern move is admitted, not
   refused, and the piece releases nothing until its creator sets it up again.
   Refusing those writes at the store would refuse every member's `setsrc`,
   removal, failed-update revert and system auto-update of every piece that
   records a creator, not only of releases; dropping the creator record would be
   a second removal path beside 5b's "records its creator once", and would leave
   the creator's argument links in a record-less piece, which is the
   legacy-record risk below. No other setup pins: not the creator's own runtime
   starting the piece, repairing its setup, swapping to a pattern another writer
   moved it to, or following its origin, since each would pin what someone else
   arranged. A source transition re-pins only while the argument still matches
   the stored pin, so the creator's upgrade or revert does not pin another
   writer's rewire; after one, only a new piece releases. An argument that
   reaches more than 64 documents of the space gets no pin, and releases
   nothing. A child is never pinned, since the pattern it runs can come from
   data another writer chose. Three consequences follow by design. A release's
   inputs are fixed by its creator, so a piece whose argument a member may write
   (a `Writable` input) releases nothing once it is written. A reclassified lift
   reads its argument and the creator's own data and nothing else of the share
   space, so it can't take another lift's output, a sub-pattern's output or a
   clock document there as an input. And an argument that reaches another
   piece's result document in the share space stops releasing when that piece
   recomputes.

## CFC debt

This is a prototype: the conditions under which a reclassification is honored
are ordinary runtime logic, not labels the store can check.

**The intended policy.** Alice's data, labeled `User(alice)`, stays hers. A
piece Alice creates in a share space may release to that space's readers what
its pattern computes from inputs Alice chose, and only those: the pattern Alice
set up, reading her own data through the argument she set up. No other member of
the space can change what is released in her name, by changing the pattern, the
argument, anything the release reads, or the event that runs it. A member's
change is admitted and stops the release; it is never refused.

**The cut corners.**

1. The creator pin is a snapshot of the pattern pointer, the argument link and
   hashes of the documents of the space the argument reaches, recorded by the
   creator's setup and compared at every release. Principled CFC would carry
   "Alice chose this link" as a store-checked claim on the link itself (§3.7.2's
   `LinkedBy` endorsement), admitted only from a session of Alice's, so a rewire
   drops the claim instead of mismatching a snapshot.
2. The read-set rule trusts a space's access list, read on the creator's
   runtime, to say that only the creator writes the creator's space. Principled
   CFC would have the store attest a document's last writer, or carry the
   creator's integrity on the inputs that select a release (§3.8.4), which today
   the store admits as a client states it.
3. The acting-principal rule reads the run's trust snapshot. That is the §3.8.4
   trigger-integrity obligation, and session authentication backs it, so this
   one is closest to principled; it lacks only a ruling.

**The semantics CFC appears to lack.** Robust declassification (§3.8.4) requires
that low-integrity values not choose which data is released, but no integrity
the store holds can tell a member's write from the creator's against a member
with WRITE: stored integrity is the writing client's say-so, and `TransformedBy`
names code, not the piece instance or principal that ran it. The rulings this
needs are the pin and read-set conditions beside specs#111 and specs#112, and a
store-attested "chosen by" or "last written by" fact.

## Risks

- **A forged creator.** A serving runtime reads any space's space-scoped
  documents as that space's owner
  (`docs/specs/server-side-execution/protocol.md`, §2b, "read a foreign doc").
  So a lift in loom B reads A's home with nobody online, and labels are the only
  thing holding the data. A modified client with WRITE on B that wrote a piece
  with `creator: A` would release A's data to B's readers. The store now refuses
  that record: a session records only its own principal, every session of the
  deployment's own identity included, and only the server's own commits, which
  carry a serving runtime's writes, record anyone else, such as a child's
  parent's creator. So a child that a member's client places under A's piece
  records no creator, and its outputs release nothing. The record is still only
  as strong as the act that writes it; the next four risks are the ways around
  it that remain, and the creator pin (decision 5) closes two of them for a
  reclassification. The store's check is a stopgap against this one forgery
  rather than a fix for the class: a creator bound into the piece's identity,
  which the store can check against the id itself, would close all five.
- **An honest owner's runtime can record itself as the creator of a piece it did
  not choose.** A piece from before the record gains one at its next source
  transition, from the principal its owner-protected fields' stored labels name,
  or the space's owner for the space's root. A member with WRITE can make a
  record-less piece whose argument and internal manifest point at A's
  owner-labeled documents, or point the space's `defaultPattern` at it. When A
  opens it and A's runtime reconciles its source, A's runtime records A, and the
  store admits it, since A's session wrote it. The legacy record wants an
  explicit act of the principal it names, or evidence the store can check. The
  creator pin does not close this: A's runtime is then the creator's, and pins
  what the member arranged.
- **A `result` link is followed as written.** Commit preparation finds a
  document's piece through the document's `result` meta link
  (`pieceResultOfDocument` in `runtime/runner/src/cfc/prepare.ts`), which a
  writer can point at A's real piece. A field such a document adds then binds A
  as its owner. Following the link only where the piece names the document back
  would close it. For a reclassification it is closed: a write is honored only
  for the piece's result document or one its creator pin's manifest names. The
  owner binding of an update-added field still follows the link as written.
- **A piece deleted and made again keeps its documents.** A member can delete
  A's piece result and recreate it under the same id recording themselves, since
  a delete is not judged and the new record names its session's principal. That
  releases only the member's own data, but A's argument and internal documents
  still link the result, so fields they add bind the member.
- **A served child takes its parent's creator, whatever chose its pattern.** A
  handler's result pattern is instantiated with its producing piece's creator,
  and the pattern can come from data another member wrote. The serving host's
  commit is not judged by the store. Closed for a reclassification: a child is
  never pinned, so it releases nothing, and a release declares its
  reclassification in its own piece rather than in a sub-pattern. A child's
  update-added owner fields still bind its parent's creator.
- **No per-value review.** Whatever `fn` returns is released, live. The trust is
  in the installed pattern.
- **Unsharing does not reach values already derived** from the window. Access to
  B does.
- **The reader's display tests a committed policy subject against the spaces the
  label was read from.** The window's flow join is cross-space, so
  label-metadata protection commits the policy's subject (spec §4.6.4.1). Spec
  §4.9.3 nominates membership candidates only from a label's `Space(...)` atoms,
  and SC-44 adds a plaintext module-policy subject. The display now also
  nominates a space the label was read from whose digest a committed subject is,
  and point-queries its ACL. That is a case the spec lacks, so it needs a ruling
  and carries a `SPEC-PENDING` marker naming specs#110. It is on by default
  under its own flag, `cfcCommittedSubjectCandidates`, whose off restores the
  current text. It opens no commitment and tells the display nothing it could
  not compute. A value stored in one space whose committed subject names another
  stays sealed: no candidate exists without a reverse index, and releasing it
  needs the `reference` representation class.
- **Whether `RequiresIntegrity` on a lift's input stops the run** is not yet
  shown in a test.
- **Anyone with WRITE on the piece's space can change the pattern.** `setsrc` is
  a space grant, not the creator's act
  (`docs/plans/piece-creator-owns-update-added-fields.md`, "What this plan does
  not change"). Closed for a reclassification by the creator pin (decision 5): a
  member's `setsrc`, or a raw write of the pattern pointer, leaves the piece
  unmatched, and it releases nothing until its creator acts. The new pattern's
  update-added owner fields still bind the creator.
- **A document created before the dial keeps its existence A's.** SC-4 freezes a
  path's existence (shape) entry at creation. A value first written with the
  dial off, or before its piece recorded a creator, keeps `User(A)` on that
  entry when it is rewritten with the dial on, while its value entry becomes
  `anyOf(User(A), P)`. A read of the value joins the shape, so B's readers still
  cannot read it. The window must be created with the dial on, or its shape
  re-minted.
- **Only the module the pattern is defined in releases.** A lift defined in a
  module the pattern imports is not the module `patternIdentity` names, so its
  declaration is ignored and a diagnostic says so. That fails closed. Admitting
  it needs the module set of the piece's program to be readable at commit.
- **A writer can rewire what the creator's pattern reads.** The creator pin
  covers the argument: its link, and a hash of every document of the piece's
  space the argument reaches through links, so repointing an argument from five
  minutes of history to all of it releases nothing. A document in another space
  is pinned only by the link to it, so a release's inputs must be links into the
  creator's own spaces, or constants. A member's raw write of an internal
  document of B, such as an intermediate node's output or the clock a window is
  measured from, releases nothing, since a release may read no document of B its
  pin does not name; nor does a handler a member fires, since a release honors
  only a run acting for no one or for the creator. Both rest on one premise the
  store does not yet hold: that only the creator writes the creator's own space,
  which needs space access lists enforced. Today a member who can write the
  creator's space can write the data itself.
- **Honest releases stop more often than the plan's examples suggest.** An
  argument that reaches another piece's result document in the space stops
  releasing when that piece recomputes, a release that reads anything of the
  share space beyond its argument releases nothing, and an argument that links
  the piece's own outputs mismatches on the piece's own write. A sub-pattern's
  reclassification pins the root, but a child's document resolves to the child's
  own result document, which is never pinned, so a release declared in a
  sub-pattern may never be honored; this has not been tested. A root piece that
  pattern code creates inside a reactive run on the creator's client is pinned
  as the creator's act; whether any such path exists is unchecked.
- **Authority names a module, not a piece.** The writer check admits any writer
  whose module is the piece's pattern, and the piece is found from the written
  document's `result` link. A piece of the same pattern created by someone else,
  writing a document that links to A's piece, would be counted as A's. Closed by
  the creator pin: the written document must be A's piece's result or one A's
  pinned manifest names.
- **One writer's schema can be attributed to another in one transaction.**
  Authoring identities are recorded per path from the first schema input, so in
  a transaction with two writers a schemaless write beneath a declaration takes
  the declaring writer's identity. Whether one transaction carries two writers
  in practice is unverified; every identity per path should be kept.
- **The owner's data includes other people's.** Connector data labeled `User(A)`
  holds content others sent A, such as received mail or invites, and a
  reclassification releases it as A's.
- **A link write can store a declaration on an existing document.** A write that
  stores a link to a share's result in an existing record brings the share's
  declaration at that path, which the record then stores. The write is not
  refused, since refusing it would refuse keeping a share in any existing
  record. A later write there is honored only with its own declaration, from the
  piece's own pattern, under its recorded creator.
- **A reclassification must cover every path the transaction writes.** The flow
  join is stamped on the whole document, so a declaration on one field is
  honored only when the transaction writes nothing else there.
