---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# The language lane

Part of [the implementation plan](README.md). It runs beside milestones 0 to
6 and needs no engine. It settles the pattern language by writing the hardest
existing patterns in it and by checking every existing pattern against it.
The native parser and type checker live in the Rust `compiler` crate.
[M7](m7-compiler.md) owns lowering and static flow analysis.

Specification:
[Pattern language](../../../specs/compiled-row-runtime/02-pattern-language.md),
and the checker part of
[Compiler and plan](../../../specs/compiled-row-runtime/03-compiler-and-plan.md).

## Why this runs early

The language is the part of this design that authors live with, and the part
most easily made too small. A pattern that has to encode a list as a string,
build its own key, or name a helper a certain way so the compiler notices it
is a sign that the language is missing something. Those signs appear when
real patterns are written in it, and they cost nothing to find before a
compiler exists.

## Work packages

L.1 and L.2 start together. L.4 needs L.2. L.5 needs L.1, L.4,
and L.10. L.6 starts with L.2 and generates its search vectors when L.2's
reference implementations are merged. L.10 needs L.1 and L.2. L.7 needs L.1
and, for each workload, the hand-written plan of the milestone that builds it:
[M3](m3-one-vote.md) for the vote, [M4](m4-views-and-demand.md) for the board,
and [M5](m5-rows-and-composition.md) for the room and the Home. L.11 needs L.2 and the Cargo workspace of
[M0.4](m0-controls-and-floors.md), and L.5 needs L.11.

### L.1 Four patterns written in the language

- [ ] **Goal.** Lunch Poll, a FabriChat room with its message rows, Home,
      and Topics exist as source files in the proposed language, each with a
      list of what it needed from the language and what it could not say.
- **Read first.** Pattern language, all of it.
  [Data model](../../../specs/compiled-row-runtime/05-data-model.md):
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
      [the chat extensions workload](../../../specs/compiled-row-runtime/16-chat-extensions-workload.md)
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
  [the pattern language](../../../specs/compiled-row-runtime/02-pattern-language.md).

### L.2 The authoring types

- [ ] **Goal.** `base/pattern-language/` exports the types and functions an
      author imports: the pattern and handler functions, the scope and
      default wrappers, statements, field references, the policy types,
      the `Kept` type, and the search functions with the `Vector` type.
      They are declarations only, except the search functions, which are
      the reference implementations that define a search's result
      ([SEARCH-5](../../../specs/compiled-row-runtime/15-search.md#what-an-author-writes)).
- **Read first.** Pattern language: declarations by type, policy in types.
  [Labels and policy](../../../specs/compiled-row-runtime/08-labels-and-policy.md#policy-representation).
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

### L.4 The rewrite inventory

- [ ] **Goal.** Record the changes each module needs for a rewrite (LANG-79).
      Count uses of encoded keys and lists, missing reference declarations,
      unsupported library members and handlers that take identity, time or
      clearance from an event. Include imported modules.
- **Read first.** The original pattern and its tests under `patterns-legacy/`.
- **Done when.** The inventory covers every original and L.5 can use its
  counts. The language census (PLAN-71 to PLAN-75) checks the rewrites.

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
  [Core execution](../../../specs/compiled-row-runtime/04-core-execution.md),
  the operation library.
- **Files owned.** `runtime/core/oplib/vectors/` and the generator.
- **Rules.** String comparison and sorting are generated with a code point
  comparator and not with the JavaScript engine's `<`
  ([CORE-79](../../../specs/compiled-row-runtime/04-core-execution.md#the-operation-library)).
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
  [Verification](../../../specs/compiled-row-runtime/14-verification.md), the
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

### L.8 and L.9 Static flow checks

[M7](m7-compiler.md) checks handler writes and query disclosures in the
native compiler. Its diagnostics identify the source locations of the
influences and the refused action (PLAN-76 to PLAN-86).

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
  T-PLAN-20 and T-PLAN-22 in the native compiler.
- The four workload patterns and the chat extensions of L.10 are written
  in the language with nothing encoded around it, and L.5 has answered
  every finding of their `NEEDS.md` files.
- The inventory finds no existing pattern that needs something the language, a
  guest frame, or a connector cannot express, or each such case has a
  decision by the owner.
- The owner has accepted the language's definition.
