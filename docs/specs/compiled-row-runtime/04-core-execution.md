# Core execution

Module 04 of [the runtime](README.md). It defines the Rust core:
how its source is laid out, what makes its two builds agree, how a host
enters it, what the plan verifier checks, what a function means, how a
function is run for requests, how work is charged, and what the operation
library computes. Review it with knowledge of Rust, interpreters, and
WebAssembly.

## Scope

This module covers the parts of the core that give a plan its meaning and run
it. It leaves these to other modules:

- The plan format and the function representation, as bytes and as an
  author's compiler emits them:
  [Compiler and plan](03-compiler-and-plan.md).
- Rows, the sequencer, and durability:
  [Store and commit](06-store-and-commit.md).
- The meaning of each query operator, and views:
  [Queries, views, and rules](07-queries-views-and-rules.md).
- What a label means and the kernel's functions:
  [Labels and policy](08-labels-and-policy.md). That module summarizes labels
  inside a function in LABEL-29 to LABEL-35. The mechanism those requirements
  rest on is defined here.
- The two hosts: [Server host](11-server-host.md) and
  [Client and rendering](09-client-and-rendering.md).

## Design

### The source tree

The core is one Cargo workspace at `runtime/core/`. Its crates:

| Crate | Holds | May depend on |
| --- | --- | --- |
| `ir` | The plan and the function representation as Rust types, the canonical codec, the plan hash, the identity recipe, the fuel cost table | Nothing in the workspace |
| `oplib` | The operation library | `ir` |
| `kernel` | The CFC kernel and the in-memory label dictionary | `ir` |
| `verify` | The plan verifier | `ir`, `oplib`, `kernel` |
| `reference` | The reference interpreter | `ir`, `oplib`, `kernel` |
| `store` | The SQLite binding, the sequencer, the memory image, the batch log | `ir`, `kernel` |
| `exec` | The executor, operators, views, demand, rules | `ir`, `oplib`, `kernel`, `store`, `verify` |
| `abi` | The entry points over bytes | All of the above |
| `wasm` | The browser build's export shim | `abi` |
| `compiler` | The pattern compiler of [Compiler and plan](03-compiler-and-plan.md), as a library and as a command-line program. It is not part of the core. | `ir`, `oplib`, `kernel`, `verify` |
| `server` | The server host binary | `abi`, `compiler` |

The workspace also holds members that are never part of a shipped build:
`floors` (hand-written floors for
[Targets and measurement](01-targets-and-measurement.md#floors)),
`workloads` (plans written by hand, and the builder for them), `testgen`
([generators](14-verification.md#generators) of plans and states), and
`tests` (harnesses that span crates).

- **CORE-1.** `reference` does not depend on `exec` or `store`, and `exec`
  does not depend on `reference`. The two share `ir`, `oplib`, and `kernel`
  and nothing else. A check in continuous integration reads the workspace's
  dependency graph and fails on any other edge between them.
- **CORE-106.** The _core_ is the crates from `ir` to `wasm` in the table.
  The `compiler` crate is outside it: no crate of the core depends on
  `compiler`, neither WebAssembly build contains it, and its third-party
  crates are dependencies of `compiler` alone. The check of CORE-1 fails on
  an edge from a crate of the core to `compiler`.
- **CORE-2.** Every crate forbids unsafe code with `#![forbid(unsafe_code)]`,
  with two exceptions: the crate that binds SQLite for `store`, and the
  export shim in `wasm`. A `forbid` cannot be lifted for one item, so each
  of the two has `#![deny(unsafe_code)]` with `#[allow(unsafe_code)]` on
  the items that need it, and `#![forbid(unsafe_op_in_unsafe_fn)]`. Each
  holds no logic beyond the binding and states the reason for each unsafe
  block beside it.
- **CORE-3.** The toolchain is pinned in the workspace, and the lock file is
  committed. A third-party crate is added under
  [the dependency rules](../../development/DEPENDENCIES.md). A crate that
  decides anything observable (hashing, Unicode data, number formatting,
  regular expressions, mathematical functions) is pinned to an exact version,
  so both builds of one core give one result (CORE-113).
- **CORE-4.** No path that untrusted input can reach panics. A condition
  that input can cause is a fault value with a code (CORE-52). Integer
  arithmetic on sizes and offsets is checked. A panic is a defect in the
  core, and [Fuel](#fuel) says how one is contained.
- **CORE-5.** No shipped crate contains the name of a pattern, a relation,
  or a field of any workload, and no behavior of the core depends on the
  spelling of a name in a plan. A test scans the shipped crates for the
  identifiers the `workloads` member declares.
- **CORE-6.** Every function of every kind runs on the executor in
  production: handlers, derived values, view functions, predicates, and rule
  handlers. The reference interpreter runs in tests and in replay tools, and
  is not linked into the server binary or the shipped WebAssembly build.
- **CORE-7.** The core's tests, lint, formatting check, and coverage run
  under the repository's gates, as
  [the implementation plan](../../history/plans/compiled-row-runtime/m0-controls-and-floors.md)
  sets up before any engine code exists.

### The trusted base

An installation trusts the core, the host's authentication of sessions, and
SQLite. It does not trust the compiler (D16), a plan, a client, or the
reference interpreter's absence of defects. A server that runs the
compiler in its own process also relies on the compiler and on the parser
it uses to leave the process's memory intact and the process running. A
server that compiles in a child process relies on neither (SERVER-50).

- **CORE-8.** The lattice, the label dictionary, and a principal's clearance
  are state of the core, computed by the kernel from stored policy and
  grants. No entry point takes a lattice table, a list of cleared classes, or
  a verdict from a host.
- **CORE-9.** Every field of a plan that affects a decision about access,
  integrity, or labels is either checked by the verifier against the plan's
  policy section or derived by the verifier itself. None is accepted because
  the compiler emitted it.

### The two builds

The core is built as native code for the server and as WebAssembly for the
browser (D1). Both builds are held to one result for one input.

- **CORE-10.** Everything that is encoded, stored, hashed, or observable
  uses fixed-width integers. `usize` appears only as an index into memory the
  core allocated.
- **CORE-11.** Floating-point arithmetic uses only the operations whose
  results IEEE 754 fixes: addition, subtraction, multiplication, division,
  remainder, square root, and conversions. Every other mathematical function
  is computed by the operation library in software, from one pinned source,
  and never by a platform's mathematical library. One bit pattern stands for
  not-a-number wherever a number is stored or encoded.
- **CORE-12.** No iteration order of a hash table is observable. A
  collection whose order can reach an output, an encoding, or a fuel charge
  is ordered.
- **CORE-13.** The core has no clock and no source of entropy. A host passes
  the time with `submit` and `tick`, and passes entropy once, when a space is
  created.
- **CORE-14.** Hash functions are fixed: one for content addresses, one
  keyed hash for identity ([Data model](05-data-model.md#identity)), and one
  unkeyed hash for internal tables. None is chosen by a platform default.
- **CORE-15.** Strings, numbers, and regular expressions behave as
  [The operation library](#the-operation-library) defines, from data tables
  generated into the source. No operation calls a library of the platform or
  of the host.
- **CORE-16.** The browser build contains `ir`, `oplib`, `kernel`, `verify`,
  `exec`, `abi`, and of `store` the memory image and the SQLite binding
  that a client's replica uses
  ([REPLICA-2](30-client-replica.md#one-file-per-principal-and-deployment)).
  It does not contain the sequencer, the batch log, or the server host. A
  second WebAssembly build that adds
  `reference` exists for tests only.
- **CORE-17.** Continuous integration reports the browser build's compressed
  and decoded sizes and the difference from the base for each change. The
  first-screen target is **470,000 gzip bytes in total** for WebAssembly and
  client JavaScript, including the worker. Each also has its own limit of
  250,000 gzip bytes for WebAssembly and 220,000 for JavaScript. Report their
  combined decoded size as well. Moving work between the two counts as a
  size reduction only if the total falls. From the client milestone on,
  continuous integration enforces the JavaScript ceilings in
  [Client and rendering](09-client-and-rendering.md), and warns when
  WebAssembly or the total is over its limit. It fails when WebAssembly
  exceeds **1,048,576 gzip bytes** (`runtime/core/wasm-size-ceiling.txt`).
  That ceiling is a temporary exception to the 250,000-byte limit, which stays
  the target. The owner authorized this headroom (2026-12-26) for the planned
  runtime and performance work, with a later pass to shrink the module back
  down. Individual changes do not raise the ceiling on their own.
- **CORE-18.** Continuous integration builds the WebAssembly build twice,
  from a pinned toolchain, and fails when the two differ in any byte.
  A deployment fixes the build it serves in one of three ways. It uses
  a committed build, a published build whose hash is committed, or a
  build made in continuous integration and embedded with the browser
  files in the server binary (D43).
- **CORE-19.** The two builds make the same observations on one recorded
  sequence of calls ([The four tests](#the-four-tests)).

A panic in the served build traps at once, without writing its text. The error
that the page reports for a stopped core has this trap as its cause, with a
stack that numbers the functions. The build writes the names of the functions
to a file that no page loads.

### The entry points

A host calls the core through the functions below and through nothing else.
Arguments and results are byte strings in one versioned, canonical encoding
that `abi` defines.

| Entry point | Arguments | Result |
| --- | --- | --- |
| `install_plan` | The bytes of a plan | The plan's hash and a handle for each function and view it exports and for each handler that is an exported verb or is bound. Or a rejection that names the verifier's rule and the location in the plan. |
| `open_space` | A space identifier and a storage handle. For a new space, also entropy for the space's secret. | A space handle and the space's sequenced and durable positions. A space that was parked is woken, as [Store and commit](06-store-and-commit.md) defines. |
| `submit` | A space handle, the current time, and a batch of events. Each event carries the session it arrived on with that session's authenticated principal, its target (an instance and a handler), its arguments, an optional retry key, and any evidence. | One outcome per event: committed with its position, refused, or faulted with a code. Each outcome is already filtered to what its session may observe. Also the messages the host is to send: outbox entries and messages to other spaces. |
| `apply_provisional` | A space handle, the current time, and a speculative burst action: a verified `micro` step (with its session, target, delta, and durable-base text anchor where applicable, STORE-88, CLIENT-113) or a burst drop on deadline expiry, equivocation, or session close (STORE-89, CLIENT-116) | Accepted (advancing the space's speculative live root and queueing `provisional` or `reverted` deltas for `tick`, with no durable position change and no settled event outcome) or refused (`LABEL-111`) |
| `read` | A space handle, a session with its principal, a handle of an exported view, parameters, a window, and optionally a position | The rows of the window as one batch of columns, with the position they were read at. Or a refusal. |
| `subscribe` | As `read`, without a position | A subscription identifier and the first rows |
| `unsubscribe` | A subscription identifier, or a session, which ends all of its subscriptions | Nothing |
| `tick` | The current time | For each session with released changes, one batch of deltas. Also rules that have come due and outbox entries ready to send. |
| `deliver` | A sink's response to an outbox entry, or a message from another space or server | As `submit` |
| `park` | A space handle | Parked, or busy |

- **CORE-20.** A function is installed once, with its plan, and is named by
  a handle afterward. No call carries the bytes of a function.
- **CORE-21.** A host enters the core once per message, gesture, commit, or
  frame, and once more for a gesture that needs a paint before it
  (CLIENT-11). No entry point takes or returns one row. A counter outside
  the core counts entries, and
  [Targets and measurement](01-targets-and-measurement.md) reports it per
  request.
- **CORE-22.** A call into the core runs to completion. The core never
  suspends a call to ask the host for a row, and never calls back into the
  host while a function runs.
- **CORE-23.** Every length in an argument is checked against a stated limit
  before memory is allocated for it. An argument that is not in canonical
  form is rejected.
- **CORE-24.** A string crosses the boundary as a length and bytes, and no
  byte is changed on either side. An identifier never passes through a text
  decoder. The browser host decodes strings with the decoder the `abi`
  package supplies, which preserves every code unit, and not with a platform
  decoder that can drop or replace one.
- **CORE-25.** An entry point either completes or leaves the core as it was.
  A space whose wake fails is still parked.
- **CORE-26.** The principal of an event or a read is the one its session
  authenticated as, which the host attaches. The core rejects an event whose
  arguments name a principal for the handler to act as
  ([Labels and policy](08-labels-and-policy.md), LABEL-24).
- **CORE-108.** `submit` refuses an event whose target is a handler that
  is neither an exported verb nor bound (PLAN-97) in the plan of the
  instance it names. The refusal is made before any function runs and is
  the refusal an event to an unknown handler gets. Such a handler is run
  only by a send from a handler of its own plan, by a rule, or by
  `deliver`. An event to a bound handler is admitted and checked as an
  event to a verb is: the binding it came through proves nothing about
  its arguments or its sender. An event may instead name an input of the
  instance. Where that input's binding holds a verb reference, the event
  goes to the instance and the handler the reference names, with the
  state the reference holds, and nothing the event carries is read as
  state. Where the binding holds anything else, the event is refused.
- **CORE-109.** The core resolves a wish where it reads the input. It
  finds the source space, that space's root instance, and the export,
  checks the match (DATA-93), and reads through the reference. For
  `home` it takes the home space from the principal the host attached
  to the session (CORE-26, DATA-90). It takes no space identifier for a
  home from an event, a subscription, or a plan, and no entry point
  resolves a wish for a principal other than the one the read or the
  event runs as.
- **CORE-27.** On the server, `read` and `subscribe` may be called from any
  thread, and they read a snapshot without waiting for the sequencer.
  `submit`, `deliver`, and `park` for one space are called by that space's
  sequencer only. [Server host](11-server-host.md) assigns the threads.
- **CORE-99.** The kernel's flow decision over declared labels is callable
  with no space and no store: `check_flow` takes a policies section and the
  terms of two labels, joins the terms of each, and answers allowed, refused,
  or not static. The verifier's check of a static derivation (CORE-47) and the
  compiler's static flow check
  ([PLAN-79](03-compiler-and-plan.md#static-flow-checking)) call this one
  function, in the build each of them runs in. The entry point `check_flows`
  takes a list of pairs of label expressions and answers each pair with it.
- **CORE-107.** The core stores a bundle, a source record, and a debug
  section as bytes. It computes each module's hash and the bundle's
  identity from the bytes it is given, and refuses a bundle whose stated
  hashes differ (PLAN-92). It parses no module. No decision of the
  verifier, the kernel, or the executor reads a bundle, a source record,
  or a debug section.
- **CORE-100.** A refused commit check puts the function and instruction of
  the refused site, and the identifiers of the two labels, into the refusal
  record that [LABEL-88](08-labels-and-policy.md#observations) governs.
  Both are positions in the hashed plan, so they mean the same with and
  without a debug section.

### The plan verifier

The verifier is the component an installation trusts in place of the
compiler (D16). `install_plan` runs it on the whole plan, and a plan that
fails any check is not installed. It is written from this specification and
from [Compiler and plan](03-compiler-and-plan.md), and not from a compiler's
source.

**Decoding and bounds**

- **CORE-28.** The verifier recomputes the plan's hash from its bytes and
  rejects a plan whose stated hash differs.
- **CORE-29.** The plan is in canonical encoding. Every section, table,
  function, constant, and type has a size limit and a nesting limit, checked
  before the verifier allocates for it or descends into it.
- **CORE-30.** Verifying a plan takes time and memory linear in the plan's
  size, with stated constants. A function is checked in one forward pass,
  which is possible because every control-flow merge in the representation
  states the types of the values that enter it. The verifier iterates to no
  fixed point and recurses to no depth that input sets.
  A single pass over a part of the plan needs no count. The checks count the
  work that each use of a shared part repeats, and refuse a plan that needs
  more than 1,048,576 units, with the reason `SizeLimit`. A unit is one entry
  that a check follows or looks up, 32 entries that it compares, or 32 bytes
  of text that it reads. Comparing two names of up to 32 bytes is one entry.

**Types inside a function**

- **CORE-31.** Every value has one static type. Every operation is applied
  to operands of the types it is defined for. There is no implicit
  conversion between the numeric types.
- **CORE-32.** Every local is assigned on every path before it is read.
  Every path through a function ends in a return of the declared type.
- **CORE-33.** A test of an optional, and a match on a tagged union, cover
  every case. An absent row, an empty field, and a field omitted from an
  update are three types and are never unified.
- **CORE-34.** A call names a function of the same plan, with arguments of
  its parameter types. The call graph is closed: no function value is
  computed at run time.

**Types across the plan**

- **CORE-35.** Every operand that names a relation, a field, a view, a
  handler, a function, a sink, a policy, or a label class resolves to a
  declaration in the plan or in an interface the plan imports.
- **CORE-36.** A field is read and written by its permanent identifier. The
  identifier exists in the row type at the stated type and optionality, and
  the relation's layout maps it to the physical slot of that type.
- **CORE-37.** Row types agree across every edge: an operator's output with
  its consumer's input, a view's result with its exported shape, a handler's
  arguments with its declared event, and a binding with the input it
  supplies.
- **CORE-38.** A function agrees with every entry that describes it: its
  number of parameters, their types, its result type, and its kind.

**References and identity**

- **CORE-39.** A reference value comes only from an argument typed as a
  reference, a reference field of a row that was read, a row the run
  created, or an element of a collection the run may read. No operation makes
  a reference from a string, a number, or bytes, and none exposes an
  identifier's bytes.
- **CORE-40.** A function reaches rows only through the relations and
  references its plan declares. Nothing enumerates a space.

**Effects**

- **CORE-41.** A function that is not a handler contains no write, no
  creation, no outbox entry, no sent event, no read of time, and no draw of
  entropy.
- **CORE-42.** A handler's declared reads, writes, creations, removals,
  sent events, effects, and context values cover its body and the bodies of
  every function it calls (PLAN-45). The
  fields it writes through each reference it takes are declared
  (LABEL-45).
- **CORE-43.** A view's declared inputs cover every relation that its
  operators and functions read, directly or through a reference or a
  binding, as [Queries, views, and rules](07-queries-views-and-rules.md)
  defines.
- **CORE-44.** An operator composition that the plan marks for incremental
  evaluation is one of the forms that module admits for those operators and
  input shapes. Any other composition is evaluated by recomputation.

**Labels**

- **CORE-45.** The policy section decodes to the portable policy
  representation and is well formed (LABEL-9 to LABEL-13).
- **CORE-46.** Every lattice entry the plan relies on is validated by the
  kernel. A pair the kernel cannot derive rejects the plan (LABEL-19).
- **CORE-47.** A static label derivation is accepted only when the verifier
  shows that it is at least as restrictive as the conservative join of what
  the function reads. A function whose derivation the verifier does not
  check is marked, and the executor computes its labels dynamically by the
  reference rule (LABEL-20).
- **CORE-48.** Nothing narrows the branch label (PLAN-40). The executor's
  branch label equals the reference interpreter's at every point of a run,
  which CORE-67 compares.
- **CORE-101.** For each event binding of a template, the lookups, the
  session-scope fields, and the mark that says it can be predicted are
  checked against the bound handler: the lookups listed are the ones its
  body performs, and the fields listed are the session-scope fields it
  reads.

**Resources**

- **CORE-49.** Every loop and every call contains a fuel charge, so no
  sequence of operations runs without one.
- **CORE-50.** Every regular expression is in the supported subset and
  within its limits of length, nesting, and expanded repetition. It is
  compiled once, at installation, and a function names it by index.
- **CORE-51.** Every constant is within the size limit of its type.

The checks above are the complete list of what the executor assumes of a
function. A condition that only a run can detect is a fault, and these are
all of them:

- **CORE-52.** The faults are: fuel exhausted, memory limit exceeded, call
  depth exceeded, value too large, integer overflow, division by zero, index
  out of range, row absent where the function required one, and a failed
  assertion. Each has a fixed code. The reference interpreter and the
  executor raise the same code for the same input, in both builds. No
  condition that input can cause is reported as a trap, a panic, or a
  host's exception.

### The reference interpreter

The function representation has one meaning, and the `reference` crate is
it. The meaning of a run is its _record of observations_, and not only its
result.

- **CORE-53.** The reference interpreter is written from this
  specification, by people or agents who have not read the executor, and for
  clarity and not for speed. It evaluates one row at a time and keeps no
  state between runs.

**Values and labels.** A value carries a label at each leaf, and at each
place where its shape can vary: the presence of an optional, the tag of a
union, and the length and order of an array. A record's fields carry their
own labels. An optional field of a record holds the value itself, or no
value, however the record was made. Its one label covers both the presence
and the value. A field whose own type is optional or available keeps the tag
of that type. A row that a query or a call builds can hold the presence of an
optional field with a label of its own. A handler gets its event with the
optional fields of a record.

**The branch label.** A run has one branch label (D12). It starts empty. It
is joined with the label of a value whenever what the run does next depends
on that value:

- the condition of a conditional, a loop, or a short-circuit operator;
- the tag in a match, and the presence in a test of an optional;
- the length of an array that bounds a loop;
- an operand that decides whether an operation faults: a divisor, an index,
  the row a lookup did or did not find, the operands of a checked integer
  operation, and the condition of an assertion.

The branch label never shrinks during a run. A call runs under its caller's
branch label, and what the callee adds stays after it returns.

**Rules of evaluation.**

- **CORE-54.** The label of an operation's result is the join of its
  operands' labels and the branch label at that point.
- **CORE-55.** A read of a row by reference gives an optional. Its presence
  carries the row's existence label joined with the reference's link-carried
  label. Its fields carry their own labels. A test for whether a row exists
  is the same read, so its answer is never public unless the existence is.
- **CORE-56.** A query inside a function gives an array. Its length and
  order carry the join of the existence labels of the rows considered and
  the labels of the fields that the predicate and the order read
  (LABEL-36).
- **CORE-103.** A lookup of one row in a collection by a reference to it
  is a _point read_, not a query. It gives an optional whose presence
  carries that row's existence label, the label of that row's occurrence
  in the collection, and the reference's link-carried label. No other
  member's existence, fields, or occurrence is read, and none contributes
  to the result's label, to the branch label, or to the labels of what the
  handler then writes. A reference names one row and a row's identifier
  never changes, so the answer cannot depend on another row. A row has no
  identifier field (DATA-1), so a reference is the one value that names
  it. A lookup by any field, including one whose values a handler keeps
  distinct (LANG-38), is a query under CORE-56, because which row holds a
  value depends on every row's field.
- **CORE-104.** A handler that reaches rows of a collection only through
  references and point reads has those rows as its read set and its write
  set, and the collection is not among its inputs for the flow analysis
  (PLAN-82) or for conflict detection. Binding a collection to a handler
  adds nothing by itself: what counts is what the handler reads.
- **CORE-110.** A lookup by the values of fields in a handler (LANG-126)
  is answered by a seek in the index the plan declares for it, whose
  visibility class is that of the fields the lookup compares (PLAN-101):
  the image's index when the relation is loaded, and the SQLite index when
  it is not (STORE-38). It loads no relation. Its charge is a fixed amount
  for the seek and the charge of CORE-69 for each row it returns. Its
  label is the label CORE-56 gives. The rows considered are every row of
  the collection, and the join of their existence labels and of the
  compared fields' labels is the join of the index's visibility classes
  that hold a row (STORE-73), which the store counts for each index. So
  the label is computed without reading a row the lookup does not return.
  The handler's read set holds the key range it looked up, so a commit
  that adds, removes, or changes a row in that range conflicts with it,
  and a commit elsewhere in the collection does not.
- **CORE-57.** A write, a creation, an outbox entry, and a sent event are
  staged in the run and carry the join of their value's label and the branch
  label. The commit check of
  [Labels and policy](08-labels-and-policy.md#where-checks-run) receives
  that label, the entity, and the position, and never a label that omits the
  branch label.
- **CORE-102.** A sent event runs after the handler that sent it, in the
  same batch and the same transaction when its target is in the same
  space. Its acting principal is the acting principal of the event that
  caused it (LABEL-24), and the sender's plan is counted in its integrity
  as the supplier of a reference is (LABEL-46). If it is refused or
  faults, the event that caused it is refused with it and nothing of
  either is committed, and the refusal names the sent event's site
  (LABEL-88). Sent events that send again run the same way, within the
  originating event's fuel. Evidence of a person's gesture that the
  originating event carries is given to the commit check of a sent event,
  for the value and the destination the evidence names and for nothing
  else (LABEL-76), so a gesture on one instance's surface can release a
  write that another instance's handler makes for it (LABEL-94). The
  runtime does not support this yet. A sent event runs without the
  evidence of the event that caused it. The runtime refuses a write
  that needs a person's gesture as `policy`. A
  sent event whose target is in another space is a separate event there,
  and the event that sent it settles with its outcome
  ([XSPACE-67](12-across-spaces-and-servers.md#writes-across-spaces)). This
  requirement is proposed, and is a row of
  [Rulings needed](08-labels-and-policy.md#rulings-needed).
- **CORE-58.** A fault ends the run. It carries the branch label joined with
  the labels of the operands that caused it. Everything the run staged is
  discarded: writes, creations with the identifiers and order keys they
  would have minted, outbox entries, and sent events. Where a run computes
  several expressions of a view, the fault ends the expression it is in
  (VIEW-79). What the run computes afterwards carries the fault's label too,
  because the branch label only grows (LABEL-30).
- **CORE-59.** Fuel used carries the join of the labels of everything the
  run read.

**The record of observations** of a run holds its result with labels, its
staged effects with labels, its fault with its code and label, and its fuel
with its label. What a caller receives from the record is decided by
[Labels and policy](08-labels-and-policy.md#observations): where the caller
may not read a label, one uniform refusal stands in the observation's place.

**Views.** The reference interpreter evaluates a view by applying each
operator's definition to its whole input, one row at a time, with the same
label rules. This gives three levels, each tested against the one before:

1. The reference interpreter, which is the definition.
2. The executor's recomputing evaluator, which computes a view from current
   rows in batches and keeps nothing.
3. Each incremental form, which
   [Queries, views, and rules](07-queries-views-and-rules.md) admits
   operator by operator.

### The executor

The executor is the code that serves requests. It is part of the engine
that holds the rows, so evaluating a function or an operator crosses no
boundary.

- **CORE-60.** A function is prepared once, when its plan is installed: it
  is decoded into the executor's internal form, its constants are interned,
  and its regular expressions are compiled. A run does none of this.
- **CORE-61.** An operator's function is evaluated over a batch of rows. Its
  inputs are slices of column arrays, and it writes column arrays. Between
  rows of a batch there is no call out of the core, no encoding or decoding
  of a row, and no allocation for a scalar.
- **CORE-62.** A batch is grouped by label. Where every row of a group has
  the same labels on the fields a function reads, the labels of its results
  are computed once for the group. A per-row branch label is kept only
  where a condition's label is not public or differs between rows.
- **CORE-63.** The executor runs under one _execution profile_: the
  operations a plan can name and what each means, the fuel cost table, the
  limits of a run, and the regular-expression dialect. A plan names the
  profile it was compiled for, and a core runs a plan only under a profile
  it implements. A core may implement an earlier one too
  ([LIFE-92](13-lifecycle-and-migration.md#saving-a-pattern)). The profile
  changes only when a core could not run an installed plan, or would run it
  with another meaning. The server then compiles installed plans again
  (LIFE-90).
- **CORE-113.** The _data versions_ of a core are those of its Unicode
  tables, its time zone data, its mathematical functions, and, in the
  server, SQLite and its extensions. They belong to the build and are not
  part of the execution profile. A build states them for diagnosis, and no
  client or server compares them. A core with later data runs every
  installed plan unchanged, and stored rows keep the values they hold. An
  index or a derived relation whose stored entries depend on a data version
  records what it was built with, and the store rebuilds it from the rows
  when that differs (SEARCH-36). Until a client has the newer build, what it
  predicts or evaluates can differ from the server's result, and the
  server's frames replace it.
- **CORE-64.** A handler runs once per event. The events of a batch run in
  order, each against the state its predecessors left, through an overlay
  that holds the batch's staged writes. A handler reads its own writes.
- **CORE-65.** A string or a row inside a run is a bounded view into column
  storage. A view is valid for the snapshot the run holds and is never kept
  after the run.
- **CORE-66.** A run is never suspended and never restarted. The fuel
  reported for a run is the fuel it was charged, once. A redelivered event
  is not a second run: it returns the recorded outcome
  ([Store and commit](06-store-and-commit.md)). When a client runs a pending
  event again after a rebase, the run has the event's own time and seed, so
  it draws the same values.
- **CORE-67.** The executor produces the same record of observations as the
  reference interpreter for every function run: result, labels, staged
  effects, fault code, and fuel. The fuel can be less where the run shares
  work with other runs of the same query (CORE-68).
- **CORE-68.** A fused pipeline, a pushed-down predicate, a shared operator,
  and a static label derivation are optimizations. Each is admitted with an
  argument that the rows, the labels, the refusals, and the per-row faults
  are unchanged, and each has a differential test against the unfused form.
  Counts of work belong to the executor's plan and are not compared with the
  reference. They are held to
  [Targets and measurement](01-targets-and-measurement.md#counts-of-work).
  The functions of one query evaluation share the positions of the rows in a
  list that they search, such as with `indexOf`, `includes` or `findIndex`. The
  evaluation is charged once for each element of the list, and then for each
  search a number of units that grows with the logarithm of its length. If the
  list has an element that is not a row, the evaluation is charged for the
  elements up to the first such one, and then for every search in full. The
  reference interpreter compares every element in every search.

### Fuel

Fuel is the count of work a function run is charged. It is a function of the
run's inputs and of nothing else, except in a query, where a run is not charged
for work that an earlier run of the same evaluation has done for it (CORE-68).

- **CORE-69.** Each operation of the representation has a fixed charge in
  the cost table. An operation whose work depends on the size of a value
  (a string or byte operation, a regular-expression match, an array
  operation, a scan) is charged per byte or per element it examines.
  `array.shift` examines one element and moves the others, which is charged one
  unit for each 64 of them. An executor knows the length of a string without
  reading it, and finds a position in it by reading at most 128 bytes. An
  operation on a part of a string is therefore charged for that part
  (LANG-156).
- **CORE-70.** A charge is made before the work it pays for. A run that
  cannot pay faults without doing the work. The distance to a match is not
  known before the search, so a search in a string reads only as many bytes as
  the remaining fuel pays for, and is then charged for the bytes that it read.
- **CORE-71.** A regular expression is matched by simulating all of its
  states together, with no backtracking, so a match takes time proportional
  to the text's length times the expression's size. Finding every match of
  an expression in a text does not examine any part of the text twice for
  one state. Positions whose states have the same continuations share one row
  of states. Each code unit of the text costs a few units of fuel. In
  addition, each different character costs one for each state and one for each
  part of a class, and each different row costs four for each state. Its causes
  are the kind of the character, the row after it and the assertions that hold
  there, such as `^` and `\b`. A match also costs its texts and the size of its
  record. A text of ordinary lines has few such pairs, so the size of the
  expression matters little. In the worst text each position has a row of its
  own, and fuel pays for its memory too. A class of whole texts, such as
  `\p{RGI_Emoji}`, needs a row for each position.
- **CORE-72.** A run has a memory limit. Every value a run allocates is
  counted against it, and a single value has its own size limit and its
  own limit on how deep its records and arrays nest. A value past the
  nesting limit refuses the run with the bound `value-depth`
  ([CALL-29](20-invocation-and-outcomes.md#what-an-outcome-holds)).
- **CORE-73.** A run has a call depth limit. A nested call uses the stack of
  the thread that evaluates it, and the limit bounds how much. A server gives
  each such thread the same stack
  ([The process](11-server-host.md#the-process)). A call past the limit
  refuses the run with the bound `call-depth` (CALL-29).
- **CORE-74.** The limits are constants of the execution profile. They are
  set so that a run at the fuel limit takes at most a stated time on the
  reference hardware and at most the memory limit. A test runs adversarial
  functions at the limit and asserts both bounds.
- **CORE-111.** A handler's fuel limit is a base, which is a constant of
  the profile, plus a stated amount for each byte of the event's
  arguments. An event can therefore pay for decoding, checking, and
  storing what it carries, and a handler's other work is bounded by the
  base at every size of event. What `JSON.parse` leaves of the amount for a
  text pays for reading the items that it gives as text (LANG-142). The time
  bound of CORE-74 holds for the base, and the time a run takes beyond it is
  proportional to the bytes the event carries. A read's fuel limit has no such
  part.
- **CORE-112.** The size limit of a value is the one bound on the length
  of a string. No encoding of an argument, a row, a frame, or a stored
  value has a smaller bound on a string's length, so a string that a
  handler may hold can be sent in an event, stored in a row, and sent in
  a frame.
- **CORE-75.** Pattern code cannot read fuel. Fuel used, counts of work, and
  timings reach a caller only under LABEL-34.

**What a fault does.** A fault ends one function run. The run's staged
effects are discarded (CORE-58), and the event's outcome is recorded as
faulted. No other event of the batch, no other function, and no other space
is affected. A fault in a function applied to one row of a view is a
property of that row, and a fault in one expression of a view is a property
of that expression (VIEW-79).

**What a trap does.** A trap is a panic or an abort inside the core, and is
a defect.

- **CORE-76.** On the server, an entry point catches a panic at its
  boundary. The space the call concerned is closed and reopened from its
  durable state. No lock, borrow, or partly written structure outlives the
  call, and other spaces continue.
- **CORE-77.** In the browser, a trap makes the WebAssembly instance
  unusable. The browser host discards the instance, creates another, and
  subscribes again. No instance is used after it trapped.
- **CORE-78.** The verifier and the decoders bound every input before they
  process it (CORE-23, CORE-29, CORE-50), so that no plan or argument can
  cause a trap by its size or its nesting.

### The operation library

The language follows JavaScript with the exceptions in LANG-2. The
`oplib` crate implements each operation of the language's standard library
table in [Pattern language](02-pattern-language.md) with that meaning, for
both builds. An operation the library does not implement with its own
meaning is a compile error and a verifier rejection. Nothing is accepted and
then evaluated as something else.

**Strings.**

- **CORE-79.** A string is a sequence of UTF-16 code units, as in
  JavaScript, and may hold an unpaired surrogate. Length, indexing, and
  slicing are by code unit. The default comparison is by code point, with
  an unpaired surrogate ordered at its own value.
- **CORE-80.** A string is stored as UTF-8, extended so that an unpaired
  surrogate has an encoding, with a flag that says whether it is all ASCII.
  An operation on an ASCII string works on bytes directly.
- **CORE-81.** The order of two strings is the order of their stored bytes.
  An index key is the stored bytes with no second encoding, so SQLite's
  binary collation, an index of the memory image, a sort, and a comparison
  in a function agree on every pair of strings. Code in TypeScript that
  orders strings for this engine, in the compiler and in a host, uses
  `@commonfabric/text/utf8`.
- **CORE-82.** Case mapping, trimming, normalization, and segmentation
  follow the ECMAScript definitions, complete for every code point, from
  tables generated from one version of the Unicode Character Database, which
  is a data version of the build (CORE-113). A build carries the
  table of an operation only when the standard library table admits that
  operation. Normalization tables and the time zone database are the
  largest, and each is admitted by the language survey on a stated need
  with its cost in bytes of the browser build beside it.

**Numbers.**

- **CORE-83.** `number` is IEEE 754 binary64. Where the ECMAScript
  specification fixes an operation's result, the library gives that result:
  arithmetic, comparison, conversion to and from integers and strings,
  rounding, and formatting with the shortest digits that round-trip.
  Negative zero is kept.
- **CORE-84.** Where the ECMAScript specification allows an approximation
  (the trigonometric, exponential, logarithmic, and power functions), the
  library has one implementation, pinned in source and identical in both
  builds.
- **CORE-85.** The 64-bit integer type is a bounded `bigint`. Its arithmetic
  is checked, and a result outside 64 bits is a fault and never wraps.
  Division truncates toward zero.
- **CORE-86.** The decimal type is a library type. Addition, subtraction,
  and multiplication are exact or fault. Division and any conversion that
  can lose digits take a scale and a rounding mode.
- **CORE-87.** A conversion between the three numeric types is an explicit
  operation, and one that would lose information faults unless it was given
  a rounding mode.

**Regular expressions.**

- **CORE-88.** The supported dialect is a stated subset of ECMAScript's:
  literals, classes, the standard escapes, a listed set of Unicode property
  escapes, anchors, word boundaries, groups with and without capture and
  with names, alternation, and greedy and lazy quantifiers, under the flags
  for case, multiple lines, dot-all, Unicode, and Unicode sets. Under the
  flag for Unicode sets it has nested classes, the difference and the
  intersection of classes, strings in a class, and the properties of
  strings (LANG-117). Backreferences and lookaround are not supported.
- **CORE-89.** A match is the one ECMAScript defines: the leftmost, with
  earlier alternatives preferred and quantifiers greedy or lazy as written.
  An anchor tests the absolute position in the text, wherever a search
  starts.
- **CORE-90.** Each supported property escape is implemented from the pinned
  Unicode data under its own name. A property of strings is implemented
  from the emoji sequence data of the same Unicode version, and that
  table is admitted as CORE-82 admits a table, on the need to test that a
  reaction is one emoji.

**Ordering.**

- **CORE-91.** Each orderable type has one total order for index keys
  and windows. Ties follow [value equality and keys](05-data-model.md#value-equality-and-keys).
  Compare numbers by value with not-a-number last and the two
  zeros equal, strings by code point, integers and decimals by value, and
  false before true. Rows that are equal in every order key are ordered by
  their identifier's bytes, which is deterministic. For two rows whose
  identifiers begin with different times (DATA-17) this is the order of
  those times. For any other two rows it carries no meaning.
  An explicit comparator instead preserves input order on ties. An
  optimization that uses an index must reproduce that order, including
  ties due to a comparator returning NaN. An optional field that is
  absent comes after every value
  of its type, in an ascending sort and in a descending one, as
  `toSorted` places `undefined` whatever its comparator. An index key
  therefore holds a leading mark that puts the rows with no value in a
  range of their own, which a window reads last in either direction.
  A nullable expression needs an explicit order key. Narrow it first
  or map `null` to an orderable value. Grouping and distinct keys can
  carry `null` directly and distinguish it from absence (DATA-7).
- **CORE-105.** The function representation distinguishes absence, a
  present `null` and a call that returns no payload (`Unit`). Only
  `null` can occupy a field as an empty value. A decoder preserves
  presence separately from the value tag, including in nested records.

**Data that changes.** Calendar and time zone operations, where the
language has them, read a snapshot of the time zone database. The snapshot
is a data version of the build (CORE-113).

- **CORE-92.** Every operation states its fuel charge, its faults, and its
  result for every input. The label of its result is the join of its
  operands' labels and the branch label. The operations that only choose and
  order the elements of a list (`at`, `with`, `concat`, `toSpliced`, and
  `toSorted`) are the exception: each element keeps its own label and its
  integrity (LABEL-116). The label of the new list is the join of the labels
  of the lists it is made of, of the positions and counts, and of the branch.
  `toSorted` compares all elements, so their labels are in the join as well.
  The operations that put a value into a container that the function made
  (`push`, `unshift`, `splice`, `fill`, `list[i] = value`, `map.set` and
  `new Map`) are an exception too: the value keeps its label, and the container
  does not take it over (LABEL-117).
- **CORE-93.** The library passes vectors generated by running each
  operation in a JavaScript engine, in both builds. The vectors include
  characters outside the basic plane, unpaired surrogates, the edges of
  exact integers, negative zero, and not-a-number.

### The four tests

Four tests hold the compiler, the executor, and every optimization to the
reference. They are the four of the six tests in
[Verification](14-verification.md) that concern the core alone.
Verification owns their harnesses and lists what each must cover. All four
use one differential harness.

**The differential harness.** It generates typed functions of the
representation, runs each in the reference interpreter and in the executor
on generated inputs, and compares the whole record of observations: results
as decoded values, labels, staged writes with their keys and field values,
outbox entries, fault codes, and fuel. It also runs every function of every
plan in the tree. A comparison of encoded bytes alone is not sufficient,
because a host uses the decoded form.

1. **Paired worlds.** A program is run on two states that differ only in
   data a viewer may not read: a hidden field's value, or whether a hidden
   row exists. Everything the viewer can observe is compared: results,
   refusals, fault codes, fuel, counts, audit records, written rows the
   viewer may read, and deltas. The generator includes functions that return
   early, assign in one arm, assert, loop, break, test for a row's
   existence, and use fuel, each depending on hidden data. The test runs in
   the reference interpreter and in the executor.
2. **Recomputation.** After every event of a generated sequence, each view's
   rows, order, and labels from the engine equal those the recomputing
   evaluator gives from current rows, for every viewer class. The sequence
   includes parks, wakes, and restarts.
3. **Two builds.** One recorded sequence of calls to the entry points is
   replayed through the native build and through the WebAssembly build, and
   every result is compared byte for byte.
4. **Plain evaluation.** Generated functions and queries are run as ordinary
   JavaScript over arrays of the rows a viewer may read, and give the value
   the engine gives that viewer. This tests the compiler, which the verifier
   does not check for meaning. Results of the functions under CORE-84 are
   compared within one unit in the last place.

Two further tests of the same kind belong to other modules: a batch gives
what its events give when committed one at a time
([Store and commit](06-store-and-commit.md)), and a mirror gives what a
direct read gives at the same position
([Across spaces and servers](12-across-spaces-and-servers.md)).

### Compiled functions

Static types (D4) make it possible to compile a function to WebAssembly or
to machine code in place of interpreting it. That is one more optimization
under CORE-68. The representation stays the contract, and the interpreter
stays the default and the oracle.

A measurement of an interpreter against direct compilation of the same
functions to WebAssembly, on a board of 120 topics with medians over 30
rounds, is the reason for the conditions below (B-050, B-094):

| | Interpreter | Compiled | Compiled, with static label simplification |
| --- | --- | --- | --- |
| New host to first screen | 98.87 ms | 97.84 ms | 104.47 ms |
| Top 50 after a committed edit | 4.51 ms | 4.45 ms | 4.44 ms |
| Durable vote | 0.85 ms | 0.93 ms | 1.02 ms |
| Size of the module | 126 KiB | 328 KiB | 323 KiB |

In every arm the host made 4,574 calls that carried 16.1 MB, because each
call sent the function again. Compilation gave no speed and more than
doubled the module. The time was in entering the engine and in moving rows,
which CORE-20, CORE-21, and CORE-61 remove.

- **CORE-94.** A compiled function is admitted only when a profile of a
  missed target shows that interpreting function bodies is where the time
  goes, measured with handles and batch evaluation already in place, so that
  the gain from types is separate from the gain from fewer crossings.
- **CORE-95.** A compiled function is produced from the verified
  representation, inside the trusted base. A compiler that would join the
  trusted base is counted in its size.
- **CORE-96.** A compiled function passes the differential harness against
  the interpreter on every observation, including fuel, discarded effects
  after a fault, string indexing, numeric edges, and replay.
- **CORE-97.** Compiled native code runs inside a stated isolation boundary
  for memory and for calls. Compiled code in the browser stays inside the
  size ceiling of CORE-17 and adds no module per pattern.
- **CORE-98.** Any compiled function can be turned off, alone, with no
  change in any observation.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A host sends the encoded function with every call | CORE-20, CORE-60 | T-CORE-10 | B-094, A-021, A-083 |
| The executor is entered once or twice per row, and a row is encoded and decoded at each entry | CORE-21, CORE-22, CORE-61 | T-CORE-9 | C-046, A-012, A-020 |
| The verifier checks one function. A field read is not checked against the row type or the physical slot. | CORE-35 to CORE-38 | T-CORE-2 | B-048, C-047 |
| Operands that name a relation, a sink, or a label class are not resolved, and a function can disagree with the entry that describes it | CORE-35, CORE-38 | T-CORE-2 | C-047, C-074 |
| Fields that decide authorization are accepted as the compiler emitted them, and the plan's hash is not recomputed | CORE-9, CORE-28 | T-CORE-3 | C-063 |
| A label operation on a pair with no lattice entry is decided by the numeric order of identifiers | CORE-46, LABEL-6 | T-LABEL-8 | B-040, C-060 |
| The lattice and the caller's cleared classes are inputs from the host on each call | CORE-8 | T-CORE-3 | C-061 |
| A branch on a hidden value leaves the label of what follows unchanged: an early return, a value an untaken arm would have assigned, a write after the branch, a loop exit | CORE-54, CORE-57, the branch label | T-CORE-5 | B-041, C-064, C-065, C-067, C-068 |
| An assertion, a fault code, a test for a row's existence, or fuel used reveals a hidden value | CORE-55, CORE-58, CORE-59, CORE-75 | T-CORE-5 | C-066, C-069, C-070, C-071, A-053 |
| The commit check is given a label that omits what the run branched on | CORE-57 | T-CORE-5 | C-075 |
| The verifier checks no labels and is still treated as the authority for a narrower label | CORE-47, CORE-48 | T-CORE-2 | C-072 |
| The reference interpreter is a port of the executor, so the two agree on every shared defect | CORE-1, CORE-53 | T-CORE-1, T-CORE-5 | C-055, A-085 |
| The differential test compares encoded bytes only, on a few hand-written cases | The differential harness | T-CORE-4 | C-056, C-057 |
| No test compares what a less-cleared viewer observes in two worlds | The paired-worlds test | T-CORE-5 | C-073 |
| A second executor runs in production on some paths, outside the stated trusted base | CORE-6 | T-CORE-1 | C-054 |
| The verifier allocates without a bound, or its time grows faster than the plan | CORE-29, CORE-30 | T-CORE-6 | B-042, C-049 |
| One crafted function or expression traps the engine, and every space that shares it fails afterward | CORE-76 to CORE-78 | T-CORE-8 | C-050 |
| Fuel is charged per instruction or per result, so a few units pay for seconds of matching or megabytes of string | CORE-69 to CORE-72, CORE-74 | T-CORE-7 | B-043, C-051 |
| A run is restarted with full fuel, and the fuel reported is less than the work done | CORE-22, CORE-66 | T-CORE-7 | C-052, A-082 |
| A regular expression is compiled each time its instruction runs | CORE-50, CORE-60 | T-CORE-10 | C-053 |
| An anchor matches at each search offset, or a property escape is parsed and evaluated as a different property | CORE-88 to CORE-90, CORE-93 | T-CORE-11 | B-044, B-045 |
| Case mapping covers part of Unicode, tables are tied to no version, and one executor calls the host's library | CORE-15, CORE-82 | T-CORE-11 | B-046, C-062, A-097 |
| Type compatibility is defined in two implementations that disagree | Types are defined once, in `ir`, and CORE-67 | T-CORE-4 | B-047 |
| Three numeric representations share one type, and a mixed operation has no defined conversion | CORE-31, CORE-87 | T-CORE-2, T-CORE-11 | B-001 |
| A host's text decoder removes a leading byte-order mark, and a row is stored under a different key than the executor produced | CORE-24 | T-CORE-12 | C-058 |
| Resource exhaustion is an exception in one executor and a trap in the other | CORE-52, CORE-72 | T-CORE-7 | C-059 |
| An allocation made inside a handler survives a later fault in the same run | CORE-58 | T-CORE-13 | A-006 |
| The representation is described as single-assignment and is not, and a redefined value keeps a stale label | CORE-30, CORE-54 | T-CORE-5 | C-048 |
| The representation has no typed calling convention, and what a suspended read or a retry preserves is not stated | CORE-34, CORE-65, CORE-66 | T-CORE-4, T-CORE-13 | B-049 |
| A second backend is adopted without a measurement that separates its gain from the gain of fewer crossings | CORE-94 to CORE-98 | T-CORE-14 | B-050, B-051, A-055, A-056 |
| The engine's clock is set once when it is constructed | CORE-13 | T-CORE-15 | C-138 |
| A claim of no unsafe code is not scoped, or a size budget is passed by ordinary use of the standard library | CORE-2, CORE-17 | T-CORE-1, T-CORE-16 | A-004, A-005 |
| The host or the engine contains behavior specific to one application | CORE-5 | T-CORE-1 | A-022, C-140 |

## Tests

- **T-CORE-1. Structure.** The workspace's dependency graph has no edge
  between `reference` and `exec` or `store`. The server binary and the
  shipped WebAssembly build do not contain `reference`. Unsafe code appears
  only in the two stated modules. No shipped crate contains an identifier
  that a workload declares. No crate of the core depends on `compiler`,
  and neither WebAssembly build contains it.
- **T-CORE-2. Verifier mutations.** For each check CORE-28 to CORE-51, a
  valid plan with one mutation that breaks that check is rejected, and the
  rejection names that check. The suite includes a field identifier mapped
  to a slot of another type, a layout with reordered slots, a handler whose
  body writes a relation it does not declare, a function with one parameter
  more than its entry states, a label derivation narrower than the
  conservative join, an event binding whose listed lookups omit one its
  handler performs, a handler that an event binding names with its bound
  mark cleared, and a handler that nothing binds with the mark set.
- **T-CORE-3. Nothing taken on trust.** A plan whose body was changed and
  whose stated hash was not is rejected. A plan whose authorization fields
  disagree with its policy section is rejected. No entry point accepts a
  lattice or a clearance. An event submitted for a session to the handler
  of an effect's response, and one to a handler that only another handler
  sends to, are refused with nothing run. An event to a handler that a
  template binds and the pattern does not return is admitted. An event
  that names an input whose binding holds a field reference is refused.
- **T-CORE-4. Differential.** Generated functions and every function of
  every plan in the tree give the same record of observations in the
  reference interpreter and in the executor, compared as decoded values.
- **T-CORE-5. Paired worlds.** As
  [The four tests](#the-four-tests) defines, with the cases of T-LABEL-1,
  and with a commit whose handler branched on hidden data before writing a
  row the viewer may read.
- **T-CORE-6. Verifier bounds.** Plans built to be costly to verify, at the
  size limits, are verified within the stated time and memory. Doubling a
  plan's size at most doubles both. A regular expression nested to the
  limit, and one nested past it, do not trap.
- **T-CORE-7. Fuel bounds time and memory.** Functions built to do the most
  work per unit of fuel (string doubling, an expression with nested
  alternation on a long text, a scan with a limit of zero) run at the fuel
  limit within the stated time and the memory limit, in both builds. Each
  kind of exhaustion gives its code in the reference interpreter and in the
  executor. Fuel reported equals fuel charged.
- **T-CORE-8. Containment.** A panic injected into a handler run on the
  server leaves every other space serving, and the affected space serves
  again after reopening. A trap injected into the WebAssembly build is
  followed by a new instance that holds the same subscriptions.
- **T-CORE-9. Entries.** A read of a window of 50 rows, a commit of 100
  events, and a frame each enter the core once, counted outside the core, at
  100 and at 10,000 rows.
- **T-CORE-10. Prepared once.** A function's bytes cross the boundary once
  per installation. A regular expression is compiled once per installation,
  counted.
- **T-CORE-11. Operation library.** Every operation passes its vectors in
  both builds. Insert both signs of zero and repeated NaNs into a Map
  and a Set. Verify lookup, iteration order, the retained key and the
  last value. Repeat the comparison on nested keys in the interpreters.
  A plan that uses an operation or a property escape the
  library does not implement is rejected.
- **T-CORE-12. Bytes at the boundary.** Strings that begin with a byte-order
  mark, hold an unpaired surrogate, or hold a character outside the basic
  plane return from the core with every code unit intact, in the server host
  and in the browser host. The byte order of index keys equals the
  comparison's order on generated pairs of strings, including pairs of a
  character outside the basic plane with one from U+E000 to U+FFFF.
- **T-CORE-13. Discarded effects.** A handler that creates a row, appends to
  a collection, enqueues an outbox entry, and then faults leaves no row, no
  order key, no identifier ordinal, and no outbox entry, and the next event
  mints what it would have minted had the faulted one never run.
- **T-CORE-14. Compiled functions.** Where a compiled function exists, it
  passes T-CORE-4, and turning it off changes no observation.
- **T-CORE-15. Time.** Two events submitted a minute apart read times a
  minute apart. No code in the core reads a clock.
- **T-CORE-17. One item of a list.** A list holds a public item and an item
  whose existence and fields are confidential. A handler that sets a box on
  the public item, given the row's reference, given the reference and the list
  to find it in, and written as one verb for the list, in each case writes a
  public value, has one row in its read set and its write set, and does not
  conflict with a concurrent write to the other item. Two worlds that differ
  only in the confidential item give the same outcome, label, and fuel. The
  same handler written with a lookup by a title field carries the labels of
  the titles of the rows considered.
- **T-CORE-16. Size.** Two builds of the WebAssembly build from one commit
  are equal byte for byte, and each change reports the build's size. From
  the client milestone on, the shipped build is within its ceiling and
  equals the pinned one.

- **T-CORE-18. A lookup in a handler.** A handler's lookup by a field in
  a collection of 1,000,000 rows reads one key range, loads no relation,
  and is charged the same as in a collection of 1,000 rows. Its result
  carries the join of the labels of every row's existence and compared
  field, in a collection whose rows are of three classes, and equals the
  label the recomputing evaluator gives. In two worlds that differ in a
  row of a class the caller may not read, a lookup that does not return
  that row gives results with the same label.

- **T-CORE-20. Later Unicode data.** A space holds rows, a text index, and a
  plan that changes the case of a string. A core whose tables give one letter
  a new uppercase form opens it. The plan's hash is unchanged and no event is
  admitted. Stored rows are unchanged, a new event uses the new form, and the
  text index equals a rebuild from the rows with the new tables (CORE-113).
- **T-CORE-19. An event pays for what it carries.** A handler that stores
  each record of its argument runs to completion at an argument of 1 KiB
  and at one of the largest event's size, and the fuel it uses beyond the
  base is at most CORE-111's amount for the argument's bytes. A handler
  that loops without reading its argument faults at the base at both
  sizes. A string of the value size limit is sent as an argument, stored,
  read back in a frame, and equal at each step, and a string one unit
  longer is refused with the bound `value-bytes`.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) defines the bytes that the
  verifier checks and the function representation that the reference
  interpreter and the executor run. The verifier needs every control-flow
  merge to state the types of the values that enter it (CORE-30).
- [Data model](05-data-model.md) defines identity. The core mints
  identifiers, and CORE-39 keeps a function from making one.
- [Store and commit](06-store-and-commit.md) supplies the snapshot a run
  reads and takes the effects a run staged.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines each
  operator, which the reference interpreter evaluates row by row and the
  executor in batches.
- [Labels and policy](08-labels-and-policy.md) defines the kernel, which
  this module's label rules call, and decides what a caller receives from a
  record of observations.
- [Client and rendering](09-client-and-rendering.md) and
  [Server host](11-server-host.md) call the entry points.
- [Lifecycle and migration](13-lifecycle-and-migration.md) says what happens
  to a space when the execution profile changes.
- [Verification](14-verification.md) owns the harnesses of the four tests.

## Rulings needed

This module states no rule about what CFC decides. Two of its mechanisms
depend on rows of
[Rulings needed](08-labels-and-policy.md#rulings-needed) in Labels and
policy: the plan verifier as the trusted component for flow precision
(CORE-47), and writes through a reference (CORE-42). The owner has ruled
on both, so a function's labels may be derived statically where the
verifier admits the derivation.

## Open questions

- **Strings by code point.** CORE-79 to CORE-81 are a proposed answer. It
  keeps today's order, needs no second encoding for index keys, and lets
  SQLite's binary collation serve every string index. Its cost is that `<`
  on two strings differs from a JavaScript engine's for a character outside
  the basic plane against one from U+E000 to U+FFFF, so the vectors
  compare strings with a supplied comparator, and the generated functions
  leave such comparisons out.
- **Approximated mathematical functions.** Under CORE-84 the engine's result
  can differ from a JavaScript engine's in the last place. Such a function
  may decide membership and order in a view: the one pinned implementation
  gives the same bits in both builds, which is what a view needs. The
  operation library's vectors compare such results with a stated tolerance.
- **The limits.** The fuel limit, the memory limit of a run, the size limit
  of a value, the call depth limit, and the verifier's size limits are set
  from measurement in the first milestone that has an executor. Proposed
  starting points are a run of at most one millisecond on the reference
  hardware, 16 MiB per run, and 4 MiB per value. The large-store
  targets need one value of at least 1 MiB and one event of at least
  8 MiB, so the memory limit of a run is at least the largest event plus
  the base, and CORE-111's amount per byte is set with it.
- **SQLite in the browser build.** CORE-16 includes the SQLite binding in
  the browser build for the client's replica. What it adds to the build's
  size, and what follows if the build exceeds its ceiling, is an open
  question of [Client replica](30-client-replica.md#open-questions).
- **Containment on the server.** CORE-76 relies on catching a panic. A stack
  overflow or an abort inside SQLite ends the process. Whether spaces are
  spread over more than one process for that reason is a question for
  [Server host](11-server-host.md).
