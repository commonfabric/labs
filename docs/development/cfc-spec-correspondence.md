# Changing Contextual Flow Control: the correspondence procedure

Contextual Flow Control (CFC) is specified outside this repository, and the
runtime here implements that specification. This document is what an agent or
a person follows when a change touches CFC: how to find the governing text, how
to classify the change, when the specification moves first, and what to do
while a ruling is pending. The [runtime profile](../specs/compiled-row-runtime/conformance-statement.md)
records implementation coverage and unresolved decisions.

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
  that this runtime executes. Where the
  "Pseudocode Coverage Matrix" in `cfc/formal/FORMALIZATION.md` has a row for
  one, that row names its Lean source.
- **Kernel.** The runtime's copies of the critical functions, grouped by spec
  chapter, each opening with a header naming its chapter file, section,
  pseudocode name, and the hash of the block it was derived from. A kernel
  function takes no transaction, reads no dial, calls no hook, and records no
  diagnostic. Public decisions live in `runtime/core/kernel/src/decisions/`.
- **Adapter.** Code that gathers a decision's inputs, calls the kernel and
  interprets the result for the host.
- **Pin.** The specs commit the snapshot at
  `tasks/spec-snapshot.json` records in its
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

1. **Read the specification before the code.** Changes to the sources
   listed in `GOVERNED_SOURCE` in `tasks/check-cfc-correspondence.ts` or to
   a `docs/specs/cfc-*.md` document start with the governing section at the
   pin and the kernel decision it describes. A `§` citation is the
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

   **A departure: agent browsing, specs#126 and specs#167.** Four
   arrangements of agent browsing admit more than the merged rulings, and
   they run at `enforce-strict` with no dial under `SPEC-PENDING` markers:
   those of a web fetch name
   [specs#167](https://github.com/commonfabric/specs/pull/167), which holds
   WF6 to WF8, and the others
   [specs#126](https://github.com/commonfabric/specs/pull/126):
   - the public web's fixed ceiling for an anonymous fetch, and R-fetch-prompt,
     which gives words a delegate wrote for the person none of its release
     (`runtime/core/harness/loop/src/calls.rs` and `session.rs`);
   - reading runs that browse (`runtime/core/harness/browsing/src/run.rs`);
   - R-card's entry of a card number the person wrote (the same file), with
     the masking that precedes it (`runtime/core/harness/loop/src/session.rs`);
   - a stored picture's web-page caveats and who observes them, as WF7 and
     WF8 on the anonymous-fetch branch rule them: a stored file takes the
     caveats of each page its fetches read from
     (`runtime/core/server/src/directory/files.rs`); a clause of the prompt
     caveats alone restricts no reader, so code admits it and the write-fit
     of a field's value or a created row sets it aside
     (`runtime/core/kernel/src/factored.rs`); and a display admits a web
     page's caveats only where its session lists `web-disclosure`, which
     stands for the renderer's mark for the person alone until the kernel
     has `BoundaryContext` and `DisclosureRendered`
     (`runtime/core/kernel/src/decisions/mod.rs`,
     `runtime/core/server/src/session/lifecycle.rs`). Every other sink
     compares them as before and refuses them, apart from the model of a
     browsing role, whose ceiling lists a page's caveats under the
     observation policy of CFC §13.13.19.4
     (`runtime/core/harness/browsing/src/run.rs`).

   The person ruled out a dial: "do not put anything behind experimental
   flags". On rulings still pending they said to "work under that
   assumption". For card entry they decided that "we will support the agent
   filling in payment instrument details if they have them". A mode used as
   the dial would be an experimental flag by another name. The re-pin that
   removes these markers changes nothing else.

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
- **Use what is public.** The decision headers and
  `tasks/spec-snapshot.json` give the section numbers, the pseudocode
  function names and their hashes. The
  [runtime conformance statement](../specs/compiled-row-runtime/conformance-statement.md)
  describes coverage and gaps under §18.6.4. The `§` citations in the code and
  the sentences they quote say what each decision rests on. The labs CFC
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

`deno task check-cfc-correspondence` runs in CI as a repository gate and checks the following against the committed snapshot:

- A public decision under `runtime/core/kernel/src/decisions/` without a
  matching `@spec` header and pseudocode digest in the same snapshot. The Rust
  function uses the specification name in snake case. Those decision modules
  may import the kernel's label data types and use Rust prelude operations.
  Standard-library and host imports fail the lexical gate. Body equivalence
  and purity still rely on review. The Rust kernel and persistent label
  sources count toward the shared marker budget.
- A `§` citation in a Rust decision or harness source
  (`CITATION_SOURCE` in the task) naming a section number the snapshot does
  not list. A citation written on purpose to something else, such as a section
  of a labs document, is recorded in `EXEMPTIONS` in
  `tasks/check-cfc-correspondence.ts` with the file, the citation and the
  reason, and an entry whose file stopped writing its citation fails too.
  The check resolves numbers, not meaning: a citation that lands on another
  existing section after a renumbering passes, and the second number of a
  range written without its own `§` is not read.
- More than forty `SPEC-PENDING` markers across the files the CFC rule
  governs, which `GOVERNED_SOURCE` in the task lists, or one on a line
  naming no `https://github.com/commonfabric/specs/pull/<n>`. A marker
  outside those files is not counted, and the rule does not reach there.

## Enforcement sites

Start at `runtime/core/kernel/src/decisions/` for the decision itself.
Trace its inputs through `runtime/core/exec/`, persistent labels through
`runtime/core/store/src/labels/`, and admission through `runtime/core/server/`.
Check the reference interpreter and ABI alongside execution. A change to
plan construction can reach the same decision through the compiler or
verifier. Check delivery and rendering in `runtime/client/src/`. A source
citation or marker count alone cannot establish conformance.

For the harness, follow the
[clause derivation](../specs/agent-harness/04-cfc-spec-correspondence.md)
and the [compiled runtime conformance statement](../specs/compiled-row-runtime/conformance-statement.md).
The loop checks observations in `runtime/core/harness/loop/src/labels.rs`.
The browsing and web providers live in `runtime/core/harness/browsing/` and
`runtime/core/harness/web/`. Check changes to those boundaries against
§13.13.19 and §13.14 respectively, including the label of each result
released to the model. Changes to prompt authority also require §14.2.2.

For agents browsing on the person's browser host, check the
[browsing provider](../../runtime/core/harness/browsing/README.md) against
§13.13.19. It enforces the task, role and site conditions before returning a
view, and its payment card restrictions count against the shared marker budget
while [specs#126](https://github.com/commonfabric/specs/pull/126) awaits a
ruling.

For passages, [specs#130](https://github.com/commonfabric/specs/pull/130)
governs the private observation record, the address clause and the conditions
for later use (BD34 and BD35). Check the read in `browsing/src/host.rs`, the
selection in `browsing/src/passage.rs` and replay in `audit/src/passages.rs`.
An address or its digest must never enter the observation atom.

Two refusals implement
[specs#132](https://github.com/commonfabric/specs/pull/132) ahead of its
ruling. Under `runtime/core/harness/`, `loop/src/session.rs` checks the
recorded prompt declaration on restore, including a run with no declaration.
`cf-harness/src/service.rs` checks each new turn and in-flight message before
a retry can return a stored turn. Each site carries the `SPEC-PENDING` marker.
Both rules can only refuse an operation. The prompt label, observations and
held inputs still go through the write gate in `loop/src/calls.rs`.

The header a kernel function carries is one `@spec` tag in its doc comment,
`@spec <chapter-file> §<section> <name> sha256:<hash>`, parsed by
`tasks/cfc-spec-header.ts`. The hash is the snapshot's
for that function, so a specs change to the block fails the check once the
snapshot is regenerated, and a header naming a block the specification no
longer has fails the same way.

The gate checks the committed snapshot. Regenerate it to check the
decisions against a new specification revision.

The conformance statement the specification asks for is
[the runtime profile](../specs/compiled-row-runtime/conformance-statement.md),
pinned to the snapshot's commit and changed whenever the behavior it
describes changes.
