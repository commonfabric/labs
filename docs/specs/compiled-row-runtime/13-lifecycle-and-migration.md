# Lifecycle and migration

Module 13 of [the compiled row runtime](README.md). It specifies what
happens to a space over time: how a schema and a plan change on a space that
holds data, undo, branches, and recovery, how an existing space is imported,
what a rewritten pattern has to pass before a space moves to it, and how the
command line, the inspector, and the file-system mount reach the engine.
Review it with knowledge of pattern updates and operations.

## Scope

Patterns are rewritten for this engine and there is no compatibility path
for today's pattern source (D2). This module covers the data: a populated
space keeps its rows, identities, and labels through a plan upgrade and
through an import from today's runtime.

The plane of grants and revocations that nothing reverts is in
[Labels and policy](08-labels-and-policy.md#grants-and-revocation). What the
batch log holds and how long it is retained is in
[Store and commit](06-store-and-commit.md). What identity a site has is in
[Data model](05-data-model.md#identity).

## Design

### Field identifiers

A plan names its relations, fields, verbs, exported views, and sites by
permanent identifiers, and a reader and a writer agree by identifier
([DATA-6](05-data-model.md)).

- **LIFE-1.** Each pattern has a _lock_: a file committed beside its
  source that maps every relation, field, verb, exported view, and site the
  pattern has ever had to its identifier. The compiler reads the lock,
  assigns an identifier to anything new, and writes the addition.
- **LIFE-2.** A lock only grows. An identifier is never reused and never
  given a different meaning. A repository check refuses a change that
  removes or alters an entry.
- **LIFE-3.** A rename keeps the identifier. It is recorded by a tool that
  edits the lock, and a reviewer sees it. When a field disappears from
  the source and a field of a compatible type appears, the compiler asks for
  the decision, rename or remove and add, and compiles neither guess.
- **LIFE-4.** A site, which is an allocation, an application of a
  sub-pattern, or a call that issues an effect, is identified by the
  identifier of its enclosing declaration and a name the lock records.
  Moving or reformatting code does not change a site's identifier. Changing
  an identifier's spelling in the source does not either.
- **LIFE-5.** A compiler change never renumbers an unchanged pattern. A
  repository check compiles every pattern and compares against its
  lock.

### Schema changes

| Change | What it needs | What is rewritten |
| --- | --- | --- |
| A new field with a default, a new relation, a new index | Nothing | No row. An index is built in background turns. |
| A renamed field or relation | The lock entry | Nothing |
| A removed field | Nothing | Nothing. The identifier is retired, and the column is dropped by a later maintenance turn. |
| A field's type or meaning changes; a relation is split or merged | A migration function | The affected rows, in logged batches |
| A declared label tightens | Nothing for confidentiality. For a raised integrity floor, a verifying migration or a check at each read ([LABEL-53](08-labels-and-policy.md#grants-and-revocation)). | Row headers, in logged batches |
| A declared label loosens | It is refused | |

- **LIFE-6.** A default supplied for old rows carries the declared label of
  its field and none of the integrity that a write by a principal carries.
- **LIFE-7.** A _migration function_ is a pure function in the function
  representation, checked by the plan verifier and subject to the same label
  derivation as any computation. It cannot produce a row with a label lower
  than its inputs' or with integrity its inputs lacked.
- **LIFE-8.** A migration runs as logged batches in background turns of
  about one millisecond
  ([SERVER-4](11-server-host.md#the-process)), followed by one cutover
  input. Events keep committing between batches. Before the cutover the
  sequencer migrates again every row written since its batch, and it cuts
  over once the number of such rows is under a stated bound.
- **LIFE-9.** Indexes, derived relations, and anything a verifier checks are
  built from all rows by the migration. None depends on which rows happened
  to be read.

### Plan upgrades

Installing a new version of a plan on a space that holds data is an event in
that space's queue.

- **LIFE-10.** Both versions are static, so the installation compares them:
  relations and fields by identifier, verbs and exported views against the
  promises of
  [Designing verbs so they can change](../../plans/verb-evolution.md), and
  sites by the lock. The comparison's result is the list of changes in
  the table above.
- **LIFE-11.** State follows identifiers. A relation keeps its rows. A site
  that keeps its identifier keeps the state its instances and rows own. A
  new site starts from its defaults. State owned through a site that the new
  plan lacks is kept for the retention period, is counted in the upgrade's
  report, and is read by nothing.
- **LIFE-12.** An upgrade is refused, and changes nothing, when:
  - an identifier is used with an incompatible type and no migration
    function is given;
  - a label is loosened, on confidentiality or on integrity;
  - a verb or an exported view that a bound consumer relies on changes in a
    way the consumer's contract does not accept
    ([XSPACE-37](12-across-spaces-and-servers.md#contracts-at-binding)), and
    the consumer is not upgraded in the same event;
  - the lock is missing, or the plan was compiled against another
    lock than the one the space's current plan extends;
  - a migration function fails verification;
  - the plan needs a version of the function representation the core does
    not have.
- **LIFE-13.** The cutover is one input at one position. Every batch record
  names the plan hash its events ran under, so a replay of the log runs each
  event under the plan it had.
- **LIFE-14.** A client's pending event that arrives after the cutover is
  matched to its verb by identifier. It runs under the new plan if the
  verb's argument contract still accepts it, and is otherwise refused with
  an outcome that tells the client to load the new plan.
- **LIFE-15.** All instances of a pattern in a space run one version. An
  upgrade moves them together.
- **LIFE-16.** An upgrade of a space that holds real data is first run on a
  branch or on a writable copy, following
  [the rehearsal procedure](../../development/space-clone-rehearsal.md).
- **LIFE-17.** There is no downgrade. An earlier state is reached by
  recovery.

### Undo and branches

Every change to ordinary data is a new write that passes current policy.
Grants, revocations, consumed claims, and egress records are not reverted by
anything in this section.

| Mechanism | What it does |
| --- | --- |
| Abort | A handler that refuses writes nothing. The log keeps the input and its outcome. |
| Client rollback | The client drops the refused pending event and computes its view again from authoritative rows ([Client and rendering](09-client-and-rendering.md)). |
| Undo and redo | A new event by the person undoing |
| Branch and merge | An overlay with its own log, replayed onto the main line |
| Recovery | A new input that writes rows back to earlier values |

- **LIFE-18.** An undo restores a column only if the column still holds what
  the original event wrote, judged from the batch log. A column someone else
  has changed since is left, and the undo's outcome says so.
- **LIFE-19.** A value restored by an undo or a recovery is a fresh write,
  under the join of its old label and the location's current declared
  label. Integrity that was bound to the earlier value or to its provenance
  is not restored.
- **LIFE-20.** An undo reverts no effect that left and returns no consumed
  claim.
- **LIFE-21.** A _branch_ is a copy-on-write overlay over a position, with
  its own log. A read on a branch sees the base at that position and the
  overlay. Its effects are recorded and do not send.
- **LIFE-22.** A branch consults the live grants and revocations. A change
  to declared policy made on a branch stays on the branch until a merge.
- **LIFE-23.** A merge replays the branch's events on the main line through
  the ordinary commit path, in order. Each may be refused, and the merge
  reports each outcome. Row states are never merged.
- **LIFE-24.** A recovery is an input authorized by the space's owner. It
  writes rows back to their values at an earlier position, leaves out rows
  whose expiry has passed, and leaves the plane of grants and revocations
  untouched. If any row would fail a floor that has been raised since, the
  whole recovery is refused with a report.
- **LIFE-25.** Undo and recovery reach as far back as the batch log is
  retained.

### Import

An existing space is imported offline, on a copy, and the original is not
written.

1. The importer reads the copy's database through the existing store's own
   reader.
2. It maps documents to rows by the rewritten pattern's _import map_.
3. It writes the rows through the engine's commit path, as one or more
   import inputs.
4. It compares labels and gives a verdict.
5. It compares what the two engines show.
6. It sets the engine mark, as LIFE-54 orders it for a space in use.

- **LIFE-26.** The importer reads real databases of today's runtime. Its
  types are the existing store's types, and its tests run against copies of
  real spaces.
- **LIFE-27.** An _import map_ is part of the rewritten pattern. For each
  shape of source document, identified by the source pattern and its schema,
  it names the relation and fields the document becomes. No document is
  classified by a prefix of its identifier.
- **LIFE-28.** Derived values and view nodes are not imported. They are
  identified by their role in the source pattern's result, and the new plan
  computes them.
- **LIFE-29.** Every imported entity keeps its identifier, bytes and text
  form ([DATA-21](05-data-model.md#identity)). A reference in the source
  becomes a reference to the same identifier.
- **LIFE-30.** A value becomes a reference or carries authority only where
  the import map says the field is one. A value that merely has the shape of
  a reference is imported as data.
- **LIFE-31.** The importer uses one serializer for every step, the
  repository's canonical value encoding, which accepts every value the
  existing store can hold. The fingerprint of the source is the repository's
  canonical value hash over that encoding.
- **LIFE-32.** After an import, a pattern-level sequence, such as a number
  shown to people, continues after the highest imported value. The engine's
  own identities need no counter.
- **LIFE-33.** Each imported row's label is derived from the source
  document's label by a stated mapping and compared with the label the new
  plan declares for the row. The verdict per class of row is equal,
  tighter, looser, or not comparable. Equal and tighter are accepted and
  reported. Looser and not comparable stop the import. A source document
  with no label to compare against stops the import.
- **LIFE-34.** Integrity the source recorded, which the kernel cannot
  verify, is not converted into integrity the kernel would have required
  evidence for. It is carried as imported under a named trust assumption
  that states which store, at which position, is trusted. The
  source's bytes and fingerprint are kept with the import record.
- **LIFE-35.** Equivalence is checked against the source. For a stated set
  of viewers, each value the source pattern's result exposes on the copy,
  read through today's runtime, equals what the corresponding view returns
  on the new engine. The check never compares the import with its own
  output.
- **LIFE-36.** Tables a pattern owns in SQLite
  ([SQLite builtin](../sqlite-builtin/README.md)) commit together with the
  pattern's other writes today, so they are imported in the same import as
  the rest of the space. They hold no history to carry.
- **LIFE-37.** An importer that seeds data for a test or a benchmark gives
  the state the pattern's handlers give from the same source events:
  identifiers, authors, and field values. A test imports and replays the
  same events and compares.
- **LIFE-38.** A failed import leaves the copy marked as not imported and
  the original as it was.

### Parity

A space moves to a rewritten pattern only when the rewritten pattern passes
what the original passed.

- **LIFE-39.** Each test of the original pattern has a counterpart for the
  rewritten one, or a recorded decision that the behavior is dropped. A
  _parity map_ committed with the rewritten pattern lists each original test
  and its counterpart, and a check fails when an original test has neither.
- **LIFE-40.** A counterpart is run twice: against the plan with no browser,
  and through the rendered control in a browser.
- **LIFE-41.** Parity covers who may act. A person the original keeps from
  an action is kept from it in the handler and is shown no control for it.
- **LIFE-42.** A view of the rewritten pattern returns the same rows as the
  original for the same viewer and parameters. Tests use more than one
  parent, such as two rooms, and more rows than a window holds.
- **LIFE-43.** Every input of an original handler is kept, or its removal is
  a recorded decision. Empty values and text-matching rules are kept as the
  original has them.
- **LIFE-44.** Readiness to migrate is reported per whole pattern: a pattern
  counts when every construct it reaches is accepted by the compiler and its
  parity map is complete
  ([Compiler and plan](03-compiler-and-plan.md)).

These are the migration cases. Each existing capability has a counterpart
and a case that shows it:

| Existing capability | In this engine | Case |
| --- | --- | --- |
| One writable value passed to two children | Both children hold a reference to the same field, and each write is decided by integrity (D6) | The Lot Watch and coordinator pair: edit through either child, observe through the other, and repeat with a reference kept from before the edit |
| Collections, attachments, and nested values | A membership relation with minted order keys; each field has its own label and its own demand | FabriChat attachments: duplicates, moving an item, deleting a linked file, and losing permission to read it |
| Session, user, and space scope | A scope is declared by a type and carried through storage and rendering | Two tabs for one user and a second user: a draft stays in its tab, a preference follows the user through a reopen, a shared change reaches both users |
| A computation that writes, or issues a request | A rule, or a derived value that issues a repeatable effect ([Effects and agents](10-effects-and-agents.md)) | The computation runs again and nothing is written or sent twice |
| A populated piece after a code change | Permanent identifiers, a plan upgrade, and an import | Reopen after an upgrade: an old consumer, references and grants held from before, defaults for old rows, and a receipt whose recorded values stay fixed |
| Who may act | Parity of handlers and of controls | Lunch Poll: a person with a profile who has not joined sees no vote control, and a vote sent anyway changes neither the roster nor the tally |

### One engine per space

- **LIFE-45.** A space is on one engine. The directory records it with a
  mark that is set once, by an import, and never cleared
  ([Server host](11-server-host.md#the-directory)).
- **LIFE-46.** A link from a space on one engine to a space on the other
  reads as unavailable
  ([XSPACE-1](12-across-spaces-and-servers.md#what-a-source-can-answer)).
- **LIFE-47.** There is no gateway between the engines. Moving to this
  engine is a migration done once: nothing translates a read from one
  engine to the other while both run.
- **LIFE-48.** Spaces that link to each other are imported together. The
  import tool reports, for a set of spaces to import, every link that would
  cross engines afterward, and the set is widened until the report is
  empty.
- **LIFE-54.** A space that is in use moves in this order. Today's runtime
  stops admitting events for the space, runs every event it has admitted
  to an outcome, and syncs. The importer reads a copy taken at that
  position, so the import holds every committed event and no other. The
  equivalence check of LIFE-35 runs. The directory then sets the engine
  mark and changes which engine answers for the space, in one transaction.
  An event that arrives between the stop and the switch is refused with an
  outcome that tells the client to send it again. If the import or the
  check fails, admission resumes on today's runtime and the mark is not
  set. Spaces that link to each other (LIFE-48) move as one group:
  admission stops for every member before any is imported, the marks and
  the routing of all members change in one directory transaction, and if
  any member's import or check fails, every member resumes on today's
  runtime and no mark is set.
- **LIFE-55.** After the mark is set, a space does not move back. The
  original database is kept, unwritten, for a stated period, and is used
  only for comparison. A defect found after the switch is repaired on this
  engine, by a new plan or by a recovery (LIFE-24).

### Tools

- **LIFE-49.** The `cf` command line, the file-system mount, and any other
  tool that reads or writes a live space is a client of the server's
  protocol with an authenticated session. A read runs as the tool's
  principal. A write is an event and passes the commit path.
- **LIFE-50.** The inspector reads a space's database offline and
  read-only, through the native build of the core. There is one decoder of
  rows, labels, and the batch log, and it is the core's.
- **LIFE-51.** The inspector shows rows with their labels expanded through
  the dictionary, the batch log, events and their outcomes, plans and their
  hashes, instances, bindings, overrides, and the outbox.
- **LIFE-52.** An address a tool accepts or prints for a row or a field is
  accepted by the repository's reference parser.
- **LIFE-53.** These commands exist: check a pattern against the language
  and report each rejected construct; run the census; import a space on a
  copy and report the label verdicts and the equivalence check; rehearse a
  plan upgrade and report its changes; list the links that would cross
  engines. Each is described in a live document.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A rewritten pattern lets a person act whom the original kept out | LIFE-39 to LIFE-41 | T-LIFE-9 | B-131 |
| One writable value shared by two children has no counterpart | The migration cases; D6 | T-LIFE-10 | B-132 |
| Membership, order, and item identity of a collection, and field-level labels of nested values, are lost | The migration cases; module 05 | T-LIFE-10 | B-133 |
| Scope is not carried from the type through storage and rendering | The migration cases | T-LIFE-10 | B-134 |
| A populated piece has no path through a code change | LIFE-1 to LIFE-17 | T-LIFE-1 to T-LIFE-4 | B-135, A-193, A-194 |
| Readiness is counted per accepted callback and not per whole pattern | LIFE-44 | T-LIFE-9 | B-136 |
| An importer and the live handlers produce different rows from the same events | LIFE-37 | T-LIFE-7 | B-137 |
| An import leaves a sequence where the next value collides with an imported one | LIFE-32, and system-minted identity (D5) | T-LIFE-7 | B-138, A-023 |
| A value shaped like a capability is imported as one | LIFE-30 | T-LIFE-6 | B-139 |
| A label comparison with no baseline accepts a downgrade | LIFE-33 | T-LIFE-6 | B-140 |
| A bridge emits an address the old reference parser refuses | LIFE-47, LIFE-52 | T-LIFE-11 | B-141 |
| A fingerprint maps two different values to one | LIFE-31 | T-LIFE-6 | B-142 |
| One value the old store can hold aborts the whole migration | LIFE-31 | T-LIFE-6 | B-143 |
| A view of the rewritten pattern is not scoped to its parent | LIFE-42 | T-LIFE-9 | B-144, B-145 |
| A window keeps the wrong end of its order | LIFE-42 | T-LIFE-9 | B-146 |
| A handler input is dropped in the rewrite, or an empty value is treated differently | LIFE-43 | T-LIFE-9 | B-147, B-148 |
| A text-matching rule changes in the rewrite | LIFE-43 | T-LIFE-9 | B-149 |
| A migration is tested on stand-in types, classifies documents by identifier prefix, and checks equivalence against its own output | LIFE-26, LIFE-27, LIFE-35 | T-LIFE-5, T-LIFE-6 | C-141, A-197, A-266 |
| A rehearsal of a policy change on a branch changes the main line | LIFE-22 | T-LIFE-8 | A-047 |
| A raised integrity floor trusts old rows without checking them | The schema-change table, LIFE-24 | T-LIFE-2, T-LIFE-8 | A-054 |
| A migration stalls live events | LIFE-8 | T-LIFE-3 | A-063, A-194 |
| An undo restores integrity that belonged to an earlier value | LIFE-19 | T-LIFE-8 | A-190 |

## Tests

- **T-LIFE-1. Baselines.** Renaming every identifier and reordering every
  declaration of a pattern leaves its lock unchanged. Removing a
  lock entry fails the repository check. A removed field's identifier is
  not given to a new field. A compiler change that would renumber an
  unchanged pattern fails the check.
- **T-LIFE-2. Schema changes.** For each row of the schema-change table: an
  upgrade on a space with data that makes that change is accepted or
  refused as the table says, and the count of rows rewritten is as the table
  says. An upgrade that loosens a label on confidentiality, and one that
  loosens it on integrity, are each refused.
- **T-LIFE-3. Migration under load.** A transforming migration runs over
  100,000 rows while events commit. The 95th percentile of a durable event
  stays within a stated multiple of its value with no migration. Rows
  written during the migration are migrated at the cutover. A kill at any
  batch and at the cutover recovers to one plan or the other.
- **T-LIFE-4. Upgrade.** After an upgrade: a site that kept its identifier
  keeps its state, a new site reads defaults, a consumer bound to an
  unchanged export still reads, a consumer bound to an incompatibly changed
  export caused the upgrade to be refused, a pending event for a changed
  verb is refused with the stated outcome, and a replay of the log runs old
  events under the old plan.
- **T-LIFE-5. Import of a real space.** A copy of a real space of each
  workload pattern is imported. Identifiers are byte for byte those of the
  source. The equivalence check passes for three viewers with different
  access. The original database is unchanged.
- **T-LIFE-6. Import refusals.** A source value with the shape of a
  reference in a data field stays data. A source document with no label
  stops the import. A row whose new label would be looser stops it. A
  space that holds a 64-bit integer value, and one that holds the text of
  that integer, import to different rows with different fingerprints.
- **T-LIFE-7. Import equals replay.** The same source events are replayed
  through the handlers and imported by the seeding importer, and the two
  spaces hold the same identifiers, authors, and field values. The next
  number a pattern-level sequence gives is one past the highest imported.
- **T-LIFE-8. Undo, branch, recovery.** An undo of a field someone else
  changed since leaves it. A restored value lacks the integrity bound to
  the earlier value. A policy tightened on a branch does not affect the
  main line, and a grant revoked on the main line is revoked on the branch.
  A merge replays and reports a refused event. A recovery leaves revocations
  in place, leaves out expired rows, and is refused whole when a row fails
  a raised floor.
- **T-LIFE-9. Parity.** For each workload pattern the parity map is
  complete, and each counterpart passes with no browser and through the
  rendered control. The cases include a person who has not joined, two
  parents of one view, a window with more rows than it holds, each handler
  input, an empty value, and each text-matching rule of the original.
- **T-LIFE-10. Migration cases.** Each case in the migration table passes.
- **T-LIFE-11. Tools.** A tool's session reads only what its principal may
  read. A write by a tool has an ingress identifier and an outcome. The
  inspector's output for a space equals what the server reads for an
  operator. Every address a tool prints is accepted by the reference
  parser.
- **T-LIFE-12. Engine mark.** A link from an imported space to a space not
  yet imported reads as unavailable, and the import tool listed it
  beforehand. A space is moved while a client sends events: every event
  admitted before the stop is in the import, an event sent between the
  stop and the switch runs once, on the new engine, and no event runs on
  both. A move whose check fails leaves the space served by today's
  runtime with no mark set. In a group of two linked spaces, a failed check
  of one leaves both served by today's runtime with no mark set. After a
  mark is set, no command clears it.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) reads and extends locks,
  emits migration functions, and runs the census.
- [Core execution](04-core-execution.md) verifies migration functions.
- [Data model](05-data-model.md) defines identity, sites, and what a kept
  identifier means for state.
- [Store and commit](06-store-and-commit.md) holds the batch log that undo,
  recovery, and replay read, and decides retention.
- [Labels and policy](08-labels-and-policy.md) decides what a restored or
  imported row's label and integrity are.
- [Server host](11-server-host.md) holds the engine mark and runs migration
  turns.
- [Across spaces and servers](12-across-spaces-and-servers.md) checks
  contracts when either side of a binding is upgraded.

## Rulings needed

Every row is also in
[the table of module 08](08-labels-and-policy.md#rulings-needed).

| Item | Why it needs a ruling |
| --- | --- |
| Undo, recovery, and merge as fresh writes | That a restored value is a new write under the join of its old label and the location's declared label is an inference from §8.12 |
| Declared-policy changes that are local to a branch | A rehearsal tests a tightened policy without changing the main line, while revocations stay global |
| Integrity imported under a named trust assumption | LIFE-34 introduces integrity whose evidence the kernel did not verify. What it may satisfy has to be stated. |
| The mapping from a source document's label to a row's label | LIFE-33 compares labels from two representations, and the mapping decides the verdict |

## Open questions

- **One version per space.** LIFE-15 upgrades every instance of a pattern in
  a space together, so a space holds one layout of that pattern's relations
  and one set of handlers, and an upgrade is one event. The alternative is
  a version per instance: each instance names its own plan, as each piece
  names its own source today, and two instances of one pattern in a space
  can differ. That lets one instance be upgraded or held back alone. It
  costs a relation layout per version in use, queries over all instances
  that read every layout, and a migration that can stop halfway. Whether
  two versions of one pattern must ever run in one space is not decided.
- **Who writes the parity map,** and how an original test written against
  today's interfaces is shown to have a faithful counterpart.
- **The retention of the batch log** sets how far undo and recovery reach,
  and is a product decision.
- **State of a removed site.** LIFE-11 keeps it for the retention period.
  Whether a later plan may claim it is not decided.
- **An address for a row and a field.** LIFE-52 needs a form the reference
  parser accepts, and the parser's grammar is defined for today's cells.
- **The file-system mount's layout** over relations and rows is not
  designed.
- **The size of the rewrite.** How many patterns change, and how much of
  each, is not known until the census runs. Every rewritten pattern needs
  the tests of its original as its acceptance, and a pattern without tests
  needs them written against the original first.
