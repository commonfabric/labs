# Lifecycle and migration

Module 13 of [the runtime](README.md). It specifies what
happens to a space over time: how a schema and a plan change on a space that
holds data, undo, branches, and recovery, the one transition from the Cell
runtime, what a rewritten pattern has to pass, and how the command line, the
inspector, and the file-system mount reach the engine.
Review it with knowledge of pattern updates and operations.
[Updating patterns and updating the runtime](../../common/concepts/updating-patterns-and-the-runtime.md)
says who decides each kind of update, and why.

## Scope

Patterns are rewritten for this engine and there is no compatibility path
for Cell pattern source (D2). This module covers the data. A populated
space of this engine keeps its rows, identities, and labels through a plan
upgrade. Nothing of the Cell runtime is carried to this engine (LIFE-27).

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
  the decision, rename or remove and add, and compiles neither guess. An
  interface has no name in the source. The compiler makes one from its
  members and asks for no decision when they change.
- **LIFE-4.** A site, which is an allocation, an application of a
  sub-pattern, or a call that issues an effect, is identified by the
  identifier of its enclosing declaration and a name the lock records.
  Moving or reformatting code does not change a site's identifier, and
  neither does another spelling of an identifier in the source. The exception
  is a change to what the recorded name contains, as the name of a request
  contains the constant that holds the request (PLAN-12). The compiler then
  asks for the decision of LIFE-3, and a rename keeps the site's identifier.
- **LIFE-5.** A compiler change never renumbers an unchanged pattern. A
  repository check compiles every pattern and compares against its
  lock.

### Schema changes

| Change | What it needs | What is rewritten |
| --- | --- | --- |
| A new field that is optional or has a default, a new relation, a new index | Nothing | No row. An index is built in background turns. |
| A new wish for a list of records | Nothing | Nothing. Its field is optional in the store. |
| A renamed field or relation | The lock entry | Nothing |
| A required field becomes optional, except a `Text` that people edit together | Nothing | Nothing. Each stored value is valid for the optional field too. |
| A removed field | Nothing | Nothing. The identifier is retired, and the column is dropped by a later maintenance turn. |
| A field's type or meaning changes, which includes a new, removed or renamed field of a record inside its value; an optional field becomes required; a relation is split or merged | A migration function | The affected rows, in logged batches |
| A source asks another interface of the instances or the patterns that its rows refer to | Nothing | Nothing. Each use of such a reference checks the interface (XSPACE-37). |
| A declared label tightens | Nothing for confidentiality. For a raised integrity floor, a verifying migration or a check at each read ([LABEL-53](08-labels-and-policy.md#grants-and-revocation)). | Nothing for confidentiality, because each read adds the installed declaration to the labels that a row stores (LABEL-72). A raised floor rewrites the rows it verifies, in logged batches |
| A declared label loosens | It is refused where the source loosens it. A runtime update may loosen it (LIFE-90) | No value has to be rewritten. The new declaration applies to stored rows too, and a label that a value has from other data stays |

- **LIFE-6.** A default supplied for old rows has the declared label of its
  field, as each read adds it, and none of the integrity that a write by a
  principal carries. So a new field with a default and an integrity floor needs
  what a raised floor needs. One that is optional and has no default gives an
  old row no value, and needs nothing. The value of a nested field can already
  be in the field around it, so a floor of its own always needs what a raised
  floor needs.
- **LIFE-7.** A _migration function_ is a pure function in the function
  representation, checked by the plan verifier and subject to the same label
  derivation as any computation. It cannot produce a row with a label lower
  than its inputs' or with integrity its inputs lacked. Whoever may know that
  the new row exists may know the same of each row it came from, by the
  rules of those rows' relations too. A row that is copied for a new index,
  field, or layout keeps its labels and its evidence. A rule that the installed
  plan has in the same place is neither worked out nor checked again for it. So
  it can name the current principal, although a migration has none, and it can
  require a claim of the writer. A value that comes from a function, or from a
  default that only the new plan has, is checked against each rule. A default
  that the installed plan already gives the row is copied without evidence
  when the migration can determine the default's label without a session.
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
  A save rewrites no row, so it also refuses a change that has to, such as a
  raised integrity floor or a field's new type. Such a change needs a migration
  (LIFE-8). A tightened confidentiality label needs none and applies to stored
  rows from the save on. It also applies in an instance that keeps an earlier
  plan and was given one of the lists, because each read of such a list adds what
  the plan of its owner declares. The exception is a rule that names the current
  principal. In a declaration that is whoever reads, so such a rule closes no
  stored row, and the answer to the save and to its check says which fields and
  lists it leaves as they were.
  A new index can still change how a relation is stored. The save then copies
  each row unchanged. Where the changed relations hold more rows than one commit
  should rewrite, the save copies them into private tables in earlier commits,
  each with its replay step, and the event publishes the tables. Its size then
  does not grow with the number of rows (STORE-83). The save holds the space's
  queue until the copy is complete. An attempt that stops before the event
  changes nothing a reader sees, and the lineage's next save deletes its tables.
  An installation that is still too large for one commit is refused with the
  bound `commit-pages`, and the space keeps running the plan it had.
  Where the compile gives the plan the space already runs, as it does
  when only a comment changed (PLAN-57), the event replaces the bundle and
  the source record. Created instances that missed a version can still
  move, and their tables can change (LIFE-15).
  A new source can lack a pattern of which handlers created instances, for
  example because an author removed it. No version can replace theirs, so these
  instances keep their plan and their rows and go on running. The names of a
  plan are those in the lock of the last save or release that contained it. If
  a later source has a pattern of that name again, it gets new identifiers
  (LIFE-2) and the old instances stay on their plan.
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
  principal may write in the space. A recompilation for a runtime update
  brings no new source and is admitted by LIFE-90 instead. The core
  decides this when the event runs, as it decides any write. The compile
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
  (LIFE-10), by an event that LIFE-59 admits or by the server under
  LIFE-90. One that an owner asks for may loosen what LIFE-90 lets the
  server loosen, under the same conditions. The upgrade keeps the stored
  bundle, so the source records of the two plans name one bundle and
  differ in the compiler's version.
- **LIFE-90.** A runtime update needs no act of an owner or a publisher.
  The server compiles the stored bundle again with its stored lock where
  the core cannot run a plan that a space holds, where a later build will
  not (LIFE-92), or where the build brings a compiler fix that installed
  patterns are to have. It installs the result as an upgrade (LIFE-10)
  where the plan verifier accepts it and LIFE-12 does not refuse it. The
  input names the host, as a rewind's does (LIFE-87). It is evidence of no
  gesture and acts for no principal, and the succession (LIFE-62) records
  the host as what admitted it. The point on followed lineages names one
  exception. Where the result is refused, or the bundle does not compile,
  the space keeps the plan it runs. No person is prompted in either case.
  Owners can read the succession, with the list of changes.

  - **Same source, later compiler.** Both plans must be known to come from
    the stored bundle, because a server that this one trusts compiled it.
    The version of the compiler that made the new plan must be higher than
    the one that made the installed plan (PLAN-96, §8.15.12.1).
  - **What may loosen.** A label, a writer list, a required gesture, or an
    integrity floor may become less strict, unless LIFE-91 holds. The
    source is the one the owners accepted, and the maintainers of the
    runtime are responsible for what a new build makes of it.
  - **Stored rows.** A looser label also applies to rows already stored,
    and no value has to be rewritten for it. A label that a value has from
    the data it was computed from stays (§8.12.7). Where those labels were
    not recorded, the clauses that the new plan drops stay in force on the
    value, beside the new ones, until the whole value is written again.
    Where the new label cannot be worked out for a value, nobody reads
    that value until someone whom the new plan lets write it writes it
    again. The upgrade's report counts the values closed in this way for
    each relation.
  - **Statements about the old plan** also cover the new one (LABEL-126).
  - **A followed lineage** gets runtime updates too, and nothing changes
    in its follow. Where the release's plan is not known to come from its
    bundle, the server may install the result only as an upgrade under the
    follow, with the follow's issuer as its acting principal (FOLLOW-27),
    and only while the follow would admit that release. The succession
    then records the follow and the release whose bundle was compiled.
    Such an upgrade loosens nothing, and LABEL-126 does not apply to it.
  - **New source.** LIFE-96 says how a save of new source is judged where
    the server could install a runtime update of the plan it replaces.

- **LIFE-96.** Where a save brings new source, LIFE-12 refuses what the
  source loosens and not what only the compiler loosened. This covers
  labels, writers, required gestures, and integrity floors. The new plan is
  compared with the plan the space runs. Where a label differs between the
  two, the server also compiles the stored bundle again with its stored
  lock. A relation that is looser in the new plan, or has a looser field, is
  then compared with that result, and is accepted where neither it nor a
  field that both plans have is looser than there. One relation and its fields are always judged
  against one plan, because a compiler may move a restriction from a field
  to its relation, or replace a limit on readers by a limit on writers.

  The second comparison applies only where the server could install that
  result as a runtime update (LIFE-90). The installed plan must be
  known to come from the stored bundle, and the compiler's version must be
  higher than the one that the plan's source record names (PLAN-96). An
  older compiler, as after a rollback, would undo what the newer one
  tightened. The result must also pass the other checks of LIFE-12. In
  every other case the plan the space runs is the only basis. The refusal of
  a looser label says so where the stored bundle no longer compiles, where a
  newer compiler made the installed plan, and where that plan is not known
  to come from the stored bundle. The server takes the bundle from its own
  record and never from the client.

  Where a statement of LIFE-91 holds, the server also compiles the stored
  bundle again if no label differs. A save is refused if its plan keeps
  anything that this result loosens, in the pattern itself or in one that it
  embeds. The refusal names the change and says whether the source or an owner
  made the statement. So a source that states the stricter form itself is
  accepted. Changes are compared by their place, and an embedded pattern is
  also found where the source moved it. If the compiler and the source both
  let another handler write one field, the save is refused. In the cases
  above where the stored bundle gives no second plan, nobody can tell which
  changes the compiler made. Then only the labels of stored rows are judged,
  and the report of the save says why. A second compile that the server did
  not finish is no such case. The save then fails and can be sent again.

  This holds for the saves that owners send. A server installs the patterns it
  ships, the releases of a follow, and the plans that it compiles again
  (LIFE-99) against the plan the space runs alone.

  Which rows need work follows from the plan the space runs alone. A label
  that the compiler tightened or loosened applies to stored rows too, and no
  row is rewritten for it. A label that a row stores with its value stays. A
  handler that
  computes the field's next value from such a value is refused, because the
  result has a label that the field no longer allows. A check, a rehearsal
  on a branch, and a merge decide as the save does, and the report of a
  check or a rehearsal marks each change of a label that the compiler made.
- **LIFE-97.** A release brings its plan and its bundle separately, so its
  statement does not show that one came from the other. Where a space keeps
  the bundle of a release it installed (FOLLOW-26), the server compiles
  that bundle with its stored lock and compares the result with the
  release's plan. Where the two hashes are equal, the server writes the
  version of its compiler into the plan's source record (PLAN-96), and the
  plan is then known to come from the bundle (LIFE-90). Until then, the
  record names no version.

  The install does not wait for this. It happens afterwards, outside the
  space's turn. It also happens when a space wakes that runs a release
  installed earlier, whether the space still follows the lineage or not. A
  difference refuses nothing and is no evidence against the publisher,
  whose compiler may be older or newer. A later build of the server
  compares again. Spaces that run one release share the result of one
  compile. The server runs these compiles one at a time, under its own
  principal's bounds (SERVER-53).
- **LIFE-91.** A pattern's source, or an owner for a lineage in a space, may
  state that a runtime update never loosens anything. This covers all that a
  comparison of the two plans shows: labels, writers, required gestures,
  and integrity floors, and a writer that the new plan adds. Such an
  update is then not installed in that space until an owner admits it.
  What counts is the statement that applied when the update began. A new
  plan cannot remove it, and only an owner ends one that an owner made.
  An owner's statement stays until an owner withdraws it or forgets the
  lineage. Whoever removes an instance does not end it. A statement in the
  source of a pattern also covers the patterns that it embeds, and one in the
  source of an embedded pattern covers that pattern. A release that a follow
  installs is the publisher's update, so no statement holds it back. Where the
  core no longer runs the plan they hold, the instances stop until an owner
  decides. The statement is off by default, and no surface offers it unasked.

  All members see an owner's statement in `runtimeUpdateStatements` (LIFE-68).
  So a session that stated a bound on
  what it reads cannot make or withdraw it (IDENT-26). A session that acts for
  an owner without such a bound can. An owner's statement is not a record of
  the space's administration, because a server that does not know a kind of
  record cannot open the space. A server that does not know the statement
  opens the space and does not follow it. A plan whose source makes the
  statement does not decode there, and LIFE-98 applies to it.
- **LIFE-92.** A build that replaces a form of plan, or an operation's
  meaning, also runs the old one, and compiles the plans that use it again
  in background turns, in parked spaces too. A later build drops the old
  form when no installed plan uses it, or when the publishers of those
  that remain have had notice. A fix for a security fault may drop it at
  once, and its release says what stops.
- **LIFE-93.** A server can compile every bundle it holds with a new build
  and install nothing. The report of such a _blind run_ holds only members
  of fixed lists (kinds of change, compiler error codes, and kinds of
  language construct) and coarse counts of them over the whole deployment.
  It holds no name, literal, source text, identifier, or hash. Whoever
  runs the server turns the report on and names who receives it, and
  otherwise none is made. The deployment tells its users whether it sends
  such reports, to whom, and what they contain. A build reports once. A
  count is given as zero or as a range that covers several numbers. The
  recipients get no exact count, message, or timing in another way. The
  report is a declared release of information about sources that may be
  private, and §9.6.1 gives its rules and what it still discloses.

  LIFE-90, LIFE-91, and LIFE-93 are ruled, and LIFE-92 is proposed. LIFE-90 is
  built for the plans named in LIFE-99, including refused and outdated plans
  under a follow.
  The parts on rewriting stored rows, on statements about the old plan, and on
  a looser label or integrity floor remain open. A source or an owner can make the
  statement in LIFE-91. A save and an installation by the server follow it,
  but an owner cannot admit an update that the source holds back. LIFE-92
  and LIFE-93 are not built. LIFE-96 and LIFE-97 are.

  An upgrade that tightens a confidentiality label writes nothing into
  the rows. A later correction opens the rows that a mistaken compiler closed.
  A value keeps the declared label if it took it over while the mistake was
  installed. This includes a value that a handler derived from such a field,
  one passed to a new instance in a list, and one that an undo restored.
  [Updating patterns and updating the runtime](../../common/concepts/updating-patterns-and-the-runtime.md)
  states the reasons.
- **LIFE-98.** A space opens when it holds a plan that the core cannot run,
  because the plan verifier refuses it or its bytes no longer decode. Such a
  plan never runs. The instances of its lineage are unavailable, and so are
  those of every plan that links it, directly or through another import. All
  other instances, saves and administration work as before. The rows and
  installations of an unavailable instance stay as they are. Bytes that do
  not match the hash of their plan are damage to the store, and the space
  does not open.

  A rule's event, a rule that another space's change fires, and an effect's
  reply wait as long as the lineage keeps that plan, and run when a build of
  the core runs it. Of several changes of one other space, only the last one
  fires the rule. Where a call waited for an event of a person that an earlier
  one had made due, it reads the error of VIEW-95 when such a build runs the
  plan. A rule that runs as the person who made the change (VIEW-90) no longer
  does if that space has changed again without a person's event, for example by
  a release that it follows. History keeps the batch of a request only until the
  request expires (STORE-64), so a reply that waits longer can be lost. An
  upgrade of the lineage treats waiting work as it treats that of any instance:
  a reply to the replaced plan is refused, and its result is not delivered. A
  rule on new members does not run for those who join while its plan cannot run.

  An owner can save a new version of an unavailable instance, or of one that is
  bound to it. The comparison (LIFE-10) needs the replaced plan and its imports
  to decode and to pass the checks for a stored plan. These are all checks of
  the plan verifier except those inside a page's template, which count only for
  a plan that runs. When they fail, the save is refused as `unavailable`. A new
  check outside the templates therefore leaves stored plans out where the
  comparison does not rely on it. A check of label flows does not, because the
  comparison relies on the label flows of the replaced plan. When the plan at
  the other end of a binding does not decode or pass, the binding counts as
  broken (LIFE-12). A follow installs no release over a plan that does not
  decode or pass, and keeps no refusal of that release.

  An undo or an event on a branch is refused as `unavailable` when it would
  write a row whose declarations are those of a plan that does not decode
  (LIFE-100). While such a row exists, a recovery of the space is refused as
  well. An undo is also refused
  when the rows are in a text index (SEARCH-16) whose texts come from
  functions of a plan that the core refuses. A branch is unavailable as a
  whole when a version that was saved on it does not decode.

  The server's log names the plan by its hash and gives the refusal, once
  for each time the space is opened. A session that opens, describes or
  invokes an unavailable instance that it may see gets the reason
  `unavailable` (CALL-14). A session that may not see it gets `not-found`, as
  for an instance that does not exist. To another instance that reads its
  exports, it is as if it were removed: a view shows its fallback, and an
  event that needs such an export is refused. A page that draws it keeps the
  rest (CLIENT-41). A call to it from another space (XSPACE-67) ends as
  `unavailable` for a person who may see the instance, and as `not-found` for
  anyone else. A call that still waits when the plan that made it is refused
  ends as `unavailable`.
- **LIFE-99.** The server replaces three kinds of running plan under LIFE-90,
  once a space has opened and first uses the plan. A _refused_ plan is one
  that the core does not run, or that links such a plan (LIFE-98). An
  _outdated_ plan runs, but has a form that the compiler no longer gives and
  that a space serves only in part, or it links such a plan. The core names
  each such form. There are two. In one, a page reads the response to a
  request through an input, and so shows only the input's default. In the
  other, the type of a stored field contains `undefined` itself (LANG-96).
  Where only that type says that the field is optional, no event can empty it.
  An _unfixed_ plan runs too. Its compiler predates a fix listed for installed
  patterns. The compiler lists what each fix does. A change belongs there only
  if installed patterns show a wrong result without it, or if measurements on
  installed patterns show that it saves enough work. No plan is replaced for
  its age alone.

  The space is open meanwhile, and an outdated or unfixed plan runs until it
  is replaced. The server compiles only a plan whose source record names a
  lower version than its own compiler has (PLAN-96), because the same
  compiler gives the same plan. It runs these compiles one at a time, under
  its own principal's bounds (SERVER-53). A refused plan waits for at most
  one that still runs, besides the one that is compiled. The server installs
  the result only if the lineage still runs the old plan. Spaces that run one
  plan from one bundle share the compiler's result. A version that an owner
  saves in the meantime stays. If an owner goes back to an outdated or
  unfixed plan that the server has replaced, that stays too. If a compiler
  with every fix gives an unfixed plan again, or the space refuses the result
  for good, the server leaves the plan until the compiler lists another fix.

  An installation by the server follows LIFE-91 even when the plan belongs
  to a followed lineage. A statement by an owner can be withdrawn, so the
  server can try again. A statement in the source holds for this build.

  A followed lineage stays followed, and the next release replaces the
  server's plan as it would replace the release's own (LIFE-90). A space that
  was restored from a backup first gets the releases that it lacks
  (FOLLOW-46). A retraction does not stop a release that a space runs
  (FOLLOW-6), so the server also compiles the bundle of a retracted one. In
  this build, an unfixed plan of a followed lineage stays, and the next
  release brings the fix.

  The server keeps a release of the Proposals pattern, to which it applies
  rules of its own by plan hash (EFFECT-54).

  A person who may only read a published pattern can create a room from it
  while the publisher's space runs the plan of a release. The server
  therefore also keeps an outdated or unfixed plan of which the space offers
  a release. It does so until that release is retracted or the lineage is
  deprecated. It replaces a refused plan, which no room can run either. The
  pattern can be used for a room again once its publisher releases the
  version that the server made.

  The first two cases end with changes 7.3 and 11.6a of [this
  plan](../../plans/runtime-layers/README.md), which remove the settings and
  the rules.

  The replacement map of a deprecated lineage names the release's plan
  (FOLLOW-57). It also takes effect where the server has compiled that release
  again.

  In this build, writer lists and stored values lose nothing. A writer list
  names only handlers of its own plan, by numbers that the lock keeps, and the
  evidence that a value carries names no plan and no handler. The forms that
  LABEL-126 describes for both are not built.

  The space records for the lineage which plan and source bundle the compiler
  tried, which compiler version tried, and why the try gave no plan. If the source does not compile, or the space does not take
  the result, the same compiler version does not try again.

  A try can also end without a lasting result. The compile took too long, or
  the compiler or the server stopped. Or the rest of the space was the reason,
  because a binding to another lineage would break or the installation was too
  large for one commit. The second try may start a minute after the first one,
  the third one ten minutes after the second, and each further one a day after
  the one before. The server waits for the second and the third one where the
  compiler gave no answer. In all other cases, it tries when the space opens
  anew.

  The server's log names the plans by their hashes, and gives the reason why
  one was not replaced. The compiler's own errors can quote the source, so for
  them the log says only that the compiler gives no plan. The space keeps the
  full text, and the inspector shows it.

  The comparison with a refused plan works under the conditions that LIFE-98
  sets for an owner's save. A plan that does not decode is therefore not
  replaced.

  The points of LIFE-90 on what may loosen and on stored rows are built only in
  part. A result can change who may write and which gesture a write needs. The
  server compares its result only with the plan that the space runs, and not as
  LIFE-96 compares an owner's save. It therefore still refuses a looser label
  and a looser integrity floor. It also refuses a result that needs stored rows
  rewritten.
- **LIFE-62.** A space records, for each plan that an upgrade installed,
  the plan it replaced and whether the two have one bundle. The
  _succession_ of a lineage in a space is that chain, from the first plan
  of the lineage the space ran to the plan it runs. The upgrade's event
  writes it, the space keeps it as long as it keeps the lineage, and a
  `bundle` message and the inspector return it with a plan's source
  record. Each link also records what admitted the upgrade: an owner, the
  host for a runtime update (LIFE-90), or a follow with the release it
  installed and the upgrade record of
  [FOLLOW-29](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as).
  The `bundle` message does not carry yet what admitted an upgrade.
  The record says which plan replaced which. A signed gesture for one plan
  cannot confirm an action on its replacement (CLIENT-70).
  LABEL-126 specifies a separate rule for recompiling the same bundle
  that the runtime does not yet implement.

### Plan upgrades

Installing a new version of a plan on a space that holds data is an event in
that space's queue.

- **LIFE-10.** Both versions are static, so the installation compares them:
  relations and fields by identifier, verbs and exported views against the
  promises of
  [Designing verbs so they can change](../../history/plans/verb-evolution.md), and
  sites by the lock. A stored reference to a row still fits if it names rows
  of the same relation. A change in the fields of those rows is judged where
  their relation is compared. The comparison's result is the list of changes in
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
  The space's root follows the same rule: the values it was made with stay
  in its rows, and its relations and columns are those of the installed
  plan and its lock, whether a save or a release installed them. A value
  can be bound to an input before any row holds the input's field. The
  first stored row then includes the value, and reads before that return
  it.
- **LIFE-12.** An upgrade is refused, and changes nothing, when:
  - an identifier is used with an incompatible type and no migration
    function is given;
  - a label is loosened, on confidentiality or on integrity, other than by
    a runtime update (LIFE-90);
  - a verb or an exported view that a bound consumer relies on changes in a
    way the consumer's contract does not accept
    ([XSPACE-37](12-across-spaces-and-servers.md#contracts-at-binding)), and
    the consumer is not upgraded in the same event;
  - an instance is linked to a field, or has a list from its creator, and the
    type of that field or the scope of the field or the list changes in a way
    that the link or the instance does not accept (DATA-23). An instance
    accepts a field that is added to the rows of such a list if the field is
    optional or has a default, unless a field of the row refers to the row's
    own type;
  - the lock is missing, or the plan was compiled against another
    lock than the one the space's current plan extends;
  - a migration function fails verification;
  - the plan needs a version of the function representation the core does
    not have.
- **LIFE-13.** The cutover is one input at one position. Every batch record
  names the plan hash its events ran under, so a replay of the log runs each
  event under the plan it had.
- **LIFE-14.** A client's pending event that arrives after the cutover is
  matched to its handler by identifier, and its arguments are matched by name
  ([CALL-8](20-invocation-and-outcomes.md)). It runs under the new plan if the
  handler is still exported or bound and its argument contract still accepts
  the event. Otherwise the refusal tells the client to load the new plan.
- **LIFE-15.** All instances of the installed pattern in a space run one
  version of its plan. An upgrade is one event and moves them together. The
  space holds one layout of the installed pattern's relations and one set
  of its handlers.
  A bundle also holds the plan of each pattern whose instances the installed
  one creates (LIFE-54). A save moves those instances in the same event,
  each to the new plan of its own pattern, and changes the tables they use.
  LIFE-12 judges each of these patterns against the plan its instances run,
  and LIFE-96 applies to its labels. Where LIFE-12 refuses one, the whole save
  is refused. The diagnostic names the pattern and the change, and says what
  the author can do instead. A migration (LIFE-8) covers the installed pattern
  only. None is built that reaches a created pattern, so a save that needs one
  there is refused too. A pattern without an instance is not judged. An
  index is never a reason to refuse a save.
  An exception applies to an instance whose pattern the running plan no
  longer names. The lock says which pattern continues which: one that still
  has an identifier of the other's inputs, views, verbs or tables, and among
  several the one with the same name. An instance of a pattern that nothing
  continues keeps the last plan that named it, with its rows and its own
  page, and the pages that refer to it show it (LIFE-56). The lock retires the
  identifiers of that pattern, and a pattern that later takes its name is
  another pattern with its own tables (LIFE-2). The lists of several patterns
  can be one table, which has the name of a list in one of them. If the lock
  retires that name, the instances of the others keep their plan too, because
  their rows are in the retired table.
  A space can hold instances that an earlier version of the server or a
  followed release left on an older plan. A save moves them where LIFE-12
  allows it. Where it does not, the save leaves them on their plan and tells
  the author why. The notice says that these instances keep the label rules of
  that plan even if the save sets stricter ones. It also leaves other instances
  bound to them on an older plan.
  Where an instance runs an earlier plan, for either reason, the tables of the
  lists that both plans declare have the fields and the indexes of the
  installed version. The
  instance does not see a field that only the installed version has. A row that
  it changes keeps the value and the label of such a field. A row that it adds
  has the default without a label, as a row that the save converted (LIFE-6),
  and each read adds the readers that the plan declares for the field. An event
  that would add a row without a value for a required field is refused with
  `unsupported`. A field that the save removed has the default of the earlier
  plan in every row, unless its label depends on the reader. What the
  instance writes there is dropped. The reply to the event says that a value
  is not kept (CALL-31), and the server's log names the field. A removed
  field without such a default is
  unavailable. A view then shows the rest of the row (VIEW-79), and an event
  whose handler takes the row whole is refused. Where a table lacks an index
  that the earlier plan declares, the instance reads the rows without it. The
  result, its order and its label are the ones that the index would give. It
  never reads an index with another key. A row that the instance writes gets an
  entry in each index of the installed version.
  A save does not change the type of a field while rows need a migration for
  it. If such rows belong only to instances that stay behind, the table stays as
  it is. An event that creates an instance whose plan has a field that the table
  lacks or stores with another type is refused with `unsupported`, because the
  space could not keep the value.
  If an instance that stays behind uses a list that another pattern passed to
  it, a save that takes away or changes a field which its plan needs there is
  refused (LIFE-12).
  The answer to a save that goes through tells the author of each created
  pattern whose instances stay behind, and of the reason. If the save is sent
  again and answered from its receipt, the answer does not repeat this.
  A save on a branch judges and moves only the installed pattern. The merge
  judges and moves the created ones. Its answer has no diagnostics: it does
  not say what stayed behind, and a refusal does not name the pattern that
  was the reason. A followed release moves only the installed pattern. It
  leaves the created instances on their plan and their tables as they are. The
  next save moves them.
- **LIFE-16.** An upgrade of a space that holds real data is first run on a
  branch or on a writable copy, following
  [the rehearsal procedure](../../development/space-clone-rehearsal.md).
  A release is rehearsed by an `apply` that names a branch
  ([FOLLOW-25](25-releases-and-following.md#installing-a-release)). A
  follow in the mode `auto` installs releases with no rehearsal, which its
  owner chose with the mode. A runtime update is not rehearsed in each
  space. A blind run stands in for that (LIFE-93).
- **LIFE-17.** There is no downgrade. An earlier state is reached by
  recovery. Earlier source is reached by saving its modules again with a
  lock that extends the present one (LIFE-56). The save is an upgrade like
  any other: it takes the next revision, it keeps every row, and LIFE-12
  checks it. That the space ran a plan with the same hash before is no
  reason to refuse it.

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
- **LIFE-19.** A value restored from the space's own log keeps its recorded
  evidence, including its author, and joins the old and current declared
  limits (CFC §8.12.10). The request names the person who asked for the
  operation. It adds no author to the data. An undo checks the selected
  fields against today's floors and ceilings. If a check fails, the undo
  leaves that row in place and reports the skipped locations.
- **LIFE-100.** An undo, a recovery, a merge and a branch apply to a row the
  declarations of the plan that its instance runs, and those of a removed
  instance's last plan. A row without an instance has those of the lineage's
  installed plan. So the versions of one pattern that a space keeps for
  different instances do not affect each other or another pattern. On a
  branch, an instance that another one created runs the plan that it had at the
  branch's base, also after a save on the main line has moved it.
  Where the instance's own plan does not decode, the installed plan's
  declarations apply. A column that only another version has keeps the
  declarations of that version. An undo or a recovery that would write a value
  into a column which the installed plan has retired is refused. A retired
  column that has a label and no value to restore is left out. An undo
  reports such a column as skipped if the event gave it a value. A restored row
  has an entry in each index of its table's present layout and in no other
  one. The entry has the labels of the columns by which the table orders that
  index, whatever the version that wrote the row declares. On a branch, any other
  instance runs the version with which the branch was made or that was saved on
  it. A read there also adds the labels that the instance's plan on the main line
  declares, so a stricter label closes the rows of a branch made before the save.
  If the main line's plan does not decode, the instance is unavailable on the
  branch. A relation that the main line's plan no longer has keeps the rules
  of the last version that had it, because its rows stay stored. The same
  holds for a field, because a branch can restore a value of it from the log,
  and for a list that an instance of an earlier version was given. The versions
  include saves and releases that a follow installed, in installation order.
  Where the server cannot read a version that may have these rules, or cannot
  resolve one of them, it withholds only that field or relation.
- **LIFE-20.** An undo reverts no effect that left and returns no consumed
  claim.
- **LIFE-21.** A _branch_ is a copy-on-write overlay over a position, with
  its own log. A read on a branch sees the base at that position and the
  overlay. The overlay has a row as the last event of the branch that wrote it
  left it. That stays so if a version saved on the branch changes the
  declarations of the row's relation, or if the main line writes the row later.
  Its effects are recorded and do not send. A page on a branch
  receives only the fields its version of the plan declares, even when a row
  at the base position has other fields. When an event calls other instances
  in the space, each runs its version on the branch. The caller and its
  receivers write to the overlay together.
  The space stores a new label class before a branch records a row that
  names it. Class numbers belong to the space and survive a merge or discard.
  If a branch cannot take what an event wrote, the branch records the event as
  refused, and the space goes on. A merge runs it again, as it does every event
  of the branch (LIFE-23).
- **LIFE-22.** A branch consults the live grants and revocations. A change
  to declared policy made on a branch stays on the branch until a merge.
- **LIFE-23.** A merge replays the branch's events on the main line through
  the ordinary commit path, in order. Each may be refused, and the merge
  reports each outcome by the original event's ingress. A call within the
  space runs the receiver on the main line. If it refuses, none of that
  event's writes commit. A call to another space is recorded in the replayed
  event's commit and runs separately (XSPACE-67). Earlier accepted events
  stand. Row states are never merged.
  Each event reads the page's rows, the members of the space and the creator
  of the instance on the main line. A file upload must still be valid when
  the event runs again. A read grant held by the session that merges the
  branch does not extend to events by another person. A merge has no evidence
  of a reviewed press, so it refuses a verb that needs one, whether a field or
  the deployment asks for it.
- **LIFE-24.** A recovery is an input authorized by the space's owner. It
  writes rows back to their values at an earlier position, leaves out rows
  whose expiry has passed, and leaves the plane of grants and revocations
  untouched. The store commits the whole recovery together with the
  requesting principal and the requested position. The original transaction
  established the writer and evidence (CFC §8.12.10). The current policy
  still applies when the data is read.
  Recovery, undo and rewind (LIFE-87) are refused if a row no longer
  fits the fields that a later version gave its table.
- **LIFE-25.** Undo and recovery reach as far back as the batch log is
  retained.
- **LIFE-87.** A _rewind_ is a host operation on a space's files that no
  server holds, such as a copy restored from a snapshot to reproduce the
  space as it was. It writes every relation back to the latest retained
  batch whose time is at most a given moment, in one forward batch, or to
  the oldest retained batch if all are later, and says so. No owner
  authorizes it and it acts for no member: its one input names the host,
  a principal no key's digest is. Each row returns exactly as recorded,
  with no tightening of its declared label, because the purpose of the
  rewind is the earlier state itself.
  Each row must still fit its table (LIFE-24).
  Like a recovery it leaves the planes of grants, revocations, policies,
  plans and pending effects as they are at the head. A host serving a
  rewound copy configures no effect sinks, so no pending effect leaves.

### The transition

The deployment moves from the Cell runtime to this engine once, and nothing
of the Cell runtime is carried.

- **LIFE-26.** This engine starts as a new deployment. Nothing in it reads,
  routes to, or links to a deployment of the Cell runtime. There is no mark
  that says which engine a space is on, no routing by engine, and no gateway
  that translates a read between the engines.
- **LIFE-27.** Nothing of the Cell runtime is carried: no data, no
  principals, and no identifiers. There is no transition tool. Every person
  starts with a new identity
  ([IDENT-23](22-identity-and-delegation.md#principals)) and creates their
  own home space. Nothing in the pattern language, the plan format, the
  core, the kernel, the store, or the protocol exists for the transition,
  and a requirement that only the transition could justify is not part of
  this design.
- **LIFE-31.** No address, session, invitation, or delegation of the Cell
  runtime resolves in this engine or is accepted by it. No principal of the
  Cell runtime holds a role in any space here, because no member is carried.
  An Ed25519 key of the Cell runtime names no principal (IDENT-23).
- **LIFE-37.** The deployment does not move back. A defect found after this
  engine opens is repaired on this engine, by a new plan or by a recovery
  (LIFE-24).
- **LIFE-88.** Data that a person moves by hand is outside this
  specification. It is written as any client writes (LIFE-49).

### Rewritten patterns

The owner selects Cell patterns for rewriting. Each rewrite must
pass the original pattern's tests or document the exceptions.

- **LIFE-39.** Each behavior the original pattern's tests check has a test in
  the rewritten one, or a recorded decision that the behavior is dropped.
- **LIFE-40.** These are pattern tests (LIFE-78) that reach the behavior
  both ways: by a send to the verb, and by an activation of the rendered
  control (LIFE-81). Neither starts a browser. The client's browser tests
  cover what these tests cannot reach, such as a reload or the frames that a
  visitor receives.
- **LIFE-41.** Parity covers who may act. A person the original keeps from
  an action is kept from it in the handler and is shown no control for it.
- **LIFE-42.** A view of the rewritten pattern returns the same rows as the
  original for the same viewer and parameters. Tests use more than one
  parent, such as two rooms, and more rows than a window holds.
- **LIFE-43.** Every input of an original handler is kept, or its removal is
  a recorded decision. Empty values and text-matching rules are kept as the
  original has them.
- **LIFE-44.** Readiness of a rewrite is reported per whole pattern: a
  pattern counts when every construct it reaches is accepted by the compiler
  and LIFE-39 holds for it ([Compiler and plan](03-compiler-and-plan.md)).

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
  bundle to a space; fetch the bundle of a plan a space holds; rehearse a
  plan upgrade and report its changes; run a pattern's tests (LIFE-78 to
  LIFE-82). A live document describes each command, including the
  following launch commands.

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
  | Wait | Moves the clock forward by a stated time, and settles the requests to sinks that are waiting |
  | Mock | Queues the reply to one later request to a sink |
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
- **LIFE-89.** The runner runs the rules of `once` and `agent` ([LANG-136,
  LANG-137](02-pattern-language.md)) with the server host's code for the
  evaluation of a trigger query, the key and the marker of an event, the count
  against an allowance, the place of an event in its chain, and the label of a
  result or a refusal. When it runs the rules, and how it keeps the events that
  wait, are its own. The rules run at the commit of the step that causes them,
  or at a read that causes them (EFFECT-61), until none has an event that it
  may send. The next step observes the effects of those events. Each rule runs
  as the principal that VIEW-90 gives it: the creator of the instance, or the
  principal of the step, or, where a response at a wait causes it, the first
  person who may write of those whose chains wait for it, and the principal of
  the request where only a view reads the response. It runs under the allowance
  and the hop limit of [VIEW-69 and
  VIEW-70](07-queries-views-and-rules.md#rules). An event over the allowance is
  held until a wait reaches the time at which it may be sent, and is then sent
  as the same principal. The recipient of each sink is the service of the
  deployment, so a principal may send what they may read (LABEL-8). A test does
  not show what a sink whose recipient is everyone refuses. A request of `agent` is
  pending until a wait, which gives it the next reply queued for the harness's
  sink, and it stays pending where none is queued. Requests that one step
  causes are given replies in the order of their rows. The runner reads nothing
  for an agent, so a result has the label of its request and not that of what a
  run would have read (EFFECT-62). A refused event reads as an error of its
  call, as in a deployment, and the report of a later failure in the same test
  names it. The step fails where a trigger query reaches a limit, where the
  handler of a rule's event faults, or where rules send more than a stated
  number of events within the step.
- **LIFE-83.** A test file is written with these functions of the
  authoring package and no others:

  | Written | States |
  | --- | --- |
  | `test(name, fn)` | One test. `fn` is given the functions that make principals, applies the pattern, and returns the list of steps |
  | `owner(name)`, `writer(name)`, `reader(name)`, `sender(name)`, `stranger(name)` | A principal and the role it holds in the test's space. A stranger holds none |
  | `p.sends(verb, event)` | A send that commits. `.returns(expected)` states its result, and `.refused(reason)` states a refusal in its place |
  | `p.sees(export, expected)` | An expectation over a view or a query, with `.given(parameters)` for a query |
  | `p.fills(control, value)`, `p.presses(control)` | An activation: the first sets a field as typing does, and the second activates a control. `p.presses(control, { at: [x, y] })` presses at a place in the control, each coordinate from 0 to 1 |
  | `p.lacks(control)` | That the principal is shown no such control. The test draws the view of one instance without the patterns that the view applies. If one of these can show a control with this role and a fixed name, the expectation fails and names the pattern. It passes if such a pattern computes the name, or if the view selects the pattern from a value |
  | `wait(duration)` | A wait |
  | `mock(sink, reply)` | The reply to one later request to the named sink: `{ ok }` holds the response as the sink's connector delivers it, and `{ error }` holds the reason of a failure. Replies to one sink are given in the order the test states them. The sink of `agent` is `harness`, and its response is the result as JSON |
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
  condition installs over whatever the space holds. A version that the
  server compiled from the same bundle (LIFE-90) does not count as a
  difference, because the editor has read its source. A save on a branch
  has to name the present revision also then.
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
  | `lineages` | Each lineage the space holds: its identifier, the hash of the plan it runs, its revision, whether it has a bundle, the bundle's identity, an owner’s statement about runtime updates (LIFE-91), and its succession (LIFE-62), in which each link says whether the server compiled the new plan (LIFE-99) |
  | `instances` | Each visible instance: its identifier, its lineage, the row that owns it where one does, the principal that made it, its creation position, whether it is the root, and the optional delegate (LIFE-84) |
  | `branches` | Each branch: its identifier, the position it was made from, and the principal that made it |
  | `history` | Each durable position within the retention of the batch log, with the time of its batch and nothing else |

  The view `runtimeUpdateStatements` shows every reader the lineage identifier
  and `neverRelax` set to true for each active owner statement (LIFE-91).
  On a branch, both this view and `lineages` show the current statements of
  the space. A withdrawal removes the row.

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
  | `recover` | A position | An owner | The recovery of LIFE-24 |

  A recovery changes no member. An owner can run it without a gesture,
  including through a delegation that admits the verb and role.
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
  was saved and not yet used, or one whose instances were removed. An
  owner reads its bundle with `source`, whether or not any subscription
  carries the plan. This follows
  [LABEL-96](08-labels-and-policy.md). Rows that
  the space holds for a lineage with no instance do not keep the space or
  its other instances from opening, also after the lineage is forgotten.
  A statement about a removed entity can be such a row
  ([DATA-54](05-data-model.md#removal)).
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
| Data imported from the Cell runtime differs from what the live handlers write, collides with a minted sequence, or brings a capability or a label the engine did not give | LIFE-27: nothing is imported | T-LIFE-12 | B-137, B-138, B-139, B-140, B-142, B-143, A-023, C-141, A-197, A-266 |
| Principals of the Cell runtime are kept, so the engine accepts their keys and bindings, or a path that creates spaces and members stays in the server | LIFE-27, LIFE-31 | T-LIFE-12, T-IDENT-13 | E-065, E-054 |
| A bridge emits an address the old reference parser refuses | LIFE-26: there is no bridge. LIFE-52 | T-LIFE-11 | B-141 |
| A view of the rewritten pattern is not scoped to its parent | LIFE-42 | T-LIFE-9 | B-144, B-145 |
| A window keeps the wrong end of its order | LIFE-42 | T-LIFE-9 | B-146 |
| A handler input is dropped in the rewrite, or an empty value is treated differently | LIFE-43 | T-LIFE-9 | B-147, B-148 |
| A text-matching rule changes in the rewrite | LIFE-43 | T-LIFE-9 | B-149 |
| A design carries rules that exist only to keep old data, and a partial move leaves links that cross engines | LIFE-26, LIFE-27 | T-LIFE-12 | D-006, D-020 |
| A rehearsal of a policy change on a branch changes the main line | LIFE-22 | T-LIFE-8 | A-047 |
| A raised integrity floor trusts old rows without checking them | The schema-change table, LIFE-24 | T-LIFE-2, T-LIFE-8 | A-054 |
| A migration stalls live events | LIFE-8 | T-LIFE-3 | A-063, A-194 |
| An undo attributes a value to the person who asked for the undo | LIFE-19 | T-LIFE-8 | A-190 |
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

- **T-LIFE-1. Baselines.** Renaming every identifier that no name in the lock
  contains, and reordering every declaration of a pattern, leaves its lock
  unchanged. A new name for the constant that holds a request fails until the
  author decides, and as a rename it keeps the request's identifiers. Removing a
  lock entry fails the repository check. A removed field's identifier is
  not given to a new field. A compiler change that would renumber an
  unchanged pattern fails the check.
- **T-LIFE-2. Schema changes.** For each row of the schema-change table: an
  upgrade on a space with data that makes that change is accepted or
  refused as the table says, and the count of rows rewritten is as the table
  says. An upgrade whose source loosens a label on confidentiality, and one
  whose source loosens it on integrity, are each refused.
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
  command upgrades one of them alone (LIFE-15). Saving the first version's
  source again, with a lock that extends the second version's, is accepted
  as the third revision and keeps every row (LIFE-17).
  An owner adds a list and a field to the pattern of a space's root, then
  removes them, and the server restarts after each save. Every read and event
  of the root is answered, and its earlier rows are kept. The same holds where
  a release added the list, and where the server stopped between the save's
  commit and its first read (LIFE-11). Another space's wish for a value of the
  root is answered before anything writes the new field. A branch made before
  that write shows the field's default (LIFE-21). A revision adds a
  confidentiality policy to an export of a home whose page nobody opens
  afterwards. A person whom the policy admits reads the export in the home and
  through a wish, also after a restart, and for everyone else the wish finds
  nothing. If an owner binds another value to an input of a home that nobody
  has open, an open page that reads the input through a wish shows the new
  value. A save adds an optional input for an instance to a root, and an owner
  binds an instance to it before the root's page opens. Reads, the page, and
  the next revision's page all have that instance. If each person has the
  input, everyone without a row of their own has the instance too, also a
  person who comes later and one whose page was open.
  A home is set up with a title bound to an input and a collection of
  instances in one state. The owner reads the title in every case. The page
  opens while the collection is empty, and is refused to the owner once the
  collection holds an instance that the owner may not know of (LABEL-85). An
  instance that only the owner may read is shown with the title, also after a
  later save and a restart. A session that may read public data alone gets
  neither of the two (IDENT-17).
- **T-LIFE-5. A new deployment.** A deployment that `cf init` makes holds
  only what `cf init` provisions: no space, no member, and no row of the
  Cell runtime (LIFE-26, LIFE-27).
- **T-LIFE-6. What the Cell runtime gave is refused.** An address, a session
  proof, an invitation, and a delegation of the Cell runtime are each
  refused, and so is an Ed25519 key. An ML-DSA-65 principal that no one has
  granted a role holds none in any space (LIFE-31).
- **T-LIFE-7. No path for importing rows.** The core exports no call that
  writes rows other than through an event (LIFE-27).
- **T-LIFE-8. Undo, branch, recovery.** An undo of a field someone else
  changed since leaves it. A restored value keeps its author, and a
  value that had none gets none. A policy tightened on a branch does not
  affect the main line, and a grant revoked on the main line is revoked on
  the branch. A merge replays and reports a refused event. A recovery leaves
  revocations in place, leaves out expired rows and keeps a raised floor in
  force. An undo and a branch work for the instances that a page creates,
  also when an update of the page gave the later ones another version, and
  for values whose declared label names the current person. An undo keeps
  the recorded readers of a value whose declaration names people through an
  input. A branch reports an unsupported creation, call or new pattern
  reference as `unsupported`.
- **T-LIFE-9. Parity.** For each workload pattern, a pattern test covers
  each behavior kept from the original, by a send and by an activation of
  the rendered control, with no browser. The cases include a person who has
  not joined, two parents of one view, a window with more rows than it
  holds, each handler input, an empty value, and each text-matching rule of
  the original.
- **T-LIFE-10. Migration cases.** Each case in the migration table passes.
  After each save that adds or removes a field or an index, an instance that
  still runs the earlier plan shows its rows, follows their changes in an open
  view, and its handlers find, change and add some (LIFE-15).
  After a save and after a release that lack the pattern of a handler's
  instance, the pages that refer to that instance show it, its handlers and
  rules run, and both still hold after a restart (LIFE-56).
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
  bundle, and whose core runs the plan it held, opens the space: the space
  runs that plan, and no event was admitted. The owner's upgrade then
  compiles the stored bundle again
  and installs the result. State follows identifiers (LIFE-11), both
  source records name one bundle, and the succession reads the first plan,
  then the second, marked as having one bundle. A second recompilation
  and an upgrade from changed source extend the chain, the second marked
  as having two bundles. After a restart, and after a replay of the log,
  the chain is the same.
- **T-LIFE-26. A runtime update.** A server whose core does not implement
  the profile of a space's plan opens the space with no owner connected.
  It compiles the stored bundle again, installs the result, and serves the
  space, for a lineage with a follow and for one without. The follow and
  the lock are unchanged, the recorded input names the host, and an owner
  reads the list of changes in the succession. A compiler that tightens a
  label installs, and the tighter label holds for stored rows. A compiler that
  loosens one installs, and a member reads a stored row that the old label
  kept closed. A row whose value was computed from its author's private
  data stays closed. An endorsement of the old plan holds for the new one
  until it is revoked, and one that names another bundle does not. A
  writer list of another pattern that names a handler of the old plan
  admits the same handler of the new one. A value that a handler of the
  old plan wrote meets the new plan's own requirement for that handler. A
  withdrawal of the old plan holds for the new one, unless the publisher
  released that one itself. The update does not install where the pattern
  or an instance states LIFE-91, where the compiler's version is not
  higher than the one that made the installed plan, or where the installed
  plan is not known to come from the bundle. In the last case a followed
  lineage installs the result under its follow, and nothing in it loosens.
  A plan that breaks a bound consumer is not installed, and the space
  keeps serving the old one while the core runs it. A save of new source
  that loosens a label is refused under that same compiler.
- **T-LIFE-27. A blind run.** A run over bundles whose names, literals,
  and identifiers are marked installs nothing, and no mark and no hash of
  a bundle or a plan is in its report. Two bundles that differ only in
  names and literals give the same report. With the setting off no report
  is made. One report covers all spaces of the deployment, and a second
  run of the same build makes none.
- **T-LIFE-28. The source of a release.** A space follows a lineage, keeps
  its source, and installs a release. A server whose compiler gives another
  plan for the release's bundle installs the release all the same, and the
  plan's source record names no version. After a restart with a compiler
  that gives the release's plan, the record names that compiler, also where
  the space has stopped following the lineage in the meantime. A later
  release with the same plan and another bundle names none until that
  bundle is compiled. A release whose bundle the space does not keep is not
  compared.
- **T-LIFE-29. A plan the core cannot run.** A server whose verifier
  refuses one plan of a space opens the space. An instance of another lineage
  answers reads and events, and one of the refused plan, or of a plan that
  links it, answers `unavailable` to a session that may see it and
  `not-found` to one that may not. The same holds where the refused plan is
  the root's. The owner saves a new version of a page that shows the refused
  instance, and then of the refused lineage, whose instances run with the rows
  they had. An effect's reply and a rule that another space fires wait while
  the plan is refused, and run once it is accepted. After a restart with a
  verifier that accepts the plan, every instance runs with the rows it had.
  Where the bytes of a plan do not decode, an undo and a branch of the other
  instances work. An undo that needs the plan's functions for a text index is
  refused. So is an undo that writes rows of a lineage without an installed
  plan, while the space keeps a plan of it that does not decode. A call from
  another space ends as LIFE-98 says, whether it waited or was made later.
- **T-LIFE-30. A save after the compiler changed.** A space runs a plan
  that another build of the compiler made from the stored bundle. Where
  that build gave a stricter label, a save that leaves the label's source
  alone is admitted, and its check, its rehearsal, and its merge agree. A
  field of a row written before the save is then readable under the looser
  declaration, and a field whose stored value carries a label of its own is
  not. A save whose source loosens a label is refused, whether or not the
  compiler also changed it. Where that build gave a looser label, a save
  tightens it, and a field of a row written before the save is closed to
  whoever the new label leaves out, on a page, in a search, on a branch from
  before or after the save, and to an instance in another space. Where a
  newer compiler gave a stricter label, a save by an older one keeps it. A
  stored lock that numbers its requests (PLAN-12) changes none of this. A
  release that an owner has taken over is judged in the same way once a
  server got its plan from its bundle, and against the installed plan alone
  before.
- **T-LIFE-31. An installed plan is compiled again.** A space runs plans of
  an older compiler. A server whose verifier refuses one of them opens the
  space and compiles that plan's bundle. The instances then run with the rows
  they had, without an act of an owner. The bundle and the lock are the same,
  the source record names the server's compiler, and the version names the
  host. The same holds for a plan that links the refused one, and for the
  plan of a followed release in two spaces, which share one compile. The next
  release then installs in one of them. That space is restored from a backup
  from before the server's plan, and runs the server's plan and the release
  again in that order. Where the source does not compile, or the space cannot
  take the result, the plan stays unavailable, and the next server with that
  compiler does not compile it. After three compiles that ended without an
  answer, the server waits for a day. A version that an owner saves during
  the compile stays, and a save on the revision before the server's version
  is accepted. A page that reads a response through an input opens before and
  after its plan is replaced, and an owner who goes back to the old plan
  keeps it. The server keeps the plans it recognizes as supplied releases of
  the Proposals pattern and an outdated or unfixed plan of which the space
  offers a release. A plan from before a fix for installed patterns is
  compiled once when a page uses it, and runs until then. If the result is
  the same plan, or one that the space refuses, the plan goes on running,
  and a later compiler without another fix does not compile it. The plan of
  a followed release stays. A plan of an older compiler that is of none of
  the three kinds is not compiled, and the space records nothing for it.
- **T-LIFE-32. An update that may not loosen.** An owner states that no
  runtime update loosens a pattern of the space. A save whose
  label only a newer compiler made looser is then refused, also after a
  restart and after a writer has removed the instance that the writer made. It
  is admitted before the statement and after an owner withdraws it. The same
  holds for the label of a view, for a label of an embedded pattern, also if
  the source moves it into another pattern, for a rehearsal, and for a merge. A
  source that states the stricter label itself is admitted throughout. A
  statement in the source has the same effect, and the next source cannot drop
  it together with the label. A member who is no owner can neither make nor
  withdraw the statement. A session that acts for an owner can make it, and one
  that also stated a bound on reads cannot withdraw it.
  A server that compiles the stored source again keeps the installed plan
  when the new one would add a writer against the statement. It can try
  again after the owner withdraws the statement.
- **T-LIFE-12. No reader of the Cell runtime.** A search of the engine's
  sources finds no reader of the Cell runtime's store and no client of a
  Cell runtime deployment (LIFE-26, LIFE-27).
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
  role in scope saves, instantiates, branches and recovers without
  gesture evidence.
- **T-LIFE-20. A lineage with no instance.** After a save and before any
  instance, `lineages` lists the lineage, an owner's `source` returns
  the bundle, and a `writer`'s `source` gets the uniform refusal. After
  an instance with rows is removed, and after its lineage is forgotten,
  another instance in the space is read and written as before, also
  after a restart.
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
- **T-LIFE-23. Data moved by hand.** Rows a client writes through the
  protocol, from data a person copied by hand, are the rows the same verbs
  write for any client: they carry that client's labels and integrity, and
  the client as issuer (LIFE-88).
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
- [Server host](11-server-host.md) runs migration turns.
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
| Declared-policy changes that are local to a branch | A rehearsal tests a tightened policy without changing the main line, while revocations stay global |
| An owner reads the times of a space's positions | The `history` view of LIFE-68 shows when the space changed, which says when others acted |

## Open questions

- **The list of rewritten patterns** is the owner's to choose for each
  deployment.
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
