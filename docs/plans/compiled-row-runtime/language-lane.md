# The language lane

Part of [the implementation plan](README.md). It runs beside milestones 0 to
6 and needs no engine. It settles the pattern language by writing the hardest
existing patterns in it and by checking every existing pattern against it.
It also builds the static flow check, whose diagnostics reach authors of
patterns on today's runtime before any engine exists. It emits no plans.
Lowering to plans is [M7](m7-compiler.md), which starts after Gate A.

The lane builds two checkers. The transition checker is a TypeScript
program that reports on patterns of today's runtime (PLAN-86). The
compiler's own parser, type checker, and checker are Rust, in the
`compiler` crate, and M7 adds the lowering to them.

Specification:
[Pattern language](../../specs/compiled-row-runtime/02-pattern-language.md),
and the checker part of
[Compiler and plan](../../specs/compiled-row-runtime/03-compiler-and-plan.md).

## Why this runs early

The language is the part of this design that authors live with, and the part
most easily made too small. A pattern that has to encode a list as a string,
build its own key, or name a helper a certain way so the compiler notices it
is a sign that the language is missing something. Those signs appear when
real patterns are written in it, and they cost nothing to find before a
compiler exists.

## Work packages

L.1 and L.2 start together. L.3 needs L.2. L.4 needs L.3. L.5 needs L.1, L.4,
and L.10. L.6 starts with L.2 and generates its search vectors when L.2's
reference implementations are merged. L.10 needs L.1 and L.2. L.7 needs L.1
and, for each workload, the hand-written plan of the milestone that builds it:
[M3](m3-one-vote.md) for the vote, [M4](m4-views-and-demand.md) for the board,
and [M5](m5-rows-and-composition.md) for the room and the Home. L.8 needs L.3,
and L.9 needs L.8. L.11 needs L.2 and the Cargo workspace of
[M0.4](m0-controls-and-floors.md), and L.5 needs L.11.

### L.1 Four patterns written in the language

- [ ] **Goal.** Lunch Poll, a FabriChat room with its message rows, Home,
      and Topics exist as source files in the proposed language, each with a
      list of what it needed from the language and what it could not say.
- **Read first.** Pattern language, all of it.
  [Data model](../../specs/compiled-row-runtime/05-data-model.md):
  collections, state owned by a row, where a value comes from. The lessons
  the Pattern language module's failure table cites.
- **Files owned.** `base/pattern-language/survey/`, one directory per
  pattern, with the source and a `NEEDS.md`. They are here as the
  language's fixtures, outside `patterns/`, because `deno task cfcheck`
  compiles every source file under `patterns/` with today's compiler.
  [M11.6](m11-lifecycle-and-rewrite.md) gives rewrites a root of their own
  and moves these four there.
- **Rules.** No key is built from strings. No list is encoded in a string.
  No helper has a name the compiler is expected to recognize. Every
  authorization decision of the original is present: who may act, who may
  see, and what a person who has not joined can do. Identity, time, and the
  acting principal come from the event's context and never from an argument.
- **Tests.** Each file type-checks against the authoring types of L.2 with
  the ordinary TypeScript compiler.
- **Out of scope.** Running them.
- **Done when.** Each `NEEDS.md` lists every construct the pattern used, by
  kind, and every place the author wanted something the language lacks.

### L.10 The chat extensions written in the language

- [ ] **Goal.** Every pattern of
      [the chat extensions workload](../../specs/compiled-row-runtime/16-chat-extensions-workload.md)
      as a source file in the proposed language, each a module of its
      own that type-checks alone. [M7.9](m7-compiler.md) compiles them.
- **Needs.** L.1 and L.2.
- **Files owned.** `base/pattern-language/survey/chat-extensions/`, one
  file per pattern, with a `NEEDS.md`.
- **Rules.** L.1's rules. The chat's source imports none of the other
  files and holds no list, switch, or table of kinds. Each kind states its
  own read and write rules.
- **Tests.** Each file type-checks against the authoring types of L.2.
- **Done when.** `NEEDS.md` lists every place a pattern wanted something
  the language lacks, and each such place is a finding against
  [the pattern language](../../specs/compiled-row-runtime/02-pattern-language.md).

### L.2 The authoring types

- [ ] **Goal.** `base/pattern-language/` exports the types and functions an
      author imports: the pattern and handler functions, the scope and
      default wrappers, statements, field references, the policy types,
      the `Kept` type, and the search functions with the `Vector` type.
      They are declarations only, except the search functions, which are
      the reference implementations that define a search's result
      ([SEARCH-5](../../specs/compiled-row-runtime/15-search.md#what-an-author-writes)).
- **Read first.** Pattern language: declarations by type, policy in types.
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md#policy-representation).
- **Files owned.** `base/pattern-language/`, apart from
  `base/pattern-language/survey/`, which L.1 and L.10 own.
- **Tests.** Type-level tests: "either of two tasters, until Friday" is
  expressible as one clause with two alternatives and a separate expiry;
  authorship, represented principal, and authorized writer are three
  distinct types; an integrity requirement carries typed parameters. The
  search functions have tests of their own, written by hand from the cases
  T-SEARCH-1 lists: rows, order, scores, distances, spans, labels, and
  refusals. L.6 generates its search vectors from these functions
  afterward, so this package does not wait for L.6.
- **Done when.** The package is a workspace member, and L.1's sources import
  only from it.

### L.3 The transition checker

- [ ] **Goal.** The transition checker (PLAN-86), in
      `base/pattern-compiler/`, types a pattern of today's runtime with
      the TypeScript compiler and reports every construct outside the
      language, with its location and the typed rewrite that would bring
      it in.
- **Read first.** Compiler and plan: stages, diagnostics, the checker.
  Pattern language: typing rules, the standard library table, what is
  excluded.
- **Files owned.** `base/pattern-compiler/src/check/` and its tests.
- **Tests.** One fixture per rule, accepted and rejected. A fixture that
  renames every helper and reorders every declaration gets the same report.
  A policy value given through a constant that does not resolve is reported.
- **Out of scope.** Lowering. The transition checker produces no plan,
  and it is not the checker that decides what the language accepts, which
  is L.11's.
- **Done when.** Its report on a fixture pattern of today's runtime names
  each construct of the fixture that is outside the language, and L.4 can
  run it over the tree.

### L.4 The census

- [ ] **Goal.** The transition checker has run over every pattern that
      `deno task cfcheck` compiles, and a record says how large the rewrite
      is. This is the transition census. The language census, in which an
      accepted module is one whose plan verifies and agrees with its
      source (PLAN-75), is [M7](m7-compiler.md)'s.
- **Read first.** Compiler and plan: the census, PLAN-71 to PLAN-74.
- **Role.** Measurer for the run; an implementer for the script.
- **Rules.** The record says "accepted by the transition checker" and
  never "accepted" or "compiles", because it produces no plan. The script has no
  classifier of its own (PLAN-71). It counts each executable body exactly
  once, including a handler or a derived value declared inside a pattern
  function (PLAN-72). It fails when it is given no files, and its report
  names the directories it read (PLAN-73).
- **Tests.** T-PLAN-12: on a fixture with a known number of bodies, the
  script's total equals an independent count.
- **What the record counts.** Per module, as PLAN-74 lists: whether the
  checker accepts it whole, and the number of executable bodies it holds
  and how many of them the checker accepts, beside the count of whole
  modules and never in its place. For the rest, each rejected construct by
  kind. Fields redirected after the fact
  that their owner's types do not declare as references. Handlers that
  write a field they were passed and not its row. Sub-patterns with state
  applied to a derived collection. Keys built from strings. Lists encoded in
  strings. Standard-library methods used and not supported. Handlers that
  take identity, time, or clearance as an argument.
- **Done when.** The record is under `docs/history/`, indexed, and produced
  by one command.

### L.5 The language's definition

- [ ] **Goal.** The Pattern language module is revised from L.1's and
      L.10's needs and L.4's counts, and its open questions are answered
      by the owner.
- **Needs.** L.1, L.4, L.10, and L.11.
- **Files owned.**
  `docs/specs/compiled-row-runtime/02-pattern-language.md`.
- **Done when.** The module's "Open questions" holds nothing that L.1,
  L.4, or L.10 could have answered, every finding in a `NEEDS.md` is
  answered in the module or decided by the owner, each "Unresolved type"
  that L.11 reports on code TypeScript accepts is answered by a rule or a
  recorded decision, and the four patterns and the chat extensions are
  updated to the revised language and accepted by the compiler's checker.

### L.6 Vectors for the standard library

- [ ] **Goal.** For every method in the language's standard library table,
      there is a file of inputs and expected outputs, generated by running
      the method in a JavaScript engine.
- **Read first.**
  [Core execution](../../specs/compiled-row-runtime/04-core-execution.md),
  the operation library.
- **Files owned.** `runtime/core/oplib/vectors/` and the generator.
- **Rules.** String comparison and sorting are generated with a code point
  comparator and not with the JavaScript engine's `<`
  ([CORE-79](../../specs/compiled-row-runtime/04-core-execution.md#the-operation-library)).
- **Tests.** The generator is deterministic. The vectors include strings
  with characters outside the basic plane, unpaired surrogates, numbers at
  the edges of exact integers, negative zero, and not-a-number. The search
  tokenizer's and the distance arithmetic's vectors are generated from the
  reference implementations of L.2, which are therefore merged first, and
  cover what T-SEARCH-2 lists.
- **Done when.** The operation library of
  [M1](m1-core-foundations.md) can be tested against them in both builds.

### L.7 Plain evaluation of the workloads

- [ ] **Goal.** For each of the four workloads that L.1 wrote, the derived
      values in L.1's source are run as ordinary JavaScript over arrays of
      the rows a viewer may read, and compared with what the hand-written
      plan of that workload returns to the same viewer.
- **Read first.**
  [Verification](../../specs/compiled-row-runtime/14-verification.md), the
  plain-evaluation test.
- **Files owned.** The plain-evaluation harness in `base/pattern-compiler/`.
- **Rules.** The harness supplies string comparison, a table of labels
  per row for reads that require integrity, and wrapper values with a
  reason for unavailable inputs, as Verification says, and nothing else of
  the engine. The plain-evaluation halves of T-VIEW-24 and T-LABEL-29 are
  written here.
- **Out of scope.** The operations of [M6](m6-many-spaces.md) across
  spaces. They have no pattern source in L.1, and M6 holds them with the
  recomputation and paired-worlds tests.
- **Done when.** The hand-written plans of M3, M4, and M5 each agree with
  their source on a generated sequence of events. The check for a workload
  runs as soon as its milestone has the plan, and the package is done when
  the fourth agrees. This holds the hand-written plans to the meaning of
  the source before a compiler exists.

### L.8 The static flow check for handler writes

- [ ] **Goal.** The transition checker reports a handler write that the
      pattern's declarations forbid, at the write, with the read that
      caused it. It runs from `deno task cfcheck` and `cf check` on
      patterns that run on today's runtime.
- **Read first.** Compiler and plan:
  [static flow checking](../../specs/compiled-row-runtime/03-compiler-and-plan.md#static-flow-checking),
  label derivations.
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md#labels-inside-a-function):
  labels inside a function, observations.
  [The correspondence procedure](../../development/cfc-spec-correspondence.md),
  to classify the change before writing it.
- **Files owned.** `base/pattern-compiler/src/flow/` and its tests. The
  wiring in the command that runs the checker.
- **Rules.** The check holds no rule about which label flows to which. It
  takes the flow decision as a parameter (PLAN-86), and the caller passes
  today's runtime's decision. The compiler's own flow check, which asks
  the kernel, is [M7.8](m7-compiler.md)'s. `base/` imports nothing from
  `runtime/` for this. The check tracks, for each write, what influenced
  the value, the destination, and whether the write runs, through helper
  calls. A site gets a static verdict only when none of the conditions of
  PLAN-78's last row holds: no term depends on a row's label, a grant, the
  acting principal, the label of an argument, a time such as an expiry, or
  the ceiling of a sink, and none is `Dynamic`. Any other site compiles and
  keeps its check at run time. A site refused on every path is a compile
  error, and a site refused on some paths is a notice (PLAN-80). One thing
  is staged: for a pattern that was in the tree before the check,
  `deno task cfcheck` prints the error and does not fail until the owner
  has read L.8's record and turns the failure on. For any other pattern,
  and in the check's own tests, the error fails the compile.
- **Tests.** T-PLAN-19 and T-PLAN-20, written first. The three cases of
  T-PLAN-19 are the acceptance test: a public write that happens only when
  a private row exists is reported with both locations, a permitted write
  compiles, and a write whose legality depends on the caller compiles and
  is allowed and refused by today's runtime, caller by caller, as the
  check's influences predict.
- **Out of scope.** What a query reveals, which is L.9. Skipping any check
  at run time, which is [M7.7](m7-compiler.md).
- **Done when.** The three cases pass, the check has run over every pattern
  `deno task cfcheck` compiles, and a record under `docs/history/` counts
  the sites by verdict and lists each site reported as refused, with
  whether a person judged it a real defect.

### L.9 The static flow check for queries, and the site of a refusal

- [ ] **Goal.** The transition checker's flow check covers what a query
      or a view reveals through membership, order, and counts. A refusal
      at run time on today's runtime is explained from the same
      influences.
- **Read first.** Compiler and plan: PLAN-48, PLAN-82, PLAN-84. Labels and
  policy: projections, LABEL-88.
- **Files owned.** `base/pattern-compiler/src/flow/`, and the part of the
  test runner that prints a refusal.
- **Rules.** The explanation of a refusal is shown only to a caller who may
  read what the refusal depends on. In a test that an author runs as the
  acting principal, that is the author.
- **Tests.** T-PLAN-22. For T-PLAN-19's third case, the refusal printed by
  the test runner names the lookup and the write.
- **Done when.** A new record under `docs/history/`, with the metadata
  header and an index entry, lists the sites found in queries and links to
  L.8's record. L.8's record is not edited.

### L.11 The compiler's checker

- [ ] **Goal.** The `compiler` crate reads a bundle, parses its modules,
      resolves every name, types every expression by the language's rules,
      and reports every construct outside the language. It emits no plan.
- **Needs.** L.2, and the Cargo workspace of
  [M0.4](m0-controls-and-floors.md).
- **Read first.** Pattern language: "Types and inference", "Typing rules",
  the standard library table, what is excluded. Compiler and plan:
  "Stages", "The compiler as a function", "Diagnostics", "The checker".
  Core execution: CORE-106.
- **Files owned.** `runtime/core/compiler/`, apart from `src/lower/`,
  `src/flow/`, and `src/bundle/`, which [M7](m7-compiler.md) owns. Until
  M7.10, a bundle is read by a helper in this package's tests.
- **Rules.** A third-party crate parses and resolves scopes and does nothing
  else, and it is pinned to an exact version (PLAN-93). The language's table is
  one table in this crate, and the crate's program prints it (PLAN-5). The
  crate's program also prints the type the checker gives each exported
  declaration, each derived value, and each handler's event and state, as a
  plan type. The checker rejects what its rules cannot type and never
  substitutes a wider type (LANG-99). Each `match` over syntax kinds names
  every kind (PLAN-62). No input makes the crate panic or overflow its stack
  (PLAN-94).
- **Tests.** T-LANG-20 and T-LANG-21, written first. T-LANG-20 compares
  TypeScript's types with the types the program prints, because this
  package emits no plan, and [M7.1](m7-compiler.md) repeats the
  comparison against the types in each emitted plan. T-LANG-4, and the
  compile errors of T-LANG-17. The parts of T-PLAN-1 and T-PLAN-4 that
  need no lowering. T-PLAN-24's generator of arbitrary bytes and its lint.
- **Out of scope.** Lowering, the flow check, bundles from files, and
  compiling in a server, which are M7's.
- **Done when.** L.1's four patterns and L.10's sources pass with no
  report, and T-LANG-20 holds over them and over every fixture, on the
  types the checker prints.

## Gate

- The compiler's checker accepts the four workload patterns and the chat
  extensions, and the types it prints agree with the TypeScript compiler
  on them (T-LANG-20).
- The static flow check passes T-PLAN-19's three acceptance cases,
  T-PLAN-20, and T-PLAN-22, and its records over the tree exist.
- The four workload patterns and the chat extensions of L.10 are written
  in the language with nothing encoded around it, and L.5 has answered
  every finding of their `NEEDS.md` files.
- The census finds no existing pattern that needs something the language, a
  guest frame, or a connector cannot express, or each such case has a
  decision by the owner.
- The owner has accepted the language's definition.
