# M7 The compiler

Milestone 7 of [the implementation plan](README.md). It turns pattern source
into plans. The checker, the language's definition, and the four workload
patterns as source already exist from [the language lane](language-lane.md),
and the hand-written plans of M3 to M6 say what a good plan for each
workload looks like.

Specification:
[Compiler and plan](../../specs/compiled-row-runtime/03-compiler-and-plan.md),
[Pattern language](../../specs/compiled-row-runtime/02-pattern-language.md),
and the plan verifier in
[Core execution](../../specs/compiled-row-runtime/04-core-execution.md).

Needs: Gate A, and the language lane's gate.

## Why the compiler comes after the engine

A compiler written before the engine has nothing to be held to, and what it
cannot lower it is tempted to leave out. Here it has four fixed points: the
checker rejects what is outside the language, the verifier rejects a plan
that is not well formed, the plain-evaluation test compares each compiled
view with the source run as JavaScript, and the hand-written plans give the
counts a compiled plan has to match.

## Order

1. M7.1 first.
2. M7.2 to M7.5 by construct, at the same time, each owning its lowering
   module and its fixtures.
3. M7.6 and M7.7 after M7.2.
4. M7.8 after M7.3 to M7.7.
5. M7.9 last.

## Work packages

### M7.1 The lowering harness

- [ ] **Goal.** For any pattern source: the checker runs, the lowering
      runs, the plan is verified, and each derived value and handler is
      compared with the source run as JavaScript over the rows a viewer may
      read.
- **Role.** Tester.
- **Files owned.** `base/pattern-compiler/test/harness/`.
- **Rules.** A lowering that meets a construct it does not handle fails
  with a diagnostic that names the construct and its location. The harness
  has a fixture for every syntax kind of TypeScript and JSX, declarations
  and JSX forms included, and for every member of the standard-library
  types, as T-PLAN-1 requires. A fixture for a form inside the language
  compiles and passes plain evaluation. A fixture for a form outside it
  fails with an error of the stated class at the stated location. The
  harness fails if a syntax kind, a library member, or a case of the
  lowering has no fixture.
- **Tests to write first.** A source with every helper renamed and every
  declaration reordered compiles to a plan with the same behavior. A source
  whose policy is given through an unresolved constant fails. An imported
  component that does not resolve fails. Mixed numeric types without a
  conversion fail.

### M7.2 Declarations

- [ ] **Goal.** Row types, references, collections, scopes, defaults,
      statements, and policy types lower to the plan's relation, field, and
      policy sections.
- **Files owned.** `base/pattern-compiler/src/lower/declarations/`.
- **Read first.** Compiler and plan: "The lock", PLAN-8 to PLAN-12.
- **Rules.** The identifier of a relation, a field, a site, and an export
  comes from the pattern's committed lock and never from a position, a
  name, a line, or a column. A declaration new to the lock gets an
  identifier as PLAN-9 states. An identifier that has been in a lock is
  never given to another declaration, and a removed declaration's
  identifier stays in the lock as retired (PLAN-10). A compile that would
  change the lock fails unless it is asked to update it (PLAN-11). A policy
  is emitted in the portable policy representation or the compile fails.
- **Tests.** T-PLAN-16 and T-LIFE-1: renaming a field without updating the
  lock fails, with the lock updated stored rows read under the new name, a
  removed field's identifier is not given to a new field, reformatting a
  module changes no site, and a compiler change that would renumber an
  unchanged pattern fails.

A keyed child application in the local authored template gets an identity
from the containing kept output and the resolved child module and declaration.
Formatting and import aliases leave that path unchanged. A second application
with the same path is a compile-time ambiguity. Evolving the lock can retire
a path or explicitly move its identity to a renamed module or component.

The native host verifies the child descriptor against the locked path, wire
name, and identity. The offline upgrade verifies the prior path history and
the same owner, filter, and state binding. Adoption of a legacy child keeps
its prior token cause and wire name. A component rename preserves the
executable plan digest, the existing token, sparse rows, and exact receipts.
The [native rehearsal](../../../runtime/core/tests/composition/child_sites.py)
checks refusal of a changed identity or missing path history and reopens a
populated adopted instance after renaming. Cross-scope child writes and
upgrading the owner relation or collection remain outside this slice.

### M7.3 Expressions and derived values

- [ ] **Goal.** Expressions over rows and collections lower to operators
      where the compiler recognizes them, and to functions otherwise.
- **Files owned.** `base/pattern-compiler/src/lower/expressions/`.
- **Rules.** What is recognized is decided by the type and the method's
  symbol. Anything not recognized is correct as a recomputed function, and
  the compiler reports a recompute whose input it cannot bound.
  `searchText` and `nearest` lower to `TextSearch` and `Nearest` over an
  index the plan declares, and a `slice` of either to a window. Over a map,
  a filter by equality, or a union, the index is that of the collection
  they start from, with the map composed into the fields or the key and
  the filter's comparisons as parts (SEARCH-38, SEARCH-39, SEARCH-42).
  Over any other computed collection that is not kept, they run on the
  recomputing evaluator, and the compiler reports the call site with the
  reason and whether `Kept` would be accepted (SEARCH-40). The plan's
  interface names each call site with its cost (SEARCH-22, SEARCH-26,
  VIEW-11). A declaration typed `Kept<T>` lowers to its query with a kept
  derived relation, or fails with the reason (LANG-83). A `flatMap` whose
  function reads only its row lowers to a `Map` that gives a row per
  element.
- **Tests.** T-SEARCH-17 and T-LANG-18.

The local compiler recognizes a row-local flatMap over one relation ordered
by its stored key and followed by a literal `.slice(0, count)`. The callback
can use checked scalar expressions, immutable locals and returning branches.
It emits at most eight rows per source row with explicit distinct
`subRowKey(row, literal)` keys. The window holds at most 256 emitted rows.
Two equal values can remain different occurrences. Formatting, edits to a
source value, and conditional removal and return keep the logical key. A rendered notice
exposes its source row ID as a separate field for edit and remove. Two
occurrences of an expanded notice can target that same stored row.

A public kept view and a separate issuer-only relation may share a pattern.
The kept view revision advances only on changes to its source relation, using a
public audience slot or an issuer slot according to that source's read policy.
Writes to issuer-only drafts leave the public response and its revision unchanged.
The installed mixed-audience fixture exercises this through reopen and checks
that 128 issuer-only drafts add no work to the public SQLite window.

For a single exported value declared `Kept<T>`, the local host updates
each changed source owner's emissions in the same transaction as the event
and receipt. Reads use the ordered SQLite projection. An issuer-scoped
source uses an issuer-specific lookup and position. The
[installed acceptance](../../../runtime/core/tests/composition/kept_flat_map.py)
compares the kept and unkept expressions with plain JavaScript and the same
native and optional Wasm evaluator, including replay, reopen, a forced
transaction failure, and an unchanged indexed lookup with unrelated rows.

The optional evaluation profile is built with `--features kept-flat-map`.
Default browser routes and installed kept reads use their usual assets.
This slice leaves general calculated subkeys, joins, multiple kept outputs,
coalescing repeated writes to one source row across events and CFC label
derivations open. On a stopped host an operator can change the verified
callback or window of an existing kept output in an unlabeled database.
The source relation, audience, events, lock identities and collection layout
must match. The upgrade rebuilds every emission atomically and preserves
source rows and receipt bytes. Online rebuilds remain open.

### M7.4 Handlers

- [ ] **Goal.** Handlers lower to functions with declared reads, writes,
      and effects, label derivations, and allocation sites.
- **Files owned.** `base/pattern-compiler/src/lower/handlers/`.
- **Rules.** Effects are inferred through helpers. Identity, time, and the
  acting principal come from the context. An assignment to a destructured
  binding is an error.

An event-only handler can omit the state parameter and bind an empty object.
The compiler still checks every declared table binding when a handler uses state.

### M7.5 Views

- [ ] **Goal.** JSX lowers to templates with holes, keyed lists, bindings
      to components, and sub-patterns per row.
- **Files owned.** `base/pattern-compiler/src/lower/views/`.
- **Rules.** Every element and attribute is lowered or is an error.

An imported child can bind two to eight handlers from its declaring module
at one locked application. The parent exports each handler under an explicit
verb name. Every action takes the same string owner argument, which the host
supplies from the verified occurrence token. The native verifier checks each
mutation against the owner key and the same state binding. Both actions use
one sparse state row, and removal of the owning row retires it once.

[Poll option controls](../../../row-patterns/samples/poll-option-controls.tsx)
adapts the [original option card](../../../patterns/apps/lunch-poll/poll-option-card.tsx)'s
separate voting and clear controls. The installed fixture exercises a single
Like mark and a separate clear action over issuer-owned options. The original
choice of all three colors, same-color withdrawal, shared tallies and resolved
profile identity are outside this fixture.

The operator can link the component from a separately installed provider.
The consumer keeps its own parent plan, locked application and state. For a
multi-verb child, the component digest covers the provider fragment and every
named instruction sequence. The installer checks each input contract and
refuses a collision with any existing parent handler. A single-verb import
retains its original digest format. The operator can also publish a new parent
template online against the same verified provider pin. The executable, child
owner binding, collection layouts and lock identities stay fixed. Saved marks
and handles survive the cutover and restart. Changing a linked child's action
interface after installation remains open.

The playable Lunch Poll uses the imported view-only form to forward four
parent-owned verbs. The application binds the current item and map index, the
explicit parent model and each exported action. The compiler inlines a
checked ordinary template and supplies the row key for the declared owner
argument. The server admits the existing verbs through their own authority
checks. This form introduces no durable child state or new write capability.
Its migration keeps the exact V7 executable and rendered template, and the
incremented lock publishes the child module with the source.

### M7.6 Composition

- [ ] **Goal.** Inputs, outputs, bound queries with parameters, references
      passed for writing, and collections of instances lower to the plan's
      interface, with its counts of work and round trips.
- **Files owned.** `base/pattern-compiler/src/lower/composition/`.

### M7.7 The complete verifier

- [ ] **Goal.** The plan verifier checks label derivations against the
      conservative join, so that static derivations are admitted.
- **Needs.** The ruling that makes the verifier the trusted component for
  flow precision. Without it, labels stay dynamic, and this package stays
  open.
- **Files owned.** `runtime/core/verify/` additions.
- **Tests.** The paired-worlds test with static derivations on. A plan with
  a derivation narrower than its function's reads is rejected.

### M7.8 Static verdicts in the plan

- [ ] **Goal.** The static flow check of the
      [language lane](language-lane.md) is given the kernel's `check_flows`
      as its flow decision, its influences are written to the plan's debug
      section, and a refusal by the core records its site.
- **Read first.** Compiler and plan: PLAN-76 to PLAN-86. Core execution:
  CORE-99, CORE-100. Labels and policy: LABEL-88, LABEL-89.
- **Files owned.** `base/pattern-compiler/src/flow/`, the debug section's
  writer, and the tool that maps a refusal's site to source locations.
- **Rules.** `base/pattern-compiler` still imports nothing from `runtime/`.
  The command that runs the checker, which lives in `runtime/`, loads the
  kernel's WebAssembly build and passes `check_flows` in as the parameter
  the language lane's L.8 defined, so `deno task check-dependency-direction`
  passes.
- **Tests.** T-PLAN-19 against the reference interpreter and the executor
  in both builds. T-PLAN-21. T-LABEL-28. A plan compiled with the analysis
  off gives the same outcome for every event of the workloads.
- **Done when.** The four workloads compile with no refused site, and each
  site decided at run time is listed in the compile's report.

The diagnostic command in `runtime/core/workloads/report-flows.ts` uses the
portable Wasm flow checker for author-declared `Confidential` floors and
explicit `MaxConfidentiality` write ceilings with literal User audiences.
It reports value, destination, and control inputs from lowered writes,
including the source positions of field reads and the writes they influence.
It asks the checker for the verdict over declared inputs and for the effective
verdict including unresolved runtime inputs. A declared refusal that still
depends on a stored label produces a notice, and the effective result remains
`not_static`. A public literal and a fixed public destination exercise the
fully declared allowed case.

The report analyzes the source paths on its command line. The acceptance
script `check-flow-report.ts` exercises all four starter sources and checks
their runtime-dependent write sites. Each check sends only the audiences it
uses. When a batch exceeds the portable checker’s budget, the report retries
smaller batches and identifies the source write if a single site exceeds the
limit. The report emits diagnostics. The executable compiler rejects the annotated fixture.
Full call-chain attribution, protected existence declarations, runtime
refusal-site correlation, wider policy families, and the M7.7 trust ruling
remain open.


The optional operator source map covers explicit top-level request guards in
the executable local plan. Installation verifies the plan hash and the separate
debug and source hashes. An ordinary HTTP refusal and its replay retain their
existing shape. A lookup over the private operator socket can retrieve a guard
location recorded with the exact generation and receipt. A stored-row read in
a preceding guard prevents attribution even when the guard that failed reads
only a request argument. See the
[host acceptance](../../../runtime/core/server/tests/source_debug.py).

This evidence covers request validation. Labeled CFC commit refusals still
need portable source and destination label IDs, the labeled observation gate
from LABEL-88, and influence mapping keyed to the typed portable instruction.
Operator socket possession alone supplies no read grant over a protected
observation. M7.7's derivation trust ruling also remains open.

### M7.9 The workloads compiled, and the census

- [ ] **Goal.** The four workload patterns compile from source, pass every
      meaning test their hand-written plans pass, and hold Gate A's targets.
      The census runs the whole compiler over every pattern that
      `deno task cfcheck` compiles and reports what PLAN-71 to PLAN-75
      require.
- **Role.** One implementer, and the measurer for the record.
- **Read first.** Compiler and plan: "The census".
- **Rules.** Each compiled plan's counts are printed beside the
  hand-written plan's. A compiled plan that reads more rows than the
  hand-written one is a finding against the compiler and not against the
  source. The census reports per module, and not one result per pattern:
  accepted or rejected, each rejected construct by class, and the other
  counts PLAN-74 lists. It counts each executable body exactly once,
  nested ones included (PLAN-72). It fails when it is given no files, and
  states which directories it read (PLAN-73). For each accepted module it
  runs the plan verifier and the plain-evaluation test, so a module counts
  as accepted only when its plan runs and agrees with its source
  (PLAN-75).
- **Tests.** T-PLAN-12.

## Gate

- The four workloads compiled from source pass the paired-worlds,
  recomputation, batch, and plain-evaluation tests in both builds.
- They hold every target Gate A recorded, with counts no worse than the
  hand-written plans', or the record says which and why.
- The compiler has no case that emits a placeholder, and the harness proves
  it by fixture.
- The census is recorded, with its counts per module and per executable
  body, and every module it counts as accepted passed the verifier and
  plain evaluation.
