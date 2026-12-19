---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M7 The compiler

Milestone 7 of [the implementation plan](README.md). It turns pattern source
into plans. The checker, the language's definition, and the four workload
patterns as source already exist from [the language lane](language-lane.md),
and the hand-written plans of M3 to M6 say what a good plan for each
workload looks like. The milestone also puts the compiler in the server: a
pattern is saved as its source, compiled there, and stored with its plan.

Specification:
[Compiler and plan](../../../specs/compiled-row-runtime/03-compiler-and-plan.md),
[Pattern language](../../../specs/compiled-row-runtime/02-pattern-language.md),
the plan verifier in
[Core execution](../../../specs/compiled-row-runtime/04-core-execution.md),
"Compiling" in
[Server host](../../../specs/compiled-row-runtime/11-server-host.md#compiling),
and "Saving a pattern" in
[Lifecycle and migration](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#saving-a-pattern).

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
5. M7.10 starts with M7.2 and is merged after M7.8, because its program
   compiles through every lowering and the verifier. M7.11 after M7.10,
   and M7.12 after M7.11.
6. M7.9 last.

## Work packages

### M7.1 The lowering harness

- [ ] **Goal.** For any pattern source: the checker runs, the lowering
      runs, the plan is verified, and each derived value and handler is
      compared with the source run as JavaScript over the rows a viewer may
      read.
- **Role.** Tester.
- **Files owned.** `runtime/core/compiler/tests/harness/`.
- **Rules.** The comparison with the source run as JavaScript calls the
  plain-evaluation harness of [L.7](language-lane.md), which stays a
  TypeScript program. A lowering that meets a construct it does not handle
  fails with a diagnostic that names the construct and its location. The harness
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
  conversion fail. T-LANG-20's comparison of types, which
  [L.11](language-lane.md) runs on the types the checker prints, runs
  here on the types in each emitted plan, and the two agree.

### M7.2 Declarations

- [ ] **Goal.** Row types, references, collections, scopes, defaults,
      statements, and policy types lower to the plan's relation, field, and
      policy sections.
- **Files owned.** `runtime/core/compiler/src/lower/declarations/`.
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

### M7.3 Expressions and derived values

- [ ] **Goal.** Expressions over rows and collections lower to operators
      where the compiler recognizes them, and to functions otherwise.
- **Files owned.** `runtime/core/compiler/src/lower/expressions/`.
- **Rules.** What is recognized is decided by the type and the method's
  symbol. Anything not recognized is correct as a recomputed function, and
  the compiler reports a recompute whose input it cannot bound.
  `searchText` and `nearest` lower to `TextSearch` and `Nearest` over an
  index the plan declares, and a `slice` of either to a window. Three computed
  collections read an index, each only in the shape its requirement
  states. A map whose function reads only the row it is given is composed
  into the fields or the key (SEARCH-38). A filter whose predicate is a
  conjunction of terms computed from the row alone and of `===`
  comparisons of such a value with a parameter gives the index its parts
  (SEARCH-39). A union reads each input's index when every input's search
  would read one (SEARCH-42). A map that reads another row, a reference,
  the viewer, or the context, a filter of any other form, and a union
  with an input that is not searchable by an index are not lowered this
  way.
  Over any other computed collection that is not kept, they run on the
  recomputing evaluator, and the compiler reports the call site with the
  reason and whether `Kept` would be accepted (SEARCH-40). The plan's
  interface names each call site with its cost (SEARCH-22, SEARCH-26,
  VIEW-11). A declaration typed `Kept<T>` lowers to its query with a kept
  derived relation, or fails with the reason (LANG-83). A `flatMap` whose
  function reads only its row lowers to a `Map` that gives a row per
  element.
  A pattern's name used as a value lowers to `pattern.ref`, `bind` to
  `pattern.bind`, a call of a pattern reference in a handler to
  `instance.create_ref`, and one applied as an element to `PerRowRef`
  (LANG-86 to LANG-89). The guards of LANG-92, and `hasIntegrity` with
  them, lower to guarded inputs (VIEW-81), so the reason reaches the guard
  and the guard narrows the type. For `hasIntegrity` the guard's test is
  `label.meets`. A read that requires integrity by type lowers to the
  read's row mode with `label.meets` deciding which rows are withheld, and
  a handler or a derived value that requires it lowers to a check before
  the run (LABEL-93). Where M7.7's verifier shows from declared labels
  that the requirement holds, the plan records the verdict and no check
  is emitted (LABEL-89). These are built as proposed and marked as
  [M5.12](m5-rows-and-composition.md) is.
- **Tests.** T-SEARCH-17, T-LANG-18, and T-LANG-19.

### M7.4 Handlers

- [ ] **Goal.** Handlers lower to functions with declared reads, writes,
      and effects, label derivations, and allocation sites.
- **Files owned.** `runtime/core/compiler/src/lower/handlers/`.
- **Rules.** Effects are inferred through helpers. Identity, time, and the
  acting principal come from the context. An assignment to a destructured
  binding is an error.

### M7.5 Views

- [ ] **Goal.** JSX lowers to templates with holes, keyed lists, bindings
      to components, and sub-patterns per row.
- **Files owned.** `runtime/core/compiler/src/lower/views/`.
- **Rules.** Every element and attribute is lowered or is an error.

### M7.6 Composition

- [ ] **Goal.** Inputs, outputs, bound queries with parameters, references
      passed for writing, and collections of instances lower to the plan's
      interface, with its counts of work and round trips.
- **Files owned.** `runtime/core/compiler/src/lower/composition/`.

### M7.7 The complete verifier

- [ ] **Goal.** The plan verifier checks label derivations against the
      conservative join, so that static derivations are admitted.
- **Needs.** Nothing more. The owner has ruled that the verifier is the
  trusted component for flow precision.
- **Files owned.** `runtime/core/verify/` additions.
- **Tests.** The paired-worlds test with static derivations on. A plan with
  a derivation narrower than its function's reads is rejected.

### M7.8 Static verdicts in the plan

- [ ] **Goal.** The compiler gives each sink site its static verdict by
      asking the kernel's `check_flows`, writes the site's influences to
      the plan's debug section, and a refusal by the core records its
      site.
- **Read first.** Compiler and plan: PLAN-76 to PLAN-86. Core execution:
  CORE-99, CORE-100. Labels and policy: LABEL-88, LABEL-89.
- **Files owned.** `runtime/core/compiler/src/flow/`, the debug section's
  writer, and the tool that maps a refusal's site to source locations.
- **Rules.** The analysis is written in the `compiler` crate from PLAN-76
  to PLAN-85. It calls `check_flows` of the `kernel` crate as one
  function and holds no rule about which label flows to which (PLAN-79,
  PLAN-95).
- **Tests.** T-PLAN-19 against the reference interpreter and the executor
  in both builds. T-PLAN-20, T-PLAN-21, and T-PLAN-22. T-LABEL-28. A plan
  compiled with the analysis off gives the same outcome for every event
  of the workloads.
- **Done when.** The four workloads compile with no refused site, and each
  site decided at run time is listed in the compile's report.

### M7.9 The workloads compiled, and the census

- [ ] **Goal.** The four workload patterns compile from source, pass every
      meaning test their hand-written plans pass, and hold Gate A's targets.
      The language census runs the compiler over every pattern in the
      tree that is written in the language and reports what PLAN-71 to
      PLAN-75 require.
- **Role.** One implementer, and the measurer for the record.
- **Read first.** Compiler and plan: "The census".
- **Tests.** The server run of T-VERIFY-5 on the plans compiled from
  [L.10](language-lane.md)'s sources, each compiled separately, with
  their counts beside those of [M5.14](m5-rows-and-composition.md)'s
  hand-written plans.
- **Rules.** Each compiled plan's counts are printed beside the
  hand-written plan's. A compiled plan that reads more rows than the
  hand-written one is a finding against the compiler and not against the
  source. The census reports per module, and not one result per pattern:
  accepted or rejected, and each rejected construct by class (PLAN-74).
  It counts each executable body exactly once, nested ones included
  (PLAN-72). It fails when it is given no files, and states which
  directories it read (PLAN-73). For each accepted module it runs the
  plan verifier and the plain-evaluation test, so a module counts as
  accepted only when its plan runs and agrees with its source (PLAN-75).
- **Tests.** T-PLAN-12, and T-PLAN-2.

### M7.10 Bundles and the compiler's program

- [ ] **Goal.** The compiler is a function of a bundle. Its program builds
      a bundle from files, compiles it, and prints the result, and each
      plan it emits has a source record.
- **Needs.** M7.1 to start, and M7.2 to M7.8 to be merged. Reading a
  bundle, resolving its imports, and checking its limits need only the
  checker. The rest of the package calls the lowerings and the verifier.
- **Read first.** Compiler and plan: "The compiler as a function",
  PLAN-90 to PLAN-96.
- **Files owned.** `runtime/core/compiler/src/bundle/`, the program in
  `runtime/core/compiler/src/bin/`, and the bundle's codec in
  `runtime/core/ir/`.
- **Rules.** The limits of PLAN-94 on a module's bytes, the bundle's bytes, the
  number of modules, and the depth of nesting are checked before a module is
  parsed. The compile's work is counted against its budget through every stage,
  and a compile over it stops with "Limit exceeded". The identifier of a new
  lineage comes from entropy passed as an option of the compile. The crate
  reads a file and an environment variable only in its program (PLAN-90).
- **Tests.** The rest of T-PLAN-24, and T-PLAN-5 run through the program.

### M7.11 Compiling in the server

- [ ] **Goal.** The server compiles a bundle that a session sends, in a
      child process by default and in its own process where configured,
      on a pool of its own.
- **Needs.** M7.10.
- **Read first.** Server host: "Compiling", and the faults table.
- **Files owned.** `runtime/core/server/src/compile/`.
- **Tests.** T-SERVER-16, written first.
- **Done when.** T-SERVER-16 passes on the platform the server is deployed
  on, and the milestone's record states what the operating system denies
  the child there.

### M7.12 Saving a pattern

- [ ] **Goal.** A `save` compiles a bundle and installs the plan with its
      bundle, its source record, and its debug section in one event, and
      a `source` request returns them.
- **Needs.** M7.11.
- **Read first.** Lifecycle and migration: "Saving a pattern". Store and
  commit: STORE-82. Core execution: CORE-107. Client and rendering: the
  `save`, `saved`, `source`, and `bundle` messages. Labels and policy:
  LABEL-96.
- **Files owned.** `runtime/core/store/src/bundles/`, the event that
  installs a plan in `runtime/core/exec/src/install/`, and the four
  messages in `runtime/core/abi/` and `runtime/core/server/`.
- **Rules.** The space's owner alone saves (LIFE-59), and that decision
  is made at one site (LIFE-60). A replay of the log runs no compiler
  (LIFE-55). A plan with no bundle stays installable (LIFE-58).
- **Tests.** T-LIFE-13, T-LIFE-14, T-STORE-26, T-LABEL-31, T-SPACE-5's
  second-owner `save` case, and the live plan-upgrade queue and restart
  cases of T-CALL-9 and T-CALL-11.

## Gate

- The four workloads compiled from source pass the paired-worlds,
  recomputation, batch, and plain-evaluation tests in both builds.
- They hold every target Gate A recorded, with counts no worse than the
  hand-written plans', or the record says which and why.
- The compiler has no case that emits a placeholder, and the harness proves
  it by fixture.
- The types in each emitted plan equal the types TypeScript gives the
  source (T-LANG-20).
- A pattern saved to the server is compiled in a child process and stored
  with its bundle, and T-SERVER-16, T-LIFE-13, and T-LIFE-14 pass.
- The census is recorded, with its counts per module and per executable
  body, and every module it counts as accepted passed the verifier and
  plain evaluation.
