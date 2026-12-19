# Changing Contextual Flow Control: the correspondence procedure

Contextual Flow Control (CFC) is specified outside this repository, and the
runtime here implements that specification. This document is what an agent or
a person follows when a change touches CFC: how to find the governing text, how
to classify the change, when the specification moves first, and what to do
while a ruling is pending. The plan that stages the machinery behind it is
[`../plans/cfc-spec-correspondence-process.md`](../plans/cfc-spec-correspondence-process.md);
the assessment that motivated it is
[`../history/specs/cfc-spec-correspondence-assessment-2026-10-05.md`](../history/specs/cfc-spec-correspondence-assessment-2026-10-05.md).

## Where the specification lives

The specification is the `cfc/` directory of the `commonfabric/specs`
repository. It is three artifacts kept equivalent, and the implementation in
this repository is the fourth thing held consistent with them:

- the prose chapters `cfc/NN-*.md`, whose critical parts are stated as
  TypeScript pseudocode;
- the Lean 4 development under `cfc/formal/`, which mechanizes that pseudocode
  and proves properties of it, with `cfc/formal/FORMALIZATION.md` holding the
  table from each pseudocode function to its Lean definition;
- the paper under `cfc/paper/`, whose claims name both.

A change to the design is a change to all three, in one specs change: the
prose, the pseudocode, and the proof land together, and the implementation
follows. A change to one that leaves the others behind is a defect in the
specification, in the same way a live document here that no longer matches the
code is a defect.

The specs repository is private; this one is public. A comment or document
here may cite the specification by section, and nothing the public build runs
may read it. The developer points the agent at their checkout, through
`CF_SPECS_DIR` or by naming it; the location is theirs to give, and nothing
here assumes one. An agent that cannot reach the repository at all follows
"Without access to the specification" below. Cite a section by number
(`§8.10.3`) and chapter file, and quote the sentence the point rests on. Never
cite a line number: it names a different sentence the moment a paragraph is
inserted above it.

## The standard this repository holds to

For every function the specification states as pseudocode and the Lean
development mechanizes, the runtime holds one function of the same name and the
same shape, pure, and that function is the only place the runtime decides what
the pseudocode decides. Everything the runtime needs beyond the pseudocode is
either an adapter around such a function or a change to the specification
first.

The vocabulary:

- **Critical function.** A function the specification states as pseudocode
  that this runtime executes. The set is the manifest's rows; where the
  "Pseudocode Coverage Matrix" in `cfc/formal/FORMALIZATION.md` has a row for
  one, that row names its Lean source.
- **Kernel.** The runtime's copies of the critical functions, grouped by spec
  chapter, each opening with a header naming its chapter file, section,
  pseudocode name, and the hash of the block it was derived from. A kernel
  function takes no transaction, reads no dial, calls no hook, and records no
  diagnostic. The kernel is being carved out of the boundary adapter one
  function at a time; the plan names the order.
- **Adapter.** Everything else under `runtime/runner/src/cfc/`. An adapter
  gathers a kernel function's inputs from the transaction, calls it, and
  interprets the result for this runtime: retry against terminal verdict,
  diagnostics, dial posture, persistence. `prepare.ts` is the boundary
  adapter.
- **Pin.** The specs commit the snapshot at
  `runtime/runner/src/cfc/kernel/spec-snapshot.json` records in its
  `specsCommit` field, which is the commit every kernel header's hash and
  every `§` citation is checked against. `deno task cfc-spec-snapshot`
  regenerates the snapshot from a specs checkout (`CF_SPECS_DIR`, or
  `~/src/specs/cfc`) at a revision (`--rev`, default `HEAD`), reading the
  chapters through git so a working tree on another branch cannot leak in.
  The snapshot holds the commit, every section number of the numbered
  chapters, and for every function a pseudocode block of chapters 03 through
  08-*, 10, 17 and 18 defines its chapter file, section, name and the SHA-256
  of the block; it holds no spec text.
- **Ruling.** A specs pull request that settles a question the specification
  did not answer, in the form `cfc/13-11-decisions.md` uses: the question, why
  it is open, the options, the proposed text, who ruled, who reviewed.

## The procedure

1. **Read the specification before the code.** A change under
   `runtime/runner/src/cfc/` or `runtime/runner/src/cfc.ts`, to the CFC
   tests under `runtime/runner/test/`, to the memory package's CFC sources
   (`runtime/memory/v2/cfc-*.ts`, which hold decisions the store shares with
   the runtime, and `runtime/memory/v2/envelope-admission.ts`) or their tests
   (`runtime/memory/test/v2-cfc-*.test.ts` and
   `runtime/memory/test/v2-envelope-admission.test.ts`), to the render
   boundaries in
   `runtime/html/src/worker/reconciler.ts`,
   `runtime/html/src/worker/display-fit.ts` and
   `runtime/html/src/worker/display-fit-atoms.ts`, to the worker's decision on a
   host's reads in `runtime/runtime-client/src/backends/host-read-gate.ts`, to
   the harness's CFC enforcement in `runtime/cf-harness/src/` (`cfc-*.ts`, `contracts/cfc-*.ts`,
   `sandbox/runsc-cfc-result.ts`), to the harness console's display ceiling in
   `runtime/cf-harness/console/display-ceiling.ts`, or to a
   `docs/specs/cfc-*.md` document
   starts by reading the governing section at the pin, and the kernel function
   for any critical function the change touches, or, until that function has
   been carved out, the adapter code that decides it today, which the kernel
   manifest names. A `§` citation in the code you are about to change is the
   pointer; follow it. Then read every
   section the governing rule itself cites, not only the one named: a rule
   about an address or an identifier also answers to §2.4, whose rule that a
   derived identifier joins the labels of all its inputs can contradict a
   local edit. The harness audit's clause derivation is recorded in
   `docs/specs/agent-harness/04-cfc-spec-correspondence.md`; the harness's
   enforcement sources named above follow this procedure.

2. **Classify the change.** Exactly one of the three below. A fourth
   activity, filing or migrating a ruling, has no labs diff to classify and
   carries its own required statement instead; "Filing a gap" has it.

   - **Host arrangement.** The specification is silent by design, because
     chapter 18 leaves it to the implementation profile: where the boundary
     pass runs in the transaction, the stored bytes, diagnostics and denial
     reporting, dial plumbing, performance. No spec action, and no kernel
     change.
   - **Conforming implementation.** The specification already says what the
     change does. The pull request names the section. A kernel change carries
     the pseudocode hash it was derived from.
   - **Semantic gap.** The specification does not answer, answers
     differently, or the runtime needs a kernel function to take an input the
     pseudocode does not. This is the only class that touches the design, and
     it goes through step 3 before code.

   Three tests settle doubtful cases, and a reviewer applies them to the
   author's classification afresh. A change that adds an argument to a kernel
   function is a semantic gap. A change that adds a case the pseudocode lacks
   is a semantic gap. A labs document that states a rule with MUST force is
   spec text, and the change that writes it is a semantic gap.

3. **For a semantic gap, open the specs pull request first.** It carries the
   prose delta, the pseudocode delta, and the Lean delta together: the model
   and the theorems that make the new rule a proved property land in the same
   change, so the three artifacts never disagree at a commit. The Lean delta
   is what the specs repository's `cfc/formal/docs/CONTRIBUTING.md` lists under
   its required documentation updates: the model and proof modules,
   `FORMALIZATION.md`, `THEOREM-MAP.md`, `COVERAGE.md`, `MODULE-INDEX.md`
   when the module map changes, `PROOF-ROADMAP.md` when the frontier does, and
   the chapter's own formal-correspondence note, which is where a reader of
   the prose meets the proof. A residual the ruling leaves open is a theorem
   under an explicit hypothesis; a cryptographic assumption is prose beside an
   abstracted definition, never a theorem; a variant the ruling rejects is a
   `decide`-checked counterexample in the examples module. Deferring a
   proof is the exception, taken when the model the rule needs does not exist
   yet; the body says why, and the deferral is an entry in
   `cfc/notes/FUTURE-SPEC-WORK.md` in that file's shape (a
   `## <Topic> Follow-Ups` heading with `### Formal proof tasks`,
   `### Paper tasks` and `### Runtime tasks` beneath it, the first sentence
   dating the entry and naming the ruling pull request). The request also
   edits `cfc/paper/README-paper-notes.md` when a paper claim is affected. Write it
   as a ruling when the question has more than one defensible answer. The labs
   pull request links it in its description.

4. **Land code behind the ruling, or behind a marker.** The labs change lands
   when the specs pull request has merged, and re-derives the kernel from the
   new pin in the same change. Where waiting would block unrelated work, code
   may land first with the deciding site marked:

   ```text
   // SPEC-PENDING https://github.com/commonfabric/specs/pull/NN
   ```

   The tree holds at most forty such markers at once. Marked code may run at
   the `enforce-strict` default only when it is fail-closed, meaning it refuses
   more than the ruled behavior would and persists nothing new, since the
   ruling can then only loosen it. Anything that admits more, or changes what
   is stored, waits behind a dial that defaults to the current behavior until
   ruled. The change that re-derives the kernel at the merged pin removes the
   marker.

5. **Keep the pin current.** When specs `main` changes a critical function's
   pseudocode, the next CFC pull request here re-derives every kernel function
   whose recorded hash no longer matches, or argues the divergence in review
   and records it with its reason. Nothing lands against a stale pin while a
   mismatch is open.

6. **Write the document where it governs.** A rule with MUST force, a label
   transition, a read exclusion, an atom's meaning, or a claim's semantics is
   spec text and goes to `commonfabric/specs`. A labs document under
   `docs/specs/` describes how this runtime arranges what the specification
   requires, and cites the section it arranges. The test for an existing
   document: it cites the section it arranges and contains no rule the
   specification does not already state; anything else in it moves.

## Filing a gap

New gaps are filed as specs pull requests, not as entries in
[`../specs/cfc-spec-changes.md`](../specs/cfc-spec-changes.md). That list is
closed to new entries; its open rows are being migrated to specs pull requests,
and it is archived once every row points at one.

### The ruling form in a pull request

`cfc/13-11-decisions.md` in the specs repository is the form written as a
chapter: for each block, the question, why it is open, lettered options, the
proposed spec text, the cases it determines, and a decision record. In a pull
request the diff is the proposed text, and the body carries the rest, in this
order, for each question the request settles:

1. the question, in one sentence;
2. why the current text leaves it open, with the sections quoted;
3. the options, lettered, each stated so that an implementer could build it;
4. which option the diff applies, and why;
5. the conformance statement: whether this runtime conforms to the current
   text (and if not, in which direction it errs, over-taint or under-taint),
   whether it conforms to the applied option, and whether a labs code change
   follows;
6. the cases the ruling determines, where a worked case exists;
7. a decision record, a table of ruling, ruled by, date and notes, left for
   the CFC owner, who rules by merging.

Specs pull requests 36 and 39 show the loop closing, from a labs review to a
ruling to a runner change, and are not examples of the form.

### Migrating an entry from the change list

- Re-read the section at specs `main` first, and say in the body whether the
  entry is already answered there. The entries are frozen prose written
  against an older text.
- One pull request per group the plan names. Entries in a group can depend on
  one another, and the body says which depends on which.
- Commit subjects follow the house style visible in `git log` (`cfc: …`);
  your harness's attribution trailers apply. Before pushing a change that
  touches `cfc/formal/` or a chapter, run `lake build`,
  `scripts/check-architecture.py` and
  `scripts/check-input-requirement-pseudocode.py` in `cfc/formal/`; they take
  under a minute on a warm build, and the specs repository's `cfc-formal`
  workflow runs the same three on every such pull request.
- When the pull request is open, the labs row's status becomes `proposed`,
  naming the request and the option applied; when it merges, `adopted` or
  `applied` as the change list's legend defines them.

The labs pull request that implements a ruling says in its description which
specs pull request it implements and which class the change is. A reviewer who
cannot find that sentence asks for it before reading the diff.

## Reviewing a CFC change

The `cf-review` skill carries the reviewer's side: classify the change
independently of the author, check the kernel header for every critical
function touched, and treat a semantic gap with no linked specs pull request,
a kernel function given an input the pseudocode lacks, or a MUST-force rule in
a labs document as a blocking finding. A reviewer of a specs ruling pull
request checks that the body says whether the entry was already answered at
specs `main`, states the runtime's conformance under the current and the
applied text, carries its proof, and, where it defers one, says why and names
the `FUTURE-SPEC-WORK.md` entry. Pull requests that change this procedure or the
machinery behind it need human review; the CFC owner rules.

## Without access to the specification

The specs repository is private, so a contributor here may be unable to read
it. The procedure still applies; what changes is who completes which step.

- **Say so.** The pull request description states that the change was made
  without access to the specification, so a reviewer with access knows to
  verify the classification rather than trust it.
- **Use what is public.** The kernel manifest and spec snapshot under
  `runtime/runner/src/cfc/kernel/` give the section numbers, the pseudocode
  function names and their hashes; `docs/specs/cfc-conformance-statement.md`
  says how this runtime answers §18.6.4; the `§` citations in the code and
  the sentences they quote say what each decision rests on; the labs CFC
  documents cite the sections they arrange. That is enough to classify most
  changes and to carry out any host arrangement.
- **A conforming implementation** can be completed when the cited sentence in
  the code or a labs document states the rule the change implements. Where it
  does not, treat the change as a semantic gap.
- **A semantic gap cannot be completed without the text.** Write the proposal
  into the labs pull request description in the ruling form (the question, the
  options, the recommendation, the conformance statement) and mark the request
  as needing a specs-side counterpart. A developer with access files the specs
  pull request from that text and links it; the labs change then lands by the
  usual rule, behind the ruling or behind a `SPEC-PENDING` marker.
- **Kernel functions are off limits**: their text is the pseudocode, and a
  change to one without reading the spec is a change to the spec by guesswork.

## What checks what

`deno task check-cfc-correspondence` runs in CI as a repository gate and fails
on five things, each read against the committed snapshot:

- A manifest row in `runtime/runner/src/cfc/kernel/manifest.ts` naming a
  function the snapshot does not define in the section the row says, or a
  section `CRITICAL_SECTIONS` does not list; a function the snapshot defines
  in a critical section that is neither a row nor a recorded companion; a row
  marked `exact` or `adapted` whose kernel file does not export the function
  under a `@spec` header for the row's section; a row marked `missing` whose
  function the kernel does export; or a kernel export whose header names a
  block that is neither a row nor a companion.
- A function exported from a file under `runtime/runner/src/cfc/kernel/`
  with no `@spec` header, with a header whose hash is not the snapshot's for
  that function, or in a file whose value imports reach past the kernel.
  Type-only imports are erased before anything runs and are not held to that;
  a constant a kernel function needs is declared inside the kernel, since the
  packages that hold such constants also export behavior. The manifest and the
  header module are the ledger: they carry no header and are held to the
  import rule.
- A row marked `missing` whose `decidedToday` names a symbol the file it
  names does not declare at top level, or a file that does not exist. The
  file is written relative to `runtime/runner/src/`, so a decision that
  lives in another package, as the release authority in
  `runtime/memory/v2/cfc-release-authority.ts` does, is named by a `../..`
  path, and a function that moves takes its row with it.
- A `§` citation in `runtime/runner/src/cfc.ts`, under
  `runtime/runner/src/cfc/`, or in the memory package's CFC sources
  (`CITATION_SOURCE` in the task) naming a section number the snapshot does
  not list. A citation written on purpose to something else, such as a section
  of a labs document, is recorded in `EXEMPTIONS` in
  `tasks/check-cfc-correspondence.ts` with the file, the citation and the
  reason, and an entry whose file stopped writing its citation fails too.
  The check resolves numbers, not meaning: a citation that lands on another
  existing section after a renumbering passes, and the second number of a
  range written without its own `§` is not read.
- More than forty `SPEC-PENDING` markers across the files the CFC rule
  governs, which `GOVERNED_SOURCE` in the task lists: the runner's CFC
  sources and their tests, the memory package's CFC sources and their tests,
  the render boundaries `reconciler.ts`,
  `display-fit.ts` and `display-fit-atoms.ts` in `runtime/html`, the host read
  gate `host-read-gate.ts` in `runtime/runtime-client`, the harness's `cfc-*.ts`,
  `contracts/cfc-*.ts` and `sandbox/runsc-cfc-result.ts`, and the harness
  console's `display-ceiling.ts`; or one on a line
  naming no `https://github.com/commonfabric/specs/pull/<n>`. A marker
  outside those files is not counted, and the rule does not reach there.

The marker count is not a complete inventory of semantic gaps. The persistence
change for enrolled stores and authenticated piece setup, pending
[specs#78](https://github.com/commonfabric/specs/pull/78), changes what is
stored at the strict default without a default-off dial or a separate marker; the
marker budget, three at the time (forty since 2026-10-30), was taken. This is a nonconforming semantic gap and does
not satisfy step 4 above. @danfuzz has authorized proceeding ahead of unresolved
specs dependencies; that authorization does not supply a ruling or amend this
procedure. Its record is the "Runtime-owned-store derived admission" entry in
[`cfc-enforcement-matrix.md`](../specs/cfc-enforcement-matrix.md) §4 and the
[conformance statement](../specs/cfc-conformance-statement.md) §5.

The own-space residency addition is a nonconforming semantic gap that still
needs a ruling. Its proposal,
[specs#71](https://github.com/commonfabric/specs/pull/71), is open and
unruled. It admits more at the strict default, with no default-off dial and
no separate `SPEC-PENDING` marker; the existing residency marker names specs#68.
This does not satisfy step 4 above. @danfuzz has authorized regular labs pull
requests ahead of unresolved specs dependencies during this development phase;
that authorization does not establish specification conformance or amend this
procedure. The conformance statement records the gap until a ruling and a
reconciled pin address it.

The display's committed-subject membership candidate is a nonconforming
semantic gap pending
[specs#110](https://github.com/commonfabric/specs/pull/110), stacked on
[specs#49](https://github.com/commonfabric/specs/pull/49). A module-policy
subject held in commitment form nominates each space the render read from
whose digest it is, which #49's §4.9.3 refuses. It admits more at the strict
default: its `cfcCommittedSubjectCandidates` dial defaults to on, and off
restores #49's text. Its deciding site carries a `SPEC-PENDING` marker naming
#110. This does not satisfy step 4 above. Berni directed building the simpler
rule ahead of the ruling and revising it after; that direction does not
supply a ruling. The conformance statement records the gap until #110 merges
and a reconciled pin addresses it.

Pattern reclassification is a semantic gap pending
[specs#111](https://github.com/commonfabric/specs/pull/111) (SC-58), which
cites the creator record of
[specs#87](https://github.com/commonfabric/specs/pull/87). With its dial on,
a value written under an `ifc.reclassify` declaration is stored with each
clause that is its piece's recorded creator's alone to release, and names
them only as a `User`, widened to that clause or the declared policy. That
holds only when one declaration covers every path the transaction writes on
the document and every writer there is the module the piece's
`patternIdentity` names; otherwise the join is stored as derived. §3.1.8 and
§8.12.7 do not permit the widening today. It sits behind the
`cfcPatternReclassification` dial, which defaults to on and has effect only
with `pieceCreatorRecord`, also on by default, so the default runtime departs
from the pinned text here until #111 rules. Its deciding
site in `runtime/runner/src/cfc/prepare.ts` carries a `SPEC-PENDING` marker
naming #111. The same site honors a reclassification only where the creator
alone may write the piece's space and the written document's space, as
their access lists say, only where the store serving each reports, when
the session opens, that it enforces those lists (`accessListsEnforced`), and only in a
run acting for no one or for the creator, conditions #111 does not state. They
refuse more than #111 and persist nothing, so they sit under the same marker.

The store's admission of the creator record is a semantic gap pending a
ruling, [specs#112](https://github.com/commonfabric/specs/pull/112), stacked on
[specs#87](https://github.com/commonfabric/specs/pull/87). The memory store
admits a session's `creator` record only when it names a principal the session
authenticated as, and refuses a session's change or removal of a stored one;
every session is judged alike, and only the commits the server makes itself
are not: `derived` ones, which carry a serving runtime's writes, `system`
ones, and delegated ones. That refuses more than #87
and stores nothing new, so it runs at the strict default, and its site in
`runtime/memory/v2/cfc-creator-record.ts` carries a `SPEC-PENDING` marker
naming #112, with #87 as the ruling it stacks on. Behind the `pieceCreatorRecord` dial, on by default, a runtime on a
client then records no creator where #87 records another principal, which
leaves that piece's update-added owner fields to their first writer.

Behind the same dial, a piece created before the creator record gains none:
the runtime admits a record only in the transaction that brings the piece into
being, where #87 as filed also records one at a legacy piece's first source
transition, from evidence a co-writer of the space can arrange. That records
less than #87 and persists nothing new, so it sits under #87's marker at
`pieceCreatorRecordReasons` in `runtime/runner/src/cfc/prepare.ts`; the
narrowing is offered to #87 as a revision of its "Pieces from before the
record" paragraph. Creation, there, is the transaction that writes the
piece's pattern pointer where none was stored, so a pointer cleared and
installed again counts as creation. Only a writer of the piece's result
document can clear it, and under `cfcPatternReclassification` the record it
writes releases only that writer's own data.

Both dials default on ahead of #87, #111 and #112, so reclassification admits
more at the default posture, which does not satisfy step 4 above. Berni
directed doing the least complex thing that works, and since a piece records
its creator only when it is created, a piece made while the record is off
releases nothing unless its pattern pointer is cleared and installed again. That direction does not supply a ruling: the deciding sites keep
their `SPEC-PENDING` markers, and the conformance statement records the gap
until the rulings merge and a reconciled pin addresses them.

An owner release (§8.12.7 route 2c) whose path holds a `*` segment is a
nonconforming semantic gap pending
[specs#86](https://github.com/commonfabric/specs/pull/86). The pinned route
releases at exactly one path; such a release reaches every stored position the
segment matches at its depth. It lowers clauses at strict, with no default-off
dial and no `SPEC-PENDING` marker, since the three marker slots are occupied.
This does not satisfy step 4 above. @danfuzz's authorization of regular labs
pull requests ahead of unresolved specs dependencies covers landing it; that
authorization does not establish specification conformance or amend this
procedure. The conformance statement's §8 records the gap until a ruling and
a reconciled pin address it.

The result-wiring stamp (§8.9.1.3) implements
[specs#88](https://github.com/commonfabric/specs/pull/88) ahead of its ruling.
Where the wiring is build-decided, a setup's membership stamp on its result
document is narrowed to what the transaction read before the setup began,
its trigger reads among it; a setup that carries the
stored result's name over is not build-decided, so its membership keeps the
full join. On a result document holding nothing but references, the stamp is
re-minted at every setup, whether or not the setup writes the value; on one
holding data as well, only a setup that writes the root re-mints it, and the
root's value entry is re-derived at an asking setup's restatement (below).
It narrows what is stored at strict, with no default-off dial, so it does not
satisfy step 4 above; its two deciding sites carry the `SPEC-PENDING` marker.
The snapshot is pinned at that pull request's head, the one place the pin
names an unmerged commit, so that the kernel manifest can carry the section's
two functions; the next regeneration after the ruling repins it to specs
`main`. @danfuzz directed landing it this way. The conformance statement's §9
records the gap.

A result document's value entry at a restatement (§8.9.1.3) implements
[specs#98](https://github.com/commonfabric/specs/pull/98), stacked on
[specs#88](https://github.com/commonfabric/specs/pull/88), ahead of its
ruling, as a nonconforming semantic gap. An asking setup that finds a result
holding data beside its references unchanged re-derives the root's value entry
from its transaction's flow join, as its write of the root would, and drops
the derived value entries below the root as that write would. A result holding
data and no reference at any depth is left as stored: whether specs#98 means to
cover it is a question there
([comment](https://github.com/commonfabric/specs/pull/98#issuecomment-6899569496)).
A setup that is not asking restates no unchanged result at all. One the runtime
starts on its own, to repair a piece, to adopt a newer release of the source a
piece follows, on open or while it runs, or to carry on with a pattern an
earlier transaction chose (`runtimeStarted` in `runner.ts`), is asking where it
is handed a transaction, and re-mints an unchanged wiring's membership, which is
what specs#98's `restateResultWiring` requires of every restating setup, but
does not restate an unchanged data root's value entry. So both leave that value
entry as stored. Whether such an adopted release is an asking setup is a
question on specs#98
([comment](https://github.com/commonfabric/specs/pull/98#issuecomment-6897565858));
until it is answered, the runtime treats it as not asking. So a hidden view
heals at an update a caller asks for, whether or not the update touches the
view, except where the update leaves the view's sub-pattern on the pattern it
had: that setup's read of the name it would carry over takes the stamp again,
and healing it needs a ruling that such a read of an absent name decides nothing
written. It does not heal at an adopted release that leaves the view unchanged;
any update that rewrites the view replaces its value entry as a write does. The
restatement mints no existence entry, and leaves the existence entry as it is.
It changes what is stored at strict, with no default-off dial, and it is not
fail-closed: asked, it lowers a stale value stamp, and it can raise one from a
restating setup's decision reads. So it does not satisfy step 4 above, and is
recorded here as an exception. Its four deciding sites, in `cfc/prepare.ts`,
carry the `SPEC-PENDING` marker. The snapshot stays pinned at specs#88's head
(`239fc839`), whose `restateResultWiring` lacks the value re-derivation specs#98
adds, so the kernel manifest's row for that function records today's decision
until the next regeneration after the ruling. @danfuzz authorized landing this
ahead of the ruling, without a flag, on 2026-11-14. The conformance statement's
§9 records the gap.

The Shelf's audience fit at a display (§8.10.6) runs ahead of a ruling. Inside
a `cf-shelf`, or an element carrying `shelfMark`, the render worker shows a
value only when each payload read behind it is covered by a stored clause that
admits no reader but the viewer, fitted before the exchange rules. One kind of
read is admitted without such a clause: view-shaped content in a document no
label touches, which is how a pattern's own markup is stored, and which also
covers an unlabeled value a pattern copies into a view node and a view node
written into an unlabeled document. The pinned text has no display region that
declares an audience. Against that text the rule only adds refusals: the
ceiling fit runs afterwards unchanged, a display with no Shelf decides as
before, and nothing is persisted, so it runs at the strict default under one
`SPEC-PENDING` marker, at `audienceRefusal()` in
`runtime/html/src/worker/display-fit.ts`. Against the rule's own stricter
reading, under which an unlabeled value fails wherever it is stored, the
markup admission is not fail-closed and has no dial, so in that respect the
rule does not satisfy step 4 above, and is recorded here as an exception. The
marker also stands for the reads `payloadReads()` in `cfc/prepare.ts` leaves
out of the fit and for the markup admission. The conformance statement's §13
records the gap.

The owner release by intent (§8.12.7 route 2d) implements
[specs#90](https://github.com/commonfabric/specs/pull/90) ahead of its ruling.
A space's owner, on a request they sign and the store verifies, removes named
clauses stored at one path of a document in their space, other principals'
clauses included. It lowers what is stored at strict, with no default-off dial,
so it does not satisfy step 4 above; its deciding sites, in the memory
engine's admission and in the runtime's transaction, carry the `SPEC-PENDING`
marker. The snapshot stays pinned at specs#88's head, which does not define
the route's pseudocode, so the kernel manifest carries no row for it until the
next regeneration after the ruling. @danfuzz directed landing it this way. The
conformance statement's §8 records the gap.

The release that appends a write-policy alternative (§8.15.13 carve-out (c))
implements [specs#96](https://github.com/commonfabric/specs/pull/96), stacked on
[specs#52](https://github.com/commonfabric/specs/pull/52), ahead of its ruling.
A stored `writePolicyAnyOf` is matched by content rather than by position, and a
release may append an alternative whose writer's module it installs, where one
stored alternative has the same keys and contract, a writer claim that differs
from the appended one's only in the symbol it binds, and that module or one the
space attests it succeeds. A later schema may omit a stored alternative, which
the merge keeps as stored, in every write. It admits more than the pin at
strict, with no default-off dial, so it does not satisfy step 4 above. Its four
deciding sites, the merge's matching and its append, and the keep rule's
matching and its admission, carry the `SPEC-PENDING` marker, and their citations
of sections the snapshot does not hold are exempted in
`tasks/check-cfc-correspondence.ts`. @danfuzz ruled that it lands at the strict
default with no default-off dial, recorded here as a nonconforming semantic gap,
pending [specs#96](https://github.com/commonfabric/specs/pull/96). His reason,
in his words: "CFC is not a gate for chat". He ruled on 2026-11-15 that keeping
an omitted alternative lands the same way, following specs#96 as amended
(§8.15.6.1, "Write-Policy Alternatives"). The conformance statement's §10
records the gap.

The restatement of a setup replay's carried-over argument slots (§8.15.4)
implements [specs#67](https://github.com/commonfabric/specs/pull/67) ahead of
its ruling. A setup of a piece over its stored argument records each slot it
carries over, preparation defers a protected field's writer requirements at or
under one where the transaction changes nothing there, and the persist loop
waives the deferred refusal where the envelope it would store declares the same
policy throughout the document and the same labels at, above and below each
deferred field, leaving out, in a release, the positions beneath held links,
and the claims at new fields. In a release, the comparison that stores the
derived envelope also counts as unchanged a position whose write policy the
release extended: the stored alternatives begin the derived list, element for
element and in order, each further alternative is one the release may append
under [specs#96](https://github.com/commonfabric/specs/pull/96) (§8.15.13
carve-out (c)), and every other claim at the position is the same. A position
whose logical path the comparison cannot tell, or that is at, above or beneath
a deferred field, is compared exactly. specs#67 as amended says the same, in
§8.15.4's replayed-setup restatement. Its set of paths whose writer refusal is
discharged is decided against the stored envelope's requirements; the
runtime's is decided against every schema the write answers to, the stored
envelope among them, so it holds those paths and can hold more, and compares
more positions exactly. The waiver admits more than the pin at strict, with no
default-off dial, so it does not satisfy step 4 above; the deferral it
discharges carries the `SPEC-PENDING` marker for specs#67. @danfuzz ruled on
2026-11-17 that the part counting a release's append as no change lands the
same way, ahead of that ruling, as he ruled for specs#96 and specs#103. The
conformance statement's §10 records the gap.

Under the same marker, the members of a list held in an argument slot a
setup re-stages are held only where the setup changes them, though the setup
writes the argument through `Cell.set()`, whose attempt above them holds them
otherwise (§8.10.2.1). A release that appends a writer to the policy of such
members is therefore adopted, where one that appends a writer to the policy
of a re-staged concrete slot is not. This admits nothing the runtime did not
admit before the change that holds attempts above list members to every member:
before it, no attempt above list members held an unchanged member, so these
releases were adopted, and they still are. It is a narrower exemption from that
new rule, not a new admission. Against the pin it admits more, with no dial:
the dial step 4 asks for would default to this same behavior, the runtime's
current one. It has no `SPEC-PENDING` marker of its own, since the budget of
forty is taken; its comment in `ifcEntryAppliesToAttemptedWrite` names
specs#67. Berni directed landing it with that change; whether the members and
the slot are to be decided alike is open with specs#67. The conformance
statement's §15 records it.

The resolution that certifies a new JavaScript action node's static read set
(`#collectStaticReadTargetsWithCompleteness` in `runner.ts`) implements
[specs#100](https://github.com/commonfabric/specs/pull/100) ahead of its
ruling. A setup that instantiates such a node resolves each declared input
through the node's argument to the cell the action will read, and the result
goes into the scheduler's certificate of the action's reads, which decides
only whether and when the action runs, and into nothing the setup writes; the
action's own run reads the same links as ordinary labeled reads. The reads
carry `STATIC_READ_TARGET_READ`
(`runtime/runner/src/cfc/static-read-target-read.ts`): `machineryRead`, as
the runtime's wiring reads do, and `schedulerDependencyRead`, which
dependency seeding (`#populateDeclaredSchedulerReads`) carries alone. The
scheduler marker decides what they consume: the flow join and the runtime
read ceiling skip them, while conflict detection and the egress and sink
consumed set keep them. §8.10.1 excludes such reads only in a transaction used
for nothing but dependency discovery, and §18.6.2's conditional classes are
wiring and write-destination reads, so the pull request proposes a third
class, dependency-discovery reads, which covers both sites and is narrower
than §8.10.1's exclusion. It changes what is stored at strict, with no
default-off dial, and it is not fail-closed: a result document whose setup
instantiates such a node no longer takes the label stored at the slots its
inputs resolve through. So it does not satisfy step 4 above. The action's own
run still consumes that label, and without the change a view that reads its
labeled cell is hidden by any update that rewrites it. @danfuzz authorized
landing this ahead of the ruling, without a flag, on 2026-11-14, at
@jkomoros's request. The `SPEC-PENDING` marker sits beside the constant, in a
file `check-cfc-correspondence` governs. The conformance statement's §2
records the gap.

Staging a source update's delegations after its transition commits, and
recording them in the piece's `pieceSourceDelegations` meta member, implements
[specs#101](https://github.com/commonfabric/specs/pull/101) ahead of its
ruling, and its markers name it. The transition reads
the piece's data, so delegation lists it staged on compile-cache records took
that data's flow label, and every later setup of the module consumed it and
could be refused. The transition now writes the lists only into the member,
through the runtime's meta seam, naming the pattern they are for: every
delegation edge of the piece's history with the history positions it was
recorded at, and the closed delegations of that pattern's modules over them
along non-increasing positions. A grant whose staging failed stays missing from
the records where nothing of the piece's carries it there, and three readers of
the records are refused it. A runtime from before the member that makes any
transition of the piece after the failed staging is refused the grant, and is
granted nothing more. Another piece's source update from the ungranted module
after the failed staging is refused it, and carries the loss into that piece's
records, so it too is only refused. Another piece's module writing through a
link after the failed staging is refused it, and is granted nothing more. A
cache transaction of its own then stages them on the records, after the
commit. A runtime that starts or swaps the piece registers the closed entries
whose module is in the successor's verified closure, reads nothing else, and
writes nothing. It admits more at strict, with no default-off dial, so it does
not satisfy step 4 above. Its two deciding sites carry the `SPEC-PENDING`
marker. @danfuzz authorized landing this design ahead of the ruling, without a
flag, on 2026-11-14. The conformance statement's §11 records the gap, what it
gives up, and what it leaves to a separate repair.

A source update that first re-derives the piece's earlier source updates under
its runtime's succession rules (`replaySuccession()` in `succession-replay.ts`)
amends that design ahead of the same ruling, and the marker at its deciding
site, `PatternManager`'s `#replayedSuccession`, names specs#101 too. It admits
more at strict, with no default-off dial: a successor inherits the authority of
a module an earlier update recorded no edge to, and for history older than the
piece's record the evidence is the space's source documents, which another
piece's source update can write. It also changes what the member stores, adding
`successionRules` and `successionMoves`. So it does not satisfy step 4 above.
Only a source update runs it: a transition that prepares none, such as the
default-root heal in `pieces-controller.ts`, neither re-derives the piece's
history nor records evidence of its own for a later re-derivation, so the
succession such a transition crosses stays unrepaired. @seefeldb authorized
landing it ahead of the ruling, without a flag and with its evidence from before
the piece's record, on 2026-12-09. The conformance statement's §11 records it
and its residuals.

The repair of compile-cache records that carry a flow stamp
(`repairCompileCacheStamps()` in `compilation-cache/cell-cache.ts`) implements
[specs#103](https://github.com/commonfabric/specs/pull/103) ahead of its
ruling. The load ahead of a setup erases a stamped compiled record and
rewrites a stamped source record to the value the compile-cache writer stores
for its identity, removing every `derived` and `structure` entry, existence
entries included, under an implementation identity reserved for the repair. It
lowers stored labels at strict, with no default-off dial, so it is not
fail-closed and does not satisfy step 4 above. Its two deciding sites, the
computation of what to write and the transaction method that writes it, carry
the `SPEC-PENDING` marker. @danfuzz authorized landing it ahead of the ruling,
without a flag, on 2026-11-14 and 2026-11-15. The conformance statement's §11
records it.

A module-policy manifest consultation that adds no commit precondition
implements [specs#109](https://github.com/commonfabric/specs/pull/109) ahead of
its ruling. The pinned §4.4.1 makes a consultation a commit dependency, and the
pin it replaced made a read of another space's manifest a write to that space,
which a serving derivation holds no grant for. It admits commits the pinned text
refuses, at strict, with no default-off dial, so it does not satisfy step 4
above. Its two deciding sites, `Runtime.#readCfcPolicyManifest` and the
sink-request gate's origin lookup in `cfc/prepare.ts`, carry the
`SPEC-PENDING` marker. The same change makes the write gate, the sink gate and
the flow join fail closed on a manifest that does not resolve, which refuses
more and needs no marker. @danfuzz's authorization of regular labs pull
requests ahead of unresolved specs dependencies covers landing it; that
authorization does not establish specification conformance or amend this
procedure. The conformance statement's §2 records the gap.

The labels and release rules of agent browsing in separate sessions
(`runtime/cf-harness/src/cfc-browsing.ts`, `runtime/cf-harness/src/browsing/`,
and the agent runner's `runtime/agent-runner/src/local-jobs/`) implement
§13.13.19 as [specs#113](https://github.com/commonfabric/specs/pull/113) merged
it, at `ce9ff248`, and as
[specs#118](https://github.com/commonfabric/specs/pull/118) changed it. Where
[specs#125](https://github.com/commonfabric/specs/pull/125) has since changed
it, the code does not yet follow, and those points are departures too. The sites
where the code departs from it carry the `SPEC-PENDING` marker naming
[specs#126](https://github.com/commonfabric/specs/pull/126), the pending change
to §13.13.19 that takes these points up, and the conformance statement's §12 and
the design document list each departure. One of them admits more than
§13.13.19: an input that enters a value into a field of a form with a card field
is judged by checkers where step 3 of §13.13.19.9 has code refuse it. That
follows a direction given on 2026-12-04 to the agent session that recorded it,
in these words: "we're going to keep hand-off as an option that agents can use,
but never rely on it. for example, we will support the agent filling in payment
instrument details if they have them, and not require a hand-off for that." It
admits more at the strict default, with no default-off dial, so it does not
satisfy step 4 above. It stands until the specification follows.

The rules for releasing what a task needs
(`runtime/cf-harness/src/browsing/needs.ts`) implement
[specs#125](https://github.com/commonfabric/specs/pull/125), §13.13.19.13, which
merged after the snapshot's pin. Its deciding sites carry the `SPEC-PENDING`
marker until the snapshot is regenerated at a commit that holds the ruling. The
module checks a need's schema, validates a value against it, says which parts of
a value are held by reference, brings a value to the need's level with
`Generalized` evidence, and applies R-need and R-declassify for a stated need by
the rule on the person's `User` atom (§13.13.19.8). The two release functions,
`releaseNeedToTask()` and `releaseNeedToSite()`, refuse unless every condition
the section names holds, and read the need's own schema again to do so, so each
is fail-closed at the strict default. As the pending
[specs#126](https://github.com/commonfabric/specs/pull/126) has it, each also
refuses a value read in a signed-in session at any site but the one its need
names with `at`, and `releaseNeedToTask()` one that holds a payment card number, which
the tool replaces with words before it binds the value to its evidence; every
need to the task that comes to an outcome, `none` included, is counted before
its search; and `none` is released with the same evidence as a value, bound to
the digest of `null`, under a label that carries the stating agent's context
unchanged. The other functions are helpers that
decide nothing by themselves. A string's `pattern` is checked by
`need-pattern.ts` in time linear in the string, and a schema whose patterns
would cost more than a fixed amount of work to check is refused when the need is
stated. Two parts are stricter than the
section. `needBasisOf()` gives no basis to a context that holds any caveat,
where the section exempts the caveats of text that R-prompt covers; such a need
goes to the consent checker. The
`state_need` tool (`runtime/cf-harness/src/tools/state-need.ts`) and the
`start_browsing` tool (`runtime/cf-harness/src/tools/start-browsing.ts`), for
the values a starter supplies by `from` (BD33) and those a need names a site
for with `at` (BD36), are the callers of the two release functions; a reading
run (`runtime/cf-harness/src/browsing/reading.ts`, run by the prompt loop)
supplies the candidate of a need with `at`, and its two points that
specs#126 settles, a reader that scrolls and a need's text held by
reference, carry that request's marker; `answer` and the prompt loop use the module's schema helpers
for the finder. The ceiling of its finder subagent
(`browsingCeilingOf("finder")` in `cfc-browsing.ts`) admits the person's `User`
atom, which the section requires of the agent that reads what search returns;
that agent holds only `answer`. CFS searches only the person's own connector
sources for a browsing run (§13.13.19.8). The tool does not rest on that: it
refuses a need whose search answered with a hit that is not the person's alone,
and the refusal keeps that hit's clauses.
The count of needs to the task, the released values and their references are
held in memory by the run's `BrowsingSessions`; a run resumed in a new process
starts a new count, so the limit of eight holds for each process of a run and
not across a resumption. That admission carries no `SPEC-PENDING` marker
of its own, because the budget of forty markers is full; the markers named above
are those of `needs.ts`. The tool admits more than the snapshot's pin at the
strict default, with no default-off dial, so it does not satisfy step 4 above: a
browsing run with a command host may release the person's data to its task or to
one site. The ruling it follows has merged (specs#125, `603cc13a`), and the
owner ruled on 2026-12-08 that the tool ships with no flag, as the browsing
rules did under the direction recorded above. `none` is answered only where
the search read every source it asked; otherwise nothing found is `failed`. The
section has two outcomes and does not say what a search that read less than it
asked answers; the owner ruled on 2026-12-08 for the "stricter reading", and
which `source_status` rows count as read (`sourceReading` in `state-need.ts`,
listed in the harness README) is this implementation's reading of it. The owner
ruled on 2026-12-09 that a source the person switched off or never connected
is "Not asked", so it does not prevent `none`; the `none` answer and its receipt name those sources
(`leftOut`), which the section does not have and which is the coordinating
session's addition, under the label an outcome has. The tool sees only the sources that have a
row, so that `none` rests on CFS sending a row for every source it asked. No
ruling here makes the snapshot current: the conformance statement's §12 records the gap until the snapshot is
regenerated at a commit that holds the section.

Two later parts of the same work also admit more than the snapshot's pin, which
predates §13.13.19, at the strict default with no default-off dial. Neither
satisfies step 4 above. The first is the reading run. With `at`, a need releases
to another site or to the task what a signed-in session at the named site
showed. specs#125 rules it (BD36), as an exception to S1 of §13.13.19.11. That
the run's reader scrolls, and that the run holds by reference a need's text that
a page influenced, are specs#126's, which is pending. A reading run starts only
for a browser host that declares that it keeps the scopes these runs work in.
That declaration says what the host can do, and is no dial. The second is the
consent checker's answer. The checker names the one consent of the run that
covers an action, a need or a start, as specs#126 has it, where specs#125 has it
answer true or false. An action, need or start that it finds one of the person's
requests covers therefore goes on when the job's standing grant ends. The
deciding sites of both carry the marker naming specs#126. The gap closes when
the snapshot is regenerated at a commit that holds the rulings.

The labels and provenance of `web_fetch` in runs that do not browse
(`runtime/cf-harness/src/cfc-web-fetch.ts`, the picture write in
`runtime/cf-harness/src/tools/web-fetch.ts`, the `web_fetch` observation in
`runtime/cf-harness/src/prompt-loop.ts`, and the record's label in
`runtime/cf-harness/src/engine.ts`) implement
[specs#120](https://github.com/commonfabric/specs/pull/120), §13.14 rows WF1 to
WF5, which merged after the snapshot's pin. Those sites keep the
`SPEC-PENDING` marker until the snapshot is regenerated at a commit that
holds the ruling, as step 4 says. Every result the model is shown carries the
two prompt caveats sourced to the web page at each origin the fetch asked, and
none where the run's read ceiling and observation policy do not admit them,
since then the tool fetches nothing. A call that saves a picture is a write,
authorized as one and refused to a read-only subagent profile, and where the
sandbox runs under a CFC policy the file carries those caveats and the run's
model-context label. The `kind: "url-fetch"` variant of `ExternalIngest` and
`NetworkProvenance` are declared in `base/api/cfc.ts`; the runtime mints them
only into the record a host asks for with `--web-fetch-record`, and stores
them nowhere. §8.10.5's requirement that evidence about a web-page source
carry a `valueRef` naming the current value is decided by
`dropUnboundWebPageEvidence` in `runtime/runner/src/cfc/exchange-eval.ts`,
which the exchange evaluator applies to the integrity its guards match. It
refuses more than the pin, which lacks the rule, and carries the same marker
until the regeneration. §8.10.5 is not a critical section, so the manifest
takes no row for it. The conformance statement's §14 records the departures
from the ruling and from the pinned text.

The agent harness's admission of a write from a prompt slot that is not a
direct command, where the write's known label fits the `sink` its host
declares (`evaluateToolPolicy` in `runtime/cf-harness/src/prompt-loop.ts`),
implements [specs#131](https://github.com/commonfabric/specs/pull/131) ahead of
its ruling, as a semantic gap against §14.2.2's slot roles. It admits more than
the harness did under `enforce-explicit`, with no default-off dial; it refuses
every unknown label and changes nothing under `enforce-strict`, and what it
admits is what §8.12.4's `canWrite` allows. So it does not satisfy step 4 above.
The owner's ruling of 2026-12-10, that what the labels imply is a legal flow
with no exception either way, directed landing it. Its deciding site carries the
`SPEC-PENDING` marker, in a file the check does not govern.

Two refusals around that declaration implement
[specs#132](https://github.com/commonfabric/specs/pull/132) ahead of its
ruling: the harness refuses a resume that declares a prompt label for a run
recorded with none (`runtime/cf-harness/src/cli.ts`), and the agent runner,
which relays a job submitter's label, refuses a message to a conversation
under any label but the one its first job declared
(`runtime/agent-runner/src/local-jobs/store.ts`). Both refuse more than before
and admit nothing new. Each site carries the `SPEC-PENDING` marker.

The header a kernel function carries is one `@spec` tag in its doc comment,
`@spec <chapter-file> §<section> <name> sha256:<hash>`, parsed by
`runtime/runner/src/cfc/kernel/spec-header.ts`. The hash is the snapshot's
for that function, so a specs change to the block fails the check once the
snapshot is regenerated, and a header naming a block the specification no
longer has fails the same way.

Two things the plan describes are not in place. The specs-side job that
clones labs and runs this check from the specification's side does not exist
yet, so a specs change goes unnoticed here until someone regenerates the
snapshot. And the kernel directory holds only the ledger: every manifest row
reads `missing`, and the header and import rules are exercised by the
check's unit test rather than by the tree.

The conformance statement the specification asks for is
[`../specs/cfc-conformance-statement.md`](../specs/cfc-conformance-statement.md),
pinned to the snapshot's commit and changed whenever the behavior it
describes changes.
