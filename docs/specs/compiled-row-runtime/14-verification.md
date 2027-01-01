# Verification

Module 14 of [the runtime](README.md). It says how the engine
is shown to be correct: the tests that define what correct means, the
generators they run on, where each runs, and which tests of the other
modules find which failures. Review it with knowledge of property-based and
differential testing.

## Scope

Each module states its own tests, numbered `T-CODE-n`. This module states
the tests that span modules, the rules every test follows, and the catalog
that maps the other modules' tests to milestones. How a latency is measured
is in [Targets and measurement](01-targets-and-measurement.md).

## Design

### What defines correct

Four implementations of the same meaning exist, and each test compares two
of them:

| Implementation | Where | What it is trusted for |
| --- | --- | --- |
| The pattern's source run as JavaScript | A test harness, over arrays of rows | What an author meant by a derived value |
| The reference interpreter | [Core execution](04-core-execution.md) | What a function of a plan means, with labels |
| The recomputing evaluator | [Queries, views, and rules](07-queries-views-and-rules.md) | What a view means, from current rows |
| The executor, with every faster path | The core | Nothing. It is what is tested. |

- **VERIFY-1.** The reference interpreter and the recomputing evaluator are
  written from this specification by someone who has not read the
  executor, and share no code with it beyond the plan types and the
  operation library.
- **VERIFY-2.** No test compares the executor only with itself. A test that
  compares two things names which of the four each is.
- **VERIFY-3.** A faster path is merged with the test that compares it with
  its definition. An operator composition with no faster path runs on the
  recomputing evaluator.

### The six tests

**Paired worlds.** For a program and a viewer, generate two states that
differ only in data the viewer may not read. Run the same sequence of events
and reads on both. Everything the viewer can observe is identical: results,
refusals, fault codes, fuel, counts, timings the engine reports, audit
records, deltas, and requests sent to a sink the viewer controls.

- **VERIFY-4.** The test runs on the reference interpreter and on the
  executor. A difference on the reference interpreter is a defect in the
  specification's rule. A difference on the executor alone is a defect in
  the executor.
- **VERIFY-5.** The generator produces handlers that branch on hidden data
  in each way the language allows: an early return, an assignment in one
  arm, a loop exit, a conditional expression, an assertion, a fault, a
  difference in fuel, and an existence test on a row that may be absent.
- **VERIFY-6.** A sink, another space, and another server are viewers. The
  test covers each boundary the engine has.

**Recomputation.** After every event of a generated sequence, each view's
rows, order, and labels, for each viewer class, equal the recomputing
evaluator's result from current rows.

- **VERIFY-7.** Sequences include inserts, updates that move a row across a
  window's edge, deletes, relabels, a grant and a revocation, an expiry, a
  write to a relation the view reads only through a reference or a binding,
  a second viewer subscribing, a park and a wake at every point, a restart,
  and a date change.
- **VERIFY-8.** Sizes include one more than every bound the implementation
  has: a chunk, a page, a window, a batch.
- **VERIFY-9.** The test runs on the production store, on a file.

**Two builds.** One recorded sequence of calls to the entry points is
replayed through the native build and the WebAssembly build. Every result,
label, fault, and count is identical byte for byte.

- **VERIFY-10.** The inputs include the operation library's vectors:
  strings with characters outside the basic plane and unpaired surrogates,
  numbers at the edges of exact integers, negative zero, not-a-number, and
  resource exhaustion.

**Plain evaluation.** Generated programs are run as ordinary JavaScript and
as compiled patterns, and their results are compared. One generator writes
functions over scalars and arrays, and each function runs in a handler and in
a live view. The other writes queries over a stored collection, and each is
compared after every event of a generated sequence, over plain arrays that
had the same changes. A fixed list of fixtures covers each construct and each
library member with a stated value. String comparisons whose order differs by
code point (LANG-75) are fixtures with a stated value, because a JavaScript
engine's own `<` orders them differently.

- **VERIFY-11.** The compiler refuses some of the fixtures. A committed list
  names each one with its diagnostic, and the test fails when a refusal
  appears or disappears without a change to the list.

**A batch equals its events.** A batch of events gives the same rows,
labels, refusals, and outcomes as the same events committed one at a time
in the same order, for everything handlers write. A rule that fires for
each occurrence fires the same number of times. A rule declared to fire
for the latest state fires once for the batch
([STORE-24](06-store-and-commit.md#the-sequencer)), so the number of its
firings depends on how events were batched, and that is observable
wherever a firing writes. The test therefore compares three things: the
writes of handlers, the firings of occurrence rules, and, for a
latest-state rule, that it fired after the last change that matched it
and that the state after rules have run is the same. The last holds
because a latest-state rule's handler gives the same state however often
it runs, which the compiler checks (VIEW-64).

**A mirror equals a direct read.** A read through a binding, a mirror, or a
remote stage equals a direct read of the source at the same position, for
each viewer class. A refusal equals a refusal.

### Rules every test follows

- **VERIFY-12.** A test is written before the code that passes it, by a
  tester who works from the specification, and is seen to fail for the
  reason it states.
- **VERIFY-13.** Whatever a test checks in a running process it checks
  again after the database is closed and reopened.
- **VERIFY-14.** A test asserts behavior. It does not assert a constant the
  code under test wrote, a counter the code under test incremented, or a
  flag the code under test set.
- **VERIFY-15.** A test waits on an event or a position, never on elapsed
  time. A unit test does not assert a latency. Latencies are asserted by
  the results script against targets.
- **VERIFY-16.** A generator's seed is printed on failure, and a failing
  case is added to the fixed cases.
- **VERIFY-17.** For each work package, one behavior is broken on purpose
  and the tests are seen to catch it before the package is done.
- **VERIFY-18.** A test that needs two servers runs two processes. A test
  of what a person sees runs a browser.
- **VERIFY-19.** A timed benchmark asserts its result against the
  recomputing evaluator before its figure is accepted.
- **VERIFY-20.** TypeScript tests register through
  `@commonfabric/test-support/test`. Rust tests run under `cargo test` in a
  continuous-integration lane of their own.

### Generators

One library of generators serves every test, in `runtime/core/testgen/`:

- **Schemas and plans.** Relations with references, collections, scopes,
  statements, and per-field labels. Views built from every operator and
  every composition the verifier accepts. Handlers built from every
  statement and expression of the function representation.
- **Policies.** Clauses with alternatives and expiry, integrity floors with
  parameters, atoms of every class in the registry, grants and revocations.
- **States.** Rows with labels drawn so that viewer classes overlap
  partly, and pairs of states that differ only above a chosen viewer.
- **Event sequences.** As VERIFY-7 lists.
- **Faults.** A crash at each named point of admission, a batch, a park, a
  checkpoint, a two-space commit, and an outbox delivery. A message held,
  dropped, duplicated, or reordered between servers.

- **VERIFY-21.** A plan the generator produces is a plan the verifier
  accepts. A second generator produces plans with one mutation each, and
  the verifier rejects every one for the reason the mutation names.
- **VERIFY-22.** A verdict the compiler gives ahead of time is held to the
  reference interpreter like any other claim. The generator of handlers
  also generates declarations, and for every sink site the compiler's
  static verdict is compared with what the reference interpreter decides in
  every generated state that reaches the site
  ([T-PLAN-21](03-compiler-and-plan.md#tests)). The static check is a way
  to report early. It is not a fifth implementation of meaning, because it
  calls the kernel and holds no rule of its own (PLAN-79).
- **VERIFY-23.** A test of what a client is sent or may do drives the
  server's shipped binary over a socket, in the one form of
  [CONN-23](17-connection-and-compatibility.md#the-server-description), and
  a test of a surface starts the entry point that the surface ships. A test
  that calls a function of the server's crates counts for a requirement only
  where the requirement is about that function. The fault of VERIFY-17 is
  made in the path the binary takes.

### Where tests run

| Lane | What runs | When |
| --- | --- | --- |
| Rust unit and property | `cargo test` for the workspace, with a fixed number of generated cases | Every pull request that touches `runtime/core/` |
| Two builds | The replay harness | The same |
| Correspondence | `check-cfc-correspondence` over the kernel | The same |
| Deep generation | The same properties with many more cases and larger sizes | On `main`, and before a gate |
| Browser | The client's integration tests | Pull requests that touch the client or the protocol |
| Two servers | The multi-server harness (two and four processes) | Pull requests that touch what crosses servers |
| Pattern tests | `cf test` over `patterns/` | Pull requests that touch a pattern or the compiler |
| Results | The results script on the reference machine | Before each gate |

The private specification repository runs a differential test of the native
kernel. Its `cfc/formal-rust/labs.rev` selects a Labs commit. The test compares
generated inputs and shared fixtures with executable Lean definitions on
the domains listed there. A passing run covers only the selected revision,
cases and projections. The public correspondence check reads the committed
snapshot and never needs the private checkout.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| The reference implementation is a port of the fast one, so a flaw both share passes the differential test | VERIFY-1, VERIFY-2 | Paired worlds on the reference interpreter | C-054, C-055, C-056 |
| No test compares what a less-cleared viewer sees in two worlds that differ only in hidden data | VERIFY-4 to VERIFY-6 | Paired worlds | C-073, C-064 to C-071 |
| The recomputation test is one scripted scenario on an in-memory store and misses defects that appear after a wake or a spill | VERIFY-7 to VERIFY-9 | Recomputation, with a size one past each bound | C-133, C-130, C-131, B-090 |
| The differential corpus is a handful of hand-written cases | VERIFY-5, VERIFY-21 | Generated cases, with seeds kept | C-057 |
| A property holds until the process restarts | VERIFY-13 | Every test repeated after a reopen | B-071, B-076, C-085, B-138 |
| An assertion checks a constant the code under test wrote | VERIFY-14 | Review of each test against VERIFY-14 | C-190, C-157, C-171 |
| A unit test asserts a latency and fails on a loaded machine | VERIFY-15 | The registration and timing lint | B-128, C-188 |
| A benchmark times a result nobody checked | VERIFY-19 | The results script | C-186, B-130 |
| Federation is tested as objects in one process, so no message can be in flight at a revocation | VERIFY-18 | The two-process harness | C-144, C-145, C-150, C-151 |
| The client is tested as function calls in the server's process | VERIFY-18 | Browser tests | C-155, C-157, C-163 |
| Tests register outside the repository's runner, run without a type check, or have no lane | VERIFY-20 | The repository's lint and the workflow | C-194, C-195, C-197 |
| The verifier is trusted for a check it does not perform | VERIFY-21 | The mutation suite | C-047, C-072, B-048 |
| A subsystem is exercised only by its own tests | The plan's rule that a milestone is one workload end to end | Each milestone's gate | C-137, C-192, C-175 |

## Tests

- **T-VERIFY-1.** Each of the six tests is run against a deliberately
  defective implementation and fails: an executor that pops the branch
  label, a window with a capped candidate set, a view with a missing input,
  a build with a different string comparison, a batch that checks labels
  once for the batch, and a mirror that returns empty on refusal.
- **T-VERIFY-2.** The mutation generator covers every check the verifier's
  specification lists, and fails if a check has no mutation.
- **T-VERIFY-3.** The generator of handlers covers every statement and
  expression of the function representation, and fails if one has no case.
- **T-VERIFY-4.** A script compares the catalog below with the modules and
  fails if a module has a `T-` identifier outside the range the catalog
  gives it, or a gap in its numbering. It also fails if the implementation
  plan assigns a test to no work package.
- **T-VERIFY-5. Chat extensions.** Every scenario of
  [the chat extensions workload](16-chat-extensions-workload.md) passes
  every condition it lists, in each run that module's "Where it runs"
  names, with `release_by_gesture` off and on. The chat's
  plan identity is the same before the first scenario and after the last.
  The recorded counts of the W scenarios are equal at 1,000 and at 10,000
  messages wherever a condition says so, and Cy's observations are equal
  across the paired runs of W4, W5, and S5.

## Catalog

Each module lists its own tests. This table says how many there are and in
which milestone of
[the implementation plan](../../history/plans/compiled-row-runtime/README.md) they
are written. A test is written at the start of its milestone, before the
code it tests.

| Module | Tests | Count | Written in |
| --- | --- | --- | --- |
| [Targets and measurement](01-targets-and-measurement.md#tests) | `T-TGT-1` to `T-TGT-15` | 15 | M0, the benchmark work package of each milestone, M6 and M8 for multi-hop waves and signed bursts (T-TGT-15), and the large-store lane for the large store (T-TGT-14) |
| [Pattern language](02-pattern-language.md#tests) | `T-LANG-1` to `T-LANG-32` | 32 | The language lane, then M7, M8 for the example in a browser, and M11 for parity, and the large-store lane (T-LANG-27) |
| [Compiler and plan](03-compiler-and-plan.md#tests) | `T-PLAN-1` to `T-PLAN-26` | 26 | The language lane for the checker and the static flow check, M1 for the plan format, M7 for lowering, and the large-store lane (T-PLAN-25) |
| [Core execution](04-core-execution.md#tests) | `T-CORE-1` to `T-CORE-20` | 20 | M1, M3 for the executor, and M5 for one item of a list (T-CORE-17), and the large-store lane (T-CORE-18, T-CORE-19). No milestone holds T-CORE-20 yet |
| [Data model](05-data-model.md#tests) | `T-DATA-1` to `T-DATA-24` | 24 | M1 for identity, M2 for events, M5 for composition, M6 for wishes |
| [Store and commit](06-store-and-commit.md#tests) | `T-STORE-1` to `T-STORE-36` | 36 | M2, M6 for upstream watermarks and read-only wakes (T-STORE-31), M7 for bundles, M8 for interned signers and speculative bursts (T-STORE-30, T-STORE-31), and the large-store lane (T-STORE-27, T-STORE-28, T-STORE-29). No milestone holds T-STORE-32 to T-STORE-36 |
| [Queries, views, and rules](07-queries-views-and-rules.md#tests) | `T-VIEW-1` to `T-VIEW-33` | 33 | M3 for the recomputing evaluator, M4 for views, M6 and M8 for unified cross-space views and provisional deltas (T-VIEW-28), and the large-store lane (T-VIEW-26). No milestone holds T-VIEW-29 to T-VIEW-33 yet |
| [Labels and policy](08-labels-and-policy.md#tests) | `T-LABEL-1` to `T-LABEL-46` | 46 | M1 for the kernel, M3 for the checks, M5 for writes through a reference, M6 and C.8 for point space membership (T-LABEL-43), M7 for static verdicts and for reading source, M8 for trusted actions and speculative micro-frame bounds (T-LABEL-43), M11 for endorsement after an upgrade (T-LABEL-32) and for an event no session sent (T-LABEL-34), and with each ruling, including prompt and ingest checks (T-LABEL-36 and T-LABEL-37). No milestone holds T-LABEL-45 or T-LABEL-46 |
| [Client and rendering](09-client-and-rendering.md#tests) | `T-CLIENT-1` to `T-CLIENT-43` | 43 | M3 for the first browser host, M7 for what the compiler reports about a binding, M8, and C.6 and C.7 for labels across sessions (T-CLIENT-23). No milestone holds T-CLIENT-33 to T-CLIENT-35 yet, and T-CLIENT-33 needs no engine. T-CLIENT-36 and T-CLIENT-37 run with the shell's browser tests, T-CLIENT-38 with the client's and the shell's unit tests, T-CLIENT-40 with the server's tests of two servers and the client core's tests, T-CLIENT-41 with the client's and the compiler's tests, and T-CLIENT-42 with the server's tests of a directory |
| [Effects and agents](10-effects-and-agents.md#tests) | `T-EFFECT-1` to `T-EFFECT-27` | 27 | M9, H.13 for a canceled harness request (T-EFFECT-22) and for the leases of requests (T-EFFECT-25 to T-EFFECT-27), and H.16 |
| [Server host](11-server-host.md#tests) | `T-SERVER-1` to `T-SERVER-19` | 19 | M3 for the first server host, M6, and M7 for compiling |
| [Across spaces and servers](12-across-spaces-and-servers.md#tests) | `T-XSPACE-1` to `T-XSPACE-19` | 19 | M6 on one server, M10 across servers |
| [Lifecycle and migration](13-lifecycle-and-migration.md#tests) | `T-LIFE-1` to `T-LIFE-32` | 32 | M7 for the lock and for saving a pattern, M11, M12, and the contracts lane for the tools and for administration (T-LIFE-11, T-LIFE-16 to T-LIFE-22), with T-LIFE-24 at C.20. No milestone holds T-LIFE-26 or T-LIFE-27 yet, and T-LIFE-28 to T-LIFE-32 were built outside them |
| [Verification](14-verification.md#tests) | `T-VERIFY-1` to `T-VERIFY-5` | 5 | M0 for the catalog's script, M1 to M6 as each of the six tests first applies, and M5, M7, and M8 for the chat extensions (T-VERIFY-5) |
| [Search](15-search.md#tests) | `T-SEARCH-1` to `T-SEARCH-20` | 20 | M4 for text and vector indexes and kept collections, M6 across spaces, M7 for what the compiler reports, M8 for a pending event, M9 for embeddings, and the large-store lane (T-SEARCH-18, T-SEARCH-19, T-SEARCH-20) |
| [Connection and compatibility](17-connection-and-compatibility.md#tests) | `T-CONN-1` to `T-CONN-19` | 19 | The contracts lane: C.1 and C.2 from M3 (direct-principal sessions), C.8 for sender-only `outcome`-first restore recovery (T-CONN-6), C.9 for delegation chains and profile control statements (T-CONN-7, T-CONN-14), M8.6 and M9.2 for reviewed-action and effect-dispatch restore recovery (T-CONN-6), and C.3 at M8 for builds and assets |
| [Addresses](18-addresses.md#tests) | `T-ADDR-1` to `T-ADDR-11` | 11 | The contracts lane: C.1 and C.4 from M1 for the codec, C.5 at M5 for resolution, C.12 for the tools |
| [Interface and reads](19-interface-and-reads.md#tests) | `T-READ-1` to `T-READ-9` | 9 | The contracts lane: C.6 at M4, and M7 for descriptions (T-READ-8), H.16 for person evidence (T-READ-9) |
| [Invocation and outcomes](20-invocation-and-outcomes.md#tests) | `T-CALL-1` to `T-CALL-15` | 15 | The contracts lane: C.7 from M3 (with C.5 for address arguments, C.8 for authorized second principals and space member removal in T-CALL-2, T-CALL-3, and T-CALL-6, and C.12 for the command line), M7.12 and M11.2 for live plan upgrades (T-CALL-9, T-CALL-11), M8.6 for live reviewed-gesture and speculative-burst cases (T-CALL-8, T-CALL-11), M9 for effects (T-CALL-10), and M10.5 for the remote freshness fence (T-CALL-14) |
| [Spaces and membership](21-spaces-and-membership.md#tests) | `T-SPACE-1` to `T-SPACE-13` | 13 | The contracts lane: C.8 at M6.4 (with C.9 to C.12 and M7.12 for delegations, `sender` and invitations, saves, and terminal prompts), M8.2 and M8.6 for shell evidence and views (T-SPACE-7, T-SPACE-13), C.14 at M10 across servers (T-SPACE-11), and M11.3 for point-in-time recovery (T-SPACE-5, T-SPACE-8, T-SPACE-12) |
| [Identity and delegation](22-identity-and-delegation.md#tests) | `T-IDENT-1` to `T-IDENT-18` | 18 | The contracts lane: C.1 for vectors, C.9, C.15 for the shell (T-IDENT-9), and C.14 at M10 (T-IDENT-10), with T-IDENT-15 at M11.9. T-IDENT-17 runs in the product that holds a person's root key, against this engine's server |
| [Sharing and invitations](23-sharing-and-invitations.md#tests) | `T-SHARE-1` to `T-SHARE-14` | 14 | The contracts lane: C.10, and C.17 for the shipped protocols (T-SHARE-11) |
| [Releases and following](25-releases-and-following.md#tests) | `T-FOLLOW-1` to `T-FOLLOW-16` | 16 | M11.9, with the statement vectors (T-FOLLOW-1) at C.1 and the commands (T-FOLLOW-16) at C.12 |
| [The agent harness](26-agent-harness.md#tests) | `T-AGENT-1` to `T-AGENT-20` | 20 | The harness lane: H.3 for the readings of the source, H.5, H.6 and H.8 for the parts that need a sandbox or a space, H.10 for the research profile |
| [Tool providers](27-tool-providers.md#tests) | `T-TOOL-1` to `T-TOOL-18` | 18 | The harness lane: H.5, H.6, H.7, H.9, H.10, and H.11, each for its provider. No package holds T-TOOL-18 |
| [Harness runs and records](28-harness-runs-and-records.md#tests) | `T-RUN-1` to `T-RUN-18` | 18 | The harness lane: H.1 for schemas, H.5, H.8 for the audit, H.13 for the worker, H.14 for the console |
| [Harness targets and conformance](29-harness-targets-and-conformance.md#tests) | `T-HTEST-1` to `T-HTEST-8` | 8 | The harness lane: H.2 for behavior that is kept, H.4 for the adapters, H.5 for the kit's own tests, H.6, H.15 for the figures |
| [Client replica](30-client-replica.md#tests) | `T-REPLICA-1` to `T-REPLICA-15` | 15 | No milestone of the implementation plan holds this work yet. It follows M8, and T-REPLICA-12 follows M11 |

There are 591 tests in all. The six tests of this module run for every
workload from the milestone in which the workload first exists.

## Interfaces to other modules

- [Core execution](04-core-execution.md) defines the reference interpreter
  and the two builds.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines the
  recomputing evaluator.
- [Labels and policy](08-labels-and-policy.md) states what a viewer may
  observe, which the paired-worlds test checks.
- [Targets and measurement](01-targets-and-measurement.md) states how a
  figure is taken once these tests pass.
- [The implementation plan](../../history/plans/compiled-row-runtime/README.md)
  says in which milestone each test is written.

## Open questions

- **How many generated cases a pull request runs** against how many the
  deep lane runs is a trade between time and coverage, to be set from the
  first measured runs.
- **Timing as an observation.** The paired-worlds test compares timings the
  engine reports. It does not measure wall-clock time, so it cannot find a
  timing difference the engine does not report. The timing design in
  [Labels and policy](08-labels-and-policy.md#timing) is checked by review
  and by the bound it states, not by this test.
- **Coverage of the kernel.** The shared vectors and differential tests
  leave equivalence for arbitrary inputs open, including agreement between
  optimized and simple decisions and between native and WebAssembly builds.
