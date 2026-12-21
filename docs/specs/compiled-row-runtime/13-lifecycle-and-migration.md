# Lifecycle and migration

Module 13 of [the runtime](README.md). It specifies what
happens to a space over time: how a schema and a plan change on a space that
holds data, undo, branches, and recovery, the one transition from the Cell
runtime, what a rewritten pattern has to pass, and how the command line, the
inspector, and the file-system mount reach the engine.
Review it with knowledge of pattern updates and operations.

## Scope

Patterns are rewritten for this engine and there is no compatibility path
for Cell pattern source (D2). This module covers the data. A populated
space of this engine keeps its rows, identities, and labels through a plan
upgrade. Data of the Cell runtime is carried once, for a few kinds of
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
- **LIFE-59.** A save is admitted when its acting principal is the
  space's owner. Any other event that upgrades the plan of a lineage a
  space holds is admitted in two cases: its acting principal is the
  space's owner, or it installs a release under a follow that an owner
  recorded, as
  [FOLLOW-27](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as)
  says. Otherwise it is refused and changes nothing, whatever its
  principal may write in the space. The core decides this when the event
  runs, as it decides any write. The compile
  that came before it is bounded per principal (SERVER-53). A plan that a
  space installs because an instance is made from a pattern reference
  (DATA-72) is not a save, and what admits it is the write that makes the
  instance.
  The same admission covers the complete writer declaration on retained
  local targets (LABEL-103, §8.15.12). The upgrade report names the
  targets and both sets of bindings. A change to just these declarations
  requires no row work. A check or a branch rehearsal can show this
  report without installing it. A merge checks live authority for the
  operation it replays. The installation records the changes by target
  with the authorizing event or follow, revision and both plan hashes
  (§8.15.12). Save receipts, committed generation metadata and the
  follow log retain the writer sets calculated at admission. A release
  links the local decision to the signed upgrade record. Restoring that
  decision preserves the approver and confers no new authority.
- **LIFE-60.** A _successor version_ of the plan a space runs is a later
  plan of the same lineage that the lineage's publisher has published as a
  release. [Releases and following](25-releases-and-following.md) says
  how a release is published, how a space learns of one, and what an
  upgrade to it has to show. No session of a principal who is not the
  owner upgrades a plan: the server submits the upgrade under a follow,
  and it acts as the owner who recorded the follow. The decision of
  LIFE-59 is made in one place, from the acting principal, the space, the
  lineage, the plan offered, and the follow where there is one, and no
  other requirement relies on the owner being the only principal whose
  authority upgrades a plan.
- **LIFE-61.** A plan may be compiled again from the bundle a space holds
  for it, by a later version of the compiler, or for a later format or
  execution profile (PLAN-13). The result is installed as a plan upgrade
  (LIFE-10), by an event that LIFE-59 admits. It is never installed
  because a space was opened, a server started, or a compiler changed.
  A lineage that has a follow is not recompiled in the following space:
  its publisher releases the plan compiled again
  ([FOLLOW-13](25-releases-and-following.md#following)).
  The upgrade keeps the stored bundle, so the source records of the two
  plans name one bundle and differ in the compiler's version.
- **LIFE-62.** A space records, for each plan that an upgrade installed,
  the plan it replaced and whether the two have one bundle. The
  _succession_ of a lineage in a space is that chain, from the first plan
  of the lineage the space ran to the plan it runs. The upgrade's event
  writes it, the space keeps it as long as it keeps the lineage, and a
  `bundle` message and the inspector return it with a plan's source
  record. Each link also records what admitted the upgrade: an owner, or
  a follow with the release it installed and the upgrade record of
  [FOLLOW-29](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as).
  It is a record of what the space did. It is not a statement of
  trust, and what carries trust from a plan to its successor is LABEL-97.

### Plan upgrades

Installing a new version of a plan on a space that holds data is an event in
that space's queue.

- **LIFE-10.** Both versions are static, so the installation compares them:
  relations and fields by identifier, verbs and exported views against the
  promises of
  [Designing verbs so they can change](../../history/plans/verb-evolution.md), and
  sites by the lock. The comparison's result is the list of changes in
  the table above. A stored plan whose prediction is no longer admissible
  can supply declarations for this comparison only. Its bytes must decode,
  match the stored hash and pass the schema and flow checks. It cannot serve
  reads, wishes or events. The replacement must pass full verification before
  installation, whether saved by the owner or installed through a follow.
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
  matched to its handler by identifier. It runs under the new plan if the
  handler is still exported or bound and its argument contract still accepts
  the event. Otherwise the refusal tells the client to load the new plan.
- **LIFE-15.** All instances of a pattern in a space run one version of its
  plan. An upgrade is one event and moves them together. No instance names
  a plan of its own, and none is upgraded or held back alone, so a space
  holds one layout of the pattern's relations and one set of its handlers.
- **LIFE-16.** An upgrade of a space that holds real data is first run on a
  branch or on a writable copy, following
  [the rehearsal procedure](../../development/space-clone-rehearsal.md).
  A release is rehearsed by an `apply` that names a branch
  ([FOLLOW-25](25-releases-and-following.md#installing-a-release)). A
  follow in the mode `auto` installs releases with no rehearsal, which its
  owner chose with the mode.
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
- **LIFE-87.** A _rewind_ is a host operation on a space's files that no
  server holds, such as a copy restored from a snapshot to reproduce the
  space as it was. It writes every relation back to the latest retained
  batch whose time is at most a given moment, in one forward batch, or to
  the oldest retained batch if all are later, and says so. No owner
  authorizes it and it acts for no member: its one input names the host,
  a principal no key's digest is. Unlike a recovery's (LIFE-19, LIFE-24),
  each row returns exactly as recorded, labels and integrity included,
  with no floor checked, because its purpose is the earlier state itself.
  Like a recovery it leaves the planes of grants, revocations, policies,
  plans and pending effects as they are at the head. A host serving a
  rewound copy configures no effect sinks, so no pending effect leaves.

### The transition

A deployment importing Cell data transitions all spaces together. The
owner selects which kinds of pattern to carry. The tool copies what it can
and reports what remains in the archive.

- **LIFE-26.** There is one transition for the whole deployment. The Cell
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
  the Cell runtime offline, through the Cell store's own reader and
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
  engine as for any other creation (D5). No identifier of the Cell runtime
  is kept, and an address of the Cell runtime does not resolve afterward. A
  reference between two carried entities becomes a reference to the new
  identifier. A reference to something that was not carried is left out
  and reported.
- **LIFE-76.** A principal is carried as an ML-DSA-65 principal
  ([IDENT-23](22-identity-and-delegation.md#principals)) or not at all. The
  tool reads, from the record that decides it in the runtime this engine
  replaces, the binding of each Ed25519 principal, and writes the identifier
  of the bound ML-DSA-65 key wherever a carried member entry, label, or
  user-scope value named that principal. A principal with no binding is not
  carried: what names it is left out and reported. A profile, whose key no
  one holds, is carried with a key the tool makes for it: the tool verifies
  the profile's earlier root statement, signs a control statement
  ([IDENT-11](22-identity-and-delegation.md#representing-a-principal)) to
  the person that statement named, as carried, and discards the key. The
  report holds the map from each earlier identifier to its new one, for a
  product that keeps principals outside a space. The engine reads no binding
  and no earlier statement at any time.
- **LIFE-77.** The tool makes a carried space as any client does (LIFE-28).
  For each one it makes a key, signs a genesis that names the transition
  principal as first owner, and sends `create`
  ([SPACE-5](21-spaces-and-membership.md#what-a-space-is)), so the space has
  a new identifier (LIFE-31). As owner it saves the rewritten patterns and
  calls their verbs. It then sends a `grant` for each carried member, with
  the principals of LIFE-76, and `leave`. The evidence for those grants is
  of the kind `terminal`
  ([SPACE-25](21-spaces-and-membership.md#the-space-instance)): the tool
  shows the operator the member lists it carries, and on the operator's
  confirmation at its prompt it signs one evidence for each `grant`, each
  bound to its own client event identifier and the session anchor. A space
  whose source holds no member list, or whose
  carried members hold no owner, is not carried. A home space is not
  carried, because only its person can sign its genesis: each person creates
  theirs after this engine opens. The tool writes the addresses of the
  carried spaces each person is a member of as rows of a space it makes for
  that purpose, each row readable by its person, and a product reads them
  from there. That space's pattern is part of the tool and is the one
  pattern that exists for the transition. No product pattern gets a verb for
  it. When the tool has finished, the transition principal holds a role in
  that one space and in no other, and the operator keeps its key for as long
  as that space is kept.
- **LIFE-32.** A value becomes a reference only where the carry map says
  the field is one. A value that merely has the shape of a reference is
  carried as data.
- **LIFE-33.** The tool reads every source value through one serializer,
  the repository's canonical value encoding, which accepts every value the
  Cell store can hold. The fingerprint of a source value is the
  repository's canonical value hash over that encoding. A source value that
  the destination's type cannot hold is left out and reported.
- **LIFE-34.** A carried value is the argument of an ordinary event by the
  transition principal, so it has the label and the integrity that event
  gives it and no other. The author and the time that the source recorded
  are carried only as data, where the rewritten pattern has a field for
  them, and nothing treats them as the issuer or the time of the event. A
  carry map names, for each label class of source document it accepts, the
  verb and the destination. A source document with no label is of the
  class _no label_, which a carry map names as it names any class. Such a
  document is governed by its space (D38). The source adds no
  confidentiality and no integrity to the carried value and the tool gives
  it no label, so in a destination that declares no policy a principal
  with the `reader` role or higher reads it and a principal with the
  `writer` role or higher changes it through the pattern's verbs
  ([SPACE-10](21-spaces-and-membership.md#members-and-roles)), as the
  carried member relation gives those roles (LIFE-76, LIFE-77). A policy
  the destination declares applies to it as to any event's argument. Its
  destination is in the space that the document's own space is carried
  as. A source document with a label class the carry map does not name is
  not carried.
- **LIFE-35.** What was carried is checked against the source. For each kind
  on the carry list and a stated set of viewers, the fields of each carried
  entity, read through the Cell runtime on the copy, are compared with what
  the rewritten pattern's views return here. The check never compares the
  tool's output with itself. Its differences are in the report, and the
  owner decides whether they are acceptable. The tool holds no person's key.
  It reads this engine as principals it makes for the check, each granted
  the role of one carried member for the length of the check and removed
  before the tool leaves. What a label lets only a named person read is not
  checked, and the report lists it.
- **LIFE-36.** The transition runs in this order. The Cell runtime stops
  admitting events for every space, runs each event it has admitted to an
  outcome, and syncs. The tool reads copies taken at that position and
  writes to the row engine as its only client. The tool runs the check
  of LIFE-35 and prints the report. The owner decides whether to open the
  row engine. If the owner declines, the Cell runtime resumes with its
  databases unchanged and the tool's writes are discarded.
- **LIFE-37.** After this engine opens, the deployment does not move back.
  The databases of the Cell runtime are kept, unwritten, as an archive for
  a stated period. A defect found afterward is repaired on this engine, by
  a new plan or by a recovery (LIFE-24).
- **LIFE-38.** The whole transition is first run on copies of every space,
  as many times as it takes for the owner to accept its report. A rehearsal
  writes nothing to the originals.

### Rewritten patterns

The owner selects Cell patterns for rewriting. Each rewrite must
pass the original pattern's tests or document the exceptions.

- **LIFE-39.** Each test of the original pattern has a counterpart for the
  rewritten one, or a recorded decision that the behavior is dropped. A
  _parity map_ committed with the rewritten pattern lists each original test
  and its counterpart, and a check fails when an original test has neither.
- **LIFE-40.** A counterpart is a pattern test (LIFE-78) that reaches the
  behavior both ways: by a send to the verb, and by an activation of the
  rendered control (LIFE-81). Neither starts a browser.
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
- **LIFE-52.** An address a tool accepts or prints is an address of
  [Addresses](18-addresses.md), read and written by the one reader and
  writer of [ADDR-13](18-addresses.md#one-encoding).
- **LIFE-53.** These commands exist: check a pattern against the language
  and report each rejected construct; run the census; save a pattern's
  bundle to a space; fetch the bundle of a plan a space holds; rehearse the
  transition on copies and print its report; rehearse a plan upgrade and
  report its changes; run a pattern's tests (LIFE-78 to LIFE-82). A live
  document describes each command, including the following launch commands.

  - `cf init` provisions the deployment seed, configuration and creation
    policy once, before the server starts.
  - `cf serve` starts that deployment. It refuses to start without its
    signing key and creates no home (CONN-23, SERVER-56).
  - `cf dev` starts a loopback deployment, sets up the developer's key
    and home if needed, and prints the address and key path. The checkout
    wrapper `bin/cf dev` builds stale inputs before launch (D43).
  - `cf home setup ENTRY` acts as the person on a session. It compiles
    the entry to identify the lineage, creates the home with that lineage
    in its genesis, saves the bundle and instantiates the root.

### Pattern tests

- **LIFE-78.** A _pattern test_ is a module whose name ends in `.test.ts`
  or `.test.tsx`, kept beside the pattern it tests and written in the
  pattern language. It applies the pattern with its inputs bound
  ([LANG-113](02-pattern-language.md)), names the principals that act and
  the role each holds, and gives a list of steps. The pattern compiler
  compiles it under the typing rules of every pattern, so a misspelled
  verb and an event of the wrong type are compile errors. What it
  compiles to is a _test plan_, which no space holds and no `save`
  carries. A test file imports patterns and the test functions of the
  authoring package and nothing else, and it has no input or output of
  its own, as no pattern has.
- **LIFE-79.** A step names the principal that makes it and is one of
  these:

  | Step | What it does |
  | --- | --- |
  | Send | Sends an event to a verb and states the outcome: committed, with a predicate over the result, or refused, with the class |
  | Expect | Reads an exported view or query and states a predicate over its rows |
  | Activate | Finds a control in the rendered view, sets the fields the step names, and activates it (LIFE-81) |
  | Wait | Moves the clock forward by a stated time |
  | Leave | Ends the principal's session, which removes its entries from every room (LIFE-85) |

  The event of a send, the values of an activation, and each predicate
  are pure functions in the pattern language over what the step's
  principal reads from exports at that step, so a step can send the row
  an earlier step made. Steps run in the order listed, and a test has as
  many principals as it names. A step does nothing that a session of its
  principal could not do: it reads a row only through an export and
  changes one only through a verb (LIFE-73). What a test has to observe,
  the pattern exports.
- **LIFE-80.** The command that runs pattern tests runs them in its own
  process, with no server process, no socket, no browser, and no JavaScript
  engine. It links the crates the server's binary links, and each step
  passes the code that a session's message passes: admission by role, the
  handler, the commit path, and the labels on every read. The server has no
  message, route, or configuration key that exists for a test. Each test has
  a space of its own, in a store with the layout a deployment's has, opened
  in memory, so a run writes no file. Each principal is a key the runner
  makes. The first one is the owner by the space's genesis, and each other
  has its role through `grant`. For a reviewed verb, of the space instance
  or of a pattern, the runner signs the evidence with the test principal's
  key. This is the one case in which a tool this repository ships produces
  evidence where no person acted, and the runner does it only with a key it
  made and only for a store it made. The runner owns the clock: a test
  starts at a fixed time, and the time moves only by a wait step. A pattern
  test is an author's test of a pattern and not a test of a requirement of
  this specification, so [VERIFY-23](14-verification.md) does not apply to
  it.
- **LIFE-81.** For an activation, the runner evaluates the view's
  template for the step's principal with the core, as the engine client
  does, and gets the tree of view nodes with their bindings. It finds a
  node by its role and its accessible name and sends the event that the
  node's binding yields from the values the step set. A control that the
  principal is not shown is not found, which is how a test states
  LIFE-41. The runner has no layout, no styles, no focus, and none of a
  host element's own behavior. No pattern test starts a browser. Tests in
  a browser are this repository's tests of the engine client and of the
  shell ([Client and rendering](09-client-and-rendering.md#tests)), and a
  pattern's author writes none: what a pattern test cannot find is a
  defect of the engine client or of layout.
- **LIFE-82.** The command prints, for each test, whether it passed. For a
  test that failed it prints the step as the file writes it, with its line,
  and what its principal was sent. For an expectation stated as a value it
  prints each row that differs, field by field, with what was stated beside
  what was read. For a predicate it prints the predicate's source text and
  the rows it was given. For a send it prints the outcome with its class.
  For a `fault` it prints the cause, which the runner holds because it ran
  the handler. The command has a form of output that a program reads, and
  its exit status tells a failed test from a test file that did not compile.
  A run takes a seed and prints it. The seed decides the keys of the
  principals and every random value, and two runs with one seed write the
  same batch log. An option writes each test's store to a directory and
  prints the path, and the inspector opens the files there (LIFE-50).
- **LIFE-85.** The runner holds rooms as the server host does
  ([SERVER-58](11-server-host.md#presence)) and runs the client's part of
  presence for each principal, each of which has one session. A handler that
  writes only presence and session-scope fields runs for that session and is
  published. An expectation over a view that reads `present` is evaluated as
  that principal's client evaluates the view's last stage. The runner applies
  the label check of LABEL-106 and no bound of time or rate. A test that needs
  two sessions of one person is a test in a browser.
- **LIFE-86.** A pattern test runs no guest's code, because the runner has no
  browser (LIFE-80). A step acts as the guest instead. The runner evaluates
  the guest node for the step's principal as a host does: it holds the frame's
  label, which grows with each thing the test's expectations and sends are
  given, it checks a send against the contract's event type, and it sends the
  event with the frame's label and with no evidence of a gesture (CLIENT-75,
  CLIENT-76). An expectation reads an input, a room's entries, `self`, or
  `participants` as the guest would be given them. A guest's own code is
  tested with the host for tests that the authoring package ships
  (CLIENT-106).
- **LIFE-83.** A test file is written with these functions of the
  authoring package and no others:

  | Written | States |
  | --- | --- |
  | `test(name, fn)` | One test. `fn` is given the functions that make principals, applies the pattern, and returns the list of steps |
  | `owner(name)`, `writer(name)`, `reader(name)`, `sender(name)`, `stranger(name)` | A principal and the role it holds in the test's space. A stranger holds none |
  | `p.sends(verb, event)` | A send that commits. `.returns(expected)` states its result, and `.refused(reason)` states a refusal in its place |
  | `p.sees(export, expected)` | An expectation over a view or a query, with `.given(parameters)` for a query |
  | `p.fills(control, value)`, `p.presses(control)` | An activation: the first sets a field as typing does, and the second activates a control |
  | `p.lacks(control)` | That the principal is shown no such control |
  | `wait(duration)` | A wait |
  | `p.leaves()` | A leave. A later step of the principal opens a new session |
  | `guest(name)` | A guest frame in the rendered view, by its accessible name. `p.sends(guest(name).verbs.add, event)` sends as the guest does, and `p.sees(guest(name).inputs.items, expected)` states what it is given (LIFE-86) |
  | `button(name)`, `field(name)`, `control(role, name)` | A control by its role and accessible name, in the rendered view of the instance the test applied, or of the instance given as a last argument |

  An expected row states the fields it compares, and its other fields are
  not compared. A list states every row in order, and `including(rows)`
  states rows that have to be among them. A function in place of a value
  is a predicate, for what a value cannot state. Where an event or an
  expected value depends on what the principal reads at that step, it is
  a function of `read`. A step has no name. A file exports as many tests
  as it states, and each runs alone.

  ```text
  import {
    button, field, test, wait,
  } from "@commonfabric/pattern-language/test";
  import Tasting from "./main.tsx";

  export const countedOnce = test("a vote is counted once", (t) => {
    const ada = t.owner("ada");
    const ben = t.writer("ben");
    const tasting = Tasting({ title: "Autumn flavors" });

    return [
      ada.fills(field("New flavor"), "plum"),
      ada.presses(button("Add flavor")),
      ben.lacks(button("Add flavor")),
      ben.sends(tasting.vote, ({ read }) => ({
        flavor: read(tasting.flavors)[0],
      })),
      ben.sends(tasting.vote, { flavor: "fig" }).refused("handler"),
      ada.sees(tasting.tally, [{ name: "plum", votes: 1 }]),
      wait({ hours: 25 }),
      ben.sends(tasting.close, {}).refused("policy"),
    ];
  });
  ```

  When the tally holds two votes, the run prints the `sees` step with its
  line, the row `plum`, and `votes: stated 1, read 2`.

### Administration

A pattern's source is edited by people and by agents, often by several at
once, and every edit reaches a space as a `save`. The operations around a
save (finding what a space runs, making an instance, trying an upgrade,
going back) are verbs and views of the space instance
([SPACE-16](21-spaces-and-membership.md#the-space-instance)), so each has
an outcome, a retry key, and a place in the batch log
([Invocation and outcomes](20-invocation-and-outcomes.md)).

- **LIFE-63.** A space keeps, for each lineage it holds, a _revision_: a
  count that the installing event raises by one each time it installs
  anything for the lineage. A first install, a plan upgrade, a
  recompilation (LIFE-61), and a save that replaces only the bundle and
  the source record (LIFE-56) each raise it. `saved` and `bundle` state
  the lineage's revision with the plan's hash and the bundle's identity.
- **LIFE-64.** A `save` may carry a _condition_: the revision of the
  lineage that the editor read before it made its change, or the
  statement that the space holds no plan of the lineage. The installing
  event tests the condition when it commits. Where the lineage's
  revision differs, the event is refused with class `guard`, installs
  nothing, and tells an owner the present revision. A save with no
  condition installs over whatever the space holds.
- **LIFE-65.** The condition and the claim of LIFE-54 are two checks, and
  a save may carry either, both, or neither:

  | | The claim (LIFE-54) | The condition (LIFE-64) |
  | --- | --- | --- |
  | What the client states | The hash of the plan it expects the compile to give | The revision it read from the space |
  | What it is compared with | The plan the server compiled from this bundle | What the space holds when the event commits |
  | What a mismatch means | The client's compiler and the server's differ, or the bundle changed on the way | Someone else saved after the editor read |
  | When it is tested | After the compile, before any event | At commit, in the installing event's transaction |
  | Sees a change of a comment only | No. The plan hash is equal | Yes. The revision was raised |

- **LIFE-66.** An installing `save` (without `check`) carries a client
  event identifier, `created_at_ms`, `session_slot`, `event_seq`, and an
  inline key-indexed ML-DSA-65 signature (`"cf-save-v2\0"`,
  [CLIENT-112](09-client-and-rendering.md#trusted-actions)) over
  `session_anchor`, the 32-byte `space_digest`
  ([SPACE-1](21-spaces-and-membership.md#what-a-space-is)) and branch where
  present, the client event identifier, `be64(event_seq)`,
  `be64(created_at_ms)`, the SHA-256 digest of the canonical `abi`-encoded
  bundle and compile options, any expected plan hash (LIFE-54), and any
  condition (LIFE-64). The server verifies the signature before
  queueing the compile ([SERVER-55](11-server-host.md)), and the installing
  event is the event of that identifier
  ([CALL-8](20-invocation-and-outcomes.md#the-states-of-an-event)),
  recording `(signer_id, signature)` in `batch_log` (STORE-86). A save
  sent again (including re-signed under a new `session_anchor` after a
  reconnect) returns the recorded `saved` and compiles nothing. A client
  that lost the response to a save never installs twice and never needs
  the condition to protect a retry.
- **LIFE-67.** A `save` with the flag `check` compiles, compares the
  result with what the space runs (LIFE-10), tests the condition, and
  returns the diagnostics, the list of changes, and whether an install
  would be refused and why. It admits no event, writes nothing, and carries
  no event signature. It is admitted from whoever a save is admitted from.
- **LIFE-68.** The space instance exports these views, readable by an
  owner:

  | View | Rows |
  | --- | --- |
  | `lineages` | Each lineage the space holds: its identifier, the hash of the plan it runs, its revision, whether it has a bundle, the bundle's identity, and its succession (LIFE-62) |
  | `instances` | Each visible instance: its identifier, its lineage, the row that owns it where one does, the principal that made it, its creation position, whether it is the root, and the optional delegate (LIFE-84) |
  | `branches` | Each branch: its identifier, the position it was made from, and the principal that made it |
  | `history` | Each durable position within the retention of the batch log, with the time of its batch and nothing else |

- **LIFE-84.** An instance retains the acting principal as its creator
  (IDENT-13). Creation through an `acts-for` link also records the
  delegate of IDENT-16. For a chain that only represents a principal,
  creation records the signing principal. Direct creation has no
  delegate. The creator can read the optional principal as field 7
  of `~space/instances` after a restart. Other owners cannot learn
  a profile's controlling key from this field (IDENT-12).
- **LIFE-69.** The space instance exports these verbs:

  | Verb | Arguments | Admitted from | Effect |
  | --- | --- | --- | --- |
  | `instantiate` | A lineage the space holds, the bindings of its inputs, and whether it is the root | A `writer`. An owner where it is the root | Makes an instance that no row owns, by the write of [DATA-72](05-data-model.md). The root is made once, for the lineage the genesis names |
  | `bind` | An instance, an input, and a value or a reference | The principal that made the instance, or an owner | Sets the binding and records who bound it |
  | `remove` | An instance | The principal that made it, or an owner | Removes the instance as [Removal](05-data-model.md#removal) specifies |
  | `forget` | A lineage | An owner | Removes the plans and bundles of a lineage that has no instance. Refused where one exists |
  | `branch` | A position | An owner | Makes a branch (LIFE-21) and returns its identifier |
  | `merge`, `discard` | A branch | An owner | Replays the branch (LIFE-23), or drops it |
  | `undo` | A client event identifier | The principal that sent the event, or an owner | Undoes it (LIFE-18) |
  | `recover` | A position | An owner, as a reviewed action | The recovery of LIFE-24 |

  `recover`, like the reviewed actions of
  [SPACE-18](21-spaces-and-membership.md#the-space-instance), needs
  evidence of a person's gesture, so no session that acts for another
  principal runs it.
- **LIFE-70.** A `subscribe`, an `event`, a `save`, a `describe`, and a
  `resolve` may name a branch of the space they name. The principal's
  role is its role in the space. A read on a branch is the read of
  LIFE-21, and an event sent to a branch is recorded in the branch's log
  and sends no effect; branch-targeted writes always send discrete signed
  `event`s ([CLIENT-112](09-client-and-rendering.md)), while `micro` and
  `seal` operate on the space's main line only and are `rejected` as
  `invalid` if they name a branch. A rehearsal of an upgrade (LIFE-16) is a
  `save` that names a branch.
- **LIFE-71.** Each space upgrades a lineage by its own event (LIFE-15). A
  tool that upgrades one lineage in many spaces sends one `save` to each,
  each with its condition, and reports each outcome. No operation
  upgrades two spaces together, and a refused upgrade in one space
  changes no other. A follow is per space as well: each following space
  installs a release by its own event, on its own occasion
  ([FOLLOW-21](25-releases-and-following.md#installing-a-release)). A fork
  is the copy of LIFE-57: it starts a lineage, runs beside the original
  where both are in one space, and no instance moves from one lineage to
  the other.
- **LIFE-72.** A space may hold a lineage with no instance: a pattern that
  was saved and not yet used. An owner reads its bundle with `source`,
  whether or not any subscription carries the plan. This adds the owner
  to those [LABEL-96](08-labels-and-policy.md) admits, and is a row of
  [Rulings needed](08-labels-and-policy.md#rulings-needed).
- **LIFE-73.** No message writes a field by its address. A tool changes a
  row only through a verb that a pattern or the space instance exports.
  A tool that presents writes through another interface, such as files,
  reports success only after a committed outcome and reports a refusal
  or a fault as a failure of that operation.
- **LIFE-74.** The inspector also shows the member relation and its
  changes, invitations and redemptions, names, recorded delegations and
  revocations, each lineage's revision, and branches. It reads a file
  that the operator's backup produced
  ([SERVER-46](11-server-host.md#configuration-deployment-and-backup)).
  The server serves no route that returns a space's file or its tables.
- **LIFE-75.** Of the launch commands in LIFE-53, `init`, `serve` and `dev`
  manage the host. `home setup` composes ordinary client operations with
  the person's authority. The command line also has one command for
  each message and each verb of the space instance that a person
  or an agent uses: resolve, describe, read, follow, call, find an outcome,
  create a space, list and change members, issue, withdraw, and redeem an
  invitation, issue, list, and revoke a delegation, bind and release a name,
  save with a condition and with `check`, list lineages and instances,
  instantiate, bind, remove, and forget, branch, merge, discard, undo, and
  recover. Each prints canonical addresses
  ([ADDR-13](18-addresses.md#one-encoding)), has a form of output that a
  program reads, and exits with a status that tells a committed outcome, a
  refusal by class, an undisclosed outcome, and an unsettled event apart.
  `save` and its `check` take the path of a pattern's entry file and build
  the bundle from the files that entry imports and the files its guest
  declarations name (PLAN-104), and `check` prints each diagnostic of the
  compile and what each guest is given.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A rewritten pattern lets a person act whom the original kept out | LIFE-39 to LIFE-41 | T-LIFE-9 | B-131 |
| One writable value shared by two children has no counterpart | The migration cases; D6 | T-LIFE-10 | B-132 |
| Membership, order, and item identity of a collection, and field-level labels of nested values, are lost | The migration cases; module 05 | T-LIFE-10 | B-133 |
| Scope is not carried from the type through storage and rendering | The migration cases | T-LIFE-10 | B-134 |
| A populated piece has no path through a code change | LIFE-1 to LIFE-17 | T-LIFE-1 to T-LIFE-4 | B-135, A-193, A-194 |
| Only an owner's own session can bring a space to a pattern's later version, so a space whose owner is away keeps old code | LIFE-59, LIFE-60, and [Releases and following](25-releases-and-following.md) | T-LIFE-14, T-FOLLOW-5 | F-021 |
| Readiness is counted per accepted callback and not per whole pattern | LIFE-44 | T-LIFE-9 | B-136 |
| An importer and the live handlers produce different rows from the same events | LIFE-28: there is no importer, and the tool calls the handlers | T-LIFE-7 | B-137 |
| An import leaves a sequence where the next value collides with an imported one | LIFE-28, LIFE-31, and system-minted identity (D5) | T-LIFE-7 | B-138, A-023 |
| A value shaped like a capability is imported as one | LIFE-32 | T-LIFE-6 | B-139 |
| Principals are carried under keys of the earlier kind, so the engine has to accept those keys and their bindings for as long as it runs | LIFE-76 | T-LIFE-23 | E-065 |
| A carried space is created or given its members by a path only the transition has, which then stays in the server | LIFE-77 | T-LIFE-23 | E-054 |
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
| Two editors read one source, and the second save silently replaces the first | LIFE-63, LIFE-64 | T-LIFE-16 | E-081 |
| A condition by plan hash misses a concurrent change of a comment, and the first editor's text is lost | LIFE-63, LIFE-65 | T-LIFE-16 | E-081 |
| A save sent again after a lost response installs twice, or is refused by its own condition | LIFE-66 | T-LIFE-17 | E-081 |
| A check of an upgrade writes to the space, or makes the server compute values it then stores | LIFE-67 | T-LIFE-18 | E-042 |
| An agent that may save a pattern also rewinds the space | LIFE-69, IDENT-15 | T-LIFE-19 | E-064 |
| Instances made by a tool or an agent cannot be listed or removed | LIFE-68, LIFE-69 | T-LIFE-19 | E-083 |
| A saved pattern with no instance has a bundle nobody may read | LIFE-72 | T-LIFE-20 | E-084 |
| A tool writes a value directly, outside any handler, or reports success before the write committed | LIFE-73 | T-LIFE-21 | E-031, E-093 |
| The inspector fetches a space's file from a route that checks a list and not the space's members | LIFE-74 | T-LIFE-21 | E-094 |
| A restore of one pattern's earlier version, or a view of the space at an earlier step, has no protocol and is done by a tool reading the store | LIFE-68 to LIFE-70 | T-LIFE-22 | E-082 |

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
  handler is refused with the stated outcome, and a replay of the log runs old
  events under the old plan. With three instances of the pattern in the
  space, all three run the new plan after the one upgrade event, and no
  command upgrades one of them alone (LIFE-15).
- **T-LIFE-5. The transition on copies.** For each kind on the carry list,
  copies of real spaces are carried. Every entity the report lists as
  carried exists here under a new identifier, a reference between two
  carried entities points at the new identifier, and the report lists each
  thing left behind. The check of LIFE-35 runs for three viewers with
  different access. The tool holds sessions of the transition principal and
  of the principals it makes for the check and no other key, and the
  originals are unchanged. A source document with no label is carried
  where the carry map names that class. In a destination that declares
  no policy, a carried member with the `reader` role reads it, one with
  the `writer` role changes it through the pattern's verb, and a
  principal with no role gets the refusal a missing space gets.
- **T-LIFE-6. What is not carried.** A source value with the shape of a
  reference in a data field stays data. A source document whose label class
  the carry map does not name is not carried and is reported. A source value
  the destination's type cannot hold is left out, and the rest of the
  transition completes. A 64-bit integer and the text of that integer have
  different fingerprints.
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
  complete, and each counterpart passes, by a send and by an activation of
  the rendered control, with no browser. The cases include a person who has
  not joined, two parents of one view, a window with more rows than it
  holds, each handler input, an empty value, and each text-matching rule of
  the original.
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
  bundles, and rows are unchanged. With no follow of the lineage, a
  release its publisher signed, offered by any session or by the server,
  installs nothing. A principal who is not the owner makes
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
  no, the Cell runtime serves again with its databases unchanged. Until the
  owner says yes, the tool is the row engine's only client. The core exports
  no call that writes rows other than through an event.
- **T-LIFE-16. A conditional save.** Two editors fetch a bundle at one
  revision. The first saves with its condition and commits. The second
  saves with the same condition and is refused with class `guard`, the
  space is unchanged, and an owner is told the present revision. This
  holds where the first save changed a handler and where it changed only
  a comment, in which case the plan hashes are equal. The two saves in
  one batch commit one, in either order. A save with a claim that
  matches and a condition that does not is refused by the condition. A
  save with a condition that matches and a claim that does not admits no
  event. A condition of "no plan" is refused where the lineage exists.
- **T-LIFE-17. A save sent again.** The connection is cut after the
  installing event is durable. The same `save` on a new session returns
  the recorded `saved`, the revision was raised once, and the compiler
  ran once, counted by the compile pool.
- **T-LIFE-18. A check.** A `save` with `check` returns the diagnostics
  and the changes of an upgrade, of a refused upgrade, and of a comment
  change. The space's positions, event table, rows, plans, and bundles
  are equal before and after. A check from a `writer` is refused as a
  save is.
- **T-LIFE-19. Instances and who may act.** A `writer` instantiates a
  saved lineage, binds an input, and removes the instance. A second
  `writer` is refused `bind` and `remove` on it, and an owner is not. A
  second root is refused. `forget` is refused while an instance exists
  and commits after. A session that acts for an owner with the `owner`
  role in scope saves, instantiates, and branches, and is refused
  `recover`. `recover` without evidence is refused.
- **T-LIFE-20. A lineage with no instance.** After a save and before any
  instance, `lineages` lists the lineage, an owner's `source` returns
  the bundle, and a `writer`'s `source` gets the uniform refusal.
- **T-LIFE-21. No other write.** Every message kind is sent with an
  address of a field and a value: none changes the field. The mount
  returns from a write only after the outcome, and returns an error for
  a refused event, checked by a handler that refuses on a marked input.
  Every route of the server is requested with a space's identifier by an
  owner: none returns the space's file.
- **T-LIFE-22. Branches and history.** An owner reads `history`, makes a
  branch at an earlier position, and subscribes on it: the rows are those
  of that position. An event on the branch changes the branch, sends no
  effect, and leaves the main line's positions unchanged. A `save` that
  names the branch reports the upgrade's changes and installs nothing on
  the main line. A `reader` is refused `history` and `branches`.
- **T-LIFE-23. Principals and spaces through the transition.** A copy
  holds a person with a binding, a person with none, a profile, a home
  space, and a social space with both people and the profile as members.
  After the transition the bound person opens a session with the
  ML-DSA-65 key, reads in the social space what the original let them
  read, creates a home space, and finds the social space's address in
  the rows the tool left for them and no row left for anyone else. The
  person with no binding is in no member relation and is in the report.
  The profile's person opens a session as the profile with the new
  control statement, and the tool's key for the profile is found
  nowhere. A session opened with the earlier key, alone or in the bound
  form, is refused. The report maps each earlier identifier to its new
  one. Every space the tool made has a signed genesis and a recorded
  `grant` with evidence for each carried member, and the transition
  principal holds a role only in the space of LIFE-77's last sentence. A
  run of the tool with its input closed makes no grant.
- **T-LIFE-24. Pattern tests.** A pattern with one verb a `writer` may call,
  one reviewed verb, an invitation that expires, and a control shown only to
  its owner has a test file with two principals. The run passes, and it
  starts no server process, opens no socket, and starts no browser. With the
  pattern changed so that the second principal's send is refused, the run
  fails and prints the step with its line and the class of the refusal. A
  failed expectation stated as a value prints the one field that differs,
  with the value stated and the value read. With a handler changed to fault,
  the run prints the cause. A step that sends the row an earlier expectation
  read removes that row. An activation of the owner's control by the second
  principal finds no control. With the template changed so that the
  control's binding yields another value, the expectation after the
  activation fails. A wait past the expiry makes the next send refused, and
  no real time passes. A test file with a verb's name misspelled does not
  compile, and nothing runs. Two runs with one seed write the same batch
  log. With the option that keeps the store, the inspector opens it.
- **T-LIFE-25. Who created an instance.** Create directly and through
  an agent of the same owner. After restarting, read `~space/instances`.
  Both rows name the owner and only the second names the agent.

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
- [Addresses](18-addresses.md) is the form of every address a tool
  accepts or prints (LIFE-52).
- [Invocation and outcomes](20-invocation-and-outcomes.md) gives the
  verbs of LIFE-69 and a `save` their outcomes and retries.
- [Spaces and membership](21-spaces-and-membership.md) defines the space
  instance and the `owner` role that LIFE-59 names.
- [Identity and delegation](22-identity-and-delegation.md) says what a
  session that acts for an owner may do here.
- [Releases and following](25-releases-and-following.md) admits an
  upgrade under a follow, and adds publications, follows, and the record
  of what each release adds.

## Rulings needed

Every row is also in
[the tables of module 08](08-labels-and-policy.md#rulings-needed).

| Item | Why it needs a ruling |
| --- | --- |
| Undo, recovery, and merge as fresh writes | That a restored value is a new write under the join of its old label and the location's declared label is an inference from §8.12 |
| Declared-policy changes that are local to a branch | A rehearsal tests a tightened policy without changing the main line, while revocations stay global |
| An owner reads the bundle of a lineage with no instance | LIFE-72 adds the owner to those who may read a plan's source |
| An owner reads the times of a space's positions | The `history` view of LIFE-68 shows when the space changed, which says when others acted |

## Open questions

- **The carry list and the list of rewritten patterns** are the owner's to
  choose for each deployment. They determine the scope of the import.
- **Authorship of carried data.** A carried entity is issued by the
  transition principal (LIFE-34), so the person who wrote it under the Cell
  runtime cannot later act on it as its issuer. If that is wanted for a
  kind, the person issues it again from their own session after the
  transition. Asserting another person's authorship would need a CFC
  ruling and is not designed.
- **Who writes the parity map,** and how an original test written against
  the Cell interfaces is shown to have a faithful counterpart.
- **The retention of the batch log** sets how far undo and recovery reach,
  and is a product decision.
- **State of a removed site.** LIFE-11 keeps it for the retention period.
  Whether a later plan may claim it is not decided.
- **The file-system mount's layout.** [Surfaces](24-surfaces.md#the-file-system-mount)
  gives a layout over names, exports, and rows. Whether a view's rows
  appear in one file or in separate files is a question for that surface.
- **A write for development.** LIFE-73 gives a tool no way to set a
  field that no verb writes. A developer who wants one exports a verb,
  or works on a branch. Whether a space may be put in a mode that admits
  such writes is the owner's to decide.
- **Finding a pattern.** A space publishes a lineage's releases, and
  another space follows them by naming the source and the publisher
  ([Releases and following](25-releases-and-following.md)). A place where
  a person finds publications, and learns which principal a publisher
  is, is not designed.
- **The size of the rewrite.** How much of each chosen pattern changes is
  not known until the census runs. Every rewritten pattern needs the tests
  of its original as its acceptance, and a pattern without tests needs them
  written against the original first.
