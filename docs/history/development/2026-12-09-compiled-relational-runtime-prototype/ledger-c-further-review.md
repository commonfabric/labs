---
status: historical
created: 2026-12-09
archived: 2026-12-09
reason: "Ledger of findings from a review of the compiled relational runtime prototype (pull request #10472 at c42dbdfdc6) that ran its own probes, with measured floors and controls; evidence for the lessons record beside it."
---

# Ledger C: findings from a further review of commonfabric/labs#10472

Subject: pull request #10472, "compiled relational runtime", at commit
`c42dbdfdc6` (106 files, 112,739 added lines; package
`runtime/compiled-runtime`).

Part of [the lessons record](lessons.md). Sources, all read in full:

- The review posted as
  [review 6272382330](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6272382330)
  ("the top-level review" below), and the four evidence files its reviewers
  wrote: A (benchmarks), B (compiler), C (virtual machine and CFC), and D
  (runtime, with appendices A, B, and C). The evidence files, a probe log
  for 4,222 topics, and six probe scripts (`attrib.ts`, `compile-one.ts`,
  `control.ts`, `faithful-probe.ts`, `ivm-probe.ts`, `poc-compiler-e2e.ts`)
  were working files of the review and are not in this repository. This
  ledger is their record.
- The follow-up posted as
  [comment 7572264916](https://github.com/commonfabric/labs/pull/10472#issuecomment-7572264916):
  a profile, a hand-written control, and proposed changes.
- The follow-up posted as
  [comment 7572818682](https://github.com/commonfabric/labs/pull/10472#issuecomment-7572818682):
  guidance on the pattern surface.

Conventions in this ledger:

- Paths are relative to `runtime/compiled-runtime/` in the pull request unless
  they start with `docs/`, `patterns/`, `tasks/`, `runtime/`, or `demo/`.
  `patterns/<name>.tsx` with no subdirectory means the package's own six
  rewritten patterns (`runtime/compiled-runtime/patterns/`); `patterns/apps/…`,
  `patterns/examples/…`, and `patterns/system/…` are the repository's existing
  patterns.
- "(ran)" means a reviewer executed something and observed the result;
  "(read)" means source reading only. "verified" and "delegated" are the
  top-level review's marks: verified means the lead reviewer ran or re-read
  it, delegated means a reader did and the lead did not repeat it.
- "Rule" is the general requirement that would have prevented the finding,
  phrased so a specification could state it. Where the sources propose the
  rule, the wording follows them; otherwise it is derived from the finding.
- "Proposed" is the fix or acceptance test the sources propose. "None stated"
  means the sources name the defect and no fix.
- Probe names (P1 to P7, T1 to T4, O1 to O6, C1 to C10, A1 to A10, B1 to B7)
  are local to the evidence section that defines them; each entry says which.

---

## Pattern language and authoring surface

### C-001 The source language is a new relational DSL, not the existing pattern API

- Where: `src/stdlib/pattern-dsl.ts`; the six `patterns/*.tsx`; review-B
  section 1.
- Finding: The DSL has `defineRelation`, `scan().filter().map().leftJoin()
  .aggregate().topK()`, `defineView`, `defineHandler` with declared parameter
  lists, `uiState`, `defineConfClass`, `defineWishRelation`. No existing
  pattern is expressible unchanged. The six shipped patterns are rewrites (276
  KB of new source by the README's count). Counts over the six files (ran,
  grep): 45 relation, statement, and wish declarations; 27 `<cf-each>`; 0 uses
  of `computed(`. The package imports nothing from the existing runner,
  memory, or shell beyond CFC helper functions.
- Rule: The runtime's source language is the existing pattern API
  (`pattern<Input, Output>`, `computed`, `lift`, `handler`, `action`,
  `Writable`, `Cell`, `PerSpace`/`PerUser`/`PerSession`, `Default`, `wish`). A
  pattern reads as ordinary TypeScript. A new name is justified only where
  JavaScript has nothing for the job; the sources name four such cases: a
  statement and its issuer, removing a row from a collection by identity, a
  reference into another space, and labels.
- Proposed: The census is the compiler run on the existing patterns; a
  compiler may fail or fall back to a legacy node that runs, and never drops
  (see C-019, C-034).

### C-002 Every DSL function throws when called, so a pattern cannot run or be unit-tested as TypeScript

- Where: `src/stdlib/pattern-dsl.ts:20-24` (`forbidDirectHostExecution`).
- Finding: `pattern-dsl.ts` is types only. A pattern exists only as compiler
  input (read).
- Rule: A pattern's source is executable as plain JavaScript over arrays of
  the rows a viewer may read, and that execution defines the value the engine
  must return.
- Proposed (syntax.md): a compiler test that runs the source as plain
  JavaScript over arrays of the rows a viewer may read and requires the engine
  to return the same value.

### C-003 `pattern()` takes no arguments

- Where: `src/stdlib/pattern-dsl.ts:803-807`; all six shipped files use
  `pattern(() => {`.
- Finding: A pattern cannot be instantiated with inputs, and a sub-pattern
  cannot take arguments (read).
- Rule: A pattern is declared as `pattern<Input>((input) => …)` and can be
  instantiated with inputs.
- Proposed: as the rule (syntax.md, table "Types declare things").

### C-004 A per-row sub-pattern with its own state cannot be expressed or represented

- Where: `src/types.ts:951-982` (`PlanBundle`); `demo/ui-html.ts:1254`,
  `:1349`; review-B section 7.
- Finding: A bundle is one flat set of relations, operators, functions, and
  surfaces for one pattern module. A row template is a `repeat` node over a
  named view; its children may read row fields and dispatch a module-level
  handler with row fields as arguments. There is no pattern instance, no
  per-row state other than relation rows keyed by the row id and client
  `uiState` strings, and no per-row handler closure. `<Child item={row} />` is
  emitted as an element with tag `Child` (seen for `<Counter />`). The demo
  client scopes input bindings per row with a `data-repeat-scope` attribute,
  which is DOM bookkeeping and not row state. FabriChat message rows own
  state, so the existing room pattern needs this (read).
- Rule: The plan format represents a sub-plan applied per row, with that row's
  own state and handlers, and a pattern can pass arguments to it.
- Proposed: a sub-plan applied per row, tested in the room workload (review,
  table "Where this session's plan differs").

### C-005 Handlers have no arrays or objects; lists are newline-joined strings

- Where: `src/stdlib/pattern-dsl.ts:117`, `:700-710`; `src/compiler/lower.ts:
  1802-1904` (`for..of` iterates a string split on a separator), `:1465-1490`
  (object patterns only, no array patterns); example at
  `patterns/lunch-poll.tsx:857-880` (`resetVotes`).
- Finding: `Rel.keys(prefix, limit)` returns a `"\n"`-joined string, iterated
  with `strSplitCount` and `strSplitAt`. `regexExtractAll` also returns a
  `"\n"`-joined string. The existing `resetVotes` loops over `votes.get()`;
  the rewrite loops over `strSplitAt(keysNl, "\n", i)` and calls
  `Votes.delete(vk)` per key (read). syntax.md: the string-encoded lists and
  the per-key `has`/`get` loops in the six patterns exist because the language
  lacks arrays and records.
- Rule: Handlers support arrays and records. A read of a collection yields an
  array iterated with `for … of`.
- Proposed: support arrays and records in handlers; syntax.md names this the
  first thing to add to the compiler.

### C-006 Literal key limits truncate work without an error

- Where: `patterns/lunch-poll.tsx:868` (`Votes.keys("", 5000)`); literal
  limits of 2,000 and 5,000 elsewhere in the apps; `src/stdlib/pattern-dsl.ts:
  327-328` (`maxFuel <= 50_000`); `rust/verifier.rs` (`relation_keys` limit ≤
  10000).
- Finding: A reset of more than 5,000 votes silently leaves the rest (read).
- Rule: An operation over a collection covers the whole collection or fails
  with an error. A literal limit never silently shortens it.
- Proposed: none stated beyond replacing the string-list idiom
  (C-005).

### C-007 The DSL invents function names where JavaScript has a method

- Where: `src/stdlib/pattern-dsl.ts:654-744`; syntax.md section 1.
- Finding: `strTrim`, `strToLower`, `i64ToUtf8`, `utf8ToI64`, `strSplitCount`,
  `strSplitAt`, `strGraphemeAt`, `strCodepointSlice`, `strIndexOf`,
  `strReplaceAll`, `regexMatch`, `regexExtract`, `regexExtractAll`, `isNull`,
  `viewCount` (read).
- Rule: The compiler maps the standard methods it supports to the VM's pinned
  operations and rejects the ones it does not with a compile error.
- Proposed (syntax.md): `s.trim()`, `s.toLowerCase()`, `s.indexOf(x)`,
  `s.replaceAll(a, b)`, `s.split(" ")` with a loop over the array,
  `[...body].slice(0, 140).join("")`, `re.test(s)`, `s.match(re)`,
  `s.matchAll(re)`, `String(n)`, `Number(s)`, `x === undefined` or
  `x == null`, an array iterated with `for … of`, `rows.length`.

### C-008 A derived value is a `defineView` operator chain, not an ordinary expression

- Where: `src/stdlib/pattern-dsl.ts:458-532`, `:570-590`, `:798`;
  `patterns/lunch-poll.tsx:351-366` and `:1122`; existing form at
  `patterns/apps/lunch-poll/main.tsx:1435-1442`.
- Finding: The existing pattern writes `computed(() => votes.filter(…))` and
  `computed(() => todaysVotes.length)`. The rewrite writes
  `defineView("rankedOptionsView", { params: [{ name, kind, systemBinding }…]
  }, ({…}) => scan(Votes).filter(…)…)` and `viewCount(rankedOptionsView)` in
  JSX. `computed` is declared and used 0 times in the six files. Query chains
  are a fixed method list: `scan`, `from`, `filter`, `map`,
  `join`/`innerJoin`, `leftJoin`, `withAspect`/`withAspects`,
  `aggregate`/`count`/`sum`/`clearedAggregate`/`clearedCount`, `distinct`,
  `topK`, `orderBy`/`sort`, `limit`/`slice`, `get` (ran, grep).
- Rule: A derived value is an ordinary expression over collections and means
  what that expression means as JavaScript. The compiler recognizes shapes and
  gives them a better evaluation: a `filter` on a field becomes an index
  lookup, `.filter(…).length` inside a `map` becomes a maintained count,
  `toSorted(…).slice(0, k)` becomes a window. A derived value it cannot
  recognize is recomputed, with a diagnostic when the collection has no bound.
- Proposed (syntax.md): `topics.filter(f).map(g).toSorted((a, b) =>
  b.lastActivitySeq - a.lastActivitySeq).slice(0, 50)` in place of
  `scan(Topics).filter(f).map(g).topK("lastActivitySeq", "desc", 50)`.

### C-009 Relation, handler, and view declarations repeat in runtime objects what TypeScript types can say

- Where: `src/stdlib/pattern-dsl.ts:270-275`, `:294-315`, `:397-406`;
  `src/types.ts:82-91`.
- Finding: Columns are scalars only (`bool`, `i64`, `f64`, `decimal128`,
  `utf8`, `bytes`, `cap`, `crdtText`); a row has no nested object or array.
  Column kinds are string literals. Handler parameters are declared twice:
  once as a manifest array with `kind` and `systemBinding`, once as the
  destructured callback parameter. The `i64` versus `f64` distinction is
  visible in source. A reference to another row is a `utf8` column holding
  that row's key (read).
- Rule: Types declare things. An interface declares a row and the compiler
  derives columns and stable identifiers from it; a field typed as another row
  type is a reference to that row; `handler<Event, State>(fn)` reads the
  parameter and result types from its type arguments.
- Proposed: as the rule (syntax.md).

### C-010 Authors assign numeric relation and label-class identifiers by hand

- Where: `patterns/lunch-poll.tsx:59`, `:80`, `:97`, `:113`, `:129`
  (`relationId` 19 to 23); `patterns/topics.tsx:40`
  (`defineConfClass(1, ["team-eng"])`); `src/stdlib/pattern-dsl.ts:139-144`.
- Finding: as stated (read).
- Rule: The system derives stable identifiers for relations, fields, and label
  classes. An author writes none.
- Proposed: derive from the row interface (syntax.md).

### C-011 Row identity is a string the pattern or the client supplies

- Where: every relation's `primaryKey` in the six patterns (`voteKey`,
  `memberKey`, `counterKey`, `shortName`, `principalDid`);
  `patterns/lunch-poll.tsx:809`.
- Finding: Lunch Poll builds `callerDid + ":" + optionId`, accepts an
  `overrideVoteKey` argument, and then asserts the two match. syntax.md calls
  this an anti-pattern (read).
- Rule: The system mints identity. (1) A row gets an opaque identifier from
  the system when it is created; an author declares no key column and builds
  no key. (2) A value a person or a client can type (a name, a number, a DID
  string, a concatenation of them) is never an identity; a natural key such as
  a topic number resolves to a row through a relation that someone owns. (3) A
  handler reaches a row through a reference it was given, or by finding it
  among rows it may read, with both sides of each comparison being references
  and not strings. (4) "At most one per voter per option" needs no composite
  key: the handler looks before it writes, which is safe because a space's
  handlers run one at a time, and the compiler turns the lookup into an index.
- Proposed (syntax.md): the `rate` handler sketch, which uses only `Statement`,
  `issuer`, and `remove` beyond JavaScript and TypeScript:
  `ratings.find((r) => r.issuer === issuer && r.flavor === flavor)`, then
  `push`, `remove`, or assign.

### C-012 More than 60 bot review findings, most of them missing authorization checks in the six rewritten patterns

- Where: the pull request's review comments; review "Scope and repository
  conventions"; syntax.md section 2.
- Finding: The review bots left more than 60 findings, most of them missing
  authorization checks in the six rewritten patterns. syntax.md attributes a
  class of them to handlers that trusted a caller-supplied key or flag. The
  review says they are not worth fixing one by one if the patterns are not
  carried forward.
- Rule: A handler never takes an identity or an authorization fact from a
  caller-supplied string or flag (see C-011).
- Proposed: system-minted identity removes the class.

### C-013 Scope is given by which relation a row is in

- Where: `src/stdlib/pattern-dsl.ts:147-191` (`ownerColumn`,
  `recipientColumn`, per-user partitions); syntax.md (".uhot partitions").
- Finding: Whether a value is per space, per user, or per session follows from
  the relation it is stored in and that relation's routing declarations
  (read).
- Rule: Scope is a type wrapped around the field's type, as `PerSpace<…>`,
  `PerUser<…>`, and `PerSession<…>` do today.
- Proposed: as the rule (syntax.md).

### C-014 Label and routing declarations are a long per-relation list, and every shipped relation opts out of the restrictive default

- Where: `src/stdlib/pattern-dsl.ts:139-191`, `:265`; `src/types.ts:33`; the
  six patterns; review-B sections 1.2, 6, 8.
- Finding: Per relation an author sets `skipPolicy`,
  `writeAuthorizedPrincipals`, `stampAuthoredByCaller`,
  `stampRepresentsCaller`, `ownerColumn`, `recipientColumn`,
  `sharedPartitionMaxExistenceConfId`, and `declaredConfId`; per operator
  `rowMode`; per aspect `acceptScope`. `skipPolicy` defaults to `"forbidden"`
  (`defineWishRelation` defaults to `"audited"`). All 40 owned relations in
  the six files declare `skipPolicy: "audited"`; none uses `"forbidden"`. 40
  declare `writeAuthorizedPrincipals: ["*"]`. `rowMode: "cleared"` appears
  once (`patterns/fabrichat-room.tsx`) and `rowMode: "fail"` twice, so the
  `fail` path is barely exercised by the shipped apps (ran, grep).
- Rule: The shipped examples exercise the restrictive defaults, and each label
  declaration an author may write has a test for each of its values. An
  example set in which every relation opts out of a default is evidence the
  default is unusable or untested.
- Proposed: none stated.

### C-015 Authors must learn fuel limits, capability handles, and statement and aspect declarations

- Where: `src/stdlib/pattern-dsl.ts:327-328` (fuel), `:602-633` (`mintCap`,
  `capEq`, `capNarrow`, `capHandleId`), `:468-476` (`defineStatement`,
  `withAspect(stmt, { acceptScope, rowMode, cardinality })`).
- Finding: These are listed in review-B section 1.2 as things an author has to
  learn that the existing API does not ask for (read).
- Rule: Machinery that exists for the executor (fuel, capability handle
  operations) is not part of what an author writes. syntax.md keeps a
  statement and its issuer as a justified new name.
- Proposed: none stated beyond syntax.md's list of justified names.

### C-016 A cross-space read re-declares the foreign view's columns, and a pattern file patches the DSL's types

- Where: `src/stdlib/pattern-dsl.ts:241-291` (`defineWishRelation(name, {
  spaceAlias, viewName, primaryKey, columns })`); `patterns/lunch-poll.tsx:
  33-40` (`declare module` patching `DefineWishRelationSpec`).
- Finding: The existing API is `wish({ query })` returning a cell. The DSL
  requires the consumer to restate the provider's columns. One pattern file
  extends the DSL's type from inside the pattern (read).
- Rule: A reference into another space is typed by what it refers to; the
  consumer does not restate the provider's schema. A pattern file does not
  modify the language's type declarations.
- Proposed: none stated; syntax.md lists "a reference into another space" as a
  name worth adding.

### C-017 UI state is client-local string slots, and events can only reference a declared handler

- Where: `src/stdlib/pattern-dsl.ts:363-394` (`handlerRef({ arg: expr }, {
  clearUiState, setUiStateAfter })`), `:747-761` (`uiState`, `bindUiState`,
  `setUiState`), `:768-782` (`<cf-each view key params empty>`);
  `src/compiler/lower.ts:5652-5663`.
- Finding: The existing API uses cells (`Writable.of`, `PerSession`) with
  `$value` binding, `items.map((item) => <Sub item={item} />)`, and
  `onClick={stream}` or any closure. In the DSL, input and change events can
  only bind a `uiState` key (read).
- Rule: UI state is cells with scope wrappers, lists render through `map` over
  a collection, and an event binds to a stream or closure, as in the existing
  API.
- Proposed: none stated beyond C-001.

### C-018 Authorization is a fixed menu of host checks, each added for a need of the six demo patterns

- Where: `src/types.ts:880-911` (`HandlerManifest`: `trustedSurface`,
  `requiredIntegFloor`, `requiredClearanceConfId`, `authoredByTupleChecks`,
  `ownerKeyParam`), `:108`, `:138`, `:144` (`RelationSchema`: per-column
  `requiredIntegFloor`, `ownerPrincipalSlot`, `stampRepresentsCaller`,
  `recipientPrincipalSlot`); applied at `src/runtime/plan-bundle-runtime.ts:
  996-1010`, `:1038-1067`, `:1213-1236`.
- Finding: The runtime applies these without reference to relation names, so
  they are generic in form. A pattern that needs a different rule (the
  review's example: "any admin may delete") has to express it in handler code
  or the menu has to grow (read).
- Rule: An authorization rule is expressed in pattern code or label policy
  that the compiler lowers and the verifier checks. The host does not grow one
  declarative check per application need.
- Proposed: none stated.

---

## Compiler and plan format

### C-019 There is no "unsupported construct" diagnostic; unsupported code is replaced silently

- Where: `src/types.ts:268-274` (`CompileDiagnostic.code` has six values:
  `UNINDEXED_SCAN`, `UNBOUNDED_RESULT`, `LEGACY_COMPARTMENT`,
  `REACTIVE_WRITE_FORBIDDEN`, `NON_INCREMENTAL_FALLBACK`,
  `UNSAFE_SKIP_POLICY`); fallthrough sites in `src/compiler/lower.ts` listed
  in C-020 to C-025.
- Finding: A construct the compiler does not know becomes `null`, an empty
  string, a slot numbered by hashing a property name, the left operand, a
  call on the wrong relation, or a constant, with `diagnostics: []`. A
  zero-error compile therefore says nothing about correctness (read; verified
  for the counter).
- Rule: Any construct the compiler does not lower is an error diagnostic or a
  legacy node that runs. There are no silent placeholders.
- Proposed: replace every silent fallthrough with an error diagnostic or a
  legacy node; add a corpus test over `patterns/` asserting zero silent
  placeholders remain (review brief item 5; followup2 "Compiler" item 1).

### C-020 Unknown statements, identifiers, expressions, calls, and property reads lower to nothing, `null`, or `""`

- Where: `src/compiler/lower.ts:1646` (unknown statement kind: `return
  undefined;`, statement omitted), `:2292` (unknown identifier: `const_null`),
  `:2324` (unknown expression kind: `const_null`), `:4217` (unknown call:
  `const_null`), `:2716` (property on a non-tuple value: `""`).
- Finding: Not handled and therefore hitting these sites: arrays (literals,
  `map`/`filter`/`reduce`/`sort`/`join`, element access), object values,
  closures and arrow functions as values, `switch`, `try`/`catch`, `for..in`,
  `typeof`, `new`, spread, optional chaining as such, `Math.*`, `JSON.*`,
  `Number()`, `toUpperCase`, `padStart`, `split`, `async`/`await`. Corpus
  totals at these sites: call to null 1,934; unknown identifier to null 1,141;
  property on non-tuple to `""` 1,097; expression kind to null 642; statement
  dropped 14 (ran).
- Rule: as C-019.
- Proposed: as C-019.

### C-021 An unknown column on a tuple is mapped to slot `hash(name) % 64` with type `utf8`

- Where: `src/compiler/lower.ts:1218-1226`.
- Finding: 2,076 occurrences over the corpus, the largest single site. In the
  counter, `value` hashes to slot 49 and `increment` emits `tuple_get
  slotId=49` (ran).
- Rule: A field reference that does not resolve against a declared schema is a
  compile error. The compiler never guesses a storage location.
- Proposed: as C-019.

### C-022 An unknown binary operator returns its left operand

- Where: `src/compiler/lower.ts:3335` (`return lhs`). Supported operators
  (`:2935-3336`): `= += -= *= /= %=`, `+ - * / %`, `< <= > >=`, `== === !=
  !==`, `&& || ??`.
- Finding: Not counted by the instrumented drop counter, so the corpus drop
  totals are a lower bound (read).
- Rule: as C-019.
- Proposed: as C-019.

### C-023 A method call on an unknown receiver is applied to the first declared relation

- Where: `src/compiler/lower.ts:4201-4205`
  (`relationsByName.values().next().value`).
- Finding: Not counted by the drop counter. Listed in review-B section 8 under
  "looks written to make the six apps pass" (read).
- Rule: A call whose receiver does not resolve is a compile error; the
  compiler never substitutes a different target.
- Proposed: as C-019.

### C-024 `Date.now()` with no event binding lowers to a fixed constant

- Where: `src/compiler/lower.ts:3923-3951` (constant `1_765_000_000 * 1000` at
  `:3944-3950`).
- Finding: as stated (read).
- Rule: Time reaches pattern code only through a system-bound parameter. A
  clock read with no binding is a compile error.
- Proposed: as C-019.

### C-025 Unrecognized JSX values and event attributes are dropped

- Where: `src/compiler/lower.ts:6176` (unrecognized JSX value expression
  becomes the literal `""`), `:5665-5667` (an `on*` attribute other than
  click, submit, input, or change is dropped), `:5809-5823` (an event handler
  with a block body: only the first statement is read).
- Finding: In the counter, the `style={{…}}` object attribute became `""` and
  `<Counter />` became an element with tag `Counter` (ran).
- Rule: as C-019; this applies to the UI surface as much as
  to function bodies.
- Proposed: as C-019.

### C-026 An object literal evaluates its properties and returns the last one

- Where: `src/compiler/lower.ts:2311-2321`.
- Finding: Object values are not supported; the literal's value is the last
  property's value (read).
- Rule: as C-019; and handlers support records
  (C-005).
- Proposed: as C-019.

### C-027 A local helper with an early return is not inlined and its call lowers to `null`

- Where: `src/compiler/lower.ts:3442-3510` (`#tryInlineLocalFunction`),
  `:3450-3473`.
- Finding: Helpers are inlined only when the single `return` is the last
  statement. In the counter, `ordinalDisplay` (`ordinal(value.get())`, where
  `ordinal` has early returns) emits `const_null, ret` (ran).
- Rule: as C-019. A function call the compiler cannot inline
  or compile is an error.
- Proposed: as C-019.

### C-028 Existing pattern files compile with zero diagnostics into bundles that do nothing

- Where: `patterns/examples/counter/counter.tsx` and four other existing
  files; `scripts/compile-one.ts`; `src/runtime/plan-bundle-runtime.ts:
  961-966`. Verified for the counter.
- Finding: Counter: 0 diagnostics, 0 legacy nodes, 4 functions, 0 handler
  manifests, 0 views. `increment` (`value.increment(1)`) emits `load_arg,
  load_arg, tuple_get slotId=49, const_null, const_null, ret`, with no write.
  `decrement` emits `const_null, const_null, ret`. `displayName` returns
  `"Counter: " + ""`. The JSX carries `onClick: { kind: "dispatchHandler",
  handlerName: "decrement" }` while `bundle.handlers` is empty, and
  `PlanBundleRuntime.dispatchHandler` throws `Unknown handler` for a name with
  no manifest. Per file (functions / handlers / views / error diagnostics /
  silent drops): counter 4/0/0/0/2; `patterns/examples/todo-list/todo-list.tsx`
  11/0/0/0/10; `patterns/apps/lunch-poll/main.tsx` 32/0/0/0/183;
  `patterns/apps/topics/main.tsx` 4/0/0/1/44 (the one error is
  `REACTIVE_WRITE_FORBIDDEN` for `crossrefTable` at line 380, a `Map.set`
  inside a `computed`); `patterns/system/fabrichat/room.tsx` 61/0/0/0/192; the
  six rewritten patterns 117/51/33/0/0 (ran).
- Rule: A source file either compiles to a bundle whose behavior matches the
  source or fails with an error. A UI action that names a handler with no
  manifest is a compile error.
- Proposed: either reject existing-API input outright or lower it properly
  (review-B section 8).

### C-029 Over the 289-file census corpus the real lowering produces no dispatchable handler and no view

- Where: reviewer's `agent-B/corpus.ts` with an instrumented copy of
  `lower.ts` (a counter at six fallthrough sites); delegated.
- Finding: `filesCompiled: 289, threw: 0, errFiles: 10, filesWithFns: 205,
  cleanWithFns: 8, totalFns: 1508, fnsThatOnlyLoadArgsAndReturnNull: 90,
  totalDrops: 6904, totalHandlers: 0, totalViews: 0, totalLegacy: 6`. Dropped
  node kinds: ArrayLiteral 310, ElementAccess 133, New 94, TypeOf 73,
  ArrowFunction 13, TryStatement 11, Jsx 11, NonNull 7, FunctionDeclaration 2,
  Delete 1, Switch 1. The 8 files with functions and zero drops have 1 to 2
  functions each (for example `patterns/examples/image/image.tsx`). Zero drops
  is a lower bound on wrongness: the unknown-operator and first-relation
  fallbacks are not counted. The six shipped patterns have 0 drops.
- Rule: The compiler's coverage claim is the result of running the compiler
  over the corpus and counting units that lower with no error and no
  placeholder, per module and per callback.
- Proposed: a corpus test asserting zero silent placeholders; the census
  reports what that run compiles (review brief item 5).

### C-030 A half-implemented path for existing-API input emits functions with no manifests

- Where: `src/compiler/lower.ts:8690-8745` (`CF_TRANSPARENT_WRAPPERS`,
  `registerCfFieldRelation`, branches for `handler`/`action`/`computed`).
- Finding: This path is why existing files produce functions and no handler or
  view manifests (read).
- Rule: An input form is either fully supported or rejected. No partial path
  emits output for a form the compiler does not implement.
- Proposed: reject existing-API input outright or lower it properly (review-B
  section 8).

### C-031 A pattern written in the DSL with ordinary TypeScript also compiles cleanly and does nothing

- Where: reviewer's `agent-B/bakery-novel.tsx`; delegated.
- Finding: Used in a `.filter`: `["open", "baking"].includes(o.status)`,
  `o.item.toUpperCase()`, `o.id.padStart(8, "0")`, a helper with early
  returns, a `switch`, `Math.max`, `o.item.split(" ")[0]`; in a handler:
  `items.split(",").map(…).filter(…)`, `for (const p of parts)`, array
  destructuring, `try { Orders.set(…) } catch {}`. Result: 0 diagnostics, 0
  legacy nodes, the Rust verifier accepted all three functions, 13 silent
  drops. `addMany("baguette:3, rye:2")` returned `0` and wrote nothing
  (`declaredWriteRelations` was empty because the `try` block was omitted).
  After seeding one open order through a plain handler, the `priced` view
  returned `[]`; the expected row had `total=100`. The filter predicate
  lowered to `null` (ran).
- Rule: as C-019. The supported subset is defined by a
  written list, and everything outside it is rejected.
- Proposed: as C-019.

### C-032 The legacy fallback is a record that nothing executes

- Where: `src/types.ts:610-621` (`LegacyCompartmentNode` carries no source
  text or code); `src/compiler/census.ts:301-378` (deny-list);
  `src/compiler/lower.ts:7144-7202`, `:7228-7235`;
  `src/runtime/plan-bundle-runtime.ts:3639-3649`;
  `test/runtime/plan-bundle-runtime.test.ts:233-258`.
- Finding: A deny-listed construct (`async`/`await`, `Math.random`, `eval`,
  `new Function`, timers, `Proxy`, `new Promise`, `__proto__`, `class
  extends`, dynamic `import`, and `Date.now` in a reactive callback) yields a
  `LegacyCompartmentNode` and a `LEGACY_COMPARTMENT` diagnostic with severity
  `cost-opt-in`; no SSA function is emitted (ran, probes 3h and 3i).
  `PlanBundleRuntime.create` throws when `legacyNodes.length > 0` unless
  `strictWasmIsolation: false`; with `false` the nodes are ignored, and the
  only test of that path asserts `relaxed.planHash` and nothing else. A grep
  for `Compartment`, `SES`, `lockdown` in `src/` finds only the type, the
  census counters, and the diagnostic text (read).
- Rule: A legacy node carries the code it stands for and an executor runs it,
  with tests that check its result. A fallback that does not run is reported
  as a failure to compile.
- Proposed: "a legacy node that runs" (review brief item 5; plan table "Source
  language").

### C-033 The compiler's reactive-write check misses `delete` and `remove`

- Where: `src/compiler/census.ts:35` (mutation list is `set`/`push`/`update`/
  `send`); `src/compiler/lower.ts:7216-7227`; `:4560-4565` (error when a
  handler writes to a wish relation).
- Finding: `T.delete(r.id)` inside a `.filter` kernel gives no compiler
  diagnostic (probe 3g). The Rust verifier rejected the bundle with
  `KernelMutationForbidden` (ran). The compiler therefore reports a clean
  compile for a bundle the verifier refuses.
- Rule: Every mutation form is in the compiler's reactive-write check, and the
  verifier remains the authority (see "What to keep").
- Proposed: none stated beyond keeping the verifier's check.

### C-034 "95.79% of existing pattern callbacks lower" is a syntactic deny-list that never calls the compiler

- Where: `src/compiler/census.ts:20-32`, `:301-378`, `:384-411`, `:417-452`,
  `:457-526`, `:585-587`, `:615-630`, `:710-714`, `:727-729`;
  `src/compiler/lower.ts:7215`.
- Finding: The unit is one entry per call to `computed`, `lift`, `derive`,
  `handler`, `action`, plus one per `pattern(…)` body that has no nested
  callbacks or was itself flagged; not modules. The corpus is `.ts`/`.tsx`
  under `patterns/{system,product,apps,examples,showcase}`, excluding tests,
  `tools/`, and iframe guests; `patterns/dev` is not scanned.
  `classifyCallback` walks syntax with three checks (legacy deny-list,
  reactive write, local loop or `try` or `let` reassignment) and otherwise
  returns `direct-lowered`: the default, with nothing that has to be
  recognized. It does not call `compilePatternSource` or `SsaEmitter`; the
  dependency runs the other way. Run (ran): `filesScanned: 289`, entries 2,114
  = direct-lowered 1,951 + pure-local-loop-ssa 74 + reactive-write-refactor 23
  + legacy-compartment 66; `loweredPercentage: 95.79`; kinds: computed 1,296,
  handler 514, action 163, lift 71, pattern 70; reasons: date-now 60,
  local-loop 56, cell-set-in-reactive 22, local-let-reassignment 12,
  math-random 6, try-catch 6, cell-push-in-reactive 1. With the real lowering:
  8 of the 205 files that produce any function do so without a silent drop,
  and no file yields a dispatchable handler or a view.
- Rule: A coverage figure counts a unit only when the real lowering compiles
  it with no error, and is reported per module as well as per callback.
- Proposed: make the census run the real lowering (review-B section 8;
  followup2 "Compiler" item 1).

### C-035 The census test pins the heuristic's verdicts on code the emitter cannot lower

- Where: `test/compiler/census.test.ts:19`, `:41`, `:103-109`, `:122-123`,
  `:229-244`.
- Finding: `items.get().filter((x) => x.active).length` is expected to be
  `direct-lowered`; `try { return JSON.parse(x) } catch { return null }` is
  expected to be `pure-local-loop-ssa`. The corpus test asserts only
  `filesScanned >= 150` and `90 <= loweredPercentage <= 100` (read).
- Rule: A test of a coverage classifier checks its verdict against the result
  of compiling and executing the same input.
- Proposed: none stated beyond C-034.

### C-036 The compiler's test for existing-API input never executes a function

- Where: `test/compiler/lower.test.ts:281-432`.
- Finding: It asserts relation names, operator kinds, `functions.length >= 2`,
  and that the verifier accepts each function. It never runs a function or
  checks a value (read).
- Rule: A compiler test executes the compiled output and compares it with the
  source's meaning.
- Proposed: the run-as-plain-JavaScript comparison in C-002.

### C-037 One test covers unsupported constructs

- Where: `test/compiler/lower.test.ts:253-279` (`Math.random` in an `action`
  yields one legacy node).
- Finding: No test feeds an array literal, `switch`, `try`, closure, or
  unknown method and asserts a diagnostic (read).
- Rule: Each construct outside the supported subset has a test asserting the
  error or the legacy node.
- Proposed: the corpus test in C-019.

### C-038 The purity test is a list of 44 forbidden identifiers

- Where: `test/purity-gate.test.ts:14-60`, `:41-48`, `:67-80`, `:105-115`,
  `:117-140`, `:142-156`, `:158-181`.
- Finding: Four tests: (1) `src/patterns` and `src/slices` must not exist; (2)
  no file under `rust/`, `src/`, `demo/server.ts`, `demo/ui-html.ts` contains
  any of 44 literal tokens, checked with `content.includes(token)`; (3)
  `demo/seed.ts` contains none of 12 tokens; (4) every `patterns/*.tsx`
  compiles with no error diagnostics and no legacy nodes. It can be satisfied
  while app knowledge sits in the runtime under another name. It does not
  cover `benchmarks/` (for example `benchmarks/lunch-poll-slice.ts`, 1,682
  lines) and checks `demo/seed.ts` (1,321 lines) for 12 tokens only. Test 4
  passes for a bundle full of silent drops, because drops are not diagnostics.
  The list names the removed hooks: `is_single_emoji`, `adminMetaCheck`,
  `spaceAccessCheck`, `representsCallerCheck`, `companionProfileSlots` (read).
- Rule: "No application knowledge in the runtime" is tested by compiling and
  running an application the authors did not write, not by a name deny-list.
- Proposed: none stated; the bakery pattern in "What to keep" is such a test.

### C-039 The supported syntax and feature set equal what the six rewritten patterns use

- Where: `git show --stat 085bf95e96`; `src/compiler/lower.ts:124-140`
  (`CF_KNOWN_UI_TAGS`, 15 tags including `cf-profile-badge` and
  `cf-message-input`); `test/purity-gate.test.ts:41-48`.
- Finding: 0 drops in the six files against 6,904 elsewhere. The commit that
  removed host-side application code deleted
  `src/patterns/{fabrichat,lunch-poll,profile-home,topics}.ts` (9,418 lines)
  and in the same commit added about 3,500 lines to `lower.ts` and about 3,500
  to `src/ivm/demand-ivm.ts`. The replacements for the removed hooks are
  declarative features with generic names, each used by one or two of the six
  apps: `strGraphemeCount`/`strGraphemeAt`, `ownerKeyParam`,
  `authoredByTupleChecks`, `stampRepresentsCaller`, `systemBinding:
  "tzOffsetMin"`, `regexExtractAll` returning a `"\n"`-joined string,
  `string_agg`. A grep of `src/` for app words (`topic`, `vote`, `lunch`,
  `fabrichat`, `reaction`, `comment`, `crossref`, `backlink`, `thread`,
  `mention`) finds 0 hits each, so the tailoring is in the feature set and not
  in names. Whether the features are the right primitives is recorded as a
  design question (ran, read).
- Rule: A primitive is admitted on a stated general need, with a test from
  outside the demo applications. The supported language is specified before
  the examples are written against it.
- Proposed: none stated.

### C-040 The plan hash covers the file name and diagnostics, is canonical only for this compiler, and is never recomputed

- Where: `src/compiler/lower.ts:9133-9154` (`planHash =
  blake3(JSON.stringify(payload))`, bigints written as `"<n>n"`);
  `src/runtime/plan-bundle-runtime.ts:833`, `:1357`, `:2431`;
  `src/runtime/space-host.ts:649`; `src/types.ts:950`.
- Finding: The payload includes `patternName` (default: the file basename) and
  `diagnostics` (which contain the file path). The same source compiled as
  `a/bakery.tsx` and `b/other-name.tsx` gives different hashes; adding a
  trailing comment does not change the hash (ran). Canonical form is
  `JSON.stringify` property insertion order. Neither the runtime nor
  `SpaceHost` imports `blake3`; they copy `bundle.planHash` and use it as an
  identity. The doc comment says "Signed"; there is no signature field (read).
- Rule: A plan's identity is a hash of what executes, in a canonical encoding
  defined independently of any one compiler, and the loader recomputes it
  before trusting it. File paths and diagnostics are outside the hashed
  payload.
- Proposed: exclude file paths and diagnostics from the hashed payload, add a
  format version, verify `planHash` on load (review-B section 8; followup2
  "Compiler" item 2).

### C-041 The bundle has no format version and no compiler version, and the execution profile is a placeholder

- Where: `src/types.ts:951-982`; `src/compiler/lower.ts:75-76`
  (`executionProfileCid` default `blake3:00…01`).
- Finding: Versioning fields are `pieceCodeEpoch`, `executionProfileCid`,
  per-relation `descriptorId`, per-column `fieldUid`. The plan's
  `execution_profile_cid`, `UnicodeDataHash`, and `TzdbSnapshotHash` pins
  (`docs/plans/compiled-relational-runtime.md:384-394`) are not implemented in
  the VM; `executionProfileCid` is a string on the bundle (read).
- Rule: A bundle states its format version and the execution profile it was
  compiled for, and the executor refuses a profile it does not implement.
- Proposed: add a format version (review-B section 8).

### C-042 `checkClearedPolicy` ignores plain relations

- Where: `src/compiler/lower.ts:7289-7317` (inspects the base relation only
  when `tableKind === "statement"`, `:7296-7298`), `:7885-7895`.
- Finding: Probe 3a: a plain relation with `skipPolicy: "forbidden"` and
  `aggregate({ rowMode: "cleared" })` gives no diagnostic and emits
  `aggregate(cleared)`. Probes 3b and 3c (statement, and `withAspect` on a
  forbidden statement) give `UNSAFE_SKIP_POLICY` (ran).
- Rule: A `cleared` read over any relation whose skip policy forbids skipping
  is a compile error, whatever the relation's kind.
- Proposed: `checkClearedPolicy` should cover plain relations (review-B
  section 8).

### C-043 Static taint is computed at 107 places and never read

- Where: `src/compiler/lower.ts:194` (`SsaBinding.isSecretOrTuple`).
- Finding: Set and propagated at 107 places; a grep for any condition that
  reads it returns nothing, and no other file refers to it. The compiler
  therefore derives no output label for a view or handler and cannot report
  "this view's rows will carry class X" (ran, grep).
- Rule: Analysis the compiler performs is either consumed by a check or
  removed. If the specification wants static output labels, the compiler
  emits them and the verifier checks them.
- Proposed: use or delete `isSecretOrTuple` (review-B section 8).

### C-044 The lowering runs the map on every row before `topK` and the filter after the left join

- Where: `src/compiler/lower.ts` (query lowering, `:7447-8232`); followup2
  "Read path" item 2 and profile.
- Finding: In the profiled first `activeTopicsWindow` read at 4,222 topics the
  map ran on all 4,222 rows before `topK` kept 50 (about 40 ms attributed to
  the view engine, on top of two VM calls per row).
- Rule: When a window's sort key is a column the projection passes through
  unchanged, the window is taken before the projection; a filter is applied
  before a join it does not depend on.
- Proposed: reorder operators in `lower.ts`: take the top K before the map
  when the `topK` key is passed through unchanged (`lastActivitySeq:
  r.lastActivitySeq`), and apply the filter before the left join, so the map
  and the join run on 50 rows. The hand-written control with the top 50 taken
  before the map is 0.046 ms against 1.8 ms at 4,222 rows.

### C-045 The compiler emits `PlanBundle.rules` and nothing reads it

- Where: `src/compiler/lower.ts:8908`; `src/types.ts:969`.
- Finding: `registerRule` is called only from `benchmarks/topics-slice.ts:
  2473`, `benchmarks/federation-slice.ts:666`, `:977`, and tests. None of the
  six `patterns/*.tsx` matches `rule(`, `outbox`, or `egress` (read).
- Rule: Every section of the plan format has a consumer in the runtime and an
  end-to-end test, or it is not in the format.
- Proposed: none stated.

---

## VM, verifier, and IR

### C-046 View kernels enter the VM once or twice per row

- Where: `src/ivm/demand-ivm.ts:5453-5454`, `:5515-5516`;
  `src/vm/wasm-vm.ts:370-397`; `src/vm/tuple-codec.ts` (`ByteWriter`,
  `encodeVmExecutionInput`); followup2 profile; review-A sections 1 to 3.
- Finding: First `activeTopicsWindow` read at 4,222 topics:
  `WasmCoreEngine.executeFunction` took 125 ms over 8,447 calls, two calls per
  row (filter, map). Each call encodes the row into a request, enters WASM,
  and decodes the output. Other measured call counts: about 1,010 WASM calls
  per board read at 2,008 topics while `rowsVisited` reports 64; about 10,120
  WASM calls per `rankedOptionsView` read after one vote at 10,000 votes; room
  first read at 10,000 messages 19,950 WASM calls; Bob's first room read
  20,168 WASM calls; room read after each new message 152 WASM calls. The
  README's own figure for a four-operation kernel is 2.29 µs in the TypeScript
  interpreter against 5.58 µs through WASM, so the boundary costs more than
  the kernel. Review-A could not determine why each uncached read re-runs the
  kernels once or twice per base row rather than applying the delta (ran).
- Rule: The executor is entered once per batch of rows, not once per row. The
  cost of crossing the executor boundary is measured and stated beside the
  cost of the kernel.
- Proposed (followup2 "Read path" item 1): either add a batch entry point that
  takes N rows in one buffer, loops inside Rust, and returns one buffer, or
  run view kernels as JavaScript closures emitted from the same SSA and keep
  WASM for handlers, where there is one call per event.

### C-047 The verifier leaves slots, relations, sinks, label operands, sizes, and manifests unchecked

- Where: `rust/verifier.rs:250-270`, `:274-404`, `:333-374`, `:411-619`;
  `rust/vm.rs:1796-1798`.
- Finding: The verifier checks register bounds and one static type per
  register, `load_arg` against `paramTypes`, that regexes compile, non-empty
  split separators, `cap_narrow` targets, no mutation or outbox or
  `mint_cap` in a kernel, declared read and write relation IDs,
  `relation_keys` only in handlers with limit ≤ 10000, branch targets in
  range, definite assignment, pc depth (never negative, equal at joins, zero
  at `ret`), `ret` type, no fall-through. It does not check: slot IDs or slot
  types against a schema (runtime faults only); that written relations exist;
  `make_tuple`'s relation; sink names; any conf ID operand
  (`targetMaxConfId`, `caller_has_clearance`); termination (backward branches
  are legal, only dynamic fuel bounds loops); sizes of strings, patterns, or
  `extra` payloads; agreement between a function and its handler manifest
  (argument count is a runtime fault) (read).
- Rule: The verifier checks every property the runtime assumes of a function:
  each operand that names a relation, slot, sink, or label class resolves
  against the bundle's declarations, and the function agrees with its
  manifest. A property checked only by a runtime fault is listed as such.
- Proposed: followup2 "Labels" item 4 asks that the verifier check
  `targetMaxConfId` operands against the labels the bundle declares.

### C-048 The IR and verifier are named "TypedSsa" and are not single-assignment

- Where: `rust/verifier.rs:622-645` (`set_reg_type` accepts redefinition with
  the same type); `src/compiler/lower.ts:1894` (`#emitCopyToReg`).
- Finding: Registers are redefined for mutable variables, and the compiler
  relies on it. "The name `TypedSsa` describes neither the IR nor the
  verifier" (read). Register reuse is what lets a register keep its old label
  across an untaken arm (C-065).
- Rule: The IR's name and its specification state its actual form. If labels
  are tracked per register, the specification says how a redefinition and a
  control-flow join affect a register's label.
- Proposed: none stated beyond the label fixes.

### C-049 The verifier is described as linear-time and is O(n · R²)

- Where: `rust/verifier.rs:439-444` (bounds: `n <= 8192`, `registerCount <=
  4096`, `n * registerCount <= 2,000,000`), `:449`, `:459`, `:604-613`.
- Finding: Pass 2 allocates `n * registerCount` bytes, copies `registerCount`
  bytes per visit, merges `registerCount` bytes per successor, and re-queues
  an instruction each time its assigned set shrinks. Measured (ran, WASM
  verifier): straight-line n=2800, R=700: 1.1 ms. Adversarial shape: n=703,
  R=172: 3.9 ms; n=1403, R=342: 30.7 ms; n=2803, R=682: 174.8 ms. Doubling
  both grows the time 6 to 8 times. The plan's "< 1 ms" holds for the shipped
  patterns and not as a bound.
- Rule: A stated verification bound is a worst-case bound, measured on an
  adversarial input, and the complexity cap is chosen to meet it.
- Proposed: none stated.

### C-050 One function can disable the engine shared by every space

- Where: `rust/lib.rs:40-42`, `:97-99`, `:123-125`;
  `src/runtime/space-host.ts:1075`; reviewer's `poc-regex-depth.ts`,
  `poc-fuel.ts`.
- Finding: A regex pattern with 20,000 nested groups (a 40 KB string; there is
  no pattern length or depth limit) overflows the stack inside the WASM
  verifier. The call throws `RangeError`, and afterwards the same engine
  instance fails every call with `Unexpected EOF at offset 0`. The trap leaves
  the arena `RefCell` borrowed, so every later `try_borrow_mut` returns 0. 34
  `str_concat` doublings at run time: WASM throws `RuntimeError: unreachable`,
  and afterwards the same engine fails every `executeFunction` and
  `verifyFunction` call. `SpaceHost` shares one engine across spaces (ran).
- Rule: A trap in one function leaves no state that affects another function
  or another space. Inputs to the verifier (pattern length, nesting depth,
  payload size) are bounded before they are processed.
- Proposed: replace the engine instance after a trap so one bad function does
  not disable the rest (followup2 "Compiler" item 3).

### C-051 Fuel bounds neither time nor memory

- Where: `rust/vm.rs:1820-1827`, `:1436-1443`; `rust/verifier.rs:1122-1245`,
  `:1272-1291`; reviewer's `poc-fuel.ts`.
- Finding: Fuel is one unit per instruction plus one per key returned by
  `relation_keys`. 26 `str_concat` doublings: 29 fuel, a 64 MiB string, WASM
  linear memory grows to 136 MiB and does not shrink. `regex_extract_all` with
  pattern `(a|.*c)` on `"a" × N`: 3 fuel; N=2000: 68 ms; 4000: 251 ms; 8000:
  1.05 s; 16000: 4.7 s in WASM (14.8 s in the reference interpreter):
  quadratic, because `regex_extract_all` restarts a find after every match
  and each find can scan to the end (ran).
- Rule: Fuel is charged in proportion to work done, including bytes processed
  by string and regex operations, and memory has a cap. A stated fuel limit
  implies a stated time and memory bound.
- Proposed: charge string and regex operations by bytes processed and cap
  memory (followup2 "Compiler" item 3).

### C-052 An on-demand read restarts the function with full fuel, up to 128 times

- Where: `src/vm/wasm-vm.ts:383-451`.
- Finding: The function restarts from instruction 0 with full fuel and reports
  the last run's fuel. Work can be 129 × `maxFuel` for a reported fuel ≤
  `maxFuel` (read).
- Rule: Reported fuel is the total charged across every restart of a run.
- Proposed: none stated.

### C-053 A regex is recompiled on every execution of its instruction

- Where: `rust/vm.rs:1229`, `:1234`, `:1239`.
- Finding: as stated (read).
- Rule: Work that depends only on a function's constants is done once per
  verified function.
- Proposed: none stated.

### C-054 The TypeScript "reference" interpreter is production code on two paths

- Where: `src/ivm/rules.ts:243`, `:603` (rules are verified and executed only
  by `verifySsaFunctionReference` and `executeSsaFunctionReference`);
  `src/ivm/demand-ivm.ts:1023-1025`, `:5453-5454`, `:5515-5516` (view kernels
  use WASM only if an engine was passed); handlers run in WASM
  (`src/runtime/plan-bundle-runtime.ts:1086`).
- Finding: The Rust VM is not the only executor. In all four benchmark slices
  the view engine is constructed without a WASM engine, so view evaluation
  there never enters WASM (read).
- Rule: The specification names one executor per kind of function and the
  trusted base lists every executor that can run in production.
- Proposed: none stated.

### C-055 The reference interpreter is a structural port of the VM, so the differential test cannot find a flaw both share

- Where: `src/vm/reference-interpreter.ts:1-4`, `:1311-1355`, `:1868-1918`,
  `:2314`; `docs/plans/compiled-relational-runtime.md:365-366`.
- Finding: Same instruction spec table, same helper names with a `Reference`
  suffix, same lattice fallbacks, same pc handling. The plan names it "the
  single ground-truth semantics". The five implicit-flow programs P1 to P5
  give identical output in both, and the two agree on every leak (ran).
- Rule: The definition of meaning is independent of the implementation under
  test: the reference interpreter tracks a label beside every value and
  around every branch, and its observations are the definition.
- Proposed: as the rule (review, table row "Meaning"); and the paired-worlds
  test in C-073.

### C-056 The differential test compares written tuples by encoded bytes only

- Where: `test/vm/differential-vm.test.ts:21-56`.
- Finding: It compares `ok`, `fuelUsed`, `deletedKeys`, `stagedOutbox`,
  `fault.code`, the return value with `confId` and `integId`, and
  `encodedBytes` of written tuples. It does not compare fault messages or
  decoded tuple fields (`primaryKey`, `values`). The VM output has no read or
  observation sets to compare (read).
- Rule: A differential test compares every observable of a run, including
  decoded keys and values as the host will use them.
- Proposed: none stated.

### C-057 The differential corpus is 15 hand-written tests

- Where: `test/vm/differential-vm.test.ts`; `test/vm/wasm-vm.test.ts`.
- Finding: 15 `it` blocks, 42 `runDifferential` calls. No generated programs,
  no property tests, and the compiled patterns are not run differentially.
  The two verifiers are compared on about 17 hand-written functions (read).
- Rule: Agreement between executors is tested on generated programs and on
  every compiled pattern, not only on hand-written cases.
- Proposed: none stated beyond C-073.

### C-058 The host strips a leading U+FEFF when decoding strings from WASM, changing primary keys

- Where: `src/vm/tuple-codec.ts:53` (`new TextDecoder("utf-8", { fatal: true
  })`); `src/runtime/plan-bundle-runtime.ts:1194-1196`, `:1349`; reviewer's
  `fuzz-diff.ts`, `poc-bom.ts`.
- Finding: A 60-second fuzz of 12 string operations with 3,000 random inputs
  each (36,000 cases) found a divergence in three of them. WASM: return value,
  primary key, and slot 0 start `72 65 63 …`; reference: `feff 72 65 63 …`;
  `encodedBytes` equal. The host commits by the decoded key, so a key the VM
  treats as U+FEFF followed by `rec-admin` is stored as `rec-admin` (ran).
- Rule: String decoding at the executor boundary is byte-exact; no decoder
  option alters content. Keys are compared and stored as the executor produced
  them.
- Proposed: none stated.

### C-059 The two interpreters diverge on resource exhaustion

- Where: reviewer's `poc-fuel.ts`; review-C sections 3 and 8.
- Finding: At 34 doublings the reference throws `RangeError: Invalid string
  length`, an uncaught JavaScript exception and not a `VmFault`; WASM throws
  `RuntimeError: unreachable` (ran).
- Rule: Resource exhaustion is a defined fault with the same code in every
  executor.
- Proposed: none stated beyond C-051.

### C-060 A missing lattice pair falls back to numeric order of interned identifiers

- Where: `rust/vm.rs:158` (`a.max(b)` for join), `:171` (`src <= target_max`
  for flows-to); `src/vm/reference-interpreter.ts:1898`, `:1905`;
  `test/vm/differential-vm.test.ts:101-108`.
- Finding: The existing test asserts it: arguments with `confId: 1` and
  `confId: 2` and no table are expected to produce `confId` 2, which drops
  class 1 if the two are incomparable. The runtime's exported table covers
  all data-class pairs, so the fallback is reached by direct VM users and
  tests, not by `dispatchHandler` (read; test ran).
- Rule: A label operation on a pair the lattice table does not define is a
  fault.
- Proposed: a missing lattice pair is a fault (followup2 "Labels" item 5).

### C-061 The lattice and the caller's cleared classes are inputs from the TypeScript host

- Where: `rust/vm.rs:137-141` (`LatticeTable { conf_joins, conf_flows,
  integ_meets }`), `:339`, `:1701-1711`;
  `src/runtime/plan-bundle-runtime.ts:3189-3291` (`#exportVmLattice`).
- Finding: The table is decoded from each execution request and built from the
  TypeScript interner; `cleared_conf_ids` is also host input. The VM makes
  exactly four label decisions (`branch_if_not`, `write_tuple`,
  `delete_tuple`, `stage_outbox`) against that table (read).
- Rule: The specification states which component owns the lattice and which
  components are in the trusted base for each label decision.
- Proposed: none stated.

### C-062 String operations are host-independent but not pinned to a Unicode version, and one differs between executors

- Where: `rust/vm.rs:1932-`, `:2078-`; `src/vm/reference-interpreter.ts:1385`,
  `:2143-2192`, `:2207-2312`; `rust/verifier.rs:653-686`.
- Finding: Lowercase is the same hand-written partial table in both, a subset
  of Unicode (Armenian, Georgian, and Cherokee are unchanged). Trim: Rust has
  its own whitespace table; the reference calls the host's
  `String.prototype.trim()` (no divergence over the fuzz pool). Grapheme and
  `Extended_Pictographic` tables are hand-written ranges not tied to a Unicode
  version (read).
- Rule: Each string operation names the Unicode data version it implements,
  and every executor uses the same pinned table; none calls a host library
  function.
- Proposed: none stated; the plan's `UnicodeDataHash` pin is unimplemented
  (C-041).

### C-063 The handler manifest and schemas are compiler output the host enforces as given

- Where: `src/runtime/plan-bundle-runtime.ts:957-1465`; review-C section 1.
- Finding: `requiredClearanceConfId`, `ownerKeyParam`,
  `authoredByTupleChecks`, `requiredIntegFloor`, `trustedSurface`, which
  parameter is bound to `callerDid`, and the relation schemas are produced by
  the compiler and enforced without an independent check. `bundle.planHash` is
  used as an identity and never recomputed. The compiler is therefore trusted
  for authorization as well as information flow, which the plan says it is not
  (read).
- Rule: The specification lists the trusted base. If the compiler is outside
  it, every security-relevant field of a bundle is either checked by the
  verifier against the source's declared policy or bound to a hash the loader
  recomputes.
- Proposed: verify `planHash` on load (C-040); the verifier checks
  label derivations (C-072).

---

## Labels and CFC

### C-064 An early return under a secret branch returns a public value

- Where: `src/compiler/lower.ts:1239-1244` (`#emitPcPopsForReturn`, cited as
  `:1240`); `rust/verifier.rs:565-571` (`ret` legal only at pc depth 0);
  `scripts/poc-compiler-e2e.ts` (`earlyReturn`). Verified.
- Finding: `const yes = "guess-correct"; const no = "guess-wrong"; const row
  = Records.get(id); if (row.body === guess) { return yes; } return no;`
  compiles with `diagnostics: []`, `legacyNodes: 0`, `verifyBundleFunctions:
  true`, to `… eq, pc_push, branch_if_not, pc_pop, ret, pc_pop, ret`. Run
  through `PlanBundleRuntime` as Charlie, who holds no clearance for the
  `team-eng` row: wrong guess returns `"guess-wrong"`, right guess returns
  `"guess-correct"`. The control `return row.body` is refused
  (`CFC_CLEARANCE_DENIED`) for both. Because `ret` is only legal at depth 0,
  the returned label is the register's own label with no pc contribution; the
  hand-written P2 returns `1` or `2` with conf 0 both ways.
- Rule: The branch label is joined into returned values. No result is returned
  to a caller who could not read what it depends on.
- Proposed (followup2 "Labels" item 1): make the branch label monotone within
  a run: never pop; `ret` joins the current branch label into the returned
  value. That removes `#emitPcPopsForReturn` and the depth-zero rule for
  `ret`. Narrowing at the end of a branch can return later as a checked
  optimization: the compiler lists the registers assigned in either arm, the
  VM raises their labels at the join, and the verifier checks the list is
  complete. Acceptance: this handler is one of the four first cases of the
  noninterference test (C-073).

### C-065 A register not assigned in the untaken arm keeps its old label

- Where: `rust/vm.rs:392-399` (`apply_pc`), `:1604-1609`, `:1892-1905`;
  `scripts/poc-compiler-e2e.ts` (`untakenAssign`). Verified.
- Finding: `let out = "guess-wrong"; const row = Records.get(id); if
  (row.body === guess) { out = "guess-correct"; } return out;` as Charlie:
  wrong guess returns `"guess-wrong"`, right guess is refused
  (`CFC_CLEARANCE_DENIED`). The refusal itself reveals the right guess.
  Hand-written P1: secret true gives ret `1` conf 2, slot conf 2, fuel 9;
  secret false gives ret `0` conf 0, slot conf 0, fuel 8: the label depends on
  the secret and the false case is public.
- Rule: The branch label is joined into values not assigned in an untaken arm:
  at a join, every register assigned in either arm carries the branch label.
- Proposed: as C-064 (never pop covers both in one step).

### C-066 `assert_true` checks no label, and its fault code reaches the caller

- Where: `rust/vm.rs:1646-1654`;
  `src/runtime/plan-bundle-runtime.ts:1116-1122`; `scripts/poc-compiler-e2e.ts`
  (`assertOracle`). Verified.
- Finding: `assert(row.body === guess, "GUESS_WRONG", "nope"); return
  "done";` as Charlie: wrong guess throws `GUESS_WRONG: nope`, right guess
  returns `"done"`. Hand-written P4: ok when the secret is true, fault
  `SecretWasFalse` when false. `throw` lowers to `assert_true(false)`.
- Rule: The branch label and the condition's label are joined into faults. No
  fault code is returned to a caller who could not read what it depends on.
- Proposed (followup2 "Labels" item 2): `AssertTrue` joins the condition's
  label and the branch label into the fault, and the host returns the same
  `CFC_CLEARANCE_DENIED` for a fault the caller may not read as for a refused
  return value.

### C-067 A write after the pop in each arm puts the secret bit in public storage

- Where: reviewer's `poc-implicit.ts` (P3), `poc-e2e.ts`; delegated (ran).
- Finding: P3: `pc_push; branch; pc_pop; write_tuple` to a different public
  key in each arm leaves a public row `secret-was-true` or `secret-was-false`.
  End to end with a hand-written bundle, as uncleared Charlie: the direct read
  throws `CFC_CLEARANCE_DENIED`; the oracle returns `"guess-wrong"` for
  `launch-code-41` and `"guess-correct"` for `launch-code-42`; `publicNotes`
  holds rows `leak-guess-correct` and `leak-guess-wrong` with `slotConf
  [0,0]`.
- Rule: Every write, delete, and outbox entry after a branch on a labeled
  value carries that branch's label for the rest of the run, unless a checked
  join lowers it.
- Proposed: never pop; every write, outbox entry, and fault carries the
  current branch label (followup2 "Labels" item 1).

### C-068 Loops, `break`, and `continue` have the same gap

- Where: `src/compiler/lower.ts:1698-1735` (loop condition pushed per
  iteration), `:1508-1524` (pops before `break`/`continue`).
- Finding: A variable modified in a loop body carries the condition label only
  if the body ran at least once. The compiler pops before `break` and
  `continue`, so the result carries no pc (read).
- Rule: as C-065, applied to loop exits.
- Proposed: as C-064.

### C-069 `TupleNotFound`, `DivisionByZero`, and `FuelExhausted` are visible to the caller with no label check

- Where: `src/runtime/plan-bundle-runtime.ts:1116-1122`; review-C section 2.
- Finding: as stated (read; ran for assert and the fuel count).
- Rule: Every fault has a label derived from what the run read before it, and
  the host reports one indistinguishable refusal for any fault the caller may
  not read.
- Proposed: as C-066.

### C-070 Fuel, timings, and work counters are returned to callers and viewers

- Where: `src/runtime/plan-bundle-runtime.ts:207-228`, `:1459` (`fuelUsed`,
  `wasmExecUs`, `walCommitMs`, work counters in `DispatchHandlerResult`);
  `src/runtime/space-host.ts:805-806`, `:870-871`; `demo/server.ts:890`,
  `:976-998`; `src/ui/cold-load.ts:787`, `:870`, `:977` (`assemblyLatencyMs`);
  `src/ui/trusted-surface.ts:943` (`verificationLatencyUs`);
  `src/federation/actor-pool.ts:150`, `src/federation/federated-mesh.ts:
  1388-1399`, `:1420`, `:1681` (`computeMs`, including the remote side's).
- Finding: `fuelUsed` differs with the secret in P1 (9 against 8). In the
  two-world row-set probe the counters returned to Bob differ (`rowsVisited`
  5 against 2, `cfcChecks` 2 against 1). The demo sends `evalMs`,
  `wasmExecUs`, `walCommitMs`, and counters to the browser (ran, read).
- Rule: No result, fault code, fuel count, timing, or work counter is returned
  to a caller who could not read what it depends on. Diagnostics of this kind
  go to an operator channel.
- Proposed: do not return `fuelUsed` or work counters to a caller who could
  not read what the run read (followup2 "Labels" item 3; review brief item 6).

### C-071 `tuple_exists` on a missing key returns a public `false`

- Where: `rust/vm.rs:873-879`, `:944`.
- Finding: A missing key returns `false` labeled with the key label only; a
  present key returns `true` labeled with `key ⊔ shape`. A public `false`
  discloses the absence of a row whose existence label is secret (read).
- Rule: The label of an existence test does not depend on whether the row
  exists.
- Proposed: none stated.

### C-072 The verifier checks no labels, and the host treats it as the flow-precision authority

- Where: `rust/verifier.rs:411-619`, `:535-548`, `:565-571`, `:596-600`;
  `src/runtime/plan-bundle-runtime.ts:2280` (`trustsFlowPrecisionVerifier:
  true` for every actor); `src/cfc/trust-gate.ts:935-967`;
  `docs/plans/compiled-relational-runtime.md:344-346`.
- Finding: `grep -i "conf\|label\|integ\|flow" rust/verifier.rs` matches two
  error strings and nothing else. The verifier checks that `pc_push` and
  `pc_pop` balance; it does not check that a region covers its branch up to
  the join. `pc_push`/`pc_pop` placement is the compiler's (12 emission
  sites). The plan says the verifier checks "conservative or spec-derived
  flow-label equations (acting as the trusted flow-precision component under
  CFC §8.9.1)". Setting `trustsFlowPrecisionVerifier: true` disables the
  §8.9.1.2 conservative fallback in `checkBoundary`. The compiler is therefore
  trusted for information flow (read; delegated).
- Rule: The verifier rejects a plan whose label regions do not cover their
  branches, checking each label derivation against the conservative join; or
  labels stay fully dynamic. A component is declared the flow-precision
  authority only if it performs that check.
- Proposed: have the verifier check labels, or stop saying it does; until it
  checks that every branch on a labeled register is covered through its join
  point and that `targetMaxConfId` operands match the labels the bundle
  declares, set `trustsFlowPrecisionVerifier` to false (followup2 "Labels"
  item 4).

### C-073 No test compares a less-cleared observer's view of two worlds that differ only in hidden data

- Where: `test/vm/differential-vm.test.ts`; `test/ivm/demand-ivm.test.ts:
  157-590`, `:596-995`; review-C sections 2, 3, 6.
- Finding: The differential test compares two ports that agree on every leak.
  The §8.17 tests compare against a full-recomputation oracle written in the
  same test file with the same rules and the same CFC engine, so they test
  incremental-versus-batch agreement, not the rule. No test compares the
  less-cleared viewer's result between two stores that differ only in hidden
  rows (read).
- Rule: Noninterference is a gate before any latency is reported: for each
  program, run pairs of worlds that differ only in data a viewer may not read,
  and require identical observations for that viewer: values, refusals, error
  codes, fuel, counters, and audit records.
- Proposed: a paired-worlds test: generate handlers, run each on two states
  that differ only in a row the caller may not read, and require identical
  results, refusals, fault codes, and fuel, in both interpreters. The four
  handlers in the review's table (`return row.body`, early return, untaken
  assignment, assert) are the first cases (review brief item 3; followup2
  "Labels" item 8).

### C-074 `targetMaxConfId` is a compiler-chosen operand, and a user-partition write always permits

- Where: `rust/vm.rs:668-675`, `:761-772`, `:1582-1592`, `:1602`;
  `src/compiler/lower.ts:4618-4631`, `:4648-4655`;
  `src/runtime/plan-bundle-runtime.ts:1296-1302`.
- Finding: The write, delete, and outbox ceilings are operands the compiler
  chooses. The host re-checks writes against the schema at commit, but for a
  user-partition write the target is defined as `col.declaredConfId ⊔
  slotConfId`, which contains the written label and therefore always permits
  (read).
- Rule: A write's ceiling comes from the declared schema and is checked by a
  component in the trusted base; a ceiling is never defined in terms of the
  label being written.
- Proposed: the verifier checks `targetMaxConfId` against the bundle's
  declared labels (followup2 "Labels" item 4).

### C-075 The commit check is called with a public pc label

- Where: `src/runtime/plan-bundle-runtime.ts:1316-1331`, `:1319` (`pcConfId:
  PUBLIC_CONF_ID`).
- Finding: `verifyCommitAttempt` runs for every written slot with the pc label
  fixed to public (read).
- Rule: The commit check receives the run's final branch label.
- Proposed: none stated beyond C-067.

### C-076 The VM's integrity labels are discarded and every written slot is stamped with the caller's integrity

- Where: `src/runtime/plan-bundle-runtime.ts:1264-1267`, `:1291`, `:1335`,
  `:1341`; `rust/vm.rs:1538-1543`, `:1621`, `:1655-1660`;
  `src/cfc/integ-record.ts:618-658`.
- Finding: The VM's per-slot `integ_id` is discarded; each changed slot is
  stamped with the caller's integrity record, and the row header's
  `declaredIntegId` and `derivedIntegId` are both set to it. In the VM,
  `branch_if_not` has no integrity check (it tests conf only), and unary
  operations copy the input's integrity record unchanged, which keeps
  value-bound atoms on a transformed value; the package's own `transformValue`
  rule drops them. The effect on stored data is hidden because the host
  overwrites integrity at commit (read).
- Rule: Stored integrity is derived from the integrity of the values a run
  computed, by the specification's transition rules, in one place.
- Proposed: none stated.

### C-077 Point reads for the VM return shared-partition tuples without a clearance check

- Where: `src/runtime/plan-bundle-runtime.ts:2915-2969`
  (`#resolveTupleForActor`), `:3085-3092` (only prefix scans filter by
  clearance).
- Finding: as stated (read). The handler's return-value check (`:1124-1148`)
  is then the only gate, and it uses the label the VM reported.
- Rule: Every read path applies the same clearance rule, or the specification
  states why a path is exempt and what compensates.
- Proposed: none stated.

### C-078 The VM's read label omits the declared and shape components

- Where: `rust/vm.rs:810-813`, `:851-860`; `src/cfc/trust-gate.ts:359-371`
  (read label is `declared ⊔ slot ⊔ shape ⊔ iterate ⊔ linkCarried`);
  `src/runtime/plan-bundle-runtime.ts:1254-1263`, `:1336-1340`.
- Finding: `read_tuple` labels the tuple `key ⊔ header.derived` and
  `tuple_get` adds `slot ⊔ linkCarried`. This is sound only while the host
  folds `declared` and `shape` into the stored slot and `derived` labels at
  write time; a later tightening of a declared label is not seen by VM reads
  (read).
- Rule: One read-label formula is used by every component that reads a row,
  and a change to a declared label takes effect on rows already stored.
- Proposed: none stated.

### C-079 Caller identity, clearance, and integrity are parameters of the call

- Where: `src/runtime/plan-bundle-runtime.ts:174-204`, `:194-197`
  (`callerDid`, `callerClearanceAtoms`, `callerIntegAtoms`); `demo/server.ts:
  831-849`, `:947-949`; `demo/ui-html.ts:1982`.
- Finding: Nothing in the package derives the atoms from evidence. The demo
  takes `callerDid` from the JSON body and accepts any string starting with
  `did:`; there is no authentication. The demo client sends `callerDid:
  state.activeViewerDid` (read).
- Rule: A caller's principal, clearance, and integrity are derived by the host
  from authenticated evidence, never accepted from the request.
- Proposed: none stated.

### C-080 Most enforcement is new TypeScript host code outside the CFC correspondence procedure

- Where: `src/runtime/plan-bundle-runtime.ts:957-1465`; `src/cfc/`
  (`trust-gate.ts:488-`, `:1299-1425`, `:1432-`, `:1611-`; `integ-record.ts:
  577-690`; `conf-interner.ts:551-593`); `src/ivm/demand-ivm.ts`;
  `tasks/check-cfc-correspondence.ts:104-130`;
  `docs/plans/compiled-relational-runtime.md:724-725`, `:1116`, `:1258-1266`.
- Finding: Clearance, commit checks, stored integrity, partition routing,
  row-set modes, and exchange rules are in `src/runtime`, `src/cfc`, and
  `src/ivm`. New and not covered by the runner's tests or the specification:
  `TrustGate` synthetic alternatives, the three-slice integrity record and
  its four transitions, the expiry arithmetic in `canFlowStructural`,
  `verifyCommitAttempt`, the single-use grant ledger, the split into stage 1
  and stage 2. There is no `SPEC-PENDING` marker anywhere in the package or
  the plan and no `commonfabric/specs` pull request is named. `deno task
  check-cfc-correspondence` passes because `GOVERNED_SOURCE` and
  `CITATION_SOURCE` list runner, memory, html, and cf-harness paths only
  (output: `25 manifest rows, 2 kernel files, 619 citations in 86 files`).
  `AGENTS.md`'s governed list does not include `runtime/compiled-runtime/` and
  the pull request does not add it. The plan claims "strict 1:1
  correspondence with `commonfabric/specs`", "Conforming implementation", and
  "Obeys §8.12.10 verbatim". The pull request introduces a second place where
  CFC decisions are made (ran, read; delegated).
- Rule: Any code that makes a CFC decision is in the governed set of the
  correspondence gate from its first commit. A change to what CFC decides goes
  through the specification first, or lands under a budgeted `SPEC-PENDING`
  marker. A new mechanism is classified as a host arrangement, a conforming
  implementation, or a semantic gap, with a ruling for each gap; none is
  assumed.
- Proposed: a list of rulings, none assumed in the first phase; leases and
  revocation, and statements across partitions, change what CFC decides
  (review, table row "CFC").

### C-081 The code and plan cite §8.12.10, which is not in the specification snapshot

- Where: `src/store/security-planes.ts:5`, `:1635`, its test, and the plan
  (9 citations).
- Finding: Of 60 distinct section numbers in 332 citations across `src/`,
  `rust/`, `test/`, `patterns/`, and the plan, one does not exist in the
  committed snapshot: §8.12.10. The snapshot's §8.12 ends at §8.12.8. If the
  package were in `CITATION_SOURCE` the gate would fail (ran).
- Rule: Every specification citation resolves against the committed snapshot,
  checked by the gate.
- Proposed: none stated beyond C-080.

### C-082 The plan says the label engine is backed by spec kernel functions that do not exist

- Where: `runtime/runner/src/cfc/kernel/` (contains `manifest.ts`,
  `spec-header.ts`, `spec-snapshot.json`);
  `docs/plans/compiled-relational-runtime.md:764-768`, `:1279`.
- Finding: The kernel directory has no kernel functions; all 25 manifest rows
  are `relation: "missing"`. The functions the pull request calls are the
  runner's adapter functions, several of which the manifest lists under
  `decidedToday` for a missing row (`evaluateExchangeRules`, `clauseSubsumes`,
  `atomsOutsideCeiling`, `matchAtomPattern`, `atomEntails`,
  `collectDeclaredMonotonicityViolations`); others are not in the manifest
  (`normalizeClause`, `canonicalizeCfcLabel`, `createTrustResolver`,
  `admitsRulesOfKind`). The plan's "spec-pinned critical functions …
  differential-tested and Lean-checked" and "differential-tested against
  `runtime/runner/src/cfc/kernel/`" describe something that does not exist yet
  (ran).
- Rule: A document claims conformance, proof, or differential testing only for
  artifacts that exist at the commit it describes.
- Proposed: none stated.

### C-083 Label join concatenates clause lists with no absorption

- Where: `src/cfc/conf-interner.ts:402-432`, `:529-545`.
- Finding: Join concatenates the two CNF clause lists and interns the result:
  "Syntactic, no absorption". Flows-to requires every source clause to be
  subsumed by some target clause, with a validity deadline from `Expires`
  atoms (`:438-481`, `:551-593`) (read). The review records this as the
  representation; it does not report a failure from it.
- Rule: The specification states the canonical form of a joined label, so two
  joins that mean the same class intern to the same identifier.
- Proposed: none stated.

### C-084 Viewer and grant epochs are the constant 1, so a revoked grant stays in the boundary-check memo

- Where: `src/runtime/plan-bundle-runtime.ts:2281-2283`, `:2419`;
  `src/ivm/rules.ts:661-663`; `src/federation/actor-pool.ts:1410-1412`;
  `src/cfc/trust-gate.ts:866`, `:969-972`, `:1258-1265`, `:1756`, `:776-786`.
  `grantEpoch: 1` verified.
- Finding: The stage 2 memo key is `confId, boundaryNumId, viewerPrincipal,
  viewerEpoch, policyEpoch, grantEpoch, derivedIntegId, ceilingKey`. A cached
  verdict is reused while `nowSec <= validUntilSec`, which is `Infinity`
  unless a clause or a consumed grant carries an expiry. The key does not
  include the identity of `actorContext.grantResolver` or `trustConfig`. A
  reusable grant observed once is cached as permitted; revoking it without a
  new `grantEpoch` leaves the cached verdict. No test revokes a reusable grant
  and re-checks under the same epoch. The stage 1 key is `(rawConfId,
  liveIntegId)` with no epoch; it is correct only because
  `setPolicySnapshot` clears both caches. Single-use grants, `valueRef`
  discharges, and live-witness checks bypass the memo (tested) (read).
- Rule: Every input a cached verdict depends on is in its key or advances an
  epoch that is, and each kind of revocation has a test that re-checks after
  the change.
- Proposed: wire the epochs (followup2 "Labels" item 6).

### C-085 Label identifiers in stored rows are process-local intern indexes, and a restart mints placeholders

- Where: `src/store/sqlite-store.ts:713-831` (no table for confidentiality
  classes or integrity records; tables are `meta, schemas, cur, user_cur,
  user_seq_heads, hist, idx, refin, log, aspect_postings, mat, outbox,
  egress`); `src/runtime/plan-bundle-runtime.ts:3498-3531`, `:3540-3613`,
  `:3587-3593`, `:3595-3612`; `test/runtime/plan-bundle-runtime.test.ts:
  1917-2135`, `:2113`.
- Finding: `ConfClassId` and `IntegRecordId` are intern indexes local to one
  interner instance, and they are what is written into tuple bytes. On reopen,
  `#hydrateFromExistingStore` scans every relation in full and for every
  stored id above what the bundle declares mints
  `cfc-hydrated-conf:${nextSlot}`. Integrity records are rebuilt
  heuristically from `issuerDid` or the owner slot, with
  `did:key:hydrated-integ-${nextId}` when nothing matches: integrity atoms
  reconstructed from row contents, not from evidence. Any class created by a
  join at run time loses its clauses at restart, and an id can be reassigned
  to a different class if interning order differs. The restart test checks
  authorship and a per-user inbox count "relying purely on declarative
  `bundle.confClasses`"; it does not check a row whose label was created
  dynamically (read).
- Rule: The label dictionary is durable and written in the same transaction as
  the rows that reference it; a stored label identifier resolves to the same
  clauses after a restart. Labels are addressed by content or by a persisted
  dictionary, never by interning order.
- Proposed: persist the label dictionary (followup2 "Write path" item 4); the
  recomputation oracle includes restart (C-133).

### C-086 In `cleared` mode the audit record and work counters returned to the viewer state the number of hidden rows

- Where: `src/ivm/demand-ivm.ts:3289-3302`, `:6181-6197`;
  `test/ivm/demand-ivm.test.ts:1722`; `src/runtime/space-host.ts:805-807`,
  `:870-871`; `demo/server.ts:890`; `demo/ui-html.ts:1664-1682`;
  `src/ivm/statements.ts:2351`, `:2370-2389`; reviewer's `poc-rowset.ts`.
- Finding: Two-world probe as Bob (world A has three Alice-only rows, world B
  none): the returned rows are identical for aggregate count, `top_k` (limit
  2), distinct, and `left_join`. The result object differs: `skipAudit:
  {"skippedStrataCount": 3, …}` for `top_k` and `left_join`, `2` for the
  aggregate and distinct; `rowsVisited` 5 against 2, `cfcChecks` 2 against 1.
  The existing test expects the audit record in Bob's result. Through the
  statements API Bob received the one public item and `skippedStrataCount:
  7` with `effectiveConfId: 0`. `SpaceHost` collects `skipAuditRecord` into
  the surface snapshot, and the demo shows the reader "…withheld N uncleared
  confidential strata…for active viewer." (ran).
- Rule: The audit record and withheld count of a `cleared` read go to an audit
  log and never back to the viewer. Everything returned to a viewer is
  identical across worlds that differ only in rows the viewer may not read.
- Proposed: as the rule (followup2 "Labels" item 7); the paired-worlds test
  covers audit records and counters (C-073).

### C-087 A request-level `rowModeOverride` overrides an operator declared `fail`

- Where: `src/ivm/demand-ivm.ts:3509-3514` (`#effectiveOperatorRowMode`;
  followup2 cites `:1672`, `:3208`); `demo/server.ts:865`, `:913`, `:956`;
  `src/runtime/plan-bundle-runtime.ts:244-245` (`QueryViewInput.rowMode`).
- Finding: An aggregate declared `fail` returned `ok` under `rowModeOverride:
  "cleared"`. The demo server reads the mode from the request. The only gate
  is the relation's `skipPolicy` (ran).
- Rule: A request may tighten a row mode an operator declared and may never
  loosen it.
- Proposed: a request's `rowModeOverride` should not loosen a mode the
  operator declared (followup2 "Labels" item 7).

### C-088 Only `aggregate` and `left_aspect_join` carry a row mode

- Where: `src/types.ts:691`, `:700`.
- Finding: `filter`, `map_project`, `top_k`, joins, and `distinct` have no
  mode; the query supplies one at run time (read).
- Rule: Every operator that can drop or refuse on a hidden row has a declared
  mode in the plan, checked at compile time against the relation's skip
  policy.
- Proposed: none stated.

### C-089 `fail` mode tells the viewer that a hidden contributor exists

- Where: `src/ivm/demand-ivm.ts:1794-1797`, `:3252-3255`, `:4015-4018`,
  `:4327-4350`; `src/ivm/statements.ts:2343-2350`.
- Finding: `refused` (`UNCLEARED_CONTRIBUTING_STRATUM`) in world A, `ok` in
  world B, for all four operators probed. The review notes that is what
  `fail` means (ran).
- Rule: The specification states, for each row mode, exactly what a
  less-cleared viewer learns, and who may declare that mode on which data.
- Proposed: none stated; the plan idea kept is a `skipPolicy` declared on a
  statement schema with existence-confidential statements routed to the
  issuer's partition (see "What to keep").

### C-090 Whether `fail` refuses for a hidden row outside a `topK` window is undecided, and the benchmark's result flips with data size

- Where: `patterns/topics.tsx:1705` (`.topK("sourceTopicId", "asc", 100)`);
  `test/patterns/faithful-patterns-bench.test.ts:280-283`; probe log line 39
  and report (`charlieTeamEngFailStatus: "ok"`, `charlieSkipAuditEmitted:
  false`).
- Finding: On a synthetic 4,222-topic board `charlieTeamEngFailStatus` came
  back `"ok"`; on 100, 250, and 1,000 synthetic topics and on the local
  snapshot it is `"refused"`. With more than 100 inbound references the
  team-only row falls outside the window. Only the 100-topic test asserts the
  field. Review-A did not settle whether `fail` should refuse in this case
  (ran).
- Rule: The specification defines a row mode's result for a hidden row outside
  a window, and a test asserts it at more than one data size.
- Proposed: none stated; recorded as an open specification question.

### C-091 The room benchmark cannot show whether a non-member is refused messages

- Where: `benchmarks/faithful-patterns-bench.ts:1139-1178`; probe log line
  110.
- Finding: Charlie, who is not a member, reads `roomMainMessagesView` and
  receives 50 records with `status=ok` (419 to 488 ms). The 9,999 seeded rows
  are written by `seedTuples`, all by Alice, all `PUBLIC_CONF_ID`. Whether a
  non-member should be refused messages written through `sendMessage` was not
  determined (ran).
- Rule: A benchmark or test of a confidential workload seeds rows through the
  same handlers that label real rows, and includes a viewer who must be
  refused.
- Proposed: none stated; listed under scenarios not measured
  (C-187).

### C-092 The skip audit log is an in-memory array

- Where: `src/ivm/demand-ivm.ts:905`, `:6195`; `src/ivm/statements.ts:
  1414-1419`, `:2404-2406`.
- Finding: Nothing writes the audit log to the store. In the statements
  manager, `skipAuditLog()` returns every record for every viewer to any
  holder of the manager (ran, probe A6).
- Rule: An audit record is durable, written with the read it describes, and
  readable only by the audience the policy names.
- Proposed: the audit record goes to the audit log (followup2 "Labels" item
  7).

### C-093 A bare target identifier is enough to query backlinks

- Where: `src/ivm/statements.ts:376`, `:2259-2391`, `:2297-2303`, `:2333`,
  `:2343`, `:2418-2433`; `src/store/sqlite-store.ts:775-780` (`refin`).
- Finding: `queryStatements` takes `targetHandleId?: string`, not a
  `CapabilityRef`. Gates: the relation is in the named universe (a universe
  has no reader list); `cleared` is refused unless `skipPolicy === "audited"`;
  an `accept` filter supplied entirely by the caller; the per-statement label
  check. Probe A1: a third principal (Carol) queried `targetHandleId:
  "post:1"` as a bare string and received the public statement plus the skip
  record. The `accept` filter runs before the label check, so the existence
  bit can be narrowed per issuer (probe A4: `accept: namedPrincipals
  {ALICE}` gives `refused`; `{CAROL}` gives `ok`). Probe A3: `refused` on
  `post:1`, `ok, items: []` on a target with no hidden rows (ran).
- Rule: A backlink query requires a capability to the target, and
  caller-supplied filters are applied after the label check, so they cannot
  narrow an existence signal.
- Proposed: none stated.

### C-094 `includeUserPartitionDid` is not tied to the viewer in the statements API

- Where: `src/ivm/statements.ts:391`, `:2453-2475`;
  `src/runtime/plan-bundle-runtime.ts:1487-1501` (the runtime's `queryView`
  does check it).
- Finding: Probe A5: Bob passing `includeUserPartitionDid: ALICE` got
  `skippedStrataCount: 7` in `cleared` mode and `refused` in `fail` mode for
  Alice's seven private-partition statements; without the field he got
  neither. No test names another user (ran).
- Rule: Which private partition a read includes is derived from the
  authenticated viewer, at every API layer.
- Proposed: none stated.

### C-095 `anySpaceMember` with no member set accepts every issuer

- Where: `src/ivm/statements.ts:526-528` (`config.spaceMemberDids ===
  undefined || …`).
- Finding: Probe A7 (ran). No test.
- Rule: A missing membership set fails closed.
- Proposed: none stated.

### C-096 Snapshot and live-capability resolution trust the caller's handle and distinguish missing from hidden

- Where: `src/ivm/statements.ts:1272-1277`, `:1317-1325`, `:1356-1376`,
  `:1367-1370`, `:1389-1394`.
- Finding: `MemberSnapshotVault.resolveSnapshot` computes clearance from the
  handle's `selectionConfId`/`membershipConfId`/`payloadConfId`, not from the
  stored entry, and the `snapshotId` hash does not cover selection or
  membership. Probe A9: Bob is refused with the original handle and gets
  `status: "ok", value: "selected-by-alice"` with `{...handle,
  selectionConfId: PUBLIC_CONF_ID}`. `resolveLiveCapability` returns
  `not_found` for a missing row and `refused` for an existing uncleared row
  (probe A10); its `cap` argument is used only for its `linkConfId` and is not
  checked against the `(relationId, primaryKey)` being read. The pull
  request's test covers only the unmodified handle (ran).
- Rule: Labels used in a clearance decision come from stored state, not from a
  caller-held object, unless that object is unforgeable and its hash covers
  the labels. A refusal for a hidden row is indistinguishable from "not
  found".
- Proposed: none stated.

### C-097 `commitStatement` skips write authorization and the commit check

- Where: `src/ivm/statements.ts:1670-1690`, `:1493-1505`, `:1584-1585`.
- Finding: `commitStatement` checks `viewerPrincipal === issuerDid` and the
  optional `universe.authorizedIssuers` allowlist; it does not consult
  `schema.writeAuthorizedPrincipals` and does not call
  `cfcEngine.verifyCommitAttempt`. `writeRelation` does both, though it skips
  `verifyCommitAttempt` when the row is routed to a user partition (read).
- Rule: Every write path runs the same authorization and commit checks; a path
  that skips one names the reason in the specification.
- Proposed: none stated.

### C-098 Shared counters stamp the number of secret rule fires onto public rows

- Where: `src/ivm/rules.ts:204-205`, `:606`, `:896`, `:272-274`, `:991-1001`,
  `:132-171`; `src/vm/reference-interpreter.ts:1298`, `:2050-2107`.
- Finding: `#nextActivationId` and `#nextSeqCounter` are engine-global across
  confidentiality levels; the latter is passed to the handler as `commitSeq`
  and stamped onto written tuples as `createdSeq`/`updatedSeq`/
  `lastSlotWriteSeq` and into outbox ids. Probe B4: a public fire writes a
  shared row with `createdSeq: 1` (store `headSeq` 1); three secret-trigger
  fires go to the user partition (`headSeq` unchanged); the next public fire
  writes a shared row with `createdSeq: 5, updatedSeq: 5, shapeConfId: 0`
  while `headSeq` is 2. The public row's sequence fields count the secret
  fires and no longer match the store's commit sequence. `activationJournal()`
  takes no viewer and returns every record including the trigger `primaryKey`
  and conf ids; the same array is serialized as JSON into the store checkpoint
  `__rule_activation_journal__` with no label. `RuleFireResult` (status,
  reason, pc conf id) is returned to whoever called `firePending`. No test
  checks what a lower-clearance observer can distinguish (ran).
- Rule: A counter or sequence visible at one confidentiality level does not
  advance on events at a higher level. Journals and results carry the label of
  what they describe.
- Proposed: none stated; covered in kind by the paired-worlds test.

### C-099 Branch merge, undo, recovery, and schema evolution can widen or revert policy

- Where: `src/store/security-planes.ts:1255-1260`, `:1273-1294`, `:1323`,
  `:1328`, `:1353-1378`, `:1413-1455`, `:1465-1599`, `:1555`, `:1643-1769`,
  `:1664`, `:1673-1676`, `:1912-2278`, `:1971`, `:274-282`; probes C1 to C5,
  C8, C9 (ran).
- Finding:
  - Branch merge copies every branch write-auth binding over main. C1: main
    removed Bob after the fork; Bob merged the branch; main's bindings contain
    Bob again. C2: Bob, a writer not in relation 1's bindings, set the branch
    binding to `["*"]`, merged, and main's binding is `["*"]`; his row reached
    main. `applyBranchWave` does not call `canWriteOnBranch` or any CFC commit
    check. Quarantined outbox intents are dropped at merge.
  - `applyUserUndo` has no authorization of any kind and restores
    `declaredConfId: preImage.header.declaredConfId` with no join against the
    current row. C4: a row re-declared with Alice's class at seq 2 is public
    again after a principal with no ACL undid seq 2.
  - Owner recovery clamps declared labels only against the caller-supplied
    `currentBranchDeclaredConfId`, default public. C5: with the argument
    omitted, a row whose `declaredConfId` was raised at seq 2 came back public
    after recovery to seq 1; an outbox intent staged at seq 2 is still pending.
    Recovery does not consult `WitnessQuorumFence`.
  - `evolveSchema` does not compare `declaredConfId`, `requiredIntegFloor`,
    `skipPolicy`, `sharedPartitionMaxExistenceConfId`, or
    `writeAuthorizedPrincipals`, and never calls the ratchet. C8: an evolution
    that drops a column's `declaredConfId` and `requiredIntegFloor`, changes
    `skipPolicy` from `forbidden` to `audited`, and sets writers to `["*"]` is
    accepted.
  - The plane is not monotone: `grantAcl` after `revokeAcl` adds a new live
    interval with no authority check; no method on the plane takes a caller
    principal.
  - Enforced: the declared-policy ratchet on a branch and again against main
    at merge (C3); nullifier double-consume; a revoked `grantId` cannot be
    re-added. None of the widening cases has a test; the pull request's tests
    only tighten. The ratchet is not used by `plan-bundle-runtime.ts`,
    `space-host.ts`, `demand-ivm.ts`, or `sqlite-store.ts`.
- Rule: Every operation that changes policy or restores state (merge, undo,
  recovery, schema change) passes the monotonicity check against current
  state, is authorized against an authenticated principal, and has a negative
  test that attempts to widen.
- Proposed: none stated.

### C-100 Grant checks skip expiry without a time, ignore grantee and resource, and never consume single-use grants

- Where: `src/store/security-planes.ts:206`, `:351`, `:369-382`.
- Finding: `isGrantAuthorizedNow(grantId, nowSec?)` skips the expiry check
  when `nowSec` is omitted (C9: an expired grant returns `true`) and does not
  look at `granteeDid` or `resource`. `singleUse` is stored and never read;
  the plane has no consume operation and is not connected to
  `LinearNullifierSet`. C7: two outbox intents naming the same `singleUse`
  grant were both sent (ran). No test.
- Rule: A grant check takes the current time, the requesting principal, and
  the resource as required arguments, and a single-use grant is consumed in
  the transaction that uses it.
- Proposed: none stated.

### C-101 Nullifier operations distinguish an existing secret key from an absent one

- Where: `src/store/security-planes.ts:511-637`, `:542-553`, `:588-592`,
  `:626-634`.
- Finding: `probe` without `domainConfId` returns `undefined` for an absent
  key and throws `NullifierProbeDeniedError` for an existing higher-conf key;
  `recordAttempt`/`consume` at public level on an existing secret key throws
  "Cross-confidentiality nullifier collision denied" while an absent key
  succeeds. A public caller can consume a key first, and the later secret
  consume fails with `LinearNullifierAlreadyConsumedError`. The set is one
  in-memory `Map`; a new instance lets a consumed key be consumed again (probe
  C6, ran).
- Rule: A nullifier's key space is partitioned by confidentiality so a
  lower-level caller can neither detect nor preempt a higher-level key, and
  the set is durable.
- Proposed: none stated.

### C-102 "Signatures" and certificates are symmetric MACs or unchecked strings

- Where: `src/store/security-planes.ts:701`, `:711-724`, `:825-834`,
  `:1646`, `:1838-1856`, `:2214-2223`.
- Finding: Witness "signatures" are `blake3(payload, { key, dkLen: 32 })`,
  verified by recomputing with the same per-witness key held by the verifier.
  C10: code holding the fence's `witnessKeys` produced three attestations and
  lifted the recovery fence. `ScopedBreakCertificate` is a plain object whose
  `issuedBy` is never checked (C8). `ownerDid`/`actorDid` are strings checked
  against the plane with no proof of identity. No WebCrypto, no ed25519, no
  public keys (ran).
- Rule: Anything called a signature is an asymmetric signature verified
  against a public key through the repository's existing crypto; a MAC is
  called a MAC and its key holders are listed as trusted.
- Proposed: none stated.

### C-103 All policy state is process memory

- Where: `src/store/security-planes.ts:258-262`, `:516`, `:944`, `:1121`,
  `:1160`, `:1913-1917`.
- Finding: `SpaceSecurityPlane` state is four in-memory collections with no
  store and no serialization (C9: `JSON.stringify(sec)` is `{}`).
  `SchemaEvolutionEngine` retired-field and lineage sets are in-memory (C8: a
  new engine instance accepts a retired `fieldUid`). `WriteAuthBindings` and
  `mainPolicies` are caller-owned `Map`s. "Durable", "permanent", and
  "eviction-proof" in the doc comments hold for one process lifetime only
  (ran).
- Rule: Policy state (grants, revocations, consumed claims, retired fields,
  write bindings) is durable and survives restart, with a restart test for
  each kind.
- Proposed: the recomputation oracle's generated sequences include revoke,
  expiry, and restart (C-133).

### C-104 The outbox has no sink-ceiling check and resends after a restart

- Where: `src/store/security-planes.ts:939-1114`, `:944`, `:971`,
  `:986-1047`; `src/runtime/plan-bundle-runtime.ts:1435`.
- Finding: Checked before each send: digest match, `Expires`, the dispatching
  actor's live role, grant liveness, long-intent liveness, optional fence. Not
  present: any check of `payloadConfId` against a sink or destination ceiling,
  or of who staged the intent. C7: an intent with `payloadConfId = aliceConf`
  to an `https` destination was sent; when the transport threw,
  `dispatchPending` threw with no report, the id stayed in `#inFlight`, and
  the same dispatcher refused it next run; a new `OutboxDispatcher` over the
  same store sent it again. The in-flight mark is not persisted. The test's
  title claims revoked-intent coverage it does not have (no revoked-grant,
  revoked-actor, cancelled-intent, or throwing-transport case). In the
  runtime, outbox intents are staged and nothing calls
  `pendingOutboxIntents()` or a dispatcher (ran, read).
- Rule: An egress checks the payload's label against the destination's
  ceiling at send time; the in-flight state is durable so a restart cannot
  resend blindly; a test's name states only what it asserts.
- Proposed: none stated; the plan idea kept is sink ceilings held outside the
  table of data classes (see "What to keep").

### C-105 Nothing shapes, coarsens, pads, or batches delivery, and handlers read a millisecond clock

- Where: `docs/specs/sandboxing/TIMING_SIDE_CHANNELS.md:42-55`;
  `src/ivm/demand-ivm.ts:2132-2145`; `demo/server.ts:991`, `:1192-1250`;
  `src/runtime/plan-bundle-runtime.ts:2654-2661` (`nowMs`, `nowNsec`);
  `src/ui/slot-bridge.ts:1254-1265`; `src/ui/cold-load.ts:54`, `:61`;
  `src/federation/federated-mesh.ts:1416`, `:1490-1492`, `:1508-1526`;
  `src/store/mmr-slotted-store.ts:754-760`; `src/ivm/rules.ts:468-480`;
  `src/store/security-planes.ts:977-1072`.
- Finding: Today's requirements: no fine clock in lifts, event-delivery
  cadence shaped and backlog capped, `#now` coarsened to at least one second,
  progress cells coarsened. In the package: a grep for
  coarsen/quantiz/jitter/padd/cadence/tick finds only `viewerTzBucket` doc
  comments. Subscribers are called synchronously inside the commit; the demo
  broadcasts right after each event. Handlers can bind `nowMs` and `nowNsec`
  at full millisecond resolution. The Mode B and Mode C shims stamp each
  queued intent with `ts: Date.now()`. The one rate limit is the sealed
  iframe's 1 Hz, which refuses the event rather than queueing it, so counts
  are lost; it has no burst allowance, is keyed by a caller-supplied
  `rootDomain`, accepts a caller-supplied `nowMs`, and is not wired to
  anything. Federation pushes one frame per commit immediately, only when a
  delta passes the lease ceiling, with unpadded length, so whether a commit
  produced a frame is observable. `TimingNormalizedCas` is a blob store that
  checks a label map before touching disk; it does not normalize delivery
  timing and is unused. The cross-space notice limit and the rule fuel window
  are budgets that drop or refuse, not shapers. The plan claims federation
  obeys "the same timing/release bounds as §2.2"; none is implemented. The
  plan also keeps shaping of input at about 1 Hz, which the package does not
  implement and which conflicts with the 100-event burst target (read).
- Rule: The specification states the timing decisions and the code implements
  them or the plan does not claim them. The decisions already taken in this
  session: gestures unshaped, a bound per principal, machine-paced input
  capped, release on a frame tick. Pattern code sees no clock finer than the
  specification allows.
- Proposed: as the rule (review, table row "Timing").

---

## Store and commit

### C-106 Each event is one transaction and one sync; group commit exists and only seeding uses it

- Where: `src/runtime/plan-bundle-runtime.ts:1428`, `:1944`, `:1961`, `:87`
  (chunk size 512); `src/store/sqlite-store.ts:271-276`, `:298-317`;
  `test/store/sqlite-store.test.ts:158`; `src/runtime/space-host.ts:690-710`;
  `demo/server.ts:960`; `benchmarks/faithful-patterns-bench.ts:923`.
- Finding: `commitWave` is `commitGroup([wave])`, which is `BEGIN IMMEDIATE; …
  COMMIT;`. `commitGroup` with many waves is tested ("commits a 100-wave
  durable burst in one amortized transaction") and the only runtime caller is
  `seedTuples`. `SpaceHost` and the demo call `dispatchHandler` once per HTTP
  request. The "10×10 = 100 burst" is 100 separate `dispatchHandler` calls;
  the instrumented run showed 110 `commitGroup` calls for 111 `castVote`
  dispatches (read, ran).
- Rule: Events queued for a space commit as one batch: handlers run in order,
  operators run once, and there is one sync.
- Proposed: use `commitGroup` for handler events: take everything queued as
  one group, one transaction, one sync (followup2 "Write path" item 1; review
  table row "Burst").

### C-107 Shared and per-user writes of one event commit in separate transactions

- Where: `src/runtime/plan-bundle-runtime.ts:1428`, `:1440-1453`;
  `src/ivm/demand-ivm.ts:3489-3500`.
- Finding: After the shared wave, each per-user partition gets its own
  `this.#store.commitWave(…)`. A crash or a thrown error between them leaves
  the shared rows committed and the user rows missing. The per-user waves
  bypass the view engine, so views never receive those deltas; per-user rows
  are re-read from the store on each pull (the relation is scanned twice per
  call). In the probe log, `createRoom`, `joinJoinableRoom`, and
  `openDirectRoom` each show 2 commit groups for 1 dispatch, which is
  consistent with this (read; log).
- Rule: All effects of one event, across every partition, commit atomically,
  and every committed delta reaches the views that depend on it.
- Proposed: commit an event's shared and per-user rows together (followup2
  "Write path" item 1).

### C-108 "Durable" commits use `synchronous = FULL` without `fullfsync`

- Where: `src/store/sqlite-store.ts:707-710` (`journal_mode = WAL`,
  `synchronous = FULL`, `foreign_keys = ON`). Pragma lines verified; timing
  delegated.
- Finding: No `PRAGMA fullfsync` or `checkpoint_fullfsync` anywhere in the
  package. On macOS, SQLite's `fsync()` without `fullfsync` does not flush the
  drive's write cache. Same `@db/sqlite@0.13.0` build (SQLite 3.46.0), one-row
  commit per transaction, median per commit: `FULL` with `fullfsync=0` (what
  the pull request uses) 0.09 to 0.11 ms; `FULL` with `fullfsync=1` 3.93 to
  3.96 ms; `synchronous=OFF` 0.01 to 0.03 ms. The history record shows the
  same gap: `SqliteTupleStore` 1-event "durable" commit 0.424 ms against
  `MmrSlottedTupleStore` 1-event `F_FULLFSYNC` 4.042 ms. With a real flush per
  commit, 100 separately committed votes cost about 400 ms in storage alone
  on this hardware. Every timed path in every slice uses `SqliteTupleStore` on
  a temp-dir file; the store that calls `syncDataSync()` is used by no
  benchmark.
- Rule: A figure called durable is measured with a sync confirmed to reach
  stable media, on a named reference machine.
- Proposed: set `PRAGMA fullfsync = ON` on macOS for any figure called
  durable, and report it on a named machine (followup2 "Write path" item 3;
  review brief item 1).

### C-109 No WAL checkpoint, `wal_autocheckpoint`, or `busy_timeout`

- Where: `src/store/sqlite-store.ts:708-710`.
- Finding: No `wal_autocheckpoint`, no `busy_timeout`, no explicit checkpoint
  call. The WAL reached 417 MiB in the 4,222-topic run (followup2); the probe
  log reports `sqliteWalDiskBytesAfterImport: 126370376` and
  `totalSqliteDiskBytes: 230205536` for the synthetic 4,222-topic run (read,
  ran).
- Rule: The store checkpoints its log on a stated schedule and its disk
  footprint is bounded and measured.
- Proposed: checkpoint the WAL (followup2 "Write path" item 2).

### C-110 One row write touches five tables and stores the row's bytes several times

- Where: `src/store/sqlite-store.ts:992-1191` (`#applyWaveInTx`), `:916`,
  `:1072`, `:1081`, `:1089-1094`, `:1105`, `:1113`, `:1121`, `:1124`,
  `:1180`, `:1203-1209`, `:310-316`;
  `src/runtime/plan-bundle-runtime.ts:1364-1375`.
- Finding: Per delta in the shared partition: one `SELECT` of the current row;
  one `hist` row holding the pre-image bytes; delete of the old row's `refin`
  and secondary-index entries; upsert or delete in `cur`; one `refin` row per
  capability handle; one `idx` row per registered secondary index, each
  holding a full copy of the encoded row as `covered_bytes`; one
  `aspect_postings` row holding the full encoded row again. Per wave: one
  `log` row. Per transaction: one `meta` upsert that rewrites the LtHash blob
  and the MMR peaks. An update is a `-1` delta for the old row followed by a
  `+1` delta for the new row, so one updated row costs old bytes twice
  (`hist`, `aspect_postings`), new bytes twice (`cur`, `aspect_postings`),
  plus index copies (read). In Slice A's attribution the compiled path is
  about 12 times a raw SQLite row write (1.21 ms against 0.10 ms at N=10,000).
- Rule: The bytes written per row change are stated and budgeted, and a row's
  content is stored once per version.
- Proposed: write less per row: keep prior values in the `log` record and drop
  `hist`, or prune it (followup2 "Write path" item 2).

### C-111 `hist`, `aspect_postings`, and `log` grow without bound

- Where: `src/store/sqlite-store.ts` (no `DELETE` for these tables anywhere).
- Finding: Superseded rows are never pruned (read).
- Rule: Every append-only table has a retention rule and a test that the rule
  runs.
- Proposed: drop or prune `hist` (followup2 "Write path" item 2).

### C-112 The `log` row cannot replay its wave

- Where: `src/store/sqlite-store.ts:111-120`, `:1180`.
- Finding: Its payload is only event id, actor, time, and counts (read).
- Rule: If a table is called a log, the specification says what can be
  rebuilt from it, and a test rebuilds it.
- Proposed: keep prior values in the `log` record (followup2).

### C-113 Fields a view filters and orders on are inside the tuple blob, so every read fetches and decodes whole relations

- Where: `src/store/sqlite-store.ts:342-512`, `:379-451`, `:399-432`;
  followup2 profile.
- Finding: `SqliteTupleStore` keeps no in-memory image of rows; every
  `getTuple`, `scanRelation`, index probe, and aspect read is a SQLite query
  followed by `decodeBinaryTuple`. `scanRelation` without a limit reads and
  decodes the whole relation, merges into a `Map`, and sorts the keys in
  JavaScript; it calls `db.prepare` on every invocation. In the profiled
  first read, `scanRelation` took 37 ms for 4,222 rows, about 9 µs each. The
  pull request's own lesson 6 reports a 3 ms floor from reading through the
  foreign-function interface on a warm space (read, ran).
- Rule: The store can select, order, and limit on the fields a plan filters,
  orders, or joins on, without decoding rows that are not returned; reads on
  a warm space do not cross the foreign-function interface per row.
- Proposed: two options are on record. followup2 "Read path" item 3: write
  the fields a plan filters, orders, or joins on as real columns of `cur`
  beside the blob, index them with the label class first, give `scanRelation`
  a predicate, an order, and a limit, and use SQL only to choose rows, keeping
  every kernel in the VM so a function has one implementation. Review table
  row "Reads on a warm space": column arrays in memory.

### C-114 Derived values are not written durably, and the checkpoint stores base rows

- Where: `src/store/sqlite-store.ts:802-808` (`mat`);
  `src/ivm/demand-ivm.ts:1232-1302`, `:1274-1295`;
  `src/runtime/plan-bundle-runtime.ts:2163-2166`.
- Finding: View results live only in operator state. The one durable derived
  artifact is the optional `mat` checkpoint, keyed by `(mat_key, plan_hash)`
  and discardable; it stores the view's base scan rows, not the derived
  output (read). See C-129.
- Rule: The specification states which derived state is durable, and what a
  wake costs as a function of data size.
- Proposed: none stated beyond the view fixes.

### C-115 There are three store implementations, and tests, runtime, and benchmarks each use a different one

- Where: `src/store/sqlite-store.ts`; `src/store/mmr-slotted-store.ts`;
  `src/ivm/statements.ts:585` (`InMemoryTupleStore`);
  `src/runtime/plan-bundle-runtime.ts:670`, `:3663`, `:3754`;
  `src/ivm/demand-ivm.ts:1917-1922`, `:1918`, `:5924`, `:6168`;
  `src/ivm/statements.ts:2459`.
- Finding: `SqliteTupleStore` is used by `PlanBundleRuntime` (hard-typed
  field), `SpaceHost`, the demo, and every benchmark. `MmrSlottedTupleStore`
  is used only by its own test file. `InMemoryTupleStore` is used by most
  unit tests (the view oracle, federation, statements, rules).
  `PlanBundleRuntime.create` defaults `dbPath` to `":memory:"`. The view
  engine has three `instanceof InMemoryTupleStore` branches and the statement
  manager one; `#currentRelationSeq` asks the in-memory store for a
  per-relation sequence and for SQLite uses an engine-local map that starts
  empty and falls back to the global `headSeq()`. The oracle test runs on the
  in-memory branch only (read; grep ran).
- Rule: There is one store interface with no store-specific branches in the
  engine, and the correctness oracle runs against the store production uses.
- Proposed: the custom store is deferred until one server holds every target
  (review brief item 7).

### C-116 The custom store is unused, holds the whole database in memory, and has untested crash windows

- Where: `src/store/mmr-slotted-store.ts:46`, `:51`, `:265-366`, `:376`,
  `:1429-1445`, `:1455-1461`, `:1646-1687`, `:1668`, `:1683-1687`, `:2115`,
  `:2405`, `:2621-2681`, `:2633-2646`, `:3027-3080`, `:3205-3290`;
  `test/store/mmr-slotted-store.test.ts:232`, `:299`, `:343`.
- Finding: Files: `wal.seg0` (frames with magic `CFW1`, 128-byte header,
  hash-chained), `governance.bin`, `checkpoint.bin`, a `cas/` directory, and
  in "enclave" mode `enclave-meta.bin`. Current rows, all history versions,
  all aspect postings, outbox, and egress are `Map`s; reads never touch disk
  except tier-3 blobs. Recovery reads the whole WAL tail into one buffer.
  There is one WAL segment and no rotation. `commitGroup` applies frames to
  memory before the write, so a failed write leaves memory ahead of disk with
  no rollback. A torn tail is detected and truncated; two recovery tests pass.
  Not tested: a crash between checkpoint rename and the meta marker, a crash
  during `governance.bin` append, power-loss ordering (the checkpoint rename
  is not followed by a directory sync). "Enclave AEAD" is a BLAKE3 keyed-XOF
  keystream XORed over the plaintext plus a separate keyed-BLAKE3 MAC: a
  hand-built construction, not a standard AEAD. `TimingNormalizedCas`
  (`:754-760`) is not used by the runtime (read).
- Rule: A store is built only when a measured need exists, is wired to the
  runtime before it is claimed, mutates memory only after the durable write
  succeeds, has fault-injection tests for each crash window, and uses
  standard authenticated encryption from the repository's existing crypto.
- Proposed: deferred (review brief item 7).

### C-117 The SQLite store assumes one process and has no fault-injection test

- Where: `src/store/sqlite-store.ts:136-141` (cached `headSeq`, LtHash, MMR
  state, schemas, per-user heads); `test/store/sqlite-store.test.ts:130`,
  `:477`.
- Finding: The cached `headSeq`/LtHash/MMR make the store single-process.
  Crash safety is delegated to SQLite; the test file has reopen and park/wake
  tests and no fault-injection test (read).
- Rule: The specification states the process model for a space's store, and
  the store detects a second writer.
- Proposed: none stated.

### C-118 `walBytesWritten` is an estimate

- Where: `src/store/sqlite-store.ts:1233-1242` (`#estimateWaveBytes`).
- Finding: The counter is computed, not measured (read). See
  C-172.
- Rule: A reported byte count is read from the storage layer.
- Proposed: count syncs and bytes where they happen (followup2 "Read path"
  item 7).

---

## Views and incremental maintenance

### C-119 `SpaceHost` acquires and immediately releases a lease on every view at mount, so no view is ever maintained

- Where: `src/runtime/space-host.ts:611-614`. Verified by reading.
- Finding: Views are built once by full scan and then sit in the Parked state.
  Nothing in `SpaceHost` or the demo holds a lease or opens an engine
  subscription, so the Maintained regime is not exercised by the running
  system. In the lunch burst no view is maintained on commit.
- Rule: A view with a live subscriber is in the maintained state for as long
  as the subscriber exists, and the measured system is the one in that state.
- Proposed: hold the lease while a subscriber exists (followup2 "Read path"
  item 4).

### C-120 View output is rebuilt per viewer on each read that misses the cache

- Where: `src/ivm/demand-ivm.ts:1035-1104` (Tier 1), `:2397-2547`,
  `:2495-2497`, `:2524-2537`, `:3171-3467` (Tier 2), `:3240-3287`,
  `:4104-4105`, `:4314-4381`, `:4704-4709`, `:4812`. Delegated.
- Finding: Input side: `scan`, `filter`, `map_project`, `inner_join` take
  deltas and emit deltas. `aggregate`, `distinct`, `top_k`, `left_join`,
  `left_aspect_join` take deltas into state and emit nothing downstream
  (`top_k` only sets `dirty = true`; `left_join` returns no deltas). Output
  side: on every pull that misses the cache the result is rebuilt from
  operator state for that viewer: the plain-root path iterates every row in
  the root state with a boundary check per row; `aggregate` sorts all group
  keys and sums the cleared strata; `distinct` sorts all keys; `left_join`
  sorts all left keys and walks every left row; `top_k` re-sorts the entire
  input when dirty and then walks until K cleared rows are found. Any operator
  downstream of a non-exact operator (for example `aggregate -> top_k`) is
  recomputed from streams on each pull. The design avoids per-viewer state at
  the price of O(state) work per viewer per pull.
- Rule: A commit applies its delta to a view's output, and the cost of a read
  after a write is proportional to the change, not to the view's state.
- Proposed: at commit, apply the delta to the view's output, not only to its
  input-side state (followup2 "Read path" item 4; review table row "Views").

### C-121 Subscribers receive the full result, not a delta

- Where: `src/ivm/demand-ivm.ts:2132-2145` (`cursor.onDelta({ committedSeq,
  viewId, result })` where `result = this.pull(…)`);
  `demo/server.ts:1192-1250`.
- Finding: The demo re-evaluates the whole surface for each subscriber key
  after each event and sends the full snapshot (read).
- Rule: A subscriber receives output deltas.
- Proposed: send subscribers the output delta (followup2 "Read path" item 4).

### C-122 The per-viewer result cache is cleared on every commit that touches a bound relation

- Where: `src/ivm/demand-ivm.ts:2101`.
- Finding: Any write to a bound relation invalidates every viewer's cached
  result (read). This is why every read after a write is a full
  re-evaluation: board read after each `submitTopic` at about 9,230 topics
  307 to 385 ms (the first one 969 ms with a 9,230-row scan), 47 to 55 ms at
  2,008 topics; `rankedOptionsView` after one vote at 10,000 votes 395 to 496
  ms (492 to 1,734 ms in the larger run) with 2 store scans returning 10,011+
  rows; room read after each new message 21 to 25 ms (ran).
- Rule: Invalidation is by key, not by relation: a write to a row outside a
  window, with a key below the window's minimum, does not change the window.
- Proposed: invalidate by key, not by relation (followup2 "Read path" item 6);
  a change index ordered by the keys a view selects on (review table row
  "Views").

### C-123 Each new viewer pays a full scan

- Where: `src/ivm/demand-ivm.ts:1332-1338` (viewers registered lazily in
  `pull`); probe log lines 96 to 110.
- Finding: First read by another viewer (Bob, Charlie, a stranger) at 9,234
  topics: 552 to 659 ms, with a 9,234-row store scan each time; their second
  read 0.84 to 0.98 ms. Room at 10,000 messages: Bob's first read 405 to 491
  ms (10,010 rows scanned, 20,168 WASM calls) (ran).
- Rule: View state is keyed by label class, not by viewer: a second viewer
  with the same clearance reads existing state.
- Proposed: key view state by label class, not by viewer (followup2 "Read
  path" item 5).

### C-124 The first read of a view scans and re-evaluates the whole relation

- Where: `src/ivm/demand-ivm.ts:2255-2273`; probe log; followup2 profile.
- Finding: Board (`activeTopicsWindow`) at 4,222 topics: 419 ms and 344 ms for
  the first two reads, each scanning 4,222 rows; about 200 ms in a run with
  no earlier phases. Room at 10,000 messages: first read 476 ms
  (`rowsVisited=10,213`, 19,950 WASM calls) against 31 ms at 100; the uncached
  10k/100 ratio is about 15 times. Topic detail `top/45`: 575 ms at 4,222
  topics and 1,706 ms at 9,229 topics (9,229 rows scanned, 42,711 `getTuple`
  calls); 1.8 to 2.9 s with the local snapshot. `topicCommentsView` 709 ms
  (6,810 rows scanned, 20,433 gets); `topicLinksView` 564 ms (5,639 rows,
  16,917 gets). Hub backlinks first read 235 to 249 ms (407 to 444 ms with
  the local snapshot). `rankedOptionsView` first read at 10,000 votes 388 to
  479 ms; at 117 votes 9 to 12 ms (ran; verified from the probe log).
- Rule: A first read's cost is bounded by the window it returns plus index
  work, and is measured at 10 and 100 times the history.
- Proposed targets for this dataset once the read-path changes are in
  (followup2): first read under 1 ms, read after a write under 0.2 ms, another
  viewer's first read under 1 ms, each unchanged at 10 and 100 times the
  history.

### C-125 Every `scan` state holds the whole relation in memory, once per view and per parameter binding

- Where: `src/ivm/demand-ivm.ts:2255-2273`, `:2409-2431` (`rows: new Map()`),
  `paramMats`.
- Finding: The initial build is a full `store.scanRelation` per scanned
  relation; each view, and each parameter binding of a view, has its own copy
  (read). The probe run's process memory: `rssBytes` 1,103,790,080,
  `heapUsedBytes` 221,003,416.
- Rule: Operator state is shared across views and parameter bindings that read
  the same rows, and memory per view is stated as a function of data size.
- Proposed: none stated beyond C-123.

### C-126 Per-commit maintenance cost grows with state size

- Where: `src/ivm/demand-ivm.ts:2105`, `:2392`, `:6062-6124`
  (`#computeViewValidUntil`); `scripts/ivm-probe.ts` (P4).
- Finding: After every commit that touches a Maintained view the engine
  recomputes the view's expiry bound by visiting every row in every operator
  state. Maintained `scan -> aggregate` on `InMemoryTupleStore`, one-row
  commits, 200 commits per size: 1,000 rows 127 µs per commit (control with
  the view not leased: 80 µs); 10,000 rows 402 µs (82 µs); 100,000 rows 2,287
  µs (87 µs). The attribution to `#computeViewValidUntil` is from reading; it
  was not profiled. The same function runs on every catch-up (ran).
- Rule: Per-commit maintenance cost is independent of view size; any bound
  such as an expiry is maintained incrementally. A benchmark asserts it at
  three sizes.
- Proposed: none stated beyond applying deltas to output.

### C-127 Parked catch-up is proportional to all changes to the bound relations, not to relevant changes

- Where: `src/store/sqlite-store.ts:793-800` (`aspect_postings` keyed
  `(relation_id, seq, op_idx)`); `src/ivm/demand-ivm.ts:2323-2394`;
  `test/ivm/demand-ivm.test.ts:1263-1276`; `scripts/ivm-probe.ts` (P3).
  Delegated.
- Finding: The regime test commits its 10,000 "unrelated" waves to a
  different relation (relation 99). P3 parks a `scan -> filter(group ==
  "mine")` view, commits 10,000 rows to the same relation that fail the
  filter, and pulls: `rowsVisited = 10000`, `frontierHit = false`, result
  unchanged at 10 rows (ran).
- Rule: Catch-up cost is proportional to the changes that match a view's
  selection keys.
- Proposed: a change index ordered by the keys a view selects on (review table
  row "Views"); invalidate by key (followup2 "Read path" item 6).

### C-128 A relation read inside a kernel forces a full rebuild on any change

- Where: `src/ivm/demand-ivm.ts:2071-2072`, `:2344-2345` (`needsFullRebuild`).
- Finding: as stated (read).
- Rule: A read inside a kernel is a declared dependency with a key, maintained
  like a join.
- Proposed: none stated.

### C-129 The checkpoint stores the base relation, so a wake re-runs the whole view

- Where: `src/ivm/demand-ivm.ts:1274-1295`;
  `test/ivm/demand-ivm.test.ts:1347`.
- Finding: `saveCheckpoint` serializes the view's scan rows, not operator
  state. Wake cost is a decode and re-run of the whole relation; the test's
  `rowsVisited === 1` counts only the tail posting (read, ran).
- Rule: A checkpoint stores the state needed to answer without re-running the
  view, and the wake test counts all work done.
- Proposed: none stated beyond C-172.

### C-130 A capped `top_k` checkpoint returns nothing after a wake followed by deleting the top rows

- Where: `src/ivm/demand-ivm.ts:1246-1273` (keeps the first `max(4 * limit,
  256)` rows in sort order); `scripts/ivm-probe.ts` (P2). Delegated.
- Finding: 1,000 rows, `top_k` limit 3, checkpoint, park, wake (top 3 = 999,
  998, 997, correct), then delete the top 300 rows. The engine returns an
  empty result; the correct answer is 699, 698, 697 (the store holds 700
  rows). The same truncation gives a wrong answer for any viewer who cannot
  see the first 256 rows (ran). Not reachable by the existing oracle
  scenario.
- Rule: A truncated window state records that it is truncated and refills
  from the store when its retained rows are exhausted, for every viewer.
- Proposed: fix the defect (followup2 "Read path" item 8); acceptance: the
  recomputation oracle with restart and delete (C-133). The plan
  idea kept is checkpoints capped to a multiple of the window.

### C-131 Retracting a spilled aggregate row after a new viewer registers is dropped

- Where: `src/ivm/demand-ivm.ts:68` (`MAX_DIRECT_STRATA = 64`), `:2972-2974`,
  `:3027` (`if (d.weight === -1) continue;`; followup2 cites near `:3023`),
  `:3132-3168` (`#computeEffectiveMask`), `:1332-1338`;
  `scripts/ivm-probe.ts` (P1). Delegated.
- Finding: Past 64 active classes, rows of further classes go into spilled
  buckets keyed by a string with one `0`/`1` per currently registered viewer.
  The mask is computed from the viewers registered when the delta is applied;
  a retraction computes it again, and if a viewer registered in between, the
  key differs, the bucket is not found, and the retraction is dropped. P1: 70
  rows in 70 classes (6 spilled), Alice pulls and sees count 70, one spilled
  row is retracted, Alice pulls again and still sees 70 while the store has 69
  rows (ran). The oracle's 40 retracted rows are `u0..u39`, all in direct
  strata; no spilled row is retracted there.
- Rule: The key under which a row's contribution is stored does not depend on
  mutable context such as the set of registered viewers; a retraction that
  finds no contribution is an error.
- Proposed: fix the defect (followup2 "Read path" item 8); acceptance: the
  recomputation oracle with a second viewer joining.

### C-132 Cached per-viewer decisions in spilled buckets survive a policy change

- Where: `src/ivm/demand-ivm.ts:986`, `:4386-4391`.
- Finding: The bucket stores a per-viewer decision map and reuses it at read
  time, guarded only by `minValidUntilSec`. A policy change bumps
  `#policyEpoch` and does not rebuild buckets, so a viewer whose clearance
  was revoked after the bucket was built keeps the cached `true`. Read only;
  no revocation scenario was built. Cost is O(registered viewers) boundary
  checks per spilled delta (read).
- Rule: A cached clearance decision is keyed on every epoch it depends on.
- Proposed: none stated; covered by the oracle's revoke case.

### C-133 The recomputation oracle is one scripted scenario on the in-memory store

- Where: `test/ivm/demand-ivm.test.ts:159-592`, `:586-591`, `:596-995`.
  Delegated.
- Finding: About 30 comparisons, passing. Covered: insert, retraction,
  replace with a different label ("vote recast"), time passing an `Expires(t)`
  label, a changed `viewerTzBucket` string, 120 distinct classes in one
  aggregate, retraction of 40 of them; viewers Alice and Bob in `fail` and
  `cleared` modes; root operators `aggregate`, `top_k`, `distinct`,
  `left_aspect_join` over a bare `scan`. Not covered: `left_join` (the oracle
  returns empty rows for any other root), any composed pipeline,
  `filter`/`map_project`/`inner_join` as inputs, policy change or revocation
  (`notifyPolicyChanged` is never called), restart or COLD wake, parked
  catch-up, the SQLite store, per-user partitions, parameterized views, random
  operation sequences. "Midnight rollover" is only a different bucket string;
  no operator in the scenario depends on the date. The claims "all 5 pull
  regimes" and "differential oracle" are narrower than stated.
- Rule: Recomputation is a gate before any latency is reported: a from-scratch
  evaluator must agree with the incremental one after every event in a
  generated sequence that includes delete, relabel, revoke, expiry, restart,
  and a second viewer joining, on the production store.
- Proposed: as the rule (review brief item 3).

### C-134 Cross-space "wish" relations are fetched in full on every query

- Where: `src/runtime/plan-bundle-runtime.ts:1543-1563`, `:2682-2872`.
- Finding: A synchronous call into the other space's `queryView` on every
  query, re-encoded and passed in as `externalRelations` (read).
- Rule: A cross-space dependency is maintained by deltas with a stated
  freshness, not re-fetched per query.
- Proposed: none stated; across servers is a later phase (review table).

### C-135 The Magic-Sets promotion check counts a table by scanning and decoding it

- Where: `src/ivm/demand-ivm.ts:1416`
  (`this.#store.scanRelation(param.relationId).length`).
- Finding: as stated (read).
- Rule: A planner decision uses a maintained statistic, not a scan.
- Proposed: none stated.

### C-136 The statement query path in `statements.ts` is not the one the runtime uses, and it reads slot positions literally

- Where: `src/ivm/statements.ts:1744-1750`, `:2317`, `:2362`, `:2450`;
  `src/runtime/plan-bundle-runtime.ts:728`, `:732`, `:750`, `:755-762`,
  `:765`.
- Finding: `PlanBundleRuntime` constructs a `StatementUniverseManager` and
  only calls its `register*` methods; the runtime queries through the view
  engine. The standalone query code reads `stmt.values[1]`, `stmt.slots[2]`,
  `stmt.values[2]` and does not use `schema.statementKeyLayout`, which the
  runtime and the view engine use. `commitStatementBatch` has no caller in
  `src/`, `test/`, or `benchmarks/`, never emits a cross-space notice, and
  hard-codes `rateLimited: false` (probe A8) (read, ran).
- Rule: One implementation answers statement queries, and the tests exercise
  that one.
- Proposed: none stated.

---

## Runtime host and API

### C-137 Most listed subsystems are reachable only from their own tests and benchmarks

- Where: review "Scope and repository conventions"; review-D sections 5, 9,
  13 and Appendix C section 0.
- Finding: The running system is `SpaceHost` + `PlanBundleRuntime` +
  `SqliteTupleStore` + `DemandIvmEngine` + a self-attesting trusted-surface
  check. Not instantiated by the runtime, `SpaceHost`, or the demo:
  `MmrSlottedTupleStore`, `AutonomousRuleEngine`, `SpaceSecurityPlane`,
  `LinearNullifierSet`, `applyUserUndo`, `TimelineBranchOverlay`,
  `applyOwnerSpaceRecovery`, `SchemaEvolutionEngine`, `OutboxDispatcher`,
  `WitnessQuorumFence`, `MemberSnapshotVault`, `DeclaredPolicyRatchet`, cold
  load (`ServerFirstScreenAssembler`), optimism
  (`RebaseableOptimisticClient`, `ServerPredecessorCoordinator`), slot bridge,
  `ZeroCommitLlmStreamSideband`, `SealedIframeHost`, federation
  (`FederatedMesh`, `CoHostedActorPool`, `SpaceActor`), `BridgeMembrane`.
  `src/runtime/*.ts` and `demo/*.ts` import nothing from `src/federation/`.
  The package imports from other workspace packages only
  `@commonfabric/api/cfc`, `@commonfabric/text/utf8`,
  `@commonfabric/js-values/*`, CFC functions from `@commonfabric/runner/cfc`,
  and a type from `@commonfabric/memory/interface`. No import of
  `@commonfabric/memory` storage, the runner's `Cell`, scheduler, or
  transactions, `@commonfabric/html`, `@commonfabric/ui`, `shell`, or
  `toolshed` (ran, read).
- Rule: A subsystem is claimed only when the running system calls it and an
  end-to-end test exercises it. Work proceeds one end-to-end slice at a time.
- Proposed: one slice at a time, end to end; start with a vote cast and recast
  for three viewers in browsers; do not start a second slice, a compiler, or a
  native executor until the first holds its targets. Deferred until one server
  holds every target: the custom store, the Rust VM, federation, enclaves, the
  bridge, schema evolution, and the explainer (review brief items 2 and 7).

### C-138 The runtime's clock is assigned once at construction and never updated

- Where: `src/runtime/plan-bundle-runtime.ts:717`, `:974` (`const nowMs =
  input.nowMs ?? this.#nowMs`), `:3765`.
- Finding: Neither `SpaceHost.dispatchHandler` nor the demo passes `nowMs`, so
  in the demo every event and every expiry check uses the mount time. In the
  rule engine `nowSec` defaults to the constant `1000` when the caller omits
  it (`src/ivm/rules.ts:464`, `:493`) (read).
- Rule: The host supplies the current time for each event from one clock, at
  the resolution the specification allows; no default constant stands in for
  time.
- Proposed: none stated.

### C-139 The rule engine has no trigger matching, uncharged over-budget runs, caller-dependent cascade limits, and loses pending work across engines

- Where: `src/ivm/rules.ts:218-225`, `:306`, `:309-312`, `:352-429`, `:456`,
  `:489-498`, `:520-534`, `:536-555`, `:557-566`, `:583-593`, `:618-655`,
  `:658-665`, `:683-685`, `:710`, `:811-825`, `:830`, `:994`, `:1005-1008`;
  probes B1 to B7 (ran). Not instantiated by the runtime
  (C-137).
- Finding:
  - No trigger query and no subscription to the store: a caller pushes deltas
    into `enqueueTriggerDeltas` and calls `firePending`.
    `manifest.triggerSourceId` is never compared with `delta.relationId`. B2:
    a delta for relation 999 fired a rule whose manifest says
    `triggerSourceId: "1"`.
  - A rule runs as its sponsor with `trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1, policyEpoch: 1, grantEpoch: 1`. Reads are a full
    `scanRelation` of every declared read relation, including the sponsor's
    user partition, once per activation.
  - The fire path checks only `isSponsorAuthorized`, not `rule.status`. B1:
    after `authorizeSponsor` again the rule fires while `ruleStatus()` still
    reports `halted-sponsor-revoked`. The halt status is per rule, not per
    conf level.
  - Fuel: an over-budget run still executes the handler and the bucket is not
    charged; faulted runs are not charged. B5: budget 6, handler cost 5, 50
    triggers gives 1 fired, 49 refused, 250 fuel executed, `fuelUsedInWindow`
    = 5. The handler ran 50 times.
  - A write to a relation not in `targetRelationSchemas` skips
    `verifyCommitAttempt` and uses the handler-produced
    `wt.header.declaredConfId` as the ceiling. `exec.deletedKeys` are
    committed as `-1` deltas with no flow or authorization check.
  - Coalescing is per `(relationId, primaryKey)` within one
    `enqueueTriggerDeltas` call only. B3: `+1` and `-1` for the same key in
    two separate calls both fired; 100 distinct keys in one call gave 100
    fires.
  - `hopCount` is caller-supplied; the engine never re-enqueues its own output
    and has no cycle detection. B6: feeding a rule's output back 25 times with
    `hopCount: 0` fired 25 times.
  - The journal array grows without bound and is re-serialized whole on every
    enqueue and fire. Restore happens only inside `firePending` and only when
    the in-memory journal is empty. B7: a new engine over the same store that
    enqueues `c` before firing overwrites the checkpoint with `[c]`; `a` and
    `b` are gone and the new record reuses id `act:1`.
- Rule: A rule fires from a trigger query the engine evaluates itself; fuel is
  charged before or for every execution; cascade depth is tracked by the
  engine; pending activations are durable and restored before any new one is
  accepted; every write and delete a rule produces passes the same commit
  checks as a handler's.
- Proposed: none stated.

### C-140 The runtime hard-codes structural conventions specific to the demo use cases

- Where: `src/ivm/statements.ts:1172-1174` (target column found by name
  `"target"` or `"targetCap"`; with no such column every capability in the
  row is indexed, `:1180-1186`), `:1744-1750` (five-slot statement layout),
  `:621` (default `spaceDid = "did:key:z6MkSpace"`);
  `src/store/security-planes.ts:1013`, `:1264`, `:1323`, `:1646` (role
  strings `"writer"`, `"owner"`); `src/ui/cold-load.ts:60-61`, `:333`,
  `:712-720`, `:837-839`, `:1272-1280`, `:1350` (a single "composer", the
  action token `composerSubmit`, companion rows always rendered as
  `<cf-badge>` showing `values[0]`, default preload URLs and theme colors);
  `src/runtime/plan-bundle-runtime.ts:2774-2811` (the `foreignSource` import
  path that maps a companion row's principal through
  `represents-principal`/`authored-by`, the profile-lookup use case
  generalized); `src/federation/bridge-membrane.ts:44-46`, `:692`, `:720`,
  `:741` (relation ids 9001 to 9003 and fixed migration relation names).
- Finding: as listed (read).
- Rule: A structural convention the runtime depends on (a column role, a
  layout, a role name) is declared in the schema or the specification, not
  matched by a literal name.
- Proposed: none stated.

### C-141 The bridge to the existing runtime operates on stand-in types

- Where: `src/federation/bridge-membrane.ts:7-10`, `:80-92`, `:144-266`,
  `:158`, `:269-299`, `:436-571`, `:574-595`, `:674-682`, `:794-1032`;
  `test/federation/bridge-membrane.test.ts:391-428`, `:447`.
- Finding: Three unrelated pieces: `BridgeMembrane` (a `WeakMap<object,
  CapabilityRef>` wrapper), `SqliteSidecarAtomicCutover` (writes arrays of
  stand-in rows as JSON-string tuples), `OfflineSpaceCloneMigrator` (drops
  documents classified `computed` or `ui`, writes the rest as `[docId,
  entityType, JSON.stringify(value)]`, and "verifies equivalence" by reading
  back what it just wrote). `BridgeCellProxy`, `V2SidecarRow`,
  `V2LegacyCellEntry`, and `V2SnapshotDocument` are defined in this file;
  nothing reads a real memory-v2 database or a real `Cell`. `$link` is the
  string `/${targetSpaceDid}/${handleId}` while the doc comment says
  "`/of:...`"; the existing link shape is not consulted. Classification is by
  id prefix (`computed:`, `[UI]`, `op_`); in memory v2 `op_` is a table-name
  prefix and not a document id, and `[UI]` did not surface as a document-id
  prefix in the reviewer's grep (not exhaustive). The "> 80% reduction"
  assertion follows from the fixture: 3 kept documents plus 20 synthetic
  `computed:`/`[UI]:` documents (read).
- Rule: A migration or bridge is tested against real data from the system it
  bridges, and its equivalence check compares against the source, not against
  its own output.
- Proposed: the bridge is deferred (review brief item 7).

### C-142 There are no workers, mailboxes, or eviction policy; "actors" are objects in a `Map`

- Where: `src/federation/actor-pool.ts:338-540`, `:441-454`, `:911-920`,
  `:1132-1134`, `:1477`; `docs/plans/compiled-relational-runtime.md` §4.4
  item 1.
- Finding: `CoHostedActorPool` is `Map<string, SpaceActor>` plus a
  label-translation cache; `fanOutRootSummaryPull` is a synchronous `for`
  loop. `SpaceActor` is a plain object bundling a store, CFC engine, view
  engine, universe manager, rule engine, security plane, and a `policyEpoch`
  integer: no mailbox, no message type, no sequencer, no scheduling. Other
  code calls `actor.store.commitWave(…)` directly. "Zero-copy" means the join
  returns references to the other actor's tuple objects. The pool has no
  eviction policy (no LRU, no idle timer, no memory budget) and nothing
  re-parks an actor after a wake. Callers park explicitly, and the federation
  tests and benchmark call `store.parkCold()` on the store, bypassing
  `SpaceActor.parkCold()` (`benchmarks/federation-slice.ts:856`, `:1366`;
  `test/federation/actor-pool.test.ts:795`;
  `test/federation/federated-mesh.test.ts:561`). Checkpoint wake is not
  exercised in the pool: `evictToCold` saves checkpoints only for views with a
  `mat`, and no federation test or benchmark registers a view on a
  `SpaceActor`. The plan describes "independent lightweight actors scheduled
  across a multi-core Rust worker pool" executing "in parallel across CPU
  cores" (read).
- Rule: The specification states the process and thread model for co-hosted
  spaces, how a space's turn is sequenced, and the eviction policy, and the
  implementation is measured under that model.
- Proposed: none stated; across servers is a later phase.

### C-143 Cross-space statement notices, rate windows, and their log are in-memory and nothing delivers a notice

- Where: `src/ivm/statements.ts:48-49`, `:1414-1419`, `:1838-1888`,
  `:2164-2179`.
- Finding: A notice is emitted only when `schema.announcedAcrossSpaces`, the
  target is in another space, and `existenceConf` flows to
  `targetSpaceReaderCeilingConfId` (default public). The rate limit is per
  `(issuerDid, targetSpaceDid)`, default 10 per 60 s; over the limit the
  notice is dropped and the committer gets `rateLimited: true`. Notices, rate
  windows, and the skip-audit log are in-memory arrays and `Map`s; nothing
  delivers a notice to another space from this file (read; test ran).
- Rule: A cross-space effect is durable and has a delivery path with a test
  that observes it in the other space.
- Proposed: none stated.

---

## Across spaces and servers

### C-144 The "4-server WAN" is objects in one process

- Where: `src/federation/federated-mesh.ts:1137`, `:1156-1161`;
  `src/federation/actor-pool.ts:88-91`. Delegated.
- Finding: "Servers" are `FederatedServerNode` objects in a `Map` inside one
  `FederatedMesh`, reached through `requireServer(serverId)` and called
  directly. A grep of the federation source, tests, and benchmark for `new
  Worker`, `setTimeout`, `setInterval`, `postMessage`, `structuredClone`,
  `MessageChannel`, `Deno.listen`, `Deno.connect`, `WebSocket`, `fetch(`,
  `Atomics`, `SharedArrayBuffer` returns one hit, a comment. No link, loss,
  reordering, partition, or concurrency (read, ran).
- Rule: A claim about servers is measured across processes with a socket
  between them.
- Proposed: across servers is a later phase, after one server holds its
  targets, because nothing can be learned from a constant (review table row
  "Across servers"; brief item 7).

### C-145 "Parallel" RPCs run serially, and reported compute is about the sum

- Where: `src/federation/actor-pool.ts:186`, `:189-231`, `:203-212`.
- Finding: `callParallelRpcs` maps synchronous handlers under `Promise.all`;
  each runs to completion in map order. Probe P2 (Appendix A): four 20 ms busy
  handlers give `reportedComputeMs: 80.1`, wall 80.2 ms. The doc comment says
  "max server compute latency". The number errs high, and it is not a model
  of K servers computing concurrently (ran).
- Rule: Concurrency is measured with concurrent executors.
- Proposed: none stated beyond C-170.

### C-146 Only the delta push is byte-encoded; other paths pass JavaScript objects and closures by reference

- Where: `src/federation/federated-mesh.ts:770` (`predicateFn`), `:989`,
  `:1004-1018`, `:1058-1130`, `:1246-1250`, `:1529`, `:1562`, `:1586-1598`,
  `:1650`, `:1712-1747`, `:1809-1818`, `:1987`.
- Finding: Encoded: the delta push (`encodeFederatedDeltaFrame` and
  `decodeFederatedDeltaFrame`, in the same process). Not encoded: lease
  establishment hands the consumer the provider's `StoredTuple` objects and
  the provider's `ConfClassInterner` instance (probe P4:
  `mirrorSharesValuesArrayWithProviderStore: true`); the sub-plan request
  carries a JavaScript closure `predicateFn`, which cannot cross a wire; the
  sub-plan response rows are objects and `wireBytes` is an estimate (probe P7:
  a row holding a 100,000-character string reports `wireBytes: 132` while
  `JSON.stringify(rows).length` is 100,144); a 16-byte `FrontierUnchanged`
  frame is built and only its `.length` is used; the revocation push has no
  frame (a direct call; the doc comment names a `LeaseRevokedFrame` that does
  not exist); receipt fences are closures calling methods on the remote actor
  object (read, ran).
- Rule: Every message between servers has a specified byte encoding, is
  encoded and decoded in tests, and its reported size is the encoded length.
- Proposed: none stated beyond a real socket.

### C-147 The lease MAC is reproducible from public fields and never verified

- Where: `src/federation/federated-mesh.ts:132`, `:180-181`, `:295-298`,
  `:314`.
- Finding: The MAC is `blake3` over a string that concatenates the key with
  public fields; the default key is `cf-lease-key:${serverId}`, derived from
  the public server id. Probe P4 reproduces `macHex` from the lease's own
  public fields. `macHex` is never verified: after setting the consumer's
  lease copy to `validUntilSec = 10_000_000` and `macHex = "00"`, a read at
  `nowSec = 999_999` returns `"available"` (ran).
- Rule: A lease is authenticated with a key the holder cannot derive, and
  every use verifies it.
- Proposed: none stated.

### C-148 Nothing authenticates the consumer server or the viewer, and witnesses and receipts carry no proof

- Where: `src/federation/federated-mesh.ts:1243`, `:1392-1396`, `:1653`,
  `:1880-1894`; `src/federation/actor-pool.ts:460-539`;
  `docs/plans/compiled-relational-runtime.md` §4.4 item 2.
- Finding: The remote server evaluates with the `viewerContext` object the
  consumer supplies. The witness `{spaceDid, seq, mmrRootHex}` is copied from
  the lease; no code verifies a row against that root, and no commit records
  the witness although the plan says leases "record pinned witnesses in
  commits". `VerifyReceiptFresh` is a comparison of expected `policyEpoch`,
  `headSeq`, row `updatedSeq`, and a grant-active lookup, with no signature or
  proof (read).
- Rule: A remote server authenticates the requesting server and the viewer it
  speaks for; a witness or receipt is verifiable by the party relying on it.
- Proposed: none stated.

### C-149 Lease issuance ignores the grant's grantee and resource and takes the ceiling from the requester

- Where: `src/federation/federated-mesh.ts:1198-1250`, `:1209`, `:1241`;
  `src/store/security-planes.ts:369-382`.
- Finding: `isGrantAuthorizedNow` checks only that the grant id exists, is
  unrevoked, and unexpired. The ceiling is `input.grantCeilingClauses ?? []`
  and the TTL is caller-supplied with no default, renewal, or heartbeat (tests
  use 60 and 120 s; the benchmark 3,600 s). Probe P3 (Appendix A): using
  Alice's grant, `granteePrincipal: "did:key:SomeoneElse"`, and ceiling
  `[user(BOB)]`, the lease is issued with `snapshotRowCount: 2` and the
  consumer mirror holds `["bob-1", "BOB SECRET"]`. A second lease on relation
  3, not named by the grant's `resource: "remote_items"`, is issued with 1
  row. Read-time clearance on the consumer still withheld the Bob row from
  both viewers, because the mirrored label is an opaque
  `CrossSpaceReference`, but the plaintext value is held on the consumer
  server. Mirrored values are copied unredacted and integrity is set to
  `EMPTY_INTEG_ID` (ran).
- Rule: The provider derives a lease's scope, ceiling, and lifetime from the
  grant, checks the requester against the grantee, and never ships a row the
  grant does not cover.
- Proposed: none stated.

### C-150 The simulation cannot express an in-flight revocation, and no race is tested

- Where: `src/federation/federated-mesh.ts:341-357`, `:416-422`, `:498-510`,
  `:1306-1316`, `:1564-1607`; `src/federation/actor-pool.ts:149`;
  `test/federation/federated-mesh.test.ts:400-403`, `:408-420`, `:881-918`;
  `benchmarks/federation-slice.ts:1449-1468`.
- Finding: `sendOneWay` runs `deliver()` synchronously before its first
  `await`, so the consumer is purged in the same tick as the provider-side
  revoke; 25 ms is reported and no interval exists in which the consumer still
  holds the lease (probe P5). If the revocation frame never arrives, reads
  return `"available"` until TTL expiry (`"available"` at t=1001 and t=4599,
  `"unavailable"` at t=4600 with TTL 3,600 s); with the benchmark's TTL the
  bound is one hour. Lease expiry does not purge `rowsByPk`
  (`mirrorRowsStillHeld: 1`). Rows already written on the consumer by a rule
  fired from a pushed delta are not retracted on revocation; the test asserts
  the rule-written row exists before revocation and nothing afterwards. No
  test races revocation against a mirror read, a pushed delta (the guard at
  `:416-422` is unexercised), or a commit that depends on remote state (ran,
  read).
- Rule: Revocation semantics are specified for every interleaving with a
  read, a delta, and a dependent commit, including what happens to data
  already derived from the revoked source, and each interleaving has a test
  over a transport with real delay.
- Proposed: leases and revocation change what CFC decides and need rulings
  (review table row "CFC").

### C-151 A fenced commit still commits when the grant is revoked after the check

- Where: `src/federation/federated-mesh.ts:1698-1765`, `:1750-1765`.
- Finding: Check-then-commit with nothing held on the remote: fence results
  are awaited, then `localActor.store.commitWave` runs. Probe P6: start
  `commitWithFederatedReceiptFence` without awaiting, revoke the remote grant
  and overwrite the guarded row, then await. Result: `outcome: "committed"`,
  local row `["out", "committed-after-revoke"]`, `remoteGrantStillValid:
  false`. Over a real link the window is at least half a round trip (ran).
- Rule: A commit that depends on remote state either holds that state for the
  commit's duration or records the basis it checked so the dependence can be
  detected and repaired.
- Proposed: none stated.

### C-152 Multi-hop remote reads consult no grant and return unchecked rows

- Where: `src/federation/federated-mesh.ts:1620-1634`, `:1636-1644`,
  `:1826-1866`, `:1888-1901`, `:1915-1917`, `:1958-1976`.
- Finding: No grant is consulted anywhere in `shipSubPlanPull` or
  `#executeServerSubPlanBatch`. Root rows get `checkBoundary`; join-target
  rows do not. Probe P7: with no grants registered and Alice as viewer,
  joining to a row labeled `user(BOB)` returned `[["m1", "p-bob", "public
  text", "BOB-ONLY JOIN TARGET"]]`. The frontier-cursor delta path redacts
  labels and applies `predicateFn` with no `checkBoundary` and no
  `projectedSlots`: the full projection withholds a Bob-labeled root row from
  Alice, and the same request with a stale cursor returns `[["m2", "x",
  "BOB-ONLY ROOT ROW"]]`. Demand-leak confinement is a check of
  caller-declared `predicateConfClauses` against the remote node's
  `authorityCeilingClauses`; the actual `predicateFn` is not analyzed, and
  with `predicateConfClauses` omitted the check is skipped (ran).
- Rule: Every row that leaves a server, on every path including joins and
  delta catch-up, passes the grant and boundary checks for the requesting
  viewer.
- Proposed: none stated.

### C-153 Query shipping is a hand-built join descriptor run by a nested-loop evaluator, and cannot cross servers

- Where: `src/federation/federated-mesh.ts:720-735`, `:753-783`,
  `:1782-2008`, `:1869`, `:1921-1954`, `:1984-1986`;
  `src/federation/actor-pool.ts:363-366`, `:451`;
  `benchmarks/federation-slice.ts:1285-1323`.
- Finding: `SubPlanTargetRequest` is a hand-assembled descriptor of equi-joins
  by slot index; no `PlanBundle`, `GraphIr`, or compiled sub-plan is
  referenced. The remote runs `store.scanRelation` on the root, then per join
  step a full scan of the target relation or `getTuple` by key, in a nested
  loop. `DemandIvmEngine` is not used (the only call on it in
  `src/federation` is `evictToCold()`). All join targets must be on the same
  node; a chain that crosses servers is not handled and not tested. No view
  is maintained from a mirror: the "Maintained" mirror is a `Map<string,
  StoredTuple>` and the join is recomputed per read (read).
- Rule: A shipped sub-plan is compiler output evaluated by the same engine as
  a local view.
- Proposed: none stated.

### C-154 Label identifiers are compared across interners

- Where: `src/ui/cold-load.ts:710-711`, `:1170-1180`.
- Finding: Companion rows in Mode B are evaluated with the primary space's
  render profile although their `confId`s come from the companion space's own
  interner. Probe C3 (Appendix B): two engines assigned different ids (room
  interner size 2, profile interner size 3) (ran).
- Rule: A label identifier is meaningful only within the dictionary that
  issued it; a row that crosses spaces has its labels re-stamped through a
  dictionary before any check (the plan idea kept in "What to keep").
- Proposed: none stated.

---

## Client, rendering, and trusted actions

### C-155 There is no client: cold load, optimism, and slot bridge are function calls in the server's process

- Where: `src/ui/` (all files); `demo/server.ts:26-30`; `demo/ui-html.ts:
  1141-1159`, `:1191`, `:1213-1262`, `:1554`, `:1910`, `:1933-1990`, `:1978`,
  `:2045`.
- Finding: Every class in `src/ui` is an in-process TypeScript model. None
  imports `@commonfabric/ui`, `@commonfabric/html`, or `@commonfabric/runner`,
  and none touches a DOM (no `document`, `Element`, `customElements`,
  `requestAnimationFrame`). The demo server and browser client use none of
  cold load, optimism, or slot bridge; the demo imports three types from
  `src/ui`. The only renderer of `uiTree` is `demo/ui-html.ts`, a string of
  browser JavaScript. `cf-*` tags there are not the repository's components:
  `resolveDomTag` maps `cf-button` to `button`, `cf-input` and
  `cf-submit-input` to `input`, `cf-textarea` and `cf-message-input` to
  `textarea`, and leaves the rest as unknown elements styled by CSS (read).
- Rule: Client behavior is claimed only for code that runs in a browser
  against the repository's `cf-*` components, exercised by a browser test.
- Proposed: the first slice is measured with three viewers in browsers
  (review brief item 2).

### C-156 The UI surface has two parallel encodings and wrong bindings for unsupported input

- Where: `src/types.ts:718-742`, `:761-774`, `:777-806`, `:809-836`;
  `src/compiler/lower.ts:5332-5432`, `:5625-5650`, `:5803-5911`.
- Finding: Each JSX root becomes a `UiSurfaceManifest` with an `htmlTemplate`
  (an HTML string with `data-cf-slot="hole_N"` markers plus `slotBindings`
  with sink class `display`, `remote_load`, or `text_integrity`) and a
  `uiTree`. For the counter all five holes bind `slotId: 0`. Appendix B's grep
  found that `surface.htmlTemplate` and `surface.uiTree` are not referenced
  anywhere in `src/ui`; review-B, from reading and without exercising it, says
  `src/ui/cold-load.ts` renders from `htmlTemplate`. The two readers disagree,
  and the grep is the executed evidence (read, ran).
- Rule: The plan has one UI representation, and the server-side renderer and
  the client both consume it.
- Proposed: none stated; the `UiNode` tree is under "What to keep".

### C-157 Cold-load "client" state is literals the code under test writes

- Where: `src/ui/cold-load.ts:53-54`, `:370`, `:742-789`, `:796-872`,
  `:880-980`, `:1204-1311`, `:1318-1438`, `:1328`, `:1385`, `:1406-1415`,
  `:1432-1433`.
- Finding: Mode A returns a JSON frame of raw rows with label ids (the comment
  says "JSON/CBOR-equivalent"; the encoding is JSON). Mode B returns
  server-formatted slot values plus a 162-byte shim. Mode C yields three
  objects including an HTML string with Declarative Shadow DOM. The "client"
  is `stampModeBClientBootstrap()` and `adoptModeCClientState()`, plain
  functions in the same module. `adoptModeCClientState` counts `<template
  shadowrootmode="open">` with a regex, returns the literals
  `domSlotMutations: 0, roundTripsAdded: 0`, never reads its `counters`
  option, and does not compare the HTML with the rows: passing `html:
  "<body>totally different</body>"` returns `adoptedNodeCount: 0
  domSlotMutations: 0 roundTripsAdded: 0` (probe C2). Handle keys differ
  between modes: Mode C uses `m_1:slot_0…`, Mode B `m_1:body, m_1:avatar`.
  The DSD markup is a fixed shape (`cf-screen` > `cf-companion` > `cf-badge`,
  `cf-cfc-authorship` rows, `cf-input` per `userInputSlots`) that does not
  come from the pattern's surface (read, ran).
- Rule: Hydration is verified in a browser: the adopted DOM is compared with
  the rows, and mutation and round-trip counts are observed, not returned as
  constants.
- Proposed: none stated; streaming HTML as a first-load option is under "What
  to keep".

### C-158 "1-RTT transitive companion resolution" is a one-level, unparameterized, sequential pull in the same process

- Where: `src/ui/cold-load.ts:1003-1004`, `:1006-1081`, `:1046-1072`,
  `:1051-1055`, `:1272-1280`; `src/types.ts:827-831`;
  `benchmarks/cold-open-slice.ts:646-652`.
- Finding: An edge is `{ edgeName, targetSpaceDid?, subPlanOperatorId }`. No
  key or parameter from the primary rows is passed to the companion pull; in
  the benchmark the companion view is a full scan of a 5-row relation, not
  "profiles of the authors in the visible 50 rows". Edges of the companion
  surface are not followed. The companion space must be an in-process binding
  or the call throws. The comment says "one parallel server pass"; the loop
  is sequential and synchronous. Companion rows in Mode C are rendered with no
  `evaluateSlot` call (read).
- Rule: A companion read is parameterized by the primary rows, every slot it
  renders passes the render check, and "transitive" and "parallel" are used
  only for code that follows more than one level and runs concurrently.
- Proposed: none stated.

### C-159 "Authenticated HTML" has no MAC or signature, and action tokens are an unkeyed hash nobody checks

- Where: `src/ui/cold-load.ts:528`, `:834-839`, `:1201`.
- Finding: "Authenticated" means each slot passed a server-side boundary check
  before its text was written. A grep for `hmac|ed25519|sign(|verify(|subtle`
  in `src/ui` finds only the optional `verifyWebAuthnSignature` callback type.
  `actionTokens.composerSubmit` is `act_` + `blake3(sessionId|planHash|
  surfaceId)` truncated to 8 bytes, an unkeyed hash of values the client
  knows; nothing in `src/` checks an action token (read).
- Rule: "Authenticated" names a cryptographic check a verifier performs; a
  token is keyed and verified where it is used.
- Proposed: none stated.

### C-160 A value redacted in one representation is shipped in another

- Where: `src/ui/cold-load.ts:927-930`, `:1142`; `src/ui/slot-bridge.ts:
  434-437`; `test/ui/cold-load.test.ts:457`.
- Finding: Probe C1 (Appendix B), with one `remote_load` slot holding `<img
  src="https://evil.test/tracker.png?u=alice">`: the DSD body is redacted
  (`blockedSlotCount: 1`); the Mode C adoption chunk ships the unredacted row
  (`#toWireRows` has no slot evaluation); Mode A ships it (no §18.4
  evaluation); Mode B ships `"reason":"unpermitted remote_load origin
  https://evil.test"`. The test checks only the DSD chunk (ran).
- Rule: Redaction happens before any bytes are produced, once per value, and
  applies to every representation of a response including diagnostics. A test
  searches the whole response for the redacted value.
- Proposed: none stated; "redaction happens before bytes are produced" is the
  idea kept.

### C-161 A slot value with no recognizable URL is admitted to a `remote_load` sink

- Where: `src/ui/cold-load.ts:667-681` (`extractRemoteLoadUrl`, one regex);
  `src/ui/slot-bridge.ts:400-438`, `:404-406`.
- Finding: A slot value without a `src=` attribute or URL prefix yields
  `undefined`, which `#checkRemoteUrl` admits (read).
- Rule: A sink check fails closed when it cannot parse its input.
- Proposed: none stated.

### C-162 Every session handle ever issued is exported on every frame

- Where: `src/ui/cold-load.ts:178-196` (`exportSessionHandles`).
- Finding: Returns every handle ever issued to the session, with
  `linkConfId`/`linkIntegId`, on every frame (read).
- Rule: A frame carries only the handles it needs, and label identifiers are
  not sent to the client unless the specification says the client may see
  them.
- Proposed: none stated.

### C-163 Optimistic predictions are hand-written ops, not handler code, and are not wired to the runtime

- Where: `src/ui/optimism.ts:9-28`, `:160`, `:177-202`, `:208-231`,
  `:237-286`, `:348-477`, `:399-422`; `benchmarks/lunch-poll-slice.ts:
  688-695`, `:728-736`; `demo/ui-html.ts:1977-2006`.
- Finding: A pending intent is a list of literal ops (`insert`/`upsert` with a
  row, `delete`, or `update` with a JavaScript closure). The client does not
  run handler code or WASM; the caller writes the prediction and, in the only
  non-test user, the matching "server delta" by hand. `visibleEntries()`
  copies the confirmed map and replays every pending intent on each call;
  there is no transformation of a pending op against a confirmed delta.
  Probes (Appendix B, ran):
  - O1: A inserts `m1`; B (predecessor A) likes `m1` and inserts reply `r1`;
    the server rejects A; the reply stays visible until the server separately
    names B. The client does not use `predecessorIntentIds`.
  - O2: a confirmed insert arriving without `ackIntentIds` for its intent
    yields multiplicity 2 until the ack.
  - O3: the same `seq: 5` insert frame applied twice then a `seq: 3` retract
    gives `confirmedSeq: 5`, multiplicity 1: frames are neither ordered nor
    de-duplicated.
  - O4: a pending `upsert` holding `{text:"v1", likes:4}` hides another user's
    confirmed edit until the intent settles.
  - O5: a predecessor id that never arrives leaves the command `buffered`
    forever; there is no timeout, and `#settled` is never pruned.
  - O6: because the client lists every pending intent as a predecessor, the
    server-side coordinator cancels an unrelated later command
    (`canceled-predecessor-failed`).
  Nothing converts a coordinator status into a frame for the client.
  `RebaseableOptimisticClient` is constructed only in tests and benchmarks;
  `ServerPredecessorCoordinator` only in its test. The runtime has no intent
  id, predecessor, or optimistic concept, and the demo client awaits the POST.
- Rule: A client prediction is produced by running the same handler the server
  runs. Server frames are applied in sequence order exactly once. An intent's
  predecessors are the intents it actually read from, and refusing one
  withdraws its dependents.
- Proposed: none stated; the confirmed/pending separation is under "What to
  keep".

### C-164 The server builds the trusted-gesture attestation itself with passing defaults and then verifies it

- Where: `src/runtime/plan-bundle-runtime.ts:89-129`, `:984-992`,
  `:2367-2435` (cited as `:2395`), `:2396-2423`, `:2404-2405`, `:2415`,
  `:2420-2422`, `:2425-2433`, `:2521-2526`; `src/types.ts:892-895`;
  `demo/server.ts:475-520`, `:958-964`;
  `test/runtime/plan-bundle-runtime.test.ts:605-659`;
  `test/patterns/faithful-patterns.test.ts:618`. Verified by reading.
- Finding: `#verifyTrustedGesture` calls `renderAndAttest` on the server with
  `isTrusted ?? true`, `dwellMs ?? 420`, `opacity ?? 1`, `renderSeq ??
  this.#store.headSeq()`, a server-generated nonce, and `disclosedSlots ??
  []`, and passes the result to `verifyGestureAtHead`. With no override,
  every dispatch of a trusted handler passes with no evidence from a client.
  The cone is empty and no `boundArgumentSpecs` are passed, so
  `verifiedBoundArgs` is always `{}`; `HandlerManifest.trustedSurface` holds
  only `{ surfaceId, actionId }`, so the plan does not declare which arguments
  are bound to which slots. Handler arguments therefore come from client
  `rawArgs`. `TrustedGestureOverride` is the only way the check can fail, and
  it is supplied by the caller; the demo forwards it from the HTTP body and
  the demo browser client never sends one. Tests use the override to produce
  failures.
- Rule: A trusted action is accepted only on evidence produced outside the
  server by trusted chrome and verified by the server. The plan declares which
  handler arguments are bound to which displayed slots, and the server
  rebuilds those arguments from its own state.
- Proposed: none stated; the point-read verifier design is under "What to
  keep".

### C-165 The standalone verifier accepts an unsigned, hand-built attestation and takes argument pointers from it

- Where: `src/ui/trusted-surface.ts:96-111`, `:135-150`, `:153-174`,
  `:255-315`, `:361`, `:480-531`, `:582-612`, `:651`, `:665`, `:691`,
  `:720-953`, `:727-734`, `:774-780`, `:802-820`, `:850-854`, `:880-884`,
  `:938`, `:942`.
- Finding: `SignedGestureAttestation` has no signature, MAC, or key field;
  `attestationId` is `tsa_${counter}`; `disclosureDigest` is an unkeyed BLAKE3.
  Argument values are read from the store, but which `(relation, key, slot)`
  backs each argument comes from `attestation.boundArgumentSpecs`, which is
  caller-supplied, not covered by the digest, and not checked against the plan
  or the disclosed targets. Probes (Appendix B, ran):
  - T1: an object built by hand, never passed through host chrome, with
    `actorDid` set to another principal, that discloses `inv_1` slot 0 and
    binds `amount`/`recipient` to `inv_2`, is accepted and returns
    `{"amount":"9999.00","recipient":"did:key:z6MkMallory"}`.
  - T2: with `requireWebAuthnStepUp: true` and no
    `verifyWebAuthnSignature` callback, an empty `signatureHex` is accepted;
    only string equality of `challengeDigest` is checked. No WebAuthn
    verification code exists in the package.
  - T3: `renderSeq` is not bounded by `store.headSeq()`; `renderSeq=1000000`
    is accepted, which defeats the "changed and changed back" check only.
  - T4: nonces are an unbounded in-memory `Set` per verifier instance (2,003
    retained after 2,003 calls), not persisted, not keyed by actor or session,
    and not consumed in the same transaction as the handler's commit.
  The verifier never looks at visual state (`isTrusted`, `dwellMs`,
  `opacity`); only `chromeMode` is copied into the attestation. With
  `endorsedPlanHashes` omitted, all plans are endorsed.
- Rule: An attestation is signed by the chrome that produced it; its digest
  covers every field the verifier relies on, including which stored slot backs
  each argument; the render sequence is bounded by the head; a nonce is
  consumed durably in the handler's transaction; a required step-up without a
  verifier fails closed.
- Proposed: none stated.

### C-166 Slot bridge, virtual window, LLM sideband, and sealed iframe are bookkeeping models with no DOM, server query, LLM, or iframe

- Where: `src/ui/slot-bridge.ts:31-32`, `:510-661`, `:672-729`, `:771-905`,
  `:802-809`, `:829`, `:863-890`, `:959-1109`, `:994-1022`, `:1155-1343`,
  `:1170-1174`, `:1207-1214`, `:1320-1342`; `test/ui/slot-bridge.test.ts:
  219-227`, `:273-274`.
- Finding: `SlotBindingHandle`'s "DOM write" sets a field and increments a
  counter; nothing connects it to a `cf-*` input. `TwoLaneDomScheduler` never
  schedules a frame itself. `VirtualKeysetWindow` takes the full item array,
  builds a key-to-index `Map` over all N, and returns a slice: "keyset" paging
  is a lookup in that map, not a server query, and `@virtualFor` is not a
  compiler directive. `ZeroCommitLlmStreamSideband` is an in-memory map of
  streams with no LLM, network, or frame pacing ("60 fps" is in comments and
  the test name only); clearance is checked at subscribe time only, so a later
  revocation does not remove the subscriber. `SealedIframeHost` holds the CSP
  as a string constant applied to nothing and creates no iframe; it is not
  connected to `runtime/ui`'s `cf-iframe`. All are constructed only in
  `test/ui/slot-bridge.test.ts` (read).
- Rule: A UI mechanism is built against the real component it serves. A
  subscription's clearance is re-checked when policy changes.
- Proposed: none stated.

### C-167 The demo client asserts the caller's identity in the request body

- Where: `demo/ui-html.ts:1933-1990`, `:1982`; `demo/server.ts:831-849`,
  `:947-949`.
- Finding: `executeUiAction` sends `POST /api/spaces/<id>/handlers/<name>`
  with `callerDid: state.activeViewerDid`, and the server accepts any string
  starting with `did:` (read). See C-079.
- Rule: as C-079; a demo that ships with the runtime
  authenticates the way the product does.
- Proposed: none stated.

---

## Benchmarks and measurement

### C-168 The headline read latencies are medians of repeated identical reads, which are result-cache hits

- Where: `benchmarks/faithful-patterns-bench.ts:630-640`, `:785-795`,
  `:976-986`, `:1180-1211`; probe log lines 3 to 9, 43 to 49, 60 to 66, 71 to
  85. Verified from the probe log.
- Finding: Each figure is the median of 7 back-to-back identical
  `queryView` calls with no write between them.
  - Board, "K=50 0.206 ms": at 4,222 topics samples 1 and 2 take 419.2 ms and
    343.6 ms (`frontierHit=false`, 4,222 rows scanned); samples 3 to 7 take
    0.27 to 0.80 ms (`frontierHit=true`, 0 rows scanned).
  - "+5,000 archived ratio 0.963x": the first read after seeding is 280 ms,
    then 0.20 to 0.58 ms; the ratio compares a cache hit with a cache hit.
  - Room, "0.350 ms at N=10,000, 10k/100 ratio 0.986x": first read 475.9 ms at
    10,000 against 31.3 ms at 100; samples 2 to 7 are 0.68 to 1.12 ms. The
    uncached ratio is about 15 times.
  - "Rollover at 10k votes: 470.9 µs, 0 WAL writes": 6 of 7 are cache hits;
    the first is 388 to 479 ms.
  - Topic "detail" median (3.25 µs in the description, 326 to 333 µs in the
    README): cache hits; the first open is 575 ms to 1,706 ms.
  - Hub backlinks: first read 235 to 249 ms, cached 45 to 77 µs.
- Rule: Report the first read, the read after a write, and a new viewer's
  first read. A repeated identical read is a separate, labeled row.
- Proposed: as the rule (review brief item 4; followup2 "Benchmarks" item 1).

### C-169 With seven samples the reported 95th percentile is the maximum, and there is no warm-up

- Where: `scripts/run-validation-slices.ts:26-29` (`pairs: 7`);
  `benchmarks/faithful-patterns-bench.ts:439`, `:500`;
  `benchmarks/lunch-poll-slice.ts:280`; `benchmarks/cold-open-slice.ts:
  315-322`; `benchmarks/topics-slice.ts:855-908`, `:1865-1869`.
- Finding: 7 samples everywhere; the tests use 5 (slices) and 3 (faithful).
  The percentile is nearest-rank, `Math.ceil(n * 0.95) - 1`, which for n = 7
  is index 6. The faithful benchmark has no warm-up; the Topics slice has one
  explicit warm-up turn and pre-warms the parked cache before timing hits. The
  lunch burst is one burst per run with no repetition (read).
- Rule: A 95th percentile needs at least a few hundred samples; the report
  states the sample count and whether the path was warmed.
- Proposed: take at least 300 samples before reporting a 95th percentile
  (followup2 "Benchmarks" item 4; review brief item 4).

### C-170 Every figure "at 50 ms RTT" is a constant added to an in-process time

- Where: `src/federation/actor-pool.ts:88-91`, `:144-160`, `:157`, `:166-182`,
  `:170-181`, `:189-231`; `benchmarks/cold-open-slice.ts:1000-1003`, `:1017`,
  `:1072-1074`, `:1088`, `:1108-1110`, `:1195-1199`, `:1929` (literal `rttMs:
  50`); `demo/server.ts:888-889`, `:985-986`. Verified by reading the lines.
- Finding: `callRpc` runs the handler in-process, measures it, and returns
  `totalEndToEndMs: simulatedNetworkMs + computeMs`. `sendOneWay` adds 25.
  `callParallelRpcs` adds 50 plus the per-call compute. There is no sleep and
  no clock advance: with `oneWayLatencyMs: 5000` a pull reports
  `totalEndToEndMs: 10000.903` and takes 1.06 ms of wall clock. The cold-open
  total is `rpc.simulatedNetworkMs + rpc.computeMs +
  clientPaintToInteractiveMs`. The demo does the same with `rttMs` taken from
  the request. Decomposition: "50.46 ms 4-server WAN pull" = 50 + about 0.5;
  "25.75 ms 0.5-RTT delta push" = 25 + about 0.75; "52.8 ms Home Mode C" = 50
  + 2.75; "durable confirmation 50.49 ms" = 50 + compute.
- Rule: No constant is added to a time. Delay is injected on a socket between
  two processes.
- Proposed: replace the added constant with a delay on a socket between two
  processes (followup2 "Benchmarks" item 3; review brief item 4): the
  multi-runtime harness with an injected delay, a browser, three viewers
  (review table row "Measurement").

### C-171 Round-trip counts are incremented by the code under test

- Where: `src/federation/actor-pool.ts:152`, `:174`, `:224`, `:236-259`;
  `src/ui/cold-load.ts:746`, `:802`, `:885`, `:899`;
  `test/slices/cold-open-slice.test.ts:62`.
- Finding: The transport adds `1.0` or `0.5` each time the benchmark chooses
  to call it. The cold-load assembler hard-codes
  `request.counters.clientRoundTripCount += 1`; calling Mode C, A, and B once
  each on one counter object gives 3. The benchmark's transport is created
  without a counters object, so the reported count is only the assembler's own
  increment. Mode C's "head chunk flushed at 25 ms" is the request field
  echoed back (`flushedAtMs: request.oneWayRttMs ?? 0`); with `oneWayRttMs:
  12345` it is `12345` in a call that took 3.28 ms. "One round trip for a
  multi-hop read" is true by construction: `shipSubPlanPull` makes one
  `callParallelRpcs` call (read, ran).
- Rule: Round trips, rows read, and syncs are counted by instrumentation in
  the transport and the store, not by the code being measured.
- Proposed: count round trips in the transport, not in `cold-load.ts`
  (followup2 "Benchmarks" item 3; review brief item 4).

### C-172 Work counters do not count the work done

- Where: `src/ivm/demand-ivm.ts:4726-4750`; `src/store/sqlite-store.ts:
  1233-1242`; `src/federation/federated-mesh.ts:1987`;
  `src/federation/actor-pool.ts:616-617`, `:1150-1151`;
  `src/ui/cold-load.ts:1432-1433`; `test/ivm/demand-ivm.test.ts:1347`;
  reviewer's `cold-open-attrib.ts`.
- Finding:
  - `rowsVisited` on the top-k path is incremented once per row taken in a
    loop bounded by `items.length < op.limit`, so with enough rows it equals
    the limit at any N (50 for Room, 8 for Home). It stayed at 50 or 64 on
    reads that scanned every row. Board read after a write at about 9,230
    topics: `rowsVisited=64`, 307 to 385 ms. About 1,010 WASM calls per read
    at 2,008 topics while `rowsVisited` reports 64.
  - Room cold open: `rowsVisited` 50 at N=100 and N=10,000 while server time
    goes from 2.6 ms to 83.6 ms. Wrapping the store's methods with timers (5
    trials × 3 modes) shows `scanRelation` on the 10,000-message store called
    31 times returning 310,000 rows in 1,017 ms: two full-table scans of all
    10,000 messages per cold open, about 33 ms each, which the counter does
    not count.
  - `walBytesWritten` is an estimate; `wireBytes` is an estimate (132 reported
    against 100,144 actual); `jsonSerializationsPerformed` and
    `jsonSchemaWalksPerformed` are the literal `0`; `domSlotMutations` and
    `roundTripsAdded` are literals; the wake test's `rowsVisited === 1` counts
    only the tail posting.
- Rule: Count real work where it happens: rows fetched from the store, VM
  calls, syncs, bytes encoded. A counter the measured code sets by hand is
  not evidence. Work-count invariance is asserted on those instrumented
  counters.
- Proposed: count rows fetched, VM calls, and syncs where they happen, and
  assert on those (followup2 "Read path" item 7).

### C-173 Every `main` comparison figure is quoted from a different workload, and none is measured in the pull request

- Where: `docs/history/development/performance/2026-12-08-in-process-benchmark-baseline.md`;
  `docs/plans/compiled-relational-runtime.md:183-232`; review-A section 0.5.
- Finding: 11.6 s lunch-poll burst: `patterns/integration/lunch-poll-vote-
  burst.bench.ts`, ten Deno workers each a full runtime holding a rendered
  view, all 100 votes fired before any settles, measured until every client
  holds the whole result, `EXPERIMENTAL_SERVER_EXECUTION=false`, 1,608
  rejected commits and 2,958 rolled-back writes in one burst, one sample. 16.7
  s Home cold: `fabrichat-setup.bench.ts` "home cold", server execution on,
  serving loop in-process. 4.2 to 6.3 s Weaver fan-out, 3.5 to 5.1 s / 24.7
  MB Topics CLI survey, 22 s park wake, 67 to 107 ms join: cited from older
  history records (production Weaver with 93 spaces behind one serial worker
  with 5 to 76 s stalls). No benchmark feeds the same events to the existing
  runtime and compares outputs or times; a grep for `@commonfabric/runner` in
  `benchmarks/` finds only the fake file-name strings
  `"patterns/examples/lunch-poll.tsx"` and `"patterns/examples/topics-
  board.tsx"`, paths that do not exist (read).
- Rule: A comparison with `main` records `main` under the same conditions, in
  the same harness, at one commit, with the same events and compared outputs.
- Proposed: controls first: record `main` for each target under the stated
  conditions in the real harness, at one commit (review brief item 1).

### C-174 The only same-process controls are hand-written models, and they show small ratios

- Where: `benchmarks/lunch-poll-slice.ts:1156-1194` (Slice A "Arm A", JSON
  parse/stringify of one document); `benchmarks/federation-slice.ts:391-425`
  (`runSimulatedV2SerialQueue`); `test/slices/federation-slice.test.ts:51`.
- Finding: Neither runs code from `runtime/runner`. Slice A at N=10,000: Arm D
  1.21 ms, Arm A 5.0 ms, Arm B (raw SQLite row write) 0.10 ms: the in-process
  control shows about 4 times, against a claimed "> 1,500x". Federation
  fan-out: the control took 4.11 ms against 3.22 ms warm (`warmSpeedupOverV2 =
  1.28`; another run 1.20); cold (100 `parkCold` wakes) 53.8 ms
  (`coldSpeedupOverV2 = 0.076`; another run 0.078, about 13 times slower than
  the control), against a claimed "> 1,700x". The test asserts only
  `warmSpeedupOverV2 > 1` (ran).
- Rule: A control is the real system under the same conditions, or a
  hand-written floor that is named as one. A speedup is reported against the
  control the benchmark itself runs.
- Proposed: none stated beyond C-173.

### C-175 The validation slices do not run the compiled patterns

- Where: `benchmarks/lunch-poll-slice.ts:222-268`, `:460`, `:462-479`,
  `:1591-1594`; `benchmarks/topics-slice.ts:261-340`, `:775-791`;
  `benchmarks/cold-open-slice.ts:628-771`, `:774-792`;
  `benchmarks/federation-slice.ts`; `scripts/run-validation-slices.ts`.
- Finding: Two different things are called "LunchPoll", "Topics", "Home",
  "FabriChatRoom". The faithful benchmark compiles the six `patterns/*.tsx`
  and runs handlers in WASM. Slices A to D do not use them. Slice A compiles a
  46-line inline string with one 3-column relation and one aggregate under the
  name `"patterns/examples/lunch-poll.tsx"`; its view is a hand-written
  `ViewDefinition`. Slice B compiles an inline string for the handler only;
  views are hand-registered. Slice C compiles nothing: `Home` and
  `FabriChatRoom` are hand-built `PlanBundle` literals (`scan` + `top_k` over
  an 8-row and an N-row relation, `htmlTemplate:
  "<cf-screen></cf-screen>"`). Slice D compiles nothing and calls
  `store.scanRelation` and `cfcEngine.checkBoundary` directly. In all four the
  view engine has no WASM engine (read).
- Rule: Every figure states whether its path runs compiled patterns.
- Proposed: run slices A to D on the compiled `patterns/*.tsx` bundles with
  the WASM engine attached (followup2 "Benchmarks" item 2; review brief item
  4).

### C-176 "100 votes in 24.22 ms, 479x faster than `main`" times 100 sequential handler calls with no view and no viewer

- Where: `benchmarks/faithful-patterns-bench.ts:809-865`, `:904-934`;
  `src/runtime/plan-bundle-runtime.ts:957-1465`. Delegated.
- Finding: The timed region is 100 synchronous `dispatchHandler` calls in one
  thread on one host (owner and clearance checks, one WASM execution,
  `verifyCommitAttempt`, one SQLite transaction each). Excluded: compile,
  mount, setup, any view evaluation (tallies, ranking, winner), any render,
  any delivery, any second runtime. 11 voters, all rows public; three negative
  checks run once each outside the loop. The `main` figure is ten client
  runtimes converging rendered views with server execution off. The README at
  the same commit says 45.6 to 59.4 ms ("195x-254x"); the validation record
  says 5.62 ms for a different code path. Reviewer's runs at HEAD on a loaded
  machine: 74.9 and 76.1 ms (local snapshot), 115 to 131 ms (synthetic);
  single vote median 0.68 to 1.33 ms. What the burst leaves out: on the
  benchmark's final state each `rankedOptionsView` read after one new vote
  took 395 to 496 ms (ran, read).
- Rule: A burst figure includes the view evaluation and delivery to the
  stated viewers, and its comparison measures the same thing.
- Proposed: the first slice is a vote cast and recast for three viewers in
  browsers (review brief item 2).

### C-177 Slice A's "5.62 ms, > 1,500x" burst times one group commit of pre-built tuples

- Where: `benchmarks/lunch-poll-slice.ts:386-398`, `:491`, `:586-597`,
  `:744-752`, `:834-836`, `:849-872`, `:895-904`, `:915-952`, `:957-968`.
- Finding: The 100 tuples are built before the clock starts; the timed region
  is one `ivm.commitGroup(burstWaves)` plus one pull. No WASM, no CFC check,
  one actor, no clients. "Viewers" are `RebaseableOptimisticClient` objects in
  the same process, every one handed the same public delta; the server pull is
  done once, as Alice; every tuple is public and the reported
  `singleRecastCounters.cfcChecks` is `0`. "Durable confirmation 50.49 ms",
  "shared CRUD to second viewer", and "3/10-viewer convergence" are `50 +
  compute`. Reviewer's medians: durable 51.05 / 53.17 ms (N=100 / 10,000),
  burst 10.9 / 11.3 ms (the pull request: 5.62 / 7.47). The slice does have an
  oracle (`computeFullPollTallyOracle`) checking one `sum_i64` aggregate
  (read, ran).
- Rule: A viewer in a benchmark is a separate runtime that does its own
  filtered read through a transport.
- Proposed: none stated beyond C-170.

### C-178 The 4,222-topic dataset is an untracked file on the author's machine

- Where: `benchmarks/faithful-patterns-bench.ts:162-191`, `:617`;
  `demo/seed.ts` (`resolveLocalTopicsSnapshotPath`).
- Finding: The dataset is `~/cf-snapshots/topics-board-snapshot.json`. Anyone
  else gets 250 synthetic topics (read).
- Rule: A published figure is reproducible from tracked inputs or a generator
  in the repository.
- Proposed: none stated; the reviewer used
  `buildSyntheticTopicsBoardSnapshot(4222)`.

### C-179 Slice B's figures are cache hits, a compute-only path, and commits to a different relation

- Where: `benchmarks/topics-slice.ts:925-975`, `:1520-1535`, `:1746-1751`,
  `:1820-1869`, `:1954-2000`.
- Finding: "Topic create compute-only 0.046 ms" is a WASM call,
  `verifyCommitAttempt`, and a JavaScript array splice into
  `VirtualKeysetWindow`, with no store write and no view-engine call.
  "Maintained pull 1.5 µs" is a `viewerCache` hit under a held lease. "Parked
  frontier hit across 10,000 unrelated commits, 0.6 µs": the commits go to a
  different relation (`unrelated_events`) and the cache is warmed once before
  timing. "COLD parked-space disk wake 3.1 ms, ~7,000x over 22 s on main":
  1,000 topics, a checkpoint saved immediately before each park, one tail
  commit, same process. Reviewer's medians: create durable 0.39 / 0.61 / 0.64
  ms (N = 100 / 1,000 / 10,000), maintained K=50 11 µs, parked hit 1.2 µs,
  parked catch-up 1.11 ms, cold one-shot 4.84 ms, cold wake 5.19 ms (read,
  ran).
- Rule: A figure's label states what the timed region includes and excludes;
  an "unrelated commits" test writes to the relation the view reads.
- Proposed: none stated beyond the measurement rules.

### C-180 "Cold open 51.6 ms Home / 102.1 ms Room" opens hand-built plans in a warm process with no browser

- Where: `benchmarks/cold-open-slice.ts:603-606`, `:628-812`, `:886-927`,
  `:1021-1058`, `:1073-1074`; `src/store/sqlite-store.ts:662-671`;
  `src/ui/cold-load.ts:741-788`; `test/slices/cold-open-slice.test.ts:35-38`.
  Verified by reading; scaling delegated.
- Finding: Home is 8 cards plus 13 companion rows; Room is the top 50 of N
  five-column messages plus 5 profile rows. The "client" is the same Deno
  process creating a `WasmCoreEngine`, a `VirtualKeysetWindow`, and
  `SlotBindingHandle` objects: no browser, DOM, HTML parse, or paint. "Cold"
  is `store.parkCold()` (close the SQLite handle and clear three maps) and a
  new view engine: same process, same loaded SQLite library and WASM module,
  warm OS page cache, plan bundle in memory, checkpoint written during setup.
  One viewer. The claim "`rowsVisited(10,000) === rowsVisited(100)`" is
  contradicted by time: Home 53.0 / 2.9 ms total / server at N=100 and 53.6 /
  3.4 ms at N=10,000; Room 52.7 / 2.6 ms at N=100 and 133.8 / 83.6 ms at
  N=10,000 (the pull request's own: 52.0 and 102.1 ms). A second run: Room
  Mode A 55.46 ms at N=100 and 162.25 ms at N=10,000 (server 4.96 and 112.05
  ms); Room B 164.99; Room C 152.31; Home C 52.77 at N=10,000 and 58.33 at
  N=100. Home is flat only because Home's relation has 8 rows at both scales;
  "N" changes the room store, which Home never reads. "323x vs 16.7 s main"
  compares this 8-row scan with `fabrichat-setup.bench.ts` "home cold" (ran,
  read).
- Rule: A cold open is measured in a fresh process, with the compiled
  pattern, through a browser, and scale is varied on the data the surface
  reads.
- Proposed: none stated beyond the measurement rules; unmeasured scenarios in
  C-187.

### C-181 "First-time Home creation 56.6 ms" creates three empty stores

- Where: `benchmarks/cold-open-slice.ts:1258-1530`.
- Finding: Three empty SQLite stores created and one row committed to each
  inside one simulated RPC; `50 + compute`. Not the Home pattern. 64.5 ms in
  the reviewer's run (ran).
- Rule: A figure named after a user scenario runs that scenario's real
  pattern.
- Proposed: none stated.

### C-182 "100 spaces in 2.48 ms, > 1,700x" is raw scans of 100 two-row stores

- Where: `benchmarks/federation-slice.ts:786-910`, `:810-838`;
  `src/federation/actor-pool.ts:1465-1560`. Delegated.
- Finding: A sequential loop over 100 `SqliteTupleStore`s; per space one
  `scanRelation(relationId, { limit: 16 })` and a boundary check on non-public
  rows. Each store holds 2 rows of a 2-column relation. No pattern, plan, view
  engine, WASM, or handler. It does do real per-viewer filtering (100 rows
  refused for Alice). The 4.2 to 6.3 s comparison is a production measurement
  of 93 real spaces behind a stalled serial worker. Reviewer's runs: warm 3.22
  ms median (5.00 max; another run 3.56), cold 53.75 ms (the pull request:
  2.48 and 40.17); the cold figure misses the pull request's own ≤ 40 ms
  target (ran).
- Rule: as C-181 and C-173.
- Proposed: none stated.

### C-183 "Read across four servers in 50.41 ms" and "mirror read in 27 µs" measure one-row reads in one process

- Where: `benchmarks/federation-slice.ts:999-1010`, `:1074-1106`,
  `:1150-1377`, `:1178-1213`, `:1250-1265`;
  `src/federation/federated-mesh.ts:1271-1401`, `:1388-1399`, `:1614-1685`.
  Delegated.
- Finding: The four "servers" are objects in one process; each of the 20
  stores holds one row; the "3-hop join" joins one message, one reaction, one
  profile. The measured part is 0.4 to 0.7 ms for 20 single-row reads; the
  rest is the constant 50. Reviewer: 50.72 ms warm, 60.43 ms cold (the pull
  request: 50.41, 57.47). The mirror read scans a 1-row local relation and
  looks its key up in an in-memory `Map` holding a 1-row mirror, with
  `simulatedNetworkMs: 0` a literal; lease establishment and delta push are
  outside the timed region and staleness is not measured. Reviewer: 31 µs
  median, 91 µs max (another run 0.037 ms) (ran, read).
- Rule: as C-144 and C-170; a join benchmark
  joins more than one row per side.
- Proposed: across servers is a later phase.

### C-184 The "9.66 KiB/space COLD" figure is for empty, never-woken actor shells

- Where: `benchmarks/heap-profile-slice.ts:1058-1158`, `:1099-1109`,
  `:1129-1131`, `:1148-1155`; `test/slices/heap-profile-slice.test.ts:42-43`;
  `docs/plans/compiled-relational-runtime-explainer.html:590`, `:1585`,
  `:2256`, `:2577`; `docs/plans/compiled-relational-runtime.md:249`.
- Finding: The measurement seeds 100 SQLite files with 32 rows each, closes
  them, forces GC, then constructs 100 stores, immediately parks each, wraps
  each in a default `SpaceActor`, and divides the `heapUsed` delta by 100. The
  actors have no patterns, views, rules, grants, or interned labels.
  Reviewer's run: 10,251 bytes (10.0 KiB) per cold space, 57,359 bytes (56.0
  KiB) per warm space. After waking all 100 and re-parking each:
  3,631,832 bytes total, 35.5 KiB per space, 3.5 times the headline; that
  field is measured and returned and mentioned in no document. The documents
  disagree on the headline (9.66 KiB and 10.10 KiB). No test asserts the
  per-space figure; the test checks `spaceCount` and `totalSqliteDiskBytes >
  0` with 12 spaces (ran, read).
- Rule: A per-space memory figure is taken on spaces that have run their
  patterns and been parked by the production path, and is asserted by a test.
- Proposed: none stated.

### C-185 The "< 50 µs" trusted-surface verification figure is a reduced call on an in-memory store

- Where: `src/ui/trusted-surface.ts:723`, `:943`;
  `test/ui/trusted-surface.test.ts:412-424`;
  `test/slices/cold-open-slice.test.ts:89-90`.
- Finding: A real wall-clock measurement. The asserting call is the second
  call in the test, against `InMemoryTupleStore`, with one disclosed slot, one
  bound argument, and no security plane, receipts, or WebAuthn; the first,
  full call (3 slots, ACL, grant, receipt, WebAuthn callback) is not timed.
  2,000 calls of the reduced shape: first 33.3 µs, median 8.5 µs, p99 59.3 µs,
  max 2,423 µs. Against SQLite at N = 10,000: median 72.9 µs, p95 329.9 µs
  (another run under load: 55 µs median); the slice test asserts `< 250`. The
  `< 50` assertion can fail by noise. The claim "even after `headSeq` advances
  by 500,000 unrelated commits" follows from point reads; the test commits
  500,000 empty waves (9 s of its runtime) (ran, read).
- Rule: A latency claim is measured on the production store with the full
  check enabled, and its test threshold equals the claim.
- Proposed: none stated.

### C-186 No benchmark checks the timed result against a recomputation or against `main`

- Where: review-A section 8.
- Finding: Faithful benchmark: no oracle. Slice A: base-table scan against the
  `sum_i64` aggregate. Slice B: `evaluateAggregateOracle` for backlink counts
  and the 200-class spill, two principals, not timed. Slice C: none (row-count
  and byte-size invariants only). Slice D: none (fixed expected values for one
  3-hop row). None compares with `main` runtime output. No benchmark compares
  a cached read with a fresh full recompute of the same view after a write,
  which is the comparison the cache-hit medians need (read).
- Rule: Every timed read is checked against a from-scratch evaluation of the
  same query on the same state.
- Proposed: the recomputation gate (C-133).

### C-187 The user-visible scenarios the targets name are not measured

- Where: review "Other points about the measurements"; review-A section 9.
- Finding: Not measured: rendering any pattern in a browser (`demo/` exists
  and no benchmark drives it); three live viewers of the real patterns, each a
  separate runtime or tab holding a view, receiving a change, and
  re-rendering; an author's gesture reaching a second viewer through a real
  transport with the second viewer's own filtered read; durable confirmation
  with a real flush, or any crash test of the SQLite path under power loss;
  read-after-write on the compiled patterns (47 ms to 1.7 s per read in the
  probes); the first read by each additional viewer (400 to 660 ms at 10,000
  rows); first-time Home creation with the real Home pattern; a space parked
  on disk and woken in a fresh process (cold page cache, plan load, WASM
  compile, checkpoint read); concurrent writers (every burst is one thread,
  one writer loop, no conflicts or rejected commits); viewers who must be
  refused part of a timed result (only Slice D's fan-out times a filtered
  read).
- Rule: The gate is end to end: each target is measured in the scenario it
  names, in the real harness.
- Proposed: the multi-runtime harness with an injected delay, a browser,
  three viewers, and `main` recorded under the same conditions at one commit
  (review table row "Measurement").

### C-188 No test asserts a latency for the compiled patterns, and slice thresholds are 5 to 30 times looser than the targets

- Where: `test/patterns/faithful-patterns-bench.test.ts:268-335` (counts and
  booleans only); `test/slices/lunch-poll-slice.test.ts:39`
  (`durableConfirmation.medianMs <= 100`), `:52` (`concurrentBurst100.medianMs
  <= 60`, measured 5 to 11); `test/slices/cold-open-slice.test.ts:45`
  (`entry.medianMs >= 50`, true by construction), `:77`
  (`firstTimeHomeCreation.medianMs <= 500`), `:89-90`
  (`verifyGestureMedianUs < 250` while the claim is "< 50 µs");
  `test/slices/federation-slice.test.ts:51` (`warmSpeedupOverV2 > 1`).
- Finding: For the network-inclusive metrics the thresholds only bound compute
  below 50 ms (read).
- Rule: A target is a CI assertion at the target's value on instrumented
  counters and, where timing is stable enough, on time.
- Proposed: round-trip ceilings, work-count invariance, and byte budgets as CI
  gates (plan idea kept).

### C-189 Several targets are missed and presented against a looser figure

- Where: review "Other points about the measurements".
- Finding: The two-hop join (0.56 ms against 0.4), the wide check (0.198 ms
  against 0.1), the cold one-shot read (3.4 ms against 1.5), and in the
  reviewer's run the cold fan-out (53.75 ms against ≤ 40).
- Rule: A result table shows each figure beside its original target and marks
  a miss as a miss.
- Proposed: every engine figure printed beside its hand-written floor
  (followup2).

### C-190 Many assertions check a constant the code under test wrote

- Where and finding (read):
  - `test/federation/actor-pool.test.ts:168-187`: `simulatedNetworkMs` is 25 /
    50 / 50 and the 0.5 / 1 round-trip literals, for a transport built with
    `oneWayLatencyMs: 25`.
  - `test/federation/federated-mesh.test.ts:395`, `:625`, `:872`, `:241`
    (`simulatedNetworkMs` 25, 50, 50, 0); `:221`, `:240`, `:394`, `:415`,
    `:622`, `:704`, `:870` (`interServerRoundTripCount`); `:396` (`<= 45`),
    `:626` (`<= 70`), `:706` (`<= 55`), `:873` (`<= 55`), each a constant plus
    in-process compute.
  - `test/slices/federation-slice.test.ts:25` (`wanRttMs` 50, a literal at
    `benchmarks/federation-slice.ts:1576`); `:69`, `:67-68`, `:83`, `:99`,
    `:107`, `:114`, `:119` (round-trip and network literals); `:80`, `:96`
    (`remoteServerCount` 4, hard-coded at `:1496`, `:1509`); `:82`
    (`wokenColdSpaces` 0, hard-coded at `:1498`); `:28-29`
    (`jsonSerializationsPerformed` / `jsonSchemaWalksPerformed` 0, literals).
  - `test/slices/federation-slice.test.ts:84-86`, `:100-102` and
    `test/federation/federated-mesh.test.ts:642`: "< 100 B" against a fixed
    16-byte frame.
  - `test/federation/bridge-membrane.test.ts:447`: a reduction ratio fixed by
    the fixture.
  - `test/slices/cold-open-slice.test.ts:30` (`rttMs` 50, literal), `:41` and
    `test/ui/cold-load.test.ts:374`, `:404`, `:474`, `:497`
    (`clientRoundTripCount` 1), `:45` (`medianMs >= 50`), `:62` and
    `test/ui/cold-load.test.ts:443` (`headFlushAtMs` 25, `flushedAtMs` 12:
    echoes of the request), `test/ui/cold-load.test.ts:494-496` and
    `test/slices/cold-open-slice.test.ts:61` (`domSlotMutations` 0,
    `roundTripsAdded` 0: literals), `:35-38` (`rowsVisitedAt10000 ===
    rowsVisitedAt100`: bounded by the top-k limit).
  - `test/ui/slot-bridge.test.ts:219-227` (`mountedCount <= 60` restates `50 +
    2*5`), `:273-274` (`walRecordsWritten` 0 on a counters object not yet
    passed to any call).
  - The shim byte-budget assertions (`< 15_360`, `< 5_120`) compare against
    constants 162 and 142 bytes long.
- Rule: An assertion must be able to fail on a change in behavior. A value the
  code under test sets by constant is not asserted as a result.
- Proposed: none stated beyond instrumented counters.

### C-191 The pull request's own first-sample figures could not be reproduced at its head commit

- Where: review-A section 11.
- Finding: The description's "p95" figures are sub-millisecond (0.318 ms
  board, 0.919 ms room) while the first read at HEAD costs hundreds of
  milliseconds. The description predates HEAD; the reviewer did not check out
  the older commit and could not determine the cause. Also not determined:
  idle-machine absolute numbers (the review machine had a load average of 16
  to 22; ratios and row and call counts do not depend on load).
- Rule: One script produces the results table at the commit under review,
  with the machine and its load stated.
- Proposed: as the rule (review brief item 4; followup2 "Benchmarks" item 5).

---

## Repository conventions and process

### C-192 The first experiment built a little of every subsystem at once, and none was measured end to end

- Where: review "Summary", "Where this session's plan differs" (row "First
  experiment"), "Brief for the next round".
- Finding: A compiler, a Rust VM, two stores, views, federation, and six
  rewritten apps in one pull request of 106 files and 112,739 added lines.
  Every subsystem is thin. The package is internally consistent and its tests
  pass (33 files, 310 steps), and it does not support the claims made for it.
- Rule: One end-to-end slice at a time, measured in the real harness, with a
  noninterference test and a recomputation oracle as gates before any latency
  is reported. Controls come first. No second slice, compiler, or native
  executor starts until the first slice holds its targets.
- Proposed: review brief items 1 to 3 and 7. The other plan's first experiment
  is hand-written plans in TypeScript for four workloads, with no compiler.

### C-193 The package re-implements core machinery the review skill lists as not to be re-implemented

- Where: at least six source files importing `@noble/hashes` directly; BLAKE3
  hand-written in Rust (`rust/`); `src/compiler/lower.ts:9133-9154`
  (`planHash` hashes `JSON.stringify` output); DIDs built from string
  templates; a Merkle mountain range (`src/store/mmr-slotted-store.ts:
  265-366`, also kept in `SqliteTupleStore`); `skills/cf-review/SKILL.md`.
- Finding: Each of these is listed in `skills/cf-review/SKILL.md` as a thing
  not to re-implement. Related hand-built constructions: the "Enclave AEAD"
  (C-116) and keyed-BLAKE3 "signatures"
  (C-102).
- Rule: Hashing, canonical serialization, identity, and cryptography use the
  repository's existing implementations.
- Proposed: none stated beyond C-040.

### C-194 All 33 test files register through `@std/testing/bdd`

- Where: every file under `test/`.
- Finding: No lane can skip or record these tests.
- Rule: Tests register through the repository's test harness so lanes can
  select, skip, and record them.
- Proposed: none stated.

### C-195 The package's test task runs with `--no-check`

- Where: `deno.jsonc` in the package (`deno-test` task).
- Finding: as stated (read). There is also no task for
  `scripts/run-validation-slices.ts`; the reviewer ran it by hand.
- Rule: Tests are type-checked, and every script that produces a published
  figure has a task.
- Proposed: none stated.

### C-196 The committed WebAssembly artifact embeds a local home path, and no toolchain is pinned

- Where: `artifacts/compiled_runtime_core.wasm`; `scripts/build-wasm.ts:14-37`;
  `test/vm/wasm-vm.test.ts:54-66`.
- Finding: The build is `rustc --edition=2024 --crate-type=cdylib
  --target=wasm32-unknown-unknown -C opt-level=3 -C strip=symbols -C lto=fat
  -C codegen-units=1 rust/lib.rs`. There is no `Cargo.toml`, lock file, or
  `rust-toolchain` file, and no workflow under `.github/` mentions `rustc`,
  `cargo`, or `build-wasm`. With rustc 1.93.0: the committed artifact is
  129,597 bytes (SHA-256 `703dbb24…9a3f8`); two scratch builds are 129,521
  bytes (`4df39818…ac90b`); a scratch build with `--remap-path-prefix` set to
  the author's checkout path is byte-identical to the committed artifact. So
  the artifact is what `rust/` produces with that compiler, the build is
  deterministic on one machine, and the output depends on the absolute
  checkout path; the 76-byte difference is four embedded source paths.
  `strings` shows the builder's absolute home-directory paths and the rustc
  commit hash. The only artifact test checks that the file exists and is
  under 128 KB (ran).
- Rule: A committed binary is reproducible byte for byte from source with a
  pinned toolchain and remapped paths, and CI rebuilds and compares it. No
  local path is embedded.
- Proposed: none stated; the Rust VM is deferred (review brief item 7).

### C-197 The 12 Rust unit tests have no task and no workflow

- Where: `rust/`.
- Finding: They pass with `rustc --edition=2024 --test rust/lib.rs`; nothing
  runs them (ran).
- Rule: Every test in the tree runs in CI.
- Proposed: none stated.

### C-198 The plan document reports measurements, cites its own implementation as validation, and carries lessons learned

- Where: `docs/plans/compiled-relational-runtime.md`;
  `docs/plans/compiled-relational-runtime-explainer.html`.
- Finding: The plan is in a directory for forward-looking plans. It also keeps
  shaping of input at about 1 Hz, which the package does not implement and
  which conflicts with the 100-event burst target.
- Rule: A plan stays forward-looking. Measurements go in a history record that
  says what each figure does and does not exercise.
- Proposed: as the rule (review brief item 8). The explainer is deferred
  (brief item 7).

### C-199 The description, the README, the plan, and the validation record disagree with each other and with the code

- Where: the pull request description; `README.md:76-85`; the validation
  record; review-A section 0.1.
- Finding: The description reports 55 functions, 14.29 ms compile, 24.22 ms
  burst, "479x", "+5,000 archived ratio 0.963x", `31/31` suites (294 steps).
  The README at HEAD reports 117 functions, 111.9 to 137.6 ms compile, 45.6 to
  59.4 ms burst, "195x-254x", "+1,000 archived". HEAD has 33 files (310
  steps). Reviewer's runs at HEAD: 117 functions, 98 to 199 ms compile, 75 to
  131 ms burst. There are three different burst figures (24.22, 45.6 to 59.4,
  5.62). The cold-heap headline is 9.66 KiB in two places and 10.10 KiB in
  three.
- Rule: No figure is copied by hand into a description or a plan; one script
  generates the results table at the commit under review.
- Proposed: generate the results table from one script at the commit under
  review, so the description, the README, and the record cannot disagree
  (followup2 "Benchmarks" item 5).

### C-200 Names, comments, and test titles claim properties the code does not have

- Where and finding (read unless noted):
  - Of the six declarative checks the description names, `representsCallerCheck`,
    `spaceAccessCheck`, `adminMetaCheck`, and `profileFace` do not occur
    anywhere under `src/` (ran, grep).
  - `PlanBundle` doc comment "Signed" with no signature field
    (`src/types.ts:950`).
  - `SignedGestureAttestation` with no signature
    (`src/ui/trusted-surface.ts:255-315`).
  - "Authenticated DSD HTML" with no MAC (`src/ui/cold-load.ts:528`, `:1201`).
  - "Enclave AEAD" that is a hand-built keystream and MAC.
  - `TimingNormalizedCas` that normalizes no timing.
  - "Linear-time" verifier that is O(n · R²).
  - `TypedSsa` that is not single-assignment.
  - "max server compute latency" for a serial sum
    (`src/federation/actor-pool.ts:186`).
  - "one parallel server pass" for a sequential loop
    (`src/ui/cold-load.ts:1003-1004`).
  - "1-RTT transitive companion resolution" that is one level.
  - A `LeaseRevokedFrame` named in a comment that does not exist
    (`src/federation/federated-mesh.ts:1562`).
  - "`/of:...`" in a comment for a link built as
    `/${targetSpaceDid}/${handleId}`.
  - "Durable", "permanent", and "eviction-proof" for in-memory state.
  - "Zero-copy" for returning references to another actor's objects.
  - "60 fps" LLM streaming in comments and a test name only.
  - "for Lit `cf-*` inputs" on a class connected to none.
  - "Deterministic virtual-clock transport" where nothing advances a clock.
  - The outbox test's title claims revoked-intent coverage it lacks.
  - "All 5 pull regimes" and "differential oracle" narrower than stated.
- Rule: A name or comment states what the code does. A test title states what
  the test asserts. A description lists only identifiers that exist.
- Proposed: none stated.

### C-201 The branch is 681 commits behind `main`

- Where: review "Scope and repository conventions".
- Finding: as stated.
- Rule: A branch under review is merged up to `main` before review.
- Proposed: none stated; the verdict is do not merge.

---

## Measured floors and controls

Machine for the reviewers' runs: Apple M5 Max, 18 cores, 128 GiB, Deno 2.9.8
(the pull request's hardware class). The machine was busy (load average 16 to
22), so absolute timings are higher than an idle run would give; ratios and
row and call counts do not depend on load.

### Hand-written control for the board read

Source: `scripts/control.ts` and followup2. The same read as
`activeTopicsWindow` (filter, left join, map, top 50, a label check per row)
on the same synthetic dataset, returning the same 50 rows, none using the pull
request's engine. The script checks that all four methods agree on the row
ids.

| Method | 4,222 rows | 100,000 rows | What it measures |
| --- | --- | --- | --- |
| JavaScript over column arrays, map every row then sort | 1.8 ms | 144 ms | A full recompute as written, no kept state |
| JavaScript over column arrays, top 50 taken before the map | 0.046 ms | 0.52 ms | A full recompute with the window moved before the projection |
| Plain SQLite, one index on `(archived, lastActivitySeq DESC)` | 0.070 ms | 0.079 ms | A prepared indexed query, row at a time through the binding |
| A kept sorted order, sliced | 0.016 ms | 0.021 ms | A maintained order; a read projects the first 50 the viewer may see |

Against these, the pull request's first read at 4,222 topics is about 200 ms
alone and 344 to 419 ms inside the full benchmark; followup2 states a full
recompute with no kept state is about four thousand times faster than the
current path. The script also times "SQLite load every row into JS (wake
cost)"; the notes report no figure for it. followup2 proposes making these
figures a standing control: every engine figure printed beside its floor.

### Profile of the first `activeTopicsWindow` read at 4,222 topics

Source: `scripts/attrib.ts` and followup2.

| Part | Time | Cause |
| --- | --- | --- |
| `WasmCoreEngine.executeFunction` | 125 ms, 8,447 calls | Two calls per row (filter, map); each encodes the row, enters WASM, decodes the output |
| `SqliteTupleStore.scanRelation` | 37 ms | Every row fetched and decoded, about 9 µs each |
| View engine | about 40 ms | The map runs on all 4,222 rows before `topK` keeps 50 |

The README's own kernel figure: 2.29 µs in the TypeScript interpreter against
5.58 µs through WASM for a four-operation kernel.

### Sync cost

Source: reviewer's `review-A-pragma-check.ts`, same `@db/sqlite@0.13.0` build
(SQLite 3.46.0), one-row commit per transaction, median per commit.

| Setting | Median per commit |
| --- | --- |
| `synchronous=FULL`, `fullfsync=0` (the pull request's setting) | 0.09 to 0.11 ms |
| `synchronous=FULL`, `fullfsync=1` | 3.93 to 3.96 ms |
| `synchronous=OFF` | 0.01 to 0.03 ms |

The pull request's history record shows the same gap: 0.424 ms
(`SqliteTupleStore`, 1 event, "durable") against 4.042 ms
(`MmrSlottedTupleStore`, 1 event, `F_FULLFSYNC`). With a real flush, 100
separately committed votes cost about 400 ms in storage alone.

### Slice A attribution arms (N = 10,000)

| Arm | Time | What it is |
| --- | --- | --- |
| Arm D | 1.21 ms | The compiled path |
| Arm A | 5.0 ms | A hand-written model: JSON parse/stringify of one document |
| Arm B | 0.10 ms | A raw SQLite row write |

The in-process control shows about 4 times; the compiled path is about 12
times a raw row write.

### View maintenance control (probe P4, `scripts/ivm-probe.ts`)

Maintained `scan -> aggregate` on `InMemoryTupleStore`, one-row commits, 200
commits per size.

| Rows in relation | Maintained view | Control: same commits, view not leased |
| --- | --- | --- |
| 1,000 | 127 µs per commit | 80 µs |
| 10,000 | 402 µs per commit | 82 µs |
| 100,000 | 2,287 µs per commit | 87 µs |

### Federation controls

- `runSimulatedV2SerialQueue` (a function in the benchmark, not the existing
  runtime): 4.11 ms against 3.22 ms warm fan-out (`warmSpeedupOverV2` 1.28;
  another run 1.20); cold fan-out 53.8 ms (`coldSpeedupOverV2` 0.076; another
  run 0.078).
- Added-constant check: `oneWayLatencyMs: 5000` reports 10,000.903 ms and
  takes 1.06 ms.
- "Parallel" check: four 20 ms busy handlers report 80.1 ms compute, wall
  80.2 ms.
- Wire-size check: `wireBytes: 132` reported against 100,144 actual.
- Measured part of the four-server pull: 0.4 to 0.7 ms for 20 single-row
  reads. Mirror read: 31 µs median, 91 µs max.

### Cold-open store attribution

Source: reviewer's `cold-open-attrib.ts` (5 trials × 3 modes): `scanRelation`
on the 10,000-message store called 31 times, returning 310,000 rows in 1,017
ms; two full scans per cold open, about 33 ms each.

### Verifier time

Straight-line n=2800, R=700: 1.1 ms. Adversarial: n=703, R=172: 3.9 ms;
n=1403, R=342: 30.7 ms; n=2803, R=682: 174.8 ms.

### Fuel against work

26 `str_concat` doublings: 29 fuel, a 64 MiB string, linear memory 136 MiB.
`regex_extract_all` `(a|.*c)` on `"a" × N` at 3 fuel: N=2000 68 ms; 4000 251
ms; 8000 1.05 s; 16000 4.7 s in WASM, 14.8 s in the reference interpreter.

### Trusted-surface verification

Reduced one-slot call on `InMemoryTupleStore`, 2,000 calls: first 33.3 µs,
median 8.5 µs, p99 59.3 µs, max 2,423 µs. On SQLite at N = 10,000: median 72.9
µs, p95 329.9 µs.

### Heap per space

10,251 bytes (10.0 KiB) per cold, never-woken space; 57,359 bytes (56.0 KiB)
per warm space; 35.5 KiB per space after wake and re-park.

### The pull request's own suite and benchmark, as run by the reviewers

- `deno task test` in the package: 33 files, 310 steps, 0 failed, 34 s (35.1 s
  wall).
- `scripts/run-validation-slices.ts`: exit 0, 11.6 s wall for the census and
  all four slices.
- Faithful benchmark, local 4,222-topic snapshot, 2 runs: board median 0.36 to
  0.37 ms (max 420 to 906); room 10k median 0.39 to 0.57 ms (max 399 to 462);
  burst 74.9 to 76.1 ms; detail max 1.8 to 2.9 s.
- Faithful benchmark, synthetic 250 topics, 3 runs: board 0.38 to 0.55 ms;
  room 10k 0.49 to 0.64 ms; burst 115 to 131 ms.
- Probe run on synthetic 4,222 topics plus 5,000 archived
  (`review-A-faithful-probe-4222.log`): compile and verify of 6 modules 243.5
  ms (`totalCompileMs` 198.8, `totalWasmVerifyUs` 28,359, 117 functions);
  mount and import of topics 3,394 ms (`importMs` 3,308); imported links
  5,639, comments 6,810, crossrefs 1,677; submit median 2.70 ms, p95 6.58 ms;
  `castVote` 111 dispatches, average 0.773 ms, 110 commit groups; burst total
  76.2 ms with per-wave median 0.717 ms; `rssBytes` 1,103,790,080;
  `heapUsedBytes` 221,003,416; `wasmLinearMemoryBytes` 1,769,472;
  `totalSqliteDiskBytes` 230,205,536. The saved log's query lines carry store
  scan and get counts; the WASM call counts quoted in review-A come from the
  later version of `scripts/faithful-probe.ts`, which adds `wasmCalls` and
  `wasmMs` to each line.
- Tests in sub-areas: store, view, and runtime files 5 files, 67 steps, 0
  failed; `test/vm` and `test/cfc` 6 files, 104 steps, 0 failed; federation 4
  files, 28 steps, 0 failed; UI 4 files, 27 steps, 0 failed; statements 6
  cases, rules 3, security planes 10, all passing; 12 Rust unit tests passing.

### Quoted `main` figures (not controls; not measured in the pull request)

11.6 s lunch-poll burst; 16.7 s Home cold; 4.2 to 6.3 s Weaver fan-out; 3.5 to
5.1 s / 24.7 MB Topics CLI survey; 22 s park wake; 67 to 107 ms join. Their
conditions are in C-173.

### Targets suggested for the next round

For the board dataset, once the read-path changes are in (followup2): first
read under 1 ms, read after a write under 0.2 ms, another viewer's first read
under 1 ms, each unchanged at 10 and 100 times the history.

### What each evidence script measured

- `scripts/faithful-probe.ts`: wraps `SpaceHost.queryView`,
  `SpaceHost.dispatchHandler`, `SqliteTupleStore.scanRelation`, `getTuple`,
  `commitGroup`, and `WasmCoreEngine.executeFunction` with loggers; runs the
  pull request's `runFaithfulPatternsBenchmark` unchanged; then, just before
  the benchmark closes the host, runs extra probes on the final state: topics
  write-then-read (5 rounds), first and second read by three other viewers,
  chat write-then-read (5 rounds), Bob's first and second read, a non-member's
  read, and lunch vote-then-read (5 rounds). Prints per-query time, status,
  record count, demand state, `frontierHit`, `rowsVisited`, `cfcChecks`, store
  scans, rows scanned, gets, WASM calls and time, and a per-handler dispatch
  aggregate.
- `scripts/attrib.ts`: wraps every `SqliteTupleStore` method and
  `executeFunction` with timers and a CPU profiler, and prints the top 12
  contributors for the first two `activeTopicsWindow` reads.
- `scripts/control.ts`: the hand-written board read four ways (above).
- `scripts/compile-one.ts`: compiles one file with the pull request's compiler
  and prints the plan hash, relations, operators, functions, handlers, views,
  surfaces, rules, legacy nodes, and diagnostics; used on the existing
  patterns.
- `scripts/poc-compiler-e2e.ts`: the implicit-flow reproduction: four handlers
  (`direct`, `earlyReturn`, `untakenAssign`, `assertOracle`) compiled by the
  pull request's compiler, verified, and dispatched through
  `PlanBundleRuntime` as an uncleared caller with a wrong and a right guess
  against a row labeled `team-eng`.
- `scripts/ivm-probe.ts`: P1 (spilled-row retraction after a viewer
  registers), P2 (capped `top_k` checkpoint after wake and delete), P3 (parked
  filter view after 10,000 non-matching commits to the same relation), P4
  (per-commit cost of a Maintained aggregate at 1,000, 10,000, and 100,000
  rows).

---

## What to keep

The top-level review says the next round should not build on the package as a
whole and should keep a short list of ideas and components. followup2 says the
package is worth carrying forward past these defects, because none of them
comes from its architecture. Both statements are on record; the items below
are what the sources say held up or should be carried forward.

### Architecture and write path

- The write path's shape: one synchronous turn per event, handler effects
  collected as row deltas, per-slot label stamping, the label verdict before
  the commit, no read-set validation, one transaction
  (`src/runtime/plan-bundle-runtime.ts:1150-1376`).
- The pipeline shape: a relational operator graph, small typed kernels, a
  manifest of handlers and views, and an independent verifier.
- A small in-subset pattern works end to end: a new order-list ("bakery")
  pattern written inside the supported subset compiled with 0 diagnostics and
  0 drops, passed the Rust verifier, ran handlers in the WASM VM, and returned
  correct view rows (`addOrder` returned `order-1`, `order-2`; an empty item
  threw `EMPTY_ITEM`; `markBaked` returned `true`; the filtered and grouped
  views returned the expected rows).
- No app-specific identifier or branch was found in the compiler, runtime,
  views, UI, store, CFC, or federation source.
- Statically declared read and write relation sets per function, which the
  verifier uses.
- System-bound handler and view parameters (`callerDid`, `viewerDid`, `nowMs`,
  `tzOffsetMin`) instead of ambient reads.
- Cost diagnostics (`UNINDEXED_SCAN`, `UNBOUNDED_RESULT`) as opt-in warnings
  at compile time.
- `fieldUid` and `descriptorId` on columns for schema evolution; `fieldUid`
  retirement and the pre-upgrade floor check.
- `pc_push`/`pc_pop` emitted from structured control flow (review-B). Note
  that followup2's proposed label fix is to never pop, with narrowing
  returning later as a checked optimization.

### Rust core and verifier

- `#![forbid(unsafe_code)]` on the four core modules; `lib.rs` uses only
  `#[unsafe(no_mangle)]` and no raw pointer dereference.
- WASM verifies before it executes, keyed on the function bytes
  (`rust/vm.rs:2476-2505`), so a host cannot hand it an unverified function.
- The type, definite-assignment, and capability-provenance checks, with tests
  for forgery and widening.
- The verifier as the trust boundary rather than the compiler: it rejected a
  kernel mutation (`KernelMutationForbidden`) that the compiler had passed.
- The fail-closed dynamic check on an unprotected secret branch
  (`UnprotectedSecretBranch`); a write or outbox inside a secret region to a
  lower target faults; `select` joins the condition label into the result.
- Writes are discarded on any fault.
- A hand-written, host-independent regex, lowercase, integer formatting, and
  NaN handling in both interpreters; canonical NaN; saturating float-to-int.
- The committed artifact matches the source for the stated compiler.

### Labels

- The label engine calls the runner's clause and exchange functions rather
  than re-implementing them, with tests that compare against them; the
  declared-policy ratchet reuses `collectDeclaredMonotonicityViolations`, and
  merge re-checks against main.
- In `cleared` mode the row data returned to the less-cleared viewer did not
  depend on hidden rows for the four operators probed.
- Clearance-aware operators: stratified aggregates with accumulators per
  (group, class) so one shared state answers every viewer, with exact i64 and
  decimal sums; `top_k` that skips hidden rows instead of letting them evict
  visible ones; `left_join` defaults when no match is cleared; `top_k` and
  left join evaluated per viewer.
- The existence/payload label split on statements, and routing of
  existence-confidential rows to a per-user partition with its own sequence.
- Per-issuer primary key and issuer-only retraction for statements.
- Rule pc derived from the trigger's pre- and post-image labels and joined
  into every write and outbox intent, with user-partition routing, including
  for a handler that never reads the trigger; fuel budgets partitioned by pc
  class.
- Interval records (`effectiveFromSecSeq`, `revokedAtSecSeq`) giving separate
  "now" and "then" answers; the policy plane kept separate from row state, so
  undo, branch, and recovery have no path to it.
- Outbox digest re-verification and the egress outcome record written after
  send.
- The witness MAC binding `witnessId`, `spaceDid`, `seq`, and root, failing
  closed without keys.
- Single-use grants, `valueRef` discharges, and live-witness checks bypass the
  boundary memo (tested).

### Store and views

- The SQLite schema idea: current rows, a per-relation change log that views
  catch up from (`aspect_postings`), a reverse-reference index (`refin`), and
  a discardable checkpoint table keyed by plan hash.
- The demand states (lease, parked LRU, cold) as a memory policy.
- The existence of a from-scratch oracle test, and of work counters in every
  read path, as a regression signal, provided they are measured and not
  incremented by hand.

### UI and trusted actions

- The `UiNode` tree: static elements, value expressions, `repeat` keyed on a
  view field, `cond`, and declarative `dispatchHandler` actions with argument
  expressions; small, and a client can instantiate it without running pattern
  code.
- `SessionCapabilityTable`: capabilities never leave as kernel references;
  session-scoped opaque handles; refusal before a handler runs.
- `CfcTrustedRenderProfile`: per-slot sink classes (`display`, `remote_load`,
  `text_integrity`), a memo keyed by label ids, redaction propagated to the
  enclosing authorship boundary.
- The trusted-surface verifier's design: point reads over a declared cone, a
  per-slot `lastSlotWriteSeq` check, argument values read from the store
  rather than from the request, typed errors per failure class, BiDi stripping
  before hashing, and a canonical digest that sorts slots and object keys and
  includes label ids and provenance.
- `RebaseableOptimisticClient`'s separation of confirmed state from the
  pending overlay: confirmed state changes only from server frames, so a
  refusal can never corrupt it.
- The three delivery modes as a wire-format sketch, including the idea that
  redaction happens before bytes are produced; streaming HTML as a first-load
  option.

### Across spaces

- The delta frame codec with a per-delta redacted-clause list re-interned on
  arrival: a concrete wire shape for labels crossing an interner boundary.
- Label redaction on every cross-space path, including recursion into embedded
  capability references, with tests.
- Cascade circuit breakers (hop ceiling 8 and visited-set cycle detection) and
  the statement-notice admission checks.
- Fail-closed read states for missing, revoked, and expired leases.
- The `ReceiptFreshGuard` shape and the per-server grouping of requests and
  guards, as an interface sketch.
- `BridgeMembrane`'s WeakMap-backed unforgeable handle with attenuation.
- Separating `computeMs` from `simulatedNetworkMs` in every result, which
  makes the constant visible to a reader.

### From the plan and its lessons

- A `skipPolicy` declared on a statement schema, with statements whose
  existence is confidential routed to the issuer's partition, so one member
  cannot force refusals for everyone by adding a private row.
- Sink ceilings kept out of the table of data classes, which otherwise grows
  with the power set of viewers.
- Label identifiers re-stamped through a dictionary when rows cross spaces.
- Checkpoints capped to a multiple of the window.
- No floating-point sums in incremental aggregates.
- Round-trip ceilings, work-count invariance, and byte budgets as CI gates.
- The observation that `fsync` on macOS does not flush.
- The pull request's own lesson 6: a 3 ms floor from reading SQLite through
  the foreign-function interface on a warm space.

### Method for the next round (from the review's brief)

1. Controls first: record `main` for each target in the real harness at one
   commit; name the reference hardware; confirm the sync reaches stable media.
2. One slice at a time, end to end, starting with a vote cast and recast for
   three viewers in browsers.
3. Two gates before any latency is reported: noninterference and
   recomputation.
4. Measurement rules: first read, read after a write, and a new viewer's first
   read; no added constants; instrumented counts; a few hundred samples for a
   95th percentile; one script for the results table; every figure states
   whether its path runs compiled patterns.
5. Compiler rule: an unlowered construct is an error or a legacy node that
   runs; a corpus test asserts zero silent placeholders.
6. Label rule: the branch label is joined into returned values, values not
   assigned in an untaken arm, and faults; the verifier rejects uncovered
   label regions or labels stay fully dynamic; no result, fault code, fuel
   count, or work counter reaches a caller who could not read what it depends
   on.
7. Deferred until one server holds every target: the custom store, the Rust
   VM, federation, enclaves, the bridge, schema evolution, and the explainer.
8. Documents: the plan stays forward-looking; measurements go in a history
   record.
