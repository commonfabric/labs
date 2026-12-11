# M1 Core foundations

Milestone 1 of [the implementation plan](README.md). It builds the parts of
the core that give a plan its meaning, before anything stores a row: the
function representation, the operation library, identity, the reference
interpreter, the plan verifier, the first kernel functions, and the entry
points, in both builds.

Specification:
[Compiler and plan](../../specs/compiled-row-runtime/03-compiler-and-plan.md)
for the plan format and the function representation,
[Core execution](../../specs/compiled-row-runtime/04-core-execution.md),
[Data model](../../specs/compiled-row-runtime/05-data-model.md#identity), and
[Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md)
for the kernel.

Needs: [M0](m0-controls-and-floors.md), for the workspace and its checks.

## Why the meaning comes before the engine

The executor, the compiler, and every optimization are held to the reference
interpreter. If the reference does not exist first, the fast path becomes
its own definition, and two implementations written from each other agree on
their shared mistakes. The reference interpreter and the verifier are
therefore written first, by different subagents, from the specification.

## Work packages

M1.1 comes first, because every other package uses its types. Then M1.2 to
M1.6 own different directories and run at the same time. M1.2 owns two
directories inside the `ir` crate that M1.1 does not touch after it is
done. M1.3 needs the vectors of the [language lane](language-lane.md)'s
L.6. M1.7 needs M1.6. M1.8 needs M1.1, M1.4, and M1.5, because its test
runs a plan through the reference interpreter. M1.9 needs all of them.

### M1.1 The plan format and the function representation

- [ ] **Goal.** The `ir` crate defines every section of a plan and the
      function representation as Rust types, with one canonical byte
      encoding, a decoder that rejects anything non-canonical, and the plan
      hash.
- **Read first.** Compiler and plan: every plan section, the function
  representation, plan identity.
- **Files owned.** `runtime/core/ir/`.
- **Rules.** The hash covers what executes and excludes file names and
  diagnostics. Debug information is a separate section outside the hash.
  Row types are carried on query edges, exported views, and handler
  arguments.
- **Tests.** Round-trip of generated plans. Two encodings of one plan are
  byte-identical. A plan that differs only in a file name or a diagnostic
  has the same hash. A plan that differs in any instruction has another.
- **Done when.** The other crates compile against these types.

### M1.2 Identity

- [ ] **Goal.** The minting recipe: one keyed hash, one canonical encoding
      of each kind of cause, and one text form, with test vectors.
- **Read first.** Data model: "Identity", DATA-17 to DATA-22.
- **Files owned.** `runtime/core/ir/src/identity/` and
  `runtime/core/ir/vectors/identity/`.
- **Tests.** T-DATA-1 in both builds. For DATA-21: the text form's version
  tag differs from every tag today's runtime writes, an identifier in any
  of today's text forms is refused where an identifier is parsed, and a
  search of the workspace finds one function that produces an identifier
  under the tag.
- **Out of scope.** Ingress identifiers, which [M2](m2-store-and-commit.md)
  assigns.

### M1.3 The operation library

- [ ] **Goal.** The `oplib` crate implements every string, number, and
      regular-expression operation the language's standard library table
      lists, with JavaScript's results.
- **Read first.** Core execution: the operation library.
  [Pattern language](../../specs/compiled-row-runtime/02-pattern-language.md):
  the standard library table.
- **Files owned.** `runtime/core/oplib/src/`.
- **Tests.** The vectors from [the language lane](language-lane.md)'s L.6,
  in both builds. Index keys encoded from strings sort in the same order as
  the library's comparison.
- **Rules.** Each operation charges fuel by the bytes it processes. A
  regular expression outside the supported subset is refused when the plan
  is verified, not when it runs.

The portable operation entry point replays 100 additional L.6 vectors across
the native CLI and the shipped Wasm module. The wave covers 52 dense
collection and detached row-edit cases, 40 Boolean cases, four JSON cases,
and four code-point text ordering cases. It shares the scalar value type
with the verified interpreter. The tally is 707 of 787 using the scalar
baseline's counting convention. See the operation library README for the
remaining callback, normalization, regexp, and structured IR work.

The 22 search vectors also replay through the native and shipped lazy search
ABI, raising the tally to 729 of 787. The local search adapter reuses the
existing tokenizer, binary32 conversion, nearest distance, and text scoring.
The Topics browser worker loads the search module on a submitted query for
a token-empty preview while the authenticated server subscription proceeds.

Four normalization vectors pass the shared native and Wasm operation ABI,
raising the tally to 733 of 787. The text module covers all four Unicode 17
normalization forms, keeps lone UTF-16 surrogates intact, and bounds input,
output, and fuel. The worker loads text tables on a text operation. Topics
search continues to load only the tokenizer and ranking module.

The text module also replays all 38 regexp vectors, raising the tally to 771
of 787. Its bounded UTF-16 matcher shares prioritized state decisions across
candidate starts. The verified subset covers the eight vector operations.
Unicode properties, full Unicode-insensitive pattern literals, unsupported flags,
and repeated nullable or capturing terms remain outside the subset. The
installed row-plan verifier does not expose regexp opcodes.

Thirteen more dense array cases replay through verified scalar callback
functions from the native and lazy Wasm operation ABI, raising replay coverage
to 784 of 787. A detached call verifies its canonical module once, checks the
selected scalar signature, and meters all invocations with one fuel budget. The
detached array-kernel compiler lowers the remaining three numeric-array
vector programs from TypeScript into a structured artifact. It carries
loop and callback accumulator updates as typed scalar functions and admits
conditional numeric array results from flatMap. The scalar verifier checks
each edge before the portable interpreter executes it. Replay reaches
787 of 787 under the recorded counting convention. The numeric array lane
operates on detached values. General structured IR and installed row-plan
lowering remain open.

The installed private totals sample lowers an ordered Integer field projection
and Number addition reducer to the same typed fold runner as the detached
array kernels. The ordinary relation read applies issuer visibility before the
fold. The reducer refuses above 4,096 visible inputs. The source compiler,
prepared native and Wasm reads, two issuer sessions, and SQLite reopen are
covered. Selection and ordering still use the existing query path.

### M1.4 The reference interpreter

- [ ] **Goal.** The `reference` crate runs a function of the representation
      and returns its result and the record of its observations.
- **Read first.** Core execution: the reference interpreter. Labels and
  policy: labels inside a function, observations.
- **Files owned.** `runtime/core/reference/`.
- **Rules.** Each value carries a label. Each run has one branch label that
  only grows. A result, a write, an outbox entry, and a fault each carry
  it. It is written for clarity and not for speed, and it shares no code
  with the executor beyond the `ir`, `oplib`, and `kernel` crates. It joins
  labels and decides flows by calling the kernel, and holds no join or
  lattice of its own. Until M1.7 has merged the join, the tests that
  depend on one wait.
- **Tests.** T-LABEL-1 on generated functions: an early return, an
  assignment in one arm, an assertion, and fuel, each depending on a value
  the caller may not read.

### M1.5 The plan verifier

- [ ] **Goal.** The `verify` crate accepts a plan or rejects it with the
      rule it broke.
- **Read first.** Core execution: the plan verifier, every check.
- **Files owned.** `runtime/core/verify/`.
- **Rules.** It is written from the specification and not from a compiler.
  It checks a whole plan: row types across query edges, field identifiers
  against stored slots, the origin of every reference, and that each
  handler's declared reads, writes, creations, removals, sent events,
  effects, and reads of context values cover its body and the body of
  every function it calls, with the fields it writes through each
  reference it takes (CORE-41, CORE-42, PLAN-45). A function that is not a
  handler declares no writes, creations, removals, sent events, effects,
  or context values. Its reads of fields and relations stay declared, and
  the check of a query's inputs uses them (PLAN-25, PLAN-45). Where it
  does not yet check a label derivation, it marks the function so that its
  labels are computed dynamically.
- **Tests.** A mutation suite: for each check, a valid plan with one
  mutation that breaks that check is rejected for that reason. It includes
  one mutation each for an undeclared write, creation, removal, sent event,
  effect, and read of a context value, placed in the handler's body and
  again in a helper two calls down. T-DATA-3. T-LABEL-8.

The [test generator](../../../runtime/core/testgen/) exercises canonical scalar
callbacks at installation, checks exact verifier reasons for single faults,
and compares native and WebAssembly replies against an integer oracle. Field,
reference and handler-effect mutations are outside this callback corpus.

### M1.6 The correspondence gate for Rust

- [x] **Goal.**
      [The correspondence procedure](../../development/cfc-spec-correspondence.md)
      and `deno task check-cfc-correspondence` cover the kernel's sources,
      before any kernel function exists.
- **Read first.** Labels and policy: "The kernel". The procedure itself.
- **Files owned.** The procedure document, the gate's task, and the
  kernel's empty module layout.
- **Done when.** A kernel function with no correspondence claim fails the
  gate.

### M1.7 The first kernel functions

- [ ] **Goal.** Join, the flow check, and clearance, each written from the
      specification's pseudocode, with the label dictionary's in-memory
      form.
- **Needs.** M1.6.
- **Read first.** Labels and policy: representation, policy
  representation, the kernel. The specification's pseudocode for each
  function.
- **Files owned.** `runtime/core/kernel/`.
- **Rules.** A function takes no input the pseudocode lacks. A pair with no
  entry is derived or is a fault. Nothing that
  [Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)
  lists is built.
- **Tests.** T-LABEL-2: the shared vectors pass here and in today's
  implementation. T-LABEL-4, T-LABEL-7, T-LABEL-8. `check_flows` (CORE-99)
  answers the pairs of T-PLAN-19's three cases as the vectors say, with no
  space and no store.

The Rust kernel implements the pinned confidentiality writer fit from
`08-12-store-label-monotonicity.md` §8.12.4, with `canWrite` in
`Cfc/Store.lean` as the formal counterpart. The persisted label dictionary's
write-fit check and the pure `check_flows` entry point use that decision.
`check_flows` classifies a CORE-99 pair of resolved confidentiality-only
declarations, including joins. It detects an unknown policy reference even in
a dynamic expression. Argument, field, existence, context, time, and unresolved
policy requirements produce `NotStatic`. No verdict discharges an online
authorization or integrity obligation.

The writer-fit vectors execute in native Rust, WebAssembly, and the current
runner's ceiling check. The empty destination clause records the runner's
documented fail-closed difference from the pinned pure subsumption relation.
The Rust kernel retains the pinned result and the deployed runner retains its
existing rejection.

General policy-instantiation and write-side integrity requirements remain
runtime checks. Compiler integration, acceptance of the plan verifier as a
trusted flow-precision component, label canonicalization, full atom-registry
coverage, and installation of a verified lattice are still open. The three
pure static outcomes exercise the CORE-99 cases used by T-PLAN-19. The
authored diagnostic and paired execution coverage of that test remain open.

### M1.8 The entry points, and plans written by hand

- [ ] **Goal.** The `abi` crate exposes the entry points as functions over
      bytes, in both builds, and a small builder lets a person write a plan
      by hand as data.
- **Read first.** Core execution: the entry points.
- **Files owned.** `runtime/core/abi/`, `runtime/core/wasm/`, and
  `runtime/core/workloads/` for the builder.
- **Rules.** A function is installed once and referred to by a handle. No
  entry point takes or returns one row at a time. A counter outside the
  core counts entries.
- **Tests.** A plan built by hand passes the verifier and runs in the
  reference interpreter through the entry points, in both builds.

The `abi` crate exposes a versioned, bounded canonical byte entry point for
CORE-99. The standalone native binary and the Wasm export call the same
decoder and kernel. The ABI comparison exercises allowed, refused, and
dynamic outcomes, unknown policy indexes, malformed inputs, byte
canonicalization, and work limits. The existing JSON evaluator and installed
plan handles continue to serve the playable workloads. Canonical encoding for
the other entry points, a unified plan builder, and the full handle protocol
remain open.

### M1.9 The two builds agree

- [ ] **Goal.** A harness replays one recorded sequence of calls through the
      native build and the WebAssembly build and compares every observation
      byte for byte.
- **Files owned.** `runtime/core/tests/two_builds/`.
- **Tests.** Generated functions over generated inputs, including the
  operation library's edge cases.
- **Done when.** The harness runs in continuous integration, and the
  WebAssembly build is produced there and compared with the committed one.

## Gate

- The two builds agree on every generated case.
- The verifier rejects every mutation in its suite for the stated reason.
- The reference interpreter passes the paired-worlds cases.
- The operation library passes its vectors in both builds.
- The kernel passes the shared vectors, and today's implementation passes
  the same ones, or each difference is filed as a finding.
- The WebAssembly build is within the ceiling M0.4 set (T-CORE-16), and its
  size is recorded.
