# Lifecycle and migration

Module 13 of [the compiled row runtime](README.md). It specifies what
happens to a space over time: how a schema and a plan change on a space that
holds data, undo, branches, and recovery, the one transition from today's
runtime, what a rewritten pattern has to pass, and how the command line, the
inspector, and the file-system mount reach the engine.
Review it with knowledge of pattern updates and operations.

## Scope

Patterns are rewritten for this engine and there is no compatibility path
for today's pattern source (D2). This module covers the data. A populated
space of this engine keeps its rows, identities, and labels through a plan
upgrade. Data of today's runtime is carried once, for a few kinds of
pattern and on a best effort, and nothing in this engine is shaped by that
(LIFE-27).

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

- **LIFE-1.** Each pattern has a _lock_, which maps every relation, field,
  verb, exported view, and site the pattern has ever had to its
  identifier. The lock is part of the pattern's bundle, and a file
  committed beside the source where the source is in a repository. The
  compiler reads the lock, assigns an identifier to anything new, and
  returns the addition.
- **LIFE-2.** A lock only grows. An identifier is never reused and never
  given a different meaning. A repository check refuses a change that
  removes or alters an entry, and a save refuses a lock that does
  (LIFE-56).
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

### Saving a pattern

A pattern is saved to a space as its source, and the space keeps the
source with the plan.

- **LIFE-54.** A pattern is saved by sending the server its bundle, in a
  `save` message ([Client and rendering](09-client-and-rendering.md#the-protocol)).
  The server compiles the bundle (SERVER-50 to SERVER-55). Where the
  compile reports no error, the server admits one event to the space's
  queue that installs what the compile emitted: the plan, the plan of each
  sub-pattern, the bundle with the lock the compile returned, and each
  plan's source record and debug section (PLAN-96). The server installs
  the plan it compiled. A plan hash that a client sends with a bundle is a
  claim, and where it differs from the hash of the compiled plan the save
  is refused with both hashes and the server's compiler version. A
  compile that reports an error admits no event and changes nothing.
- **LIFE-55.** The event holds the compile's result, and the batch log
  records it. A replay of the log installs the recorded plans and bundles
  and runs no compiler, so a replay does not depend on which version of
  the compiler a server has.
- **LIFE-56.** Where the space holds no plan of the bundle's lineage, the
  event installs the plan. Where it holds one, the event is a plan upgrade
  (LIFE-10), and the bundle's lock extends the lock of the bundle the
  space holds for that lineage: every entry of the stored lock is in it,
  unchanged. A save whose lock does not extend it is refused (LIFE-12).
  Where the compile gives the plan the space already runs, as it does
  when only a comment changed (PLAN-57), the event replaces the bundle and
  the source record and changes no plan, no instance, and no row.
- **LIFE-57.** A bundle whose lock names no lineage starts one, and the
  lock the save returns names it. A copy of a pattern is its bundle with
  the lineage removed from the lock, saved again. The copy shares no
  identifier and no state with the pattern it was copied from.
- **LIFE-58.** A plan may be installed with no bundle. A plan written by
  hand has none, and neither has a plan a space read from another space
  (DATA-72). Such a plan has no source record, and a `source` request for
  it says so. Nothing else about the plan, its instances, or what it may
  do differs, in any space.
- **LIFE-59.** A save, and any other event that upgrades the plan of a
  lineage a space holds, is admitted when its acting principal is the
  space's owner. From any other principal it is refused and changes
  nothing, whatever that principal may write in the space. The core
  decides this when the event runs, as it decides any write. The compile
  that came before it is bounded per principal (SERVER-53). A plan that a
  space installs because an instance is made from a pattern reference
  (DATA-72) is not a save, and what admits it is the write that makes the
  instance.
- **LIFE-60.** An upgrade is also to be admitted from a principal who is
  not the owner where a _successor version_ of the plan the space runs is
  available: a later plan of the same lineage. How a successor version is
  published, how a space learns that one is available, and what such an
  upgrade has to show are not specified. Until they are, a server admits
  an upgrade from the owner only. The decision of LIFE-59 is made in one
  place, from the acting principal, the space, the lineage, and the plan
  offered, so that the rule for successor versions is added there and
  nowhere else, and no other requirement relies on the owner being the
  only principal who upgrades a plan.
- **LIFE-61.** A plan may be compiled again from the bundle a space holds
  for it, by a later version of the compiler, or for a later format or
  execution profile (PLAN-13). The result is installed as a plan upgrade
  (LIFE-10), by an event that LIFE-59 admits. It is never installed
  because a space was opened, a server started, or a compiler changed.
  The upgrade keeps the stored bundle, so the source records of the two
  plans name one bundle and differ in the compiler's version.
- **LIFE-62.** A space records, for each plan that an upgrade installed,
  the plan it replaced and whether the two have one bundle. The
  _succession_ of a lineage in a space is that chain, from the first plan
  of the lineage the space ran to the plan it runs. The upgrade's event
  writes it, the space keeps it as long as it keeps the lineage, and a
  `bundle` message and the inspector return it with a plan's source
  record. It is a record of what the space did. It is not a statement of
  trust, and what carries trust from a plan to its successor is LABEL-97.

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
- **LIFE-15.** All instances of a pattern in a space run one version of its
  plan. An upgrade is one event and moves them together. No instance names
  a plan of its own, and none is upgraded or held back alone, so a space
  holds one layout of the pattern's relations and one set of its handlers.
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

### The transition

The deployment moves to this engine once, with every space at the same
time. Today's runtime has not been launched to the public, so the move is
closer to starting over than to a migration: data is carried for a few
kinds of pattern, on a best effort, and the rest is left behind in an
archive.

- **LIFE-26.** There is one transition for the whole deployment. Today's
  runtime stops serving every space, the transition tool runs, and this
  engine starts serving. At no time do both engines serve spaces. There is
  no mark that says which engine a space is on, no routing by engine, no
  gateway that translates a read between the engines, and no link between a
  space on one engine and a space on the other.
- **LIFE-27.** Nothing in the pattern language, the plan format, the core,
  the kernel, the store, or the protocol exists for the transition. A
  requirement in any module that only the transition could justify is not
  part of this design. Where carrying data well and the design disagree,
  the data is carried less well.
- **LIFE-28.** The transition tool is a client. It reads the databases of
  today's runtime offline, through the existing store's own reader and
  types, and its tests run against copies of real spaces. It writes to
  this engine through the server's protocol, by calling the verbs of the
  rewritten patterns as a _transition principal_, and each write passes the
  ordinary commit path ([SERVER-38](11-server-host.md#faults)). The
  core has no entry point for importing rows.
- **LIFE-29.** Data is carried for the kinds of pattern on a _carry list_
  that the owner chooses. For each kind, a _carry map_ in the transition
  tool says which source documents, identified by the source pattern and
  its schema, become which calls of which verbs. No document is classified
  by a prefix of its identifier. A carry map is part of the tool and not of
  the pattern. Data of a pattern that is not on the list is not carried.
- **LIFE-30.** Carrying is best effort and covers current values only.
  History, derived values, view nodes, pending events, effects in flight,
  and state scoped to a session are not carried. The tool reports, per
  kind, each entity it carried and each thing it left behind with the
  reason. A thing it cannot carry does not stop the transition.
- **LIFE-31.** Every carried entity gets a new identifier, minted by this
  engine as for any other creation (D5). No identifier of today's runtime
  is kept, and an address of today's runtime does not resolve afterward. A
  reference between two carried entities becomes a reference to the new
  identifier. A reference to something that was not carried is left out
  and reported.
- **LIFE-32.** A value becomes a reference only where the carry map says
  the field is one. A value that merely has the shape of a reference is
  carried as data.
- **LIFE-33.** The tool reads every source value through one serializer,
  the repository's canonical value encoding, which accepts every value the
  existing store can hold. The fingerprint of a source value is the
  repository's canonical value hash over that encoding. A source value that
  the destination's type cannot hold is left out and reported.
- **LIFE-34.** A carried value is the argument of an ordinary event by the
  transition principal, so it has the label and the integrity that event
  gives it and no other. The author and the time that the source recorded
  are carried only as data, where the rewritten pattern has a field for
  them, and nothing treats them as the issuer or the time of the event. A
  carry map names, for each label class of source document it accepts, the
  verb and the destination. A source document with no label, or with a
  label class the carry map does not name, is not carried.
- **LIFE-35.** What was carried is checked against the source. For each
  kind on the carry list and a stated set of viewers, the fields of each
  carried entity, read through today's runtime on the copy, are compared
  with what the rewritten pattern's views return here. The check never
  compares the tool's output with itself. Its differences are in the
  report, and the owner decides whether they are acceptable.
- **LIFE-36.** The transition runs in this order. Today's runtime stops
  admitting events for every space, runs each event it has admitted to an
  outcome, and syncs. The tool reads copies taken at that position and
  writes to this engine, which serves no client yet. The check of LIFE-35
  runs and the report is printed. The owner then says whether this engine
  opens. If the owner says no, today's runtime resumes with its databases
  as they were, and what the tool wrote is discarded.
- **LIFE-37.** After this engine opens, the deployment does not move back.
  The databases of today's runtime are kept, unwritten, as an archive for
  a stated period. A defect found afterward is repaired on this engine, by
  a new plan or by a recovery (LIFE-24).
- **LIFE-38.** The whole transition is first run on copies of every space,
  as many times as it takes for the owner to accept its report. A rehearsal
  writes nothing to the originals.

### Rewritten patterns

The owner also chooses which existing patterns are rewritten for this
engine. A pattern that is not rewritten is removed with today's runtime. A
pattern that is rewritten is held to what the original passed.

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
- **LIFE-44.** Readiness of a rewrite is reported per whole pattern: a pattern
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
| A populated piece after a code change | Permanent identifiers and a plan upgrade | Reopen after an upgrade: an old consumer, references and grants held from before, defaults for old rows, and a receipt whose recorded values stay fixed |
| Who may act | Parity of handlers and of controls | Lunch Poll: a person with a profile who has not joined sees no vote control, and a vote sent anyway changes neither the roster nor the tally |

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
  hashes, each plan's source record and the modules of its bundle,
  instances, bindings, overrides, and the outbox.
- **LIFE-52.** An address a tool accepts or prints for a row or a field is
  accepted by the repository's reference parser.
- **LIFE-53.** These commands exist: check a pattern against the language
  and report each rejected construct; run the census; save a pattern's
  bundle to a space; fetch the bundle of a plan a space holds; rehearse
  the transition on copies and print its report; rehearse a plan upgrade
  and report its changes. Each is described in a live document.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A rewritten pattern lets a person act whom the original kept out | LIFE-39 to LIFE-41 | T-LIFE-9 | B-131 |
| One writable value shared by two children has no counterpart | The migration cases; D6 | T-LIFE-10 | B-132 |
| Membership, order, and item identity of a collection, and field-level labels of nested values, are lost | The migration cases; module 05 | T-LIFE-10 | B-133 |
| Scope is not carried from the type through storage and rendering | The migration cases | T-LIFE-10 | B-134 |
| A populated piece has no path through a code change | LIFE-1 to LIFE-17 | T-LIFE-1 to T-LIFE-4 | B-135, A-193, A-194 |
| Readiness is counted per accepted callback and not per whole pattern | LIFE-44 | T-LIFE-9 | B-136 |
| An importer and the live handlers produce different rows from the same events | LIFE-28: there is no importer, and the tool calls the handlers | T-LIFE-7 | B-137 |
| An import leaves a sequence where the next value collides with an imported one | LIFE-28, LIFE-31, and system-minted identity (D5) | T-LIFE-7 | B-138, A-023 |
| A value shaped like a capability is imported as one | LIFE-32 | T-LIFE-6 | B-139 |
| A label comparison with no baseline accepts a downgrade | LIFE-34 | T-LIFE-6 | B-140 |
| A bridge emits an address the old reference parser refuses | LIFE-26: there is no bridge. LIFE-52 | T-LIFE-11 | B-141 |
| A fingerprint maps two different values to one | LIFE-33 | T-LIFE-6 | B-142 |
| One value the old store can hold aborts the whole migration | LIFE-30, LIFE-33 | T-LIFE-6 | B-143 |
| A view of the rewritten pattern is not scoped to its parent | LIFE-42 | T-LIFE-9 | B-144, B-145 |
| A window keeps the wrong end of its order | LIFE-42 | T-LIFE-9 | B-146 |
| A handler input is dropped in the rewrite, or an empty value is treated differently | LIFE-43 | T-LIFE-9 | B-147, B-148 |
| A text-matching rule changes in the rewrite | LIFE-43 | T-LIFE-9 | B-149 |
| A migration is tested on stand-in types, classifies documents by identifier prefix, and checks equivalence against its own output | LIFE-28, LIFE-29, LIFE-35 | T-LIFE-5, T-LIFE-6 | C-141, A-197, A-266 |
| A design carries rules that exist only to keep old data, and a partial move leaves links that cross engines | LIFE-26, LIFE-27 | T-LIFE-12 | D-006, D-020 |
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
  events under the old plan. With three instances of the pattern in the
  space, all three run the new plan after the one upgrade event, and no
  command upgrades one of them alone (LIFE-15).
- **T-LIFE-5. The transition on copies.** For each kind on the carry list,
  copies of real spaces are carried. Every entity the report lists as
  carried exists here under a new identifier, a reference between two
  carried entities points at the new identifier, and the report lists each
  thing left behind. The check of LIFE-35 runs for three viewers with
  different access. The tool holds a session of the transition principal
  and nothing else, and the originals are unchanged.
- **T-LIFE-6. What is not carried.** A source value with the shape of a
  reference in a data field stays data. A source document with no label,
  and one whose label class the carry map does not name, are not carried
  and are reported. A source value the destination's type cannot hold is
  left out, and the rest of the transition completes. A 64-bit integer and
  the text of that integer have different fingerprints.
- **T-LIFE-7. Carried rows are handler rows.** A carried entity's rows
  equal the rows the same verb writes for any client that sends the same
  arguments: their labels, and the transition principal as issuer. After
  the transition, the next number of a pattern-level sequence does not
  collide with a carried one.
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
  parser. The command that saves a bundle of three modules to a space,
  followed by the command that fetches it, gives the same modules and
  lock byte for byte, and the fetch of a plan installed with no bundle
  says that the plan has none. For that space the inspector shows each
  plan's source record and the modules of its bundle, and shows the plan
  with no bundle as having no source.
- **T-LIFE-13. Saving a pattern.** A bundle of an entry module and two
  modules it imports is saved to a space. The space then holds the plan,
  each module, the lock the compile returned, and a source record for the
  plan and for each sub-plan. Compiling the fetched bundle with the
  compiler version a record names gives that plan's bytes. A save whose
  claimed plan hash differs is refused with both hashes. A save whose
  compile reports an error admits no event. Saving the same modules with
  one comment changed keeps the plan's hash, every instance, and every
  row, and replaces the bundle. A save whose lock lacks an entry of the
  stored lock is refused. After a restart, and after a replay of the log
  on a server with no compiler, the space holds the same plans, bundles,
  and records. A bundle saved with its lineage removed installs a second
  pattern that shares no relation and no state with the first. The same
  plan installed in another space with no bundle gives the same outcome
  for every event of a generated sequence.
- **T-LIFE-14. Who may save.** A save by the space's owner is admitted. A
  save and an upgrade by a principal who may write every relation of the
  pattern, and who is not the owner, are refused, and the space's plans,
  bundles, and rows are unchanged. A principal who is not the owner makes
  an instance from a pattern reference where the pattern's rules allow it,
  and the space installs the plan. The check that decides who may upgrade
  is called from one site, and a build that calls it from a second fails
  the test.
- **T-LIFE-15. Recompilation.** A space holds a plan saved by one version
  of the compiler. A server whose compiler gives other bytes for the same
  bundle opens the space: the space runs the plan it held, and no event
  was admitted. The owner's upgrade then compiles the stored bundle again
  and installs the result. State follows identifiers (LIFE-11), both
  source records name one bundle, and the succession reads the first plan,
  then the second, marked as having one bundle. A second recompilation
  and an upgrade from changed source extend the chain, the second marked
  as having two bundles. After a restart, and after a replay of the log,
  the chain is the same.
- **T-LIFE-12. One switch.** The transition is run while clients send
  events. Every event admitted before the stop is in the copies, and an
  event sent after the stop is refused with an outcome. When the owner says
  no, today's runtime serves again with its databases unchanged. Until the
  owner says yes, this engine accepts no client. The core's build exports
  no call that writes rows other than through an event.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) reads and extends locks,
  emits migration functions, and runs the census.
- [Core execution](04-core-execution.md) verifies migration functions.
- [Data model](05-data-model.md) defines identity, sites, and what a kept
  identifier means for state.
- [Store and commit](06-store-and-commit.md) holds the batch log that undo,
  recovery, and replay read, and decides retention.
- [Labels and policy](08-labels-and-policy.md) decides what a restored
  row's label and integrity are.
- [Server host](11-server-host.md) runs migration turns, and is the
  protocol the transition tool writes through.
- [Across spaces and servers](12-across-spaces-and-servers.md) checks
  contracts when either side of a binding is upgraded.

## Rulings needed

Every row is also in
[the tables of module 08](08-labels-and-policy.md#rulings-needed), and both
are parked until the milestone on lifecycle.

| Item | Why it needs a ruling |
| --- | --- |
| Undo, recovery, and merge as fresh writes | That a restored value is a new write under the join of its old label and the location's declared label is an inference from §8.12 |
| Declared-policy changes that are local to a branch | A rehearsal tests a tightened policy without changing the main line, while revocations stay global |

## Open questions

- **The carry list and the list of rewritten patterns** are the owner's to
  choose, and neither is chosen. The transition tool and the rewrite are
  sized by them.
- **Authorship of carried data.** A carried entity is issued by the
  transition principal (LIFE-34), so the person who wrote it under today's
  runtime cannot later act on it as its issuer. If that is wanted for a
  kind, the person issues it again from their own session after the
  transition. Asserting another person's authorship would need a CFC
  ruling and is not designed.
- **Who writes the parity map,** and how an original test written against
  today's interfaces is shown to have a faithful counterpart.
- **Successor versions.** The owner has ruled that an upgrade is also
  allowed where a successor version is available (LIFE-60). How a
  successor version is published and found, who may apply it, and how it
  relates to a succession statement (LABEL-97) are not designed.
- **The retention of the batch log** sets how far undo and recovery reach,
  and is a product decision.
- **State of a removed site.** LIFE-11 keeps it for the retention period.
  Whether a later plan may claim it is not decided.
- **An address for a row and a field.** LIFE-52 needs a form the reference
  parser accepts, and the parser's grammar is defined for today's cells.
- **The file-system mount's layout** over relations and rows is not
  designed.
- **The size of the rewrite.** How much of each chosen pattern changes is
  not known until the census runs. Every rewritten pattern needs the tests
  of its original as its acceptance, and a pattern without tests needs them
  written against the original first.
