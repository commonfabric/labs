# A performance-first runtime, designed from the goals

Status: Proposal. Nothing here is built.
[Phase 0](#phase-0-the-oracle-experiment) is a bounded experiment against
current `main` that decides whether any later phase starts, and every number in
"What the design is expected to change" is a target that Phase 0 either confirms
or refutes.

This document starts from the goals of the runtime, which are Contextual Flow
Control (CFC), multiplayer, and secondarily a verifiable append-only log with
attested execution, and asks what the system would look like if performance were
the first criterion for every structural choice. It was written from `main`
alone, without reading any other redesign proposal, so where it agrees with work
in progress the agreement is independent evidence and where it differs the
difference is a question to settle.

It proposes five changes that depend on each other:

1. **A pattern compiles to a static plan.** The author still writes TypeScript
   and JSX. The compiler evaluates the pattern body once and emits a
   content-addressed _pattern plan_: typed relations, dataflow operators, pure
   functions and handlers in a small intermediate representation (IR), view
   templates, and a label derivation for every output. No pattern JavaScript
   runs to build a graph, to find a dependency, or to render.
2. **State is rows in typed relations, and relations across owners are
   statements.** A fact about something a pattern does not own is a row the
   pattern does own. Backlinks, membership, reactions, and annotations are
   queries over statements, with no write to the thing they are about.
3. **The log holds inputs and nothing derivable.** One sequencer per space
   orders events, effect responses, and policy records, and runs each handler
   once against authoritative state. Derived values are caches that the runtime
   keeps or drops by a stated rule.
4. **Derived values are maintained incrementally and only where demanded.** A
   change costs work proportional to the rows it changed and to the consumers
   that are being watched. Autonomous work is a declared rule whose trigger is a
   predicate over written rows.
5. **The view is a template with holes.** The client fills holes from row
   deltas. A sensitive action carries a reference to what was rendered, and the
   server recomputes the disclosed values itself from the template and the state
   at that version.

The CFC specification stays the authority on what is allowed. This design
changes where label work happens and how much of it there is, and
"[CFC specification correspondence](#cfc-specification-correspondence)" lists
every place where it needs a ruling before code.

## What the measurements say

This section draws on two sources. The first is a run of the repository's
in-process benchmarks made for this document on 2026-12-08, at commit
`06aae87ec3`, on an 18-core Apple M5 Max, recorded in
[the baseline record](../history/development/performance/2026-12-08-in-process-benchmark-baseline.md).
The second is the dated investigation records under
`docs/history/development/performance/`. Those records were mostly taken on
loaded machines, so their counts are reliable and their wall-clock figures are
not exact, and each describes the code of its date.

### The store and the pattern's own code are not where the time goes

| Operation, measured for this document | Result |
| --- | --- |
| The storage engine reads 256 documents | 1.3 ms |
| 100 raw transaction writes and one commit | 10.5 ms |
| 100 transactions that each set one cell | 114 ms |
| 100 value changes delivered to one cell subscription | 159 ms |
| Preparing one commit's CFC labels, at 8 written paths and at 200 | 1.1 to 3.5 ms, and 16 to 23 ms |
| One note created and removed, in a home that lists 0, 32, and 128 notes | 14, 28, and 67 ms |
| A handler that walks a collection of 74, 296, and 1,184 rows | 15, 41, and 111 ms |
| Compiling and evaluating one pattern's modules | 118 ms |
| Bringing up a new person's Home with compile caches warm | 5.7 s |
| Creating a chat room | 4.3 s |
| Reopening a Home that holds one room | 2.1 s |
| A burst of 100 votes from ten clients | 11.6 s, with 1,608 commits rejected and 2,958 writes rolled back |

The three Home and room rows ran with server execution on, which is the local
default, and with the serving loop in the benchmark's own process. With server
execution off the same three steps took 2.3 s, 1.7 s, and 1.5 s. The vote burst
ran with it off, so each client derived its own view; with it on, the benchmark
failed before measuring, as the baseline record describes.

The engine reads a document in about 5 µs. The records attribute 0.1% of a Topic
create's time, 2.8% of a chat room load's, and 0.07% of a serving process's to
pattern code itself
([Topic create](../history/development/performance/2026-08-topics-create-off-screen.md),
[serving benchmarks](../history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md)).
Nearly all the time is spent in the runtime between the two, on work that exists
because the runtime learns what a pattern is while running it.

What that adds up to for a person, from the records:

- A chat room with 30 messages took 24 s to load cold, and one with 120 messages
  did not display within five minutes
  ([cold load phases](../history/development/performance/2026-10-16-fabrichat-room-cold-load-phases.md),
  [room load](../history/development/performance/2026-10-11-fabrichat-room-load-local.md)).
- A lunch poll's first render took 3.2 s at 74 votes, 9.0 s at 296, and 45 to 57
  s at 1,184
  ([render attribution](../history/development/performance/2026-09-11-lunch-poll-render-attribution.md)).
- A new viewer of a Topics board waited 11.6 s at 50 topics and 70.4 s at 200
  before the stored-output index, and 0.8 s and 1.9 s with it
  ([currency index](../history/development/performance/2026-11-19-currency-index-topics-board.md)).
- Creating a topic took 284 ms on an empty board and 891 ms on the fiftieth.

### The structural causes

| Cost | Evidence | Cause in the architecture | What removes it here |
| --- | --- | --- | --- |
| Schema traversal on read | One traversal visited 83,133 nodes. 73% of visits repeat work under unions ([traversal redundancy](../history/development/performance/2026-08-schema-traversal-redundancy.md)). | Data is JSON documents, and a schema is applied by walking them at each read | Rows are typed when written |
| Interning and hashing schemas | 1,253,168 interning calls on one room reload ([schema interning](../history/development/performance/2026-10-13-schema-interning-on-reload.md)) | Schemas and node descriptions are objects rebuilt at every instantiation | A plan is built once and addressed by hash |
| Link resolution and read journaling | About 1,750 resolutions and 2,060 recorded reads per computation commit ([link probe memo](../history/development/performance/2026-09-13-link-probe-memo.md)) | A dependency is whatever a run was logged reading | Dependencies are edges of the plan |
| Label preparation at commit | A 150-row render took 10 s with CFC on and 1 s with it off ([CFC posture](../history/development/performance/2026-09-15-cfc-pattern-test-posture.md)) | Labels are derived per commit from the journal of reads | Label derivations are in the plan, over interned ids |
| Derived values stored as documents | 6,579 commits for one first render. 190 commits for a 30-message cold load, 167 of them session-scoped derivations ([row instances](../history/development/performance/2026-10-16-fabrichat-row-instances.md)). | A computation's result is a document with a commit, a label, and history | Derived values are not stored |
| Derivations contending | 1,608 rejected commits and 2,958 rolled-back writes for 100 votes with server execution off, measured for this document | Each client commits what it derives, and the commits race | Only events are ordered. Nothing derived is committed. |
| Subscriptions per view element | 5,504 for 30 messages ([sink census](../history/development/performance/2026-10-17-fabrichat-render-sink-census.md)) | The view is a tree of cells | A template with holes |
| Delivery by document | 24.7 MB and 20,039 documents delivered to print 60 KB ([board cost](../history/development/performance/2026-09-cf-cli-topics-board-cost.md)) | Sync sends every document a schema reaches, whole | Subscriptions deliver changed columns of visible rows |
| Per-session walks on the server | 725 root evaluations and 34 serving runs per vote ([work census](../history/development/performance/2026-10-21-served-vote-work-census.md)) | Demand is recomputed from each session's watch set | One subscription per query, shared by an audience class |
| Compiling and evaluating per load | 2.3 s to evaluate one closure in a cold worker | The pattern body is a script | Instantiation is a row |
| Memory that only grows | About 2.1 MB of serving heap per started topic. Replicas, watch sets, and identity caches do not shrink ([unbounded caches](../history/development/performance/2026-07-unbounded-runtime-caches.md)). | A graph of objects per instance | Operators per plan, state per row |

The records also show what the fixes have been. Most replace a quadratic scan
with an index or add a cache keyed on object identity, and several note that
such a cache cannot hit because each execution builds its objects fresh. What
remains after them is the constant cost of doing this work at all: 3 to 7 µs per
traversal visit or link resolution, and 0.3 to 0.4 ms per cell the renderer
reads. That constant, multiplied by reads, schema branches, written paths, and
connected sessions, is the performance of the system, and no further cache
removes it.

One conclusion follows for the language question. Restricting what patterns may
express cannot make the system faster by making pattern code faster, because
pattern code is already a negligible share of the time. The gain a restriction
can produce is in what the runtime then knows about a pattern without running
it.

## What the design is expected to change

These are targets. None has been measured. Phase 0 measures the first four.

|  | Today | Target | What it rests on |
| --- | --- | --- | --- |
| Server time for an event that changes a bounded number of rows | Grows with the collection: 14 to 67 ms from 0 to 128 notes | Under 1 ms, and flat to 10,000 rows | Static edges and incremental operators |
| What one event writes | About 12 documents and N+12 computation runs for a topic create | The handler's own rows and one log record | Derived values are not stored |
| Commits refused under concurrent writes | 1,608 for 100 votes when clients derive | None | Ordering replaces validation |
| Label work per commit | 1 to 23 ms | A few table lookups per written row | Static derivations and interned labels |
| Label storage | About 1.1 KB per entity | At most 32 bytes per row | Label ids |
| Instantiating a pattern | Compiling or loading, then evaluating its body | One row insert | The plan |
| First screen, cold | Seconds to tens of seconds | One round trip that reads stored rows, or at once from the client's replica | Templates and first-screen materialization |
| Subscriptions for a view | About three per element | One per visible query | Templates |
| Cost of state nobody is looking at | Nodes registered, outputs tracked for staleness | None per write | Demand states |
| Heap for an instance with no consumer | About 2.1 MB per started piece | None | Operators belong to plans |

## Design principles

These follow from holding three requirements at once: CFC, in which policy is
attached to data and checked at boundaries; composition without prior
coordination, in which two patterns written by authors who never spoke can be
combined by a third party; and performance.

1. **Authority comes from references and policy comes from data.** A pattern
   holds no authority of its own. It can name only what was bound to its inputs
   or what it created, and a value it reads brings its own policy.
2. **Patterns combine through the shape of data.** One pattern can use another's
   output when the output has the fields and verbs the first one declared it
   uses. There is no registry both authors needed to know about and no shared
   code.
3. **Across an ownership boundary, add a row instead of changing someone
   else's.** A pattern relates to a thing it does not own by writing a statement
   about it into its own storage. Combining statements with the thing happens at
   read time, under the reader's clearance.
4. **Whatever can be decided before run time is decided before run time.**
   Dependencies, read and write surfaces, label derivations, and the structure
   of a view are properties of the plan. Run time evaluates only what depends on
   data.
5. **The log holds inputs, state is a function of the log, and views are
   functions of state.** Nothing derivable is authoritative, so nothing
   derivable needs conflict handling, history, or replication.
6. **An effect leaves only from committed state, through an enumerated sink,
   once.** Demand, speculation, a branch, an undo, and a rollback can neither
   cause an effect nor take one back.
7. **Policy state only moves forward.** Grants, revocations, consumed claims,
   egress records, and the declared label of a storage location form a _monotone
   plane_ that no rollback mechanism reverts. Ordinary data forms a _data plane_
   that is changed only by new writes.
8. **Pattern code observes converged values and nothing else.** It has no clock,
   sees no intermediate state, and cannot tell in which order or how fast its
   inputs were computed.
9. **A label is stored at the granularity of the data it covers and compared by
   identity.** A label is an interned integer on a row or a column. Label work
   at commit is proportional to the rows written.
10. **A refusal is a value that names the flow.** Whatever cannot be shown to
    satisfy policy is refused, at compile time where the plan decides it and at
    commit otherwise, and the author, who is an agent, receives the flow that
    failed.

### References are capabilities

A _reference_ names one entity or one collection in one space and carries
rights: read, write, append, or invoke, each optionally narrowed to named
columns or verbs. It exists in three forms. In the language it is an opaque
typed value. In storage it is a reference column. On the wire to a client it is
a handle that is valid only for the session it was sent to.

The rules:

- **A reference cannot be made from data.** The IR has no operation from a
  string, a number, or a hash to a reference. The plan verifier checks that
  every reference-typed value originates from a plan input, from a reference
  column of a row the plan read, from an entity the plan created, or from a
  directory lookup (below).
- **A space cannot be enumerated.** A plan scans only relations it owns and
  collections it holds a reference to. There is no operation that lists the
  entities of a space.
- **Rights only narrow.** A holder can derive a read-only or a column-limited
  reference from one it holds. No operation widens one.
- **A client can use only handles it was sent.** The server keeps, per session,
  the set of references it has delivered to that session. A reference argument
  in an event must be in that set or be created by the event. An identifier that
  was guessed or copied from another session is refused before a handler runs.
- **A reference into another space is backed by a grant.** A reference column
  whose target is in another space stores a grant identifier beside the target.
  The target space checks the grant at each dereference, so revoking is one edit
  to the grant and takes effect at the next read.
- **Entity identifiers are not guessable.** The server derives an identifier at
  commit as a keyed function of a per-space secret, the creating event's
  identifier, and a creation counter. That is deterministic for replay and
  cannot be computed or probed without the secret, which is what §17.1 of the
  CFC specification requires of causal identifiers.
- **Holding a reference is necessary and not sufficient.** A dereference still
  passes the label check. The reference decides whether code may name a thing.
  CFC decides whether the value may flow to where the code sends it.

Today an entity identifier is a hash of its parent and cause, a holder of READ
on a space can list every live identifier in it, and access is decided by the
space's ACL and by labels, not by possession
(`docs/specs/cell-reference-grammar.md`, and `entity-id.list` in
`docs/specs/memory-v2/04-protocol.md`). The ACL stays as it is, as the outer
boundary for principals. The rules above add the inner boundary for code.

### Where global and external identifiers enter

Some identifiers are meant to be known without being handed over: an email
address, a topic's number, a webhook URL. Each kind enters through one named
boundary, and none of them is a reference.

| Identifier | What it is in this design | How it becomes a reference |
| --- | --- | --- |
| A natural key: an email address, a slug, a topic number, a name | A plain value | Through a _directory_: a relation from key to reference that someone owns. A lookup needs a reference to the directory, and its result carries the directory's integrity and the join of the key's label and the directory row's label. |
| Discovery by tag, which `wish()` does today | A query on a directory that the user's home space owns | The shell binds a reference to that query as a plan input. Where a person chooses among results, the choice returns a reference with the integrity of a user's selection. |
| An identifier in an outside system: a mail message id, a URL, an issue number | An `ExternalRef` value naming the system and the key | It never does. A connector that holds the credential fetches through a sink, and the rows it writes carry provenance for the fetch. |
| A webhook or ingest channel address | A bearer secret held outside pattern-readable state | An ingress directory row maps the secret to an append-only stream with a fixed label and an integrity floor of "unverified external". |
| An address a person types into the shell or the CLI | A string presented by an authenticated principal | The host resolves it under that principal's ACL rights and gives the session a handle. This is the one place where the ACL acts as ambient authority, and the authority is a principal's, never a pattern's. |
| A content hash of a blob, a plan, a schema, or a policy | A name for immutable bytes | It never does. Fetching the bytes needs a reference that came from a labeled row (§17.4). |
| A principal | A public identifier used in labels and ACLs | It never does. A principal is not data storage. |

### Timing: what convergent reactivity closes, and what it bounds

`docs/specs/sandboxing/TIMING_SIDE_CHANNELS.md` closes fine clocks inside
pattern code by withholding them one at a time. This design makes the same
result a property of the execution model, and states what is left.

Definitions. A partition's _input log_ is a sequence of inputs: events, effect
responses, clock ticks, and policy records. Applying input _n_ to state _S(n-1)_
by running its handler gives _S(n)_. A derived node _v_ has the value _D(v,
S(n))_, where _D_ is a pure function. _Wave n_ is the processing of input _n_ up
to the point where every demanded node holds its value for _S(n)_. A _release_
is a value leaving the runtime for a viewer, a guest frame, or a sink.

The properties the runtime enforces:

- **Confluence.** The value any consumer observes for wave _n_ is _D(v, S(n))_.
  It does not depend on evaluation order, on which other nodes were demanded, on
  caching, or on how long evaluation took. The plan verifier establishes it: a
  pure function has no clock, entropy, or I/O operation and no state outside its
  arguments. The executor releases a wave's outputs only when the wave is
  complete, which turns assumption 6 of §9.4 of the CFC specification, that
  transient intermediate states are not observable, from an assumption into an
  enforced property.
- **No clock in pattern code.** Two IR operations depend on real time. A handler
  reads the time of the event that caused it, coarsened to one second and
  identical along a causal chain. A plan reads a `now` input on a grid of one
  second or coarser, and each tick it consumes is a logged input. Neither
  advances while pattern code runs.
- **Effects are nodes.** A request to a sink is a row, and its response is a
  later input. No pattern code runs across the request, so nothing can time it.
  The interval between a request and its response is observable only as the
  difference of two coarse event times.
- **Bounded external inputs.** Events from a person or a guest frame carry no
  clock field and are admitted per pattern instance through a token bucket, with
  the parameters the timing document uses today. An event is unpredictable to
  pattern code, which is acceptable because its sustained rate is bounded.
- **Deterministic cost.** Every IR operation charges a fixed amount of _fuel_, a
  wave has a fuel budget, and exceeding it is a deterministic error value. Run
  time as pattern code could ever observe it is fuel, and fuel is a function of
  the inputs.

What follows:

1. **Pattern code cannot turn execution time into data.** Every value pattern
   code computes is a function of logged inputs, and no logged input encodes how
   long a computation took. This closes the channel in which code measures its
   own secret-dependent work, whatever the hardware does.
2. **Release timing is bounded, and can be closed per sink.** What still depends
   on real time is the moment of a release. Releases happen on a tick of period
   _t_. A release that is sent at the first tick after its wave completes
   reveals at most log2(1 + _W_/_t_) bits, where _W_ is the wave's budget in
   real time. A sink can instead be given a fixed delay: its requests leave at
   the first tick at or after the wave's start plus _W_. Whether a sink gets the
   fixed delay is decided from the plan alone, so the decision itself reveals
   nothing: the compiler marks a sink for it when the plan can process, in the
   same wave, data whose label does not flow to that sink. A plan that mixes
   nothing pays no delay.
3. **Scheduling does not depend on labels.** The executor orders work by plan
   position and input order. A wave's fuel budget is fixed by the plan. Work for
   one label cannot be delayed by a decision that depends on another label's
   data, only by the fixed total.
4. **Counters do not reveal private activity.** Each scope partition has its own
   sequence numbers, so a write to one user's partition does not advance a
   number another member can read.

A guest frame in a `cf-iframe` has the browser's clock and is outside these
properties, so it is modeled as a release target and as an input source of
unknown behavior. Deliveries to a guest are releases and follow item 2. An event
from a guest carries the join of the labels of everything delivered to that
guest so far, since its output can depend on any of it. The same rule covers a
legacy compartment node (under "The exits from the language").

Out of scope, as in §9.3.2 of the specification: hardware channels that need no
cooperation from pattern code, and resource exhaustion, which fuel bounds but
does not hide.

## Authoring language and execution boundary

### The choice

Agents write every pattern, and what agents write most reliably is TypeScript
with JSX. The surface language therefore stays. What changes is what the source
means: it is a description of a dataflow program that a compiler turns into a
plan, and no longer a script the runtime executes to find out what the program
is.

A pattern contains four kinds of code, and each gets a different treatment.

| Kind of code | Today | Proposed |
| --- | --- | --- |
| The pattern body, which connects cells, computations, and sub-patterns | JavaScript, evaluated in a Secure ECMAScript (SES) compartment at every instantiation | Evaluated once, by the compiler. The result is the plan's graph. Instantiating a pattern writes one row. |
| A reactive computation (`computed`, `lift`) | A JavaScript closure. Its dependencies are whatever its last run was logged reading. | A pure function in the IR. Its inputs are edges of the plan. |
| A handler or action | A JavaScript closure run in a transaction, committed after read-set validation | A deterministic transaction in the IR, run by the space's sequencer |
| JSX | Calls that build view-node objects, stored as cells | A view template with holes, stored once per plan |

The pattern survey behind this document read 221 pattern-side files under
`patterns/system`, `patterns/product`, `patterns/apps`, and `patterns/showcase`.
It found 1,310 reactive callbacks and 697 handlers and actions. Of the reactive
callbacks, 97% contain no loop, no reassignment, no `try`, and no write, and 66%
are three lines or shorter. No pattern-side file uses a class, `async`, a
promise, a timer, or an import other than `commonfabric`. So the language the
platform's patterns are written in is already close to a pure expression
language with transactions. The JavaScript engine's generality is paid for at
run time and used almost nowhere.

### What a plan contains

A plan is one content-addressed artifact per pattern:

- **Relations**: the record types and collections the pattern owns, each with a
  schema, a scope (`space`, `user`, or `session`), declared labels, keys, and
  uniqueness constraints.
- **Inputs**: typed parameters. A parameter is a value or a reference with
  stated rights.
- **Operators**: scan, lookup by reference, map by a pure function, filter,
  join, group and aggregate, sort and window, union, and per-row application of
  a sub-plan.
- **Functions**: the bodies of pure functions and handlers, in a typed register
  IR with fuel accounting.
- **Handlers and verbs**: named transactions with input and result schemas.
- **Rules**: a trigger query and the handler it fires (under "Autonomous work").
- **Effect nodes**: a sink name, a request expression, and a response schema.
- **View templates**: static element trees with holes, keyed lists, and event
  bindings.
- **Label derivations**: for each operator output, each handler write, and each
  sink request, an expression over the labels of its inputs, with the checks
  that could not be decided statically left as instructions.
- **Interface**: the shapes of the outputs and verbs it exports.

A single `computed` value is a relation with one row, so scalars and collections
go through the same operators.

A set-oriented plan is the main structural difference from today. A `.map()`
over a collection with a sub-pattern creates, today, one sub-pattern instance
per element, each with its own cells and scheduler nodes. In a plan it is one
operator applied to all rows. The number of operators in a running pattern
depends on its source text and not on its data.

### What pure functions and handlers can do

A pure function, which is what a `computed` body compiles to, may use:

- numbers, strings, booleans, `null` and `undefined`, arrays, tuples, plain
  records, references as opaque values, and timestamps as data;
- `const` and `let`, `if` and `switch`, `for...of`, counted `for`, `while`,
  early return, and `try` around operations that fail on bad data, such as
  parsing JSON;
- local mutation: a function may build and change arrays, records, `Map`, and
  `Set` values that it created and that have not yet escaped. The compiler
  treats such a function as pure because no caller can observe the mutation;
- helper functions, closures, which the existing transformer already lowers to
  explicit parameters, and recursion;
- a pinned library of deterministic operations: the array, string, and math
  methods; JSON; regular expressions on a linear-time engine, including an
  expression built from data; and formatting of dates and numbers with an
  explicit locale and time zone from a pinned table;
- reads of fields, and, in a function that follows references, reads of the rows
  it reaches. Such a function's dependencies are recorded when it runs. That is
  the dynamic tracking every computation uses today, and here only the functions
  that follow references incur its cost.

A pure function may not write a row, create an entity, send an event, issue a
request, read the clock or a random source, or keep state at module scope. Loops
and recursion are bounded by fuel, so termination is enforced by accounting and
needs no proof.

A handler may do everything a pure function may, and also: read through its
references, insert, update, and delete rows, create entities, instantiate a
pattern, send an event to a verb, enqueue an effect request, read the coarse
time of its event, draw random numbers from a generator seeded by its event's
identifier, refuse by throwing, which leaves nothing written and returns the
reason to the sender, and return a result. It may not wait for anything.

Excluded everywhere: `async` and promises, generators, classes with inheritance
and prototype manipulation, accessors, `Proxy` and reflection, `eval` and
`Function`, dynamic `import`, and casts that defeat the type checker, which the
transformer already refuses.

An illustration, in the pattern language as an author would write it. The
compiler reads the same source for a different purpose, so nothing in it is new
syntax:

```text
// A donut shop's order board. Types elided for brevity.
export default pattern<Input, Output>(({ orders, glazes }) => {
  const open = computed(() => orders.filter((o) => !o.pickedUp));
  const byGlaze = computed(() => open.groupBy((o) => o.glaze));

  const pickUp = handler<{ order: Ref<Order> }>(({ order }) => {
    if (order.get().pickedUp) throw new Refusal("already picked up");
    order.update({ pickedUp: true, pickedUpAt: event.time });
  });

  return {
    [UI]: (
      <cf-vstack>
        {glazes.map((g) => (
          <GlazeRow glaze={g} count={byGlaze.count(g)} />
        ))}
        {open.map((o) => (
          <cf-button onClick={pickUp({ order: o })}>{o.label}</cf-button>
        ))}
      </cf-vstack>
    ),
    open,
    pickUp,
  };
});
```

The plan the compiler emits for it, in outline:

```text
plan sha256:…
  inputs    orders: Collection<Order> (read, write pickedUp, pickedUpAt)
            glazes: Collection<Glaze> (read)
  operators n1 = filter(orders, f1)            f1 reads Order.pickedUp
            n2 = group(n1, key Order.glaze)    maintains a count per key
  handlers  h1 pickUp(order: Ref<Order>)       reads Order.pickedUp
                                               writes Order.pickedUp, .pickedUpAt
  view      t1 <cf-vstack>
                 list L1 over glazes, key row → t2(glaze, hole: n2.count)
                 list L2 over n1, key row → <cf-button on:click=h1(order: row)>
                                               hole: Order.label
  labels    n1.row = Order.row ⊔ label(Order.pickedUp)      existence of a row in n1
            n2.count = ⊔ over contributing rows             aggregate rule, §8.17
            h1 write fits Order.pickedUp declared label     decided statically
  exports   open: Collection<Order>, pickUp: verb({ order: Ref<Order> })
```

Marking one order picked up changes one row of `orders`, removes one row from
`n1`, decrements one count in `n2`, and sends the client two list operations.
None of that depends on how many orders exist.

### The plan verifier and the execution substrate

The compiler is not trusted, as today, where the runner re-derives the
transformer's classification from the emitted bytes
(`runtime/runner/test/esm-verifier-adversarial.test.ts`). A separately written
_plan verifier_ checks every plan before it is installed: the IR is well typed,
every reference has a permitted origin, pure functions contain no excluded
operation, the declared read and write sets of each handler cover its body, and
each label derivation is at least as restrictive as the conservative join of
what its function reads. Verifying a plan is a pass over a small typed format,
which is a much smaller problem than classifying arbitrary JavaScript.

§8.9.1 of the CFC specification calls any label narrower than the conservative
join a flow-precision claim and requires the component that makes it to be
trusted. The plan verifier is that component, and its input is the normalized
authored graph that §14.1.3.5 names as an open frontier. Here the graph is the
compiler's output format, so nothing has to extract it from builder artifacts.

The IR has one specified meaning, given by a small reference interpreter that is
the oracle for everything else. Two back ends execute it:

- **In a JavaScript engine**, for browsers and for the server while it runs on
  Deno: each function becomes a plain JavaScript function over immutable values,
  taking its operations as parameters. Because the verifier has shown the
  function closed, it needs no compartment and no membrane around each call, and
  the engine's optimizing compiler applies.
- **In the reference interpreter**, for replay by a verifier and for
  differential testing of the first back end.

A native core, with relations stored in column layouts and the executor and
label tables implemented outside the garbage-collected heap, is a later decision
that Phase 0 informs. The storage engine today reads 256 documents in 1.3 ms, so
the store is not where time goes now. Once the layers above it are gone it may
be.

### The exits from the language

Three exits keep everything expressible that the language excludes. Each is a
boundary the runtime already has, and each is treated as untrusted and opaque.

- **A guest frame.** A `cf-iframe` guest stays unrestricted browser code with
  its own libraries. The survey counted 8.3K lines of guest code, with almost
  all of the logic of the iframe patterns in it. The bridge contract stays:
  named resources, each a readable or writable cell, a stream, a database, or
  presence. To the runtime a guest is a release target and an event source,
  labeled as "Timing" describes.
- **A legacy compartment node.** A `lift` or handler body that the compiler
  cannot lower becomes a node that runs the original JavaScript in an SES
  compartment, as today. It declares its read and write schemas. Its output
  label is the join of all its inputs, it is recomputed whole, and it cannot be
  a release target for anything finer. Every existing pattern therefore runs on
  the new engine from its first release, and a pattern gets faster as its nodes
  leave this form.
- **A connector or a server-side tool.** Code that must hold a credential, wait
  on a network, or run a sandbox (`runtime/cf-harness`) stays outside patterns
  and is reached through a sink.

### Checked against real patterns

| What real patterns do | Where | In this design |
| --- | --- | --- |
| Compose fixed children in the body | `patterns/system/home/home.tsx`, `patterns/system/default-app/default-app.tsx` | Sub-plans referenced by hash and connected at compile time |
| Create an instance per element of a list | FabriChat message rows and thread composers in `patterns/system/fabrichat/room.tsx` | Per-row application of a sub-plan. A child's state row does not exist until one of its handlers first writes it, and reads as its declared defaults before then. |
| Render a piece of unknown type with `cf-render` | `patterns/system/piece-grid/` | A hole bound to "the view of this instance". The template comes from the instance's own plan. |
| Create a piece or a space in a handler | `navigateTo(Note(...))`, `FabriChatRoom.inSpace(...)` in `patterns/system/fabrichat/manager.tsx` | A handler operation that inserts an instance row, in this space or as an event to a new one |
| Compile source that a model chose, at run time | `fetchProgram` and `compileAndRun` in `patterns/system/common-fabric/` | Compilation is a sink: source goes in and a verified plan hash comes back as a response. Instantiating by hash is an ordinary handler operation. No code is evaluated in place. |
| Discover by tag | 98 `wish()` calls in 51 files | A directory query bound as an input (under "Where global and external identifiers enter") |
| Keep state per space, per user, per session | 151 `Writable.perUser`, `perSpace`, and `perSession` uses | The scope of a relation. The compiler splits a plan into a stage over space-scoped data that is computed once, a stage per user, and a stage per session that runs on the client. |
| Let anyone append to a shared list, with write policies naming a handler | Messages and reactions in `patterns/system/fabrichat/room-records.tsx` | Statement relations. Write authority is the handler's identity in the plan, as §8.15 defines it. |
| Split one action into several transactions to keep labels apart | `createRoom` in `patterns/system/fabrichat/manager.tsx` | Unchanged in meaning: a handler sends events to its own verbs. With labels derived per written row and no longer per transaction, fewer splits are needed. |
| Run an LLM or agent loop | `generateObject` in 14 files, `llmDialog` in 8, `agent()` in 2 | Effect nodes. `llmDialog` and `agent()` are state machines the runtime runs, with tools given as verb references or sub-plans. |
| Start a request per list element | `patterns/apps/shopping-list/main.tsx` | An effect node applied per row. Whether a request is issued is governed by "Demand". |
| Write from a reactive computation | `patterns/system/backlinks-index/backlinks-index.tsx`, a migrating lift in `patterns/apps/topics/topic.tsx`, a lift that mints documents in `patterns/product/collection-naming/naming.ts` | Not expressible, and each has a direct replacement: an inverse-reference query, a migration function, a keyed derived relation, or a rule. |
| Apply an edit when an asynchronous lookup finishes | `patterns/system/notes/note.tsx` | A rule: when the lookup's response row is present, run the handler |
| Run imperative algorithms | 125 helpers with loops or mutable locals, a mutually recursive parser in `common-fabric.tsx`, a 133-line board scorer in `patterns/showcase/scrabble/main.tsx` | Expressible: local mutation and recursion under fuel |
| Use `Date.now()` and `Math.random()` in handlers | 54 and 12 uses | The event's coarse time, and a generator seeded from the event's identifier, which makes a shuffle replayable |
| Read a label as data | `principalOf(record, "authored-by")`, `spaceAccess()`, `currentPrincipal()` | A column a schema declares as backed by an integrity atom; a read of the ACL relation; an input of the event or of the per-user stage. Introspection stays first-layer only (invariant 12). |
| Turn an entity identifier into a string for a key | Vote keys in `patterns/apps/lunch-poll/main.tsx` | `keyOf(reference)`: a stable token keyed to the space that cannot be turned back into a reference |
| Query with SQL text | `patterns/apps/topics/main.tsx`, the ledger primitives | A literal query is compiled to plan operators. A database handed to a guest frame stays an opaque resource. |
| Build a regular expression from data or model output | `patterns/apps/self-improving-classifier/`, `patterns/apps/redactor/` | Allowed on the linear-time engine. Backreferences and lookbehind are not available, and the census in Phase 0 counts who needs them. |

Roughly four fifths of pattern logic by line count is declarative dataflow or a
short handler, another tenth to a sixth is local-mutation code the language
keeps, and three to five percent has to be rewritten into one of the
replacements above. That last part sits in important system patterns: FabriChat,
Home, the backlinks index, Topics, and the suggestion tools.

## Data model

### Entities, records, and statements

An _entity_ is an identity with no content of its own. All content is rows, of
two kinds.

- A **record** is the set of fields an owner keeps about an entity: at most one
  row per entity in a relation, written under the owner's write authority. This
  is what a document is today.
- A **statement** is a row that an issuer writes about one or more entities it
  may not own: `Mentions(source, target)`, `Member(room, profile)`,
  `Reaction(message, emoji)`, `Rating(recipe, stars)`. The statement belongs to
  its issuer. It is stored in the issuer's space or scope partition, labeled by
  the issuer's policy, and carries the issuer as integrity. Writing it needs a
  reference to each entity it names and write authority over nothing but the
  statement itself.

A **collection** is a relation with a parent reference and an order key.
Appending is inserting a row. Because one sequencer orders all writes to a
space, the order key is a position the sequencer assigns, with fractional keys
for an insert between two rows. No row is rewritten when another is added.

A set or a relation between things is then never a stored array. It is a query:
the statements of one relation about one subject that the reader accepts. A
reader says which statements it accepts by issuer integrity, for instance
"issued by a member of this room" or "endorsed by the space's owner". That is
the only coordination two patterns need: the reader names a statement shape and
an acceptance rule, and any pattern that writes that shape participates.

This replaces the most common awkward construction in today's patterns, in which
registering a membership, a reaction, or an offer means writing into an array on
someone else's record through a stream and a write policy. The survey found that
most of the 3.1K lines of `patterns/system/fabrichat/manager.tsx` are that
coordination.

### Validation: backlinks and membership sets

Today `patterns/system/backlinks-index/backlinks-index.tsx` computes backlinks
in a lift that, for every piece in a registry, clears the piece's `backlinks`
field and then pushes into the `backlinks` field of each piece it mentions. It
needs write authority on every target, it scans the whole registry on any
change, and a piece outside the registry has no backlinks. Topics works around
this with mirrored relation tables and SQL (`MENTIONED_BY_SQL` in
`patterns/apps/topics/topic.tsx`).

In this model a mention is a statement `Mentions(source, target)` that the
mentioning pattern writes when its text changes. Backlinks are the inverse
query:

```text
backlinks(note) = Mentions.where(target == note).accepted(by: anyMemberOf(space))
```

The cases, one at a time:

- **No write to the target.** The store maintains an inverse-reference index
  over every reference column (under "Indexes"). The query is a range scan of
  that index.
- **Several independent issuers.** Each statement row carries its issuer's
  integrity. The acceptance rule selects among them, and two readers may accept
  different issuers over the same statements.
- **Statements in another space.** A statement stored in space A about an entity
  in space B is not visible to B's index. If the relation is declared
  `announced` and the statement's existence label permits disclosure to B's
  readers, A sends B a _notice_: the target, the statement's shape hash, and a
  grant-backed reference to the statement. B admits notices under a policy its
  owner sets, for instance "from members" or "from anyone who already holds a
  reference to the target", and under a rate bound. B's index then holds the
  reference, and a reader in B dereferences it under A's label.
- **A private or existence-confidential link.** The issuer does not announce it.
  It exists only in the issuer's own partition. The issuer's view of
  `backlinks(note)` is the union of B's index and the issuer's own statements,
  so the issuer sees the private link beside the entity and nobody else can
  learn that it exists.
- **A reader who cannot see some statements.** Each index entry has the
  existence label of its statement. A reader's result contains the entries the
  reader's clearance satisfies. The count, order, and presence of the result
  carry the join of every contributing entry, including the withheld ones, which
  is invariant 14. A query that drops withheld entries without failing uses
  `skip`, which §8.17 requires to be declared, permitted by policy, and audited.
  The default is `fail`.
- **Revocation.** The issuer deletes its statement, or the grant behind a notice
  is revoked. Either one removes the entry at the next read.

Membership works the same way and resolves a recorded stopgap. A roster today is
a list one handler may write, and a guest is added by a manager acting for it
(`docs/plans/social-space-join-as-viewer.md`). Here a member's own statement
`Member(room, me)`, accepted when the room's owner has issued a matching
`Invited(room, profile)` or the ACL lists the principal, is the membership. Each
party writes only its own row.

### Validation: annotations

Today an annotation is a separate piece that points at its target and relies on
the backlinks lift to make the target aware of it
(`patterns/apps/annotation/annotation.tsx`).

Here an _aspect_ is a statement relation keyed by subject, with a declared
cardinality: one per issuer, one in total with a stated rule for which issuer
wins, or many. An annotator writes `Rating(recipe, stars)` or
`Todo(target, text, status)` into its own partition. It needs no write authority
on the subject and does not touch the subject's rows.

Reading the subject with its aspects is a left join the language gives a short
form:

```text
const recipe = recipes.with(Rating, { accept: mine })   // recipe.rating?.stars
const shown  = recipes.with(Todo, { accept: anyMemberOf(space), many: true })
```

The combined value is a record whose fields keep their own labels. The subject's
fields carry the subject's confidentiality and integrity, unchanged. The
aspect's fields carry the annotator's. A consumer that reads only `recipe.title`
is not tainted by any annotation, and one that reads `recipe.rating.stars` takes
the join for that field. So an annotation neither raises the label of the
original nor borrows its integrity. An aspect in another space reaches the
subject's space through a notice, as a backlink does, and a private annotation
stays in its author's partition and is visible in the author's own joined view.

### Scopes

A relation is declared with one scope, as a cell is today with `PerSpace`,
`PerUser`, and `PerSession`:

- `space`: one set of rows per space.
- `user`: one set per principal, stored in that principal's partition of the
  space, with a `User(principal)` clause the storage layer adds and patterns
  cannot remove.
- `session`: one set per session, held by the client and never written to the
  server's durable store. A handler that reads session rows receives the values
  in its event, since the set of session columns a handler reads is known from
  the plan.

A derived value's scope is the narrowest scope among its inputs, as
`docs/specs/scoped-cell-instances.md` specifies now. Because scopes are static
in a plan, the compiler uses them to split the plan into stages, so the part
over space-scoped data is computed once for everyone.

## Storage model

The unit of storage is the space, as in memory v2 (`runtime/memory/v2/`), and a
space has one writer. What is stored, and what a commit does, both change.

### Layout

Each space is one ordered key-value store. SQLite tables without row ids serve
as that store to begin with, since the deployment, the backup procedure, and
`cf inspect` already depend on SQLite. The keyspaces:

```text
cur    relation / scope / primary key            → row
hist   relation / scope / primary key / seq      → superseded row
idx    index / scope / indexed columns / key     → ()
refin  target entity / relation / column / key   → ()        inverse references
notice target entity / shape hash / source       → grant-backed reference
log    partition / seq                           → input record
ckpt   partition / seq                           → state root, signatures
label  label id                                  → canonical label
atom   atom id                                   → canonical atom
policy policy hash                               → policy artifact
grant  grant id                                  → grant record         monotone
claim  claim key                                 → consuming seq        monotone
egress request id                                → egress record        monotone
outbox request id                                → request, send state
plan   plan hash                                 → verified plan
inst   instance entity                           → plan hash, bindings
mat    node / binding / audience class           → frontier, state      cache
blob   blob key                                  → size, chunks, count
```

A row is a fixed header followed by its columns in a compact binary encoding in
schema order:

```text
row = seq            the input that wrote this version
      created        the input that created the row
      schema         version of the relation's schema this row was written under
      existence      label id, fixed at creation
      derived        label id of the row's content
      column labels  one label id per column the schema declares as labeled
      link labels    one label id per reference column
      columns
```

Compared with memory v2 (`runtime/memory/v2/engine.ts`):

|  | Memory v2 | Proposed |
| --- | --- | --- |
| Current state | Not stored. A `head` row points at a revision, and a read finds the nearest snapshot or `set` and replays patches. A 128 MiB cache of decoded documents sits in front. | Stored: one `cur` row per record, read with one seek |
| History | Every revision of every document, including derived ones, kept until an operator compacts the space offline | `hist` holds superseded versions of base rows only, pruned online by a retention window |
| A commit's payload | Stored twice: in `commit.original` and in `revision.data` | Stored once. The log record holds the input and the keys it wrote, and the row versions are the payload. |
| Derived values | Ordinary documents with revisions | Not in the log and not in `cur`. Optionally in `mat`, which can be deleted at any time. |
| Labels | A map from path to entries inside each document's JSON, copied into every revision, about 1.1 KB per entity, with larger labels in `cid:` documents that are never collected | Label ids in the row header, four bytes each, with one interned table per space |
| Unit of sync | A whole document per change | Changed rows, by column |
| Document shape | Schema applied at read time by a traversal that the server shares with the runner | Schema fixed at write time. A read decodes columns. |

### How labels and policies are stored and checked

A label is interned: the `label` table maps an integer to a canonical label,
which is a list of clauses over atom ids and a list of integrity atom ids, in
the canonical form §4.1 of the specification defines. Across spaces a label
travels as its content hash and is interned on arrival. The join of two label
ids, the test that one fits under another, and the test that a principal
satisfies one are memoized by id, so after the first occurrence each is one
table lookup.

The three components §8.12.8 distinguishes have distinct places:

- **Declared** labels are in the relation's schema, or in a labeled column's
  label id for a store declared `upgradable`. A schema change may only tighten
  them (under "Evolution").
- **Derived** labels are the `derived` and column label ids of the row version.
  A new version replaces them, which is the replace-on-overwrite rule.
- **Link-carried** labels are the link label ids, replaced when the reference is
  rewritten.
- The **existence** label is fixed when the row is created, copied to each later
  version, and minted again if the row is deleted and re-created.

Where each check runs:

- **At compile time**, the verifier decides every writer-fit, sink ceiling, and
  required-integrity check whose operands are static. For most patterns that is
  all of them, because most columns have static labels.
- **At commit**, the executor evaluates the remaining label expressions on label
  ids and checks writer-fit, the declared-monotonicity rule, and the
  required-integrity floor for each written row. The cost is a few table lookups
  per row. Today the same work is a pass over the transaction's read and write
  activity that costs milliseconds (under "What the measurements say").
- **At delivery**, the server sends a row to a session only if the session's
  principal satisfies the row's labels, from a per-session cache of label id to
  verdict. Delivery today goes by space read authority, and the display ceiling
  runs in the client (`docs/features/view-scoped-client-replication.md`). The
  client keeps its ceiling as a second check.
- **At a consumption point**, exchange rules are evaluated as §5.3 requires and
  never change a stored label. A value-intrinsic rule's result is memoized by
  label id and rule-set version. A grant-guarded rule is evaluated at every
  access by a point lookup in `grant`.

Policies are content-addressed artifacts in `policy`. Grants, consumed claims,
and egress records are relations in the monotone plane: create-only or
append-only, written only by the runtime, and excluded from every mechanism in
"Rollback, undo, and branching".

### Indexes

A plan declares keys, uniqueness constraints, and the orders it reads in, and
the store keeps an index for each. Without being asked, the store also keeps
`refin`, an inverse index over every reference column, which is what backlink
and aspect queries read. An index entry is covered by the existence label of its
row.

### Concurrency and conflicts

A client sends an event: the target verb, the arguments, the values of any
session columns the handler reads, and evidence about the interface it came
from. The sequencer of the space appends it to the log and runs its handler
against the current state. There is no read set to validate, because the
handler's reads happen after its position in the order is fixed.

- **Writes to different rows, or to different columns of one row,** both apply.
- **Writes to the same column** apply in log order. A handler that must not
  overwrite a value the person did not see states that as a guard on the row
  version its event carries, and the guard failing is a deterministic refusal
  returned to the sender.
- **A shared allocator**, such as the next topic number, is a row that a handler
  reads and increments. Handlers run one at a time, so two events cannot receive
  the same number.
- **A constraint**, such as uniqueness or a capacity, is declared on the
  relation or checked in the handler, and is evaluated against the state the
  handler runs on.
- **A constraint across spaces** cannot be atomic. It is a reservation row in
  one space, an event to the other, and a confirming or releasing event back,
  with the reservation's claim in the monotone plane.
- **Collaborative text** stays operation-based, as
  `docs/features/collaborative-fields.md` describes, as a column type with its
  own operation log.

The client runs the same handler on its replica to predict the result, shows the
prediction, and replaces it with the authoritative rows when they arrive. A
prediction is never the source of a release.

Server execution on `main` already moves in this direction: a client commits
only intent, and a serving loop commits derivations in waves
(`docs/specs/server-side-execution/README.md`). This design goes further in two
ways. The client's event is the only thing committed for an action, and the
server derives nothing into the store.

### Blobs

Bytes over a threshold are not rows. Today a blob is a document holding base64
text, limited to 10 MiB (`runtime/runner/src/blob-record.ts`). Here the bytes
are chunked by content, stored in files or an object store, and referenced from
a row by a `BlobRef` with the hash, the size, and the media type. The storage
key is a keyed hash, so the presence of a blob cannot be probed by its content
hash. Reading bytes needs a short-lived token minted from a read of the row, so
the row's label and the session's clearance decide access, which §17.4 requires.
Chunks travel over a separate channel from row sync and are reference counted
from live and retained rows.

### Client cache and resync

A client today holds an in-memory replica and loads everything again after a
reload. Here the client keeps a persistent replica of the rows its subscriptions
delivered, together with the templates, both keyed by content. A view first
renders from the replica, marked with the sequence it reflects, and then catches
up.

A subscription has a cursor: the sequence up to which the client holds its
result. On reconnect the server sends the rows in the result that are newer than
the cursor and the keys that left it, which it computes from `hist` and the
delete markers inside the retention window. Past the window the server sends the
result whole.

The replica is covered by the same rules as delivery. A row with an `Expires`
atom is dropped locally when it expires. When a principal's access is revoked,
the next connection instructs the client to drop the affected rows. A device
that stays offline keeps what it was sent, which is the limit
`docs/features/space-access-changes.md` already states for any revocation.

### Crash recovery

The log record, the row versions, the index entries, and the monotone-plane rows
of one input are written in one transaction of the underlying store, so the
store's own journal makes an input atomic. After a crash the space holds a
prefix of the log and the state for exactly that prefix.

Entries in `mat` carry the sequence they reflect. One that is behind is caught
up from the rows written since, or dropped. Sessions reconnect and resync by
cursor.

An effect request in `outbox` is marked as sending before it is sent. After a
crash, a request marked as sending with no response is sent again with the same
idempotency key when the sink honors one, and is otherwise reported as a request
of unknown outcome for the pattern to handle. The egress record is written by
the send path after the send and before the outbox entry is cleared, so it can
understate and never overstate, as §8.10.7 requires.

## Derived values and demand

### What is stored, and why

Every value falls into one of four tiers. The first is the only durable,
authoritative one.

| Tier | What is in it | Where it lives | When it is discarded |
| --- | --- | --- | --- |
| Input | Events, effect requests and responses, consumed clock ticks, random seeds, policy and plan records, and the base rows handlers wrote | The log, `cur`, and `hist` | By retention policy only |
| Materialized | Operator state and results that are expensive to rebuild | `mat`, stamped with the sequence it reflects | At any time. It is rebuilt from inputs. |
| Memoized | Results of pure functions per input row | Executor memory, bounded | Under memory pressure |
| Inline | Everything else | Nowhere. It is computed into its consumer. | Immediately |

The rule for the first tier is one test: **a value is logged if and only if it
could not be recomputed from earlier log entries.** An LLM response, a fetched
page, a person's click, and the tick of a clock are inputs. A filter, a tally, a
formatted string, and a view are not, whatever they cost.

The rule for the second tier is a cost test the runtime applies per operator
from numbers it already has, the fuel a result took to compute and the size of
the state it needs:

- **An index or aggregate over a large collection** is materialized, because its
  state is what makes an update cost one row instead of the collection. The
  threshold is a collection size, 256 rows to start with.
- **An operator with a standing consumer**, which is a mounted view, a
  subscription from another space, or a rule, is maintained in memory while the
  consumer exists. Its state is written to `mat` when the space is parked, if
  rebuilding it would cost more fuel than a threshold set to about one
  millisecond of work.
- **The queries of a view's first screen**, per audience class, keep their
  result rows in `mat` so that a cold load reads rows and computes nothing.
- **Nothing else is stored.**

A materialized value is never authoritative. It is absent from the log, from the
state root a verifier checks, and from replication. Deleting all of `mat`
changes how fast the next read is and nothing else.

A pipeline shows the split. Mail arrives through a connector, each message is
normalized, a model classifies each one, the classifications are grouped by
sender, a model summarizes each group, and a view lists the summaries.

| Step | Tier | Reason |
| --- | --- | --- |
| The connector's rows | Input | They came from outside |
| Normalizing one message | Inline, or memoized if it is slow | A pure function of one row |
| Each classification request and response | Input | The response cannot be recomputed. It is keyed by the request's content hash, so an unchanged message never causes a second call. |
| The grouping by sender | Materialized while it has a consumer | Its state makes a new message cost one group update |
| Each summary request and response | Input | As for classification |
| The list the view shows | Materialized, for the first screen only | It is what a cold load reads |

If nobody is looking and no rule depends on the grouping, new mail costs the
connector's row writes and nothing more. The grouping is brought up to date when
someone asks, from the rows written since it was last current.

Compared with today: every derived value is a document, committed with a label,
kept in history, and sent to subscribers. The history records count 6,579
commits for the first render of a 1,184-vote poll
(`docs/history/development/performance/2026-09-11-lunch-poll-render-attribution.md`)
and 46,729 computed documents rewritten 671,434 times in one day in one
production space
(`docs/history/development/performance/2026-10-07-topics-space-write-storm.md`).

### Audience classes

A derived value over rows with different labels is not the same value for every
viewer. The current system keeps derived state per viewer. Here the executor
groups viewers into _audience classes_: two principals are in one class for an
operator when they satisfy the same subset of the label ids among its inputs. An
operator is materialized once per class. A social space whose rows are all
readable by its members has one class. A row-preserving operator, such as a
filter or a sort, is materialized once in any case, and its rows are filtered
per session at delivery by their own labels. Only an aggregate declared with
`skip` needs a result per class, since its value depends on which rows
contribute.

Work that depends on user-scoped rows runs in the per-user stage of the plan,
over the shared stage's output, so a per-user cost is paid only for the part
that is per user.

### Demand

An operator is in one of three states.

- **Maintained**: it has a consumer. Row changes flow through it as deltas
  within the wave that made them.
- **Parked**: it has state in `mat` and no consumer. Writes do not touch it. It
  records the sequence it reflects.
- **Cold**: it has no state.

A write marks nothing. A parked or cold operator learns that its inputs changed
when it is next demanded, by comparing its sequence with its inputs' sequences.
It then catches up from the rows written since, when the store still has them
and they are few, or recomputes. So state that nobody watches costs nothing per
write. Today a dormant piece's nodes are registered and its stored outputs
tracked for staleness on every change, the cost that
`docs/plans/stored-output-currency.md` exists to reduce.

Demand comes from four sources, all through one protocol, a subscription to a
query with a cursor:

- **A mounted view** subscribes to the queries behind its visible holes. A list
  subscribes to a window of its rows, and scrolling moves the window.
- **A one-time read**, from the CLI, a verb result, or an API call, evaluates at
  one sequence and holds nothing afterward.
- **Another space** subscribes exactly as a viewer does, with the reading
  space's principal and a grant-backed reference. What it receives is an input
  to that space's log, recorded with the version it reflects, so the reading
  space stays deterministic.
- **A rule** is a subscription the space itself holds (next section).

Demand travels upstream along plan edges. It never causes an effect by itself.
When demand reaches an effect node whose request has no logged response, the
executor appends an _issue record_ naming the request and the demand that
reached it, and the request leaves from that committed record. The sink check
then covers three labels: the request's content, the conditions that decided
whether the node is reached, which the plan gives as a label expression, and the
demand, which for a viewer is that viewer's own activity. A request that would
reveal who is looking to a sink that may not learn it is refused like any other
flow.

### Autonomous work

Work that must happen while nobody is looking is declared as a _rule_: a trigger
query and a handler.

```text
rule restock = when(
  inventory.where((i) => i.count < i.reorderAt && !i.onOrder),
  (item) => placeOrder({ item }),
)
```

The compiler turns the trigger into a predicate over the rows of the relations
it reads. At commit, the executor tests the rows the input wrote against the
predicates of the rules on those relations. That costs an index probe per
written row per rule on that relation, and does not depend on the size of the
state. A row that newly satisfies a trigger appends an event for the handler,
and the event runs as its own input. A trigger that needs an aggregate keeps
that aggregate maintained, which is a cost the author chose and the space's
owner can see.

Ingestion is the same mechanism: a connector's or a webhook's rows arrive as
inputs, and a rule on that relation fires.

A rule's event carries the label of its trigger's inputs as the label of its own
existence. The handler runs under at least that label, so its writes and
requests carry it, and a rule triggered by a secret cannot cause an effect that
an observer without clearance for the secret can see. The event is ordered by
the partition's sequencer like any other input and is charged to a fuel budget
fixed per rule, so it cannot be told apart, by timing, from any other input by
someone who cannot read it, beyond the bounds "Timing" states.

A rule that fires on a schedule needs clock ticks as inputs while no session is
connected. `docs/plans/scheduled-work-in-the-server.md` records that a scheduled
wake needs a ruling, and this design adds nothing to that question except the
mechanism: a tick is logged only when a rule consumes it.

## User interface

### Representation and rendering

Today a view is a tree of view-node objects that the pattern stores as cells.
The worker's reconciler reads it under a renderer schema in which every props
object and every child is its own cell with its own subscription
(`runtime/html/src/worker/reconciler.ts`). The history records count 5,504
subscriptions for a room showing 30 messages, about three per element, and state
that this follows from the design
(`docs/history/development/performance/2026-10-17-fabrichat-render-sink-census.md`).
Under server execution the server walks the same tree a second time to decide
what to send.

Here JSX compiles to a _view template_: the static element tree, with numbered
_holes_ where a value from a query appears, _regions_ that switch between
sub-templates, _lists_ keyed by row, and event bindings that name a verb and how
to build its arguments. A template is part of the plan, stored once, and fetched
by hash.

A mounted view is a template, a binding, and one subscription per query behind a
visible hole. The server sends initial rows and then deltas:

```text
set-hole     mount, hole, value, label id
list-insert  mount, list, row key, position, child binding
list-move    mount, list, row key, position
list-remove  mount, list, row key
region       mount, region, sub-template
```

The client applies each delta to the element that holds the hole. Nothing
compares trees, and no cell or subscription exists per element. The work to
update a view is proportional to the rows that changed and are visible.

The renderer is part of the runtime, as now. Pattern code supplies templates and
bindings, which are data, and has no access to the document.

### Persisting and precomputing views

A view is never stored as state. It is a function of the template, the rows, the
viewer, and session input, and storing it would repeat the cost this design
removes.

Two things are kept, both as caches. The server keeps the first-screen query
results per audience class in `mat`. The client keeps templates and the rows of
its last visit in its replica. A cold load then renders from the client's
replica at once and corrects from the server's delta. A first visit reads
materialized rows and a template, and the server computes nothing.

Rendering to HTML on the server is not proposed. The result would be specific to
one viewer's clearance, would carry that viewer's labels as a document, and
would save only the client's application of rows to a template, which is small.

### Trusted actions

The CFC specification defines a UI gesture event that binds a render reference,
a target path, and a snapshot digest, which a verifier recomputes from the
retrieved render snapshot (§6 and §18.4). None of that binding is built. What
the runtime checks now is that a browser-trusted gesture, dispatched by this
runtime's renderer, landed on an element whose attributes match a field's UI
contract, and `docs/features/host-embedding.md` and
`docs/specs/server-side-execution/events.md` both state that the mark attests
the event's origin within the client and that no render binding or client
attestation exists.

Because a view here is a pure function of a template and of rows at a known
sequence, the server can verify most of the specified binding without receiving
or storing a snapshot.

A reviewed surface is a template hash and an action node within it, endorsed by
a trust statement over the hash. The template declares, for that action, its
_disclosure set_: the bindings a person must have seen for the action to mean
what the surface says, such as a recipient and an amount.

When a person acts, the client sends an intent containing:

- the template hash and the action node;
- the mount's binding and the sequence, per space, of the rows the view was
  showing;
- the values of session inputs in the disclosure set, such as text the person
  typed;
- a digest over the disclosure set as rendered;
- the renderer's gesture attestation.

The server then:

1. looks up the template by hash and checks its endorsement;
2. evaluates the disclosure set's queries itself, at the cited sequences, from
   `hist`, for the acting principal. A short-lived intent, which §6.4.4 limits
   to five seconds, is always within retention;
3. combines its own values with the session inputs from the intent, recomputes
   the digest, and refuses a mismatch;
4. builds the action's arguments from the same bindings. It does not accept
   argument values from the client for anything the template binds to rows;
5. evaluates authorization, grants, and labels against current state, at commit;
6. for each disclosed binding the template marks as `current`, which is the
   default, refuses if the row changed after the cited sequence, and returns the
   new value so the surface can show it and ask again.

What this establishes and what it leaves to the client:

| Question | Who establishes it |
| --- | --- |
| Were the argument values the ones the reviewed template binds, for this viewer, at that moment? | The server, from its own state. This holds against a modified client. |
| Was every disclosed value one the viewer was cleared to see? | The server, by evaluating as the viewer |
| Is the actor still authorized, and has no grant been revoked or claim consumed? | The server, at commit, against current state |
| Did the disclosed values change between render and action? | The server, by row version |
| Were those values drawn on the screen as the template specifies, with nothing covering them? | The client's renderer. The server cannot observe this. |
| Did a person make the gesture? | The client. A browser's trusted-event flag does not distinguish a person from an automation tool. |
| Are the session inputs what the person typed? | The client. They are bound into the digest, so they cannot change after the gesture. |

The last three rest on the client being the user's own agent. That is a
reasonable place for the remaining trust: a client that lies about them can act
only as its own user, with that user's authority, on values the server has
checked the user may see. For an action whose policy asks for more, the intent's
digest is signed by a platform authenticator with user verification, which ties
a hardware-attested act of presence to exactly the disclosed values.

The cases the request names:

- **Local input and drafts** are session rows. Those in a disclosure set are
  sent by value and bound into the digest. Their integrity is "entered by this
  session's user through this surface", not more.
- **Data from several spaces.** The intent cites a sequence per space. The
  verifying space evaluates its own rows. For another space's rows it uses that
  space's signed statement of the row version, value hash, and label, which the
  reading space already recorded as an input when it subscribed.
- **Visual spoofing by untrusted code.** A pattern cannot script the page, so
  what remains is a template that imitates a reviewed surface or tries to cover
  one. Templates are confined to their own box by layout containment and a
  restricted style vocabulary. An action whose policy requires it is confirmed
  in a surface the shell draws outside any pattern's box, showing the disclosure
  set the server computed, with each value's provenance. An imitation can
  collect a click, and the click carries the imitation's template hash, which
  has no endorsement.
- **Revocation between render and commit.** Step 5 always evaluates current
  policy. A grant revoked or a claim consumed after the render fails there,
  whatever the client displayed.

Invariant 13, that every visible text inside a trusted boundary satisfies the
boundary's integrity predicate, becomes a check on a template's holes:
statically where the bound columns have static integrity, and at delivery
otherwise.

### Guest frames

A `cf-iframe` guest is not a trusted surface. Rows sent to it are a release to a
named sink whose ceiling is the display ceiling of its mount. Its events enter
as inputs from untrusted interface code and carry no surface integrity, so a
write that requires a reviewed surface cannot be satisfied from a guest, and
they carry the label of what the guest was shown.

## Rollback, undo, and branching

One rule governs all five mechanisms in this section: **nothing reverts the
monotone plane, and every change to the data plane is a new write that passes
the current policy.** The monotone plane is the grants and revocations, the ACL,
the consumed claims, the egress records, and the declared label of each storage
location. No mechanism below removes or rewrites a row in it.

| Mechanism | What it does | Store label monotonicity | Revocations | Single-use claims | Egress records |
| --- | --- | --- | --- | --- | --- |
| Transaction abort | A handler that refuses, or fails a check, writes nothing. The log keeps the input and its outcome. | Nothing was written | Untouched | A claim is written only in a commit that succeeds, which is the no-consume-on-failure rule of §6.5 | A request is enqueued only by a commit that succeeds |
| Optimistic client rollback | The client discards a prediction and shows the authoritative rows | Predictions never reach the store | Untouched | A prediction cannot claim | A prediction cannot issue a request |
| Undo and redo | A new event that writes earlier values back | The restored value takes the join of its old label and the location's current declared label | Not undone by a data undo | A consumed claim stays consumed | Stay. An action with egress is undone only by a compensating verb its pattern declares. |
| Branch and merge | Events are applied to a copy and later replayed on the main line | The branch starts from the main line's labels. The replay is checked on the main line. | Evaluated when the replay commits | Claimed when the replay commits | Issued when the replay commits |
| Point-in-time recovery | A new input writes the data plane's rows back to their values at an earlier sequence | As for undo | Excluded from recovery | Excluded | Excluded |

### Abort and optimistic rollback

A handler runs against a write buffer. A refusal, a failed constraint, a failed
label check, or exhausted fuel discards the buffer. The log records the input
and its outcome, so a replay reaches the same result, and the client receives
the outcome with the reason, limited to what the sender may learn.

The client's state is the authoritative rows it holds plus the result of running
its pending events on top of them. When the server's result for an event
arrives, the client drops the event from the pending list and recomputes. Since
effects leave only from committed state, nothing a prediction did needs undoing.

### Undo and redo with several people

Undo cannot be a return to an earlier state, because other people have written
since. It is a new event, submitted by the person undoing, that inverts one
earlier event of theirs.

Each input's row versions record what they replaced, so the inverse of an input
is known: for each row it wrote, the previous version. The undo event applies
that inverse where it still makes sense. For each column the original event
wrote, if the column still holds the value that event wrote, it is restored to
the previous value, and if someone has changed it since, it is left alone and
the result reports it. A row the event inserted is deleted unless others have
since added statements about it or changed it. A row it deleted is re-created,
with an existence label minted fresh, which §8.12.8 requires for a re-created
row. Redo inverts an undo by the same method.

An undo is an ordinary write and goes through the ordinary checks. The restored
value's label is the join of the label it had and the location's current
declared label, so an undo never lowers a label. The person must still be
authorized to write the row. Policy records are not inverted by undoing data:
undoing an event that happened to grant access does not revoke, and undoing one
that revoked does not grant. A grant is withdrawn by a revocation and restored
by a new grant through its own surface. A consumed claim stays consumed. An
event that issued an effect request is marked as not undoable, unless its
pattern declares a compensating verb, such as one that sends a correction.

The undo history is a per-user, per-session list of event identifiers, which is
session state.

### Branching, rehearsal, and merge

A _branch_ is a copy-on-write overlay over a space at one sequence, with its own
log. Creating one copies no rows. Three uses:

- **Rehearsal** of a plan upgrade or a migration against real data, which today
  needs a clone of the space (`docs/development/space-clone-rehearsal.md`).
- **Speculation** by an agent: apply a series of events and show the difference
  for approval.
- **Inspection** of history, as `docs/features/space-history.md` provides now
  with forks.

A branch is confined. Its effect nodes do not send: a request with a recorded
response on the main line replays it, and any other stays pending. A claim made
on a branch is recorded on the branch only. Rows on a branch are labeled at
least as restrictively as their sources. A branch cannot announce statements to
other spaces.

Merging is replay. The branch's events are submitted to the main line, in order,
as new inputs by their original principals, with a reference to the branch. Each
runs through the ordinary commit path against current state, so current
authorization, grants, revocations, and labels apply, claims are consumed at
that moment, and effect requests are issued at that moment. If a replayed event
writes something different from what it wrote on the branch, the merge stops and
reports the divergence, which for a rehearsal is the finding. State is never
copied from a branch to the main line.

The approval of an agent's speculation is a trusted action whose disclosure set
is the difference the branch produced.

### Point-in-time recovery

Recovery to sequence _n_ is a new input, `restore(n)`, that an owner submits.
For each row in the data plane it writes the row's value at _n_ back as a new
version, creating rows deleted since and deleting rows created since. History is
preserved: the input is in the log and the versions it replaced are in `hist`,
so a restore can itself be undone.

It does not touch the monotone plane. A principal revoked after _n_ stays
revoked, a claim consumed after _n_ stays consumed, and an egress record made
after _n_ stays. Rows are restored under labels that are the join of their label
at _n_ and their location's current declared label. Session rows and guest
databases are excluded, as they are from the restore that exists today. Recovery
reaches back as far as `hist` retention, and beyond that to checkpoints the
owner pinned.

## Evolution

### Stored data

A relation's schema has versions, and each row records the version it was
written under. A plan upgrade that changes a relation includes, for each changed
relation, a classification that the installer verifies from the two schemas:

- **Additive**: a new optional column, a new relation, or a wider column type.
  Old rows are read with defaults. Nothing is rewritten.
- **Renaming**: the upgrade maps old column identities to new ones. Column
  identity is the declared name in the exported schema plus the rename history.
  An internal derived value has no stored identity, so renaming a variable in a
  pattern changes nothing that is stored. Today a cell's identity derives from
  variable names, which is why `deno task check-cause-assignments` exists.
- **Transforming**: the upgrade carries a _migration function_ from an old row
  to new rows, written in the pattern language as a pure function and compiled
  and verified like any other. It is applied when an old row is read and, in the
  background, written back.

A migration cannot launder a label, because it is subject to the same derivation
as every computation. Its output's confidentiality is the join of the columns it
read. A column it copies unchanged keeps its integrity as an exact copy (§8.4),
a column it projects keeps scoped integrity (§8.3), and a column it computes has
the integrity of a value transformed by that migration's hash and nothing more.
A declared label may only tighten across schema versions, which the installer
checks by comparing the two schemas. A loosening is a release and goes through
the routes of §8.12.7.

The installer refuses an upgrade under which some existing row would have no
reading, and reports the rows. The current system has no migration mechanism: an
update whose new schema cannot read a stored argument is refused, and fields the
new version drops stay stored and unreachable
(`docs/specs/piece-source-lifecycle.md`).

### Interfaces and verbs

An instance pins the hash of its plan. A caller holds a reference to a verb by
name, with the input and result shapes it was compiled against.

Since both versions of a plan are static artifacts, compatibility is computed by
comparing them, where today it is sampled by replaying recorded baselines
(`deno task pattern-compat`) and stored fixtures (`deno task pattern-vintage`).
An upgrade is compatible for a verb when the new input shape accepts everything
the old one did and the new result shape provides everything the old one
promised. Otherwise the new plan keeps the old verb as an adapter over the new
one, or retires it, in which case callers receive a typed refusal.
`docs/plans/verb-evolution.md` states the same promises as authoring
conventions, and this makes them a check at installation.

A reader that consumes another pattern's exported relation states the columns it
uses. An upgrade that removes one of them needs a _lens_ for the old shape,
which is a pure function like a migration, or the installer lists the readers it
would break.

### Policies

A label refers to a policy by content hash, so stored data continues to mean
what it meant when it was labeled. A policy's authority may publish a successor.
A successor that only tightens applies to existing data when it is read. A
successor that loosens anything is a release: it takes effect through an
exchange rule or a recorded grant, attributed and revocable, and never as a
silent change to what stored labels mean. Stored label ids are never rewritten
in bulk.

### Replaying the log over years

Reconstructing state never needs old code, because the row versions an input
wrote are stored. Replay from a checkpoint applies row versions.

Verifying that an input's writes were what its handler produces does need the
handler. The log records, per input, the plan hash, and plans are retained as
long as the log segments that cite them. The plan names the version of the IR's
semantics and of the pinned operation library, and the reference interpreter
keeps every version it has shipped, which is practical because it is small. The
alternative for old segments is a checkpoint signed by attested verifiers that
have replayed them, after which the segment's inputs can be reduced to
commitments, in the way `docs/plans/compact-space.md` keeps every commit's
identity while dropping payloads.

The inputs the current system does not record are what make replay impossible
today: `docs/specs/verifiable-execution/` notes that recovery recomputes from
current state, that read sets are not kept, and that an output cannot be linked
to the code that produced it. Here an input, the plan that handled it, a digest
of the rows it read, and the rows it wrote are one log record, which is the
receipt that specification describes.

### Upgrading a live space

An upgrade is an input like any other:
`upgrade(instance, new plan, migrations)`. The installer verifies the plan,
computes compatibility against the old one, checks every label change, and can
first apply the upgrade on a branch, where the differences in exported values
and in rendered first screens are the rehearsal's report. The input then commits
at one sequence, and every event after it runs on the new plan.

## CFC specification correspondence

This design changes how the runtime computes and stores what the specification
decides. Under `docs/development/cfc-spec-correspondence.md` most of it is host
arrangement or conforming implementation. The following items are, or may be,
semantic gaps. Each needs a ruling in `commonfabric/specs` before code depends
on it, and none of them is assumed in Phase 0.

| Item | Why it needs a ruling |
| --- | --- |
| The plan verifier as the trusted component for flow precision | §8.9.1 requires the component asserting a label narrower than the conservative join to be trusted. The verifier's rules need to be the specification's own derivation, stated over the IR. |
| Labels on rows and columns in place of paths in a document | The envelope of §4.6.4 is defined over paths. A row header with existence, derived, column, and link labels has to be shown equivalent for the paths a relation's schema allows. |
| Statements, notices, and acceptance rules | The specification covers collections and row-set reads (§8.5, §8.17). A set formed from statements by several issuers, with a per-reader acceptance rule and announcements across spaces, is not described. |
| Aspects joined to a subject | The combined record keeps labels per field. §8.6 gives combination rules, and the claim that a subject's integrity is unaffected by a joined aspect needs to follow from them. |
| The label of an issue record's demand | Treating a viewer's demand as labeled data that a sink check covers is new. |
| A rule's event carrying its trigger's label | This is flow-path confidentiality (invariant 9) applied to a state-triggered event, and should be confirmed as such. |
| Undo, restore, and merge as fresh writes | The specification has no rollback rule. The reading here, that a restored value is a new write labeled by the join of its old label and the location's declared label, is an inference from §8.12. |
| Server verification of a trusted action by recomputation | §6 and §18.4 specify retrieving a render snapshot. Recomputing the disclosure set from a template and state is a different mechanism for the same binding. |
| Release on a tick and fixed delay per sink | The specification puts timing outside the label model. Whether these bounds belong in a runtime profile under §18 is for its author. |
| Guest frames and compartment nodes as opaque functions | An output label equal to the join of everything delivered so far is the conservative choice, and should be stated in the sandbox profile. |

## Validation, phases, and coexistence

### Phase 0: the oracle experiment

Phase 0 tests the claims of this document on three workloads, with current
`main` as the oracle for behavior and the baseline for cost. It builds no
compiler. It decides whether Phase 1 starts.

**What is built.** Hand-written plans for three patterns, a row store on SQLite
with the layout above, a sequencer and incremental executor, and a template
renderer, all in TypeScript and all outside the product's code paths.

**The workloads**, chosen because the repository already benchmarks each and
already records where it is slow:

| Workload | Pattern | Existing benchmark | What it tests |
| --- | --- | --- | --- |
| A vote, alone and as a 10 by 10 burst, at 74, 296, and 1,184 votes | `patterns/apps/lunch-poll/` | `lunch-poll-read-scale.bench.ts`, `lunch-poll-vote-burst.bench.ts` | Contention, aggregates, keyed statements, per-user state |
| Creating a topic and loading a board at 100, 1,000, and 10,000 topics | `patterns/apps/topics/` | `topic-board-scale.bench.ts` | Collections, windows, backlinks, an allocator, cold load |
| Loading a room and sending a message at 30 and 120 messages, and bringing up a Home | `patterns/system/fabrichat/` | `fabrichat-room.bench.ts`, `fabrichat-setup.bench.ts` | Per-row sub-plans, per-user stages, labels on rows, statements across issuers |

**The oracle.** For one recorded sequence of events per workload:

- every exported output and every rendered text of the pattern, read at
  quiescence, equals what `main` produces for the same events;
- every stored value's label is at least as restrictive as the label `main`
  persists for it, and each difference in either direction is listed and
  explained;
- every write `main` refuses is refused.

**What is measured**, on one machine, alternating arms, as
`skills/perf-investigation/SKILL.md` prescribes: server time and end-to-end time
per event; rows and bytes written per event; time and bytes to first screen,
cold and from a client replica; heap per instance and per connected session; and
each of these against collection size.

**The census.** Separately, a checker built on the existing transformer runs
over every pattern that `deno task cfcheck` compiles and reports, per reactive
callback and per handler, whether it lowers to the IR and the reason when it
does not. Its output replaces the survey's estimates in "Checked against real
patterns".

**The decision.** Phase 1 starts only if all of these hold:

- the oracle passes on all three workloads;
- an event's server time does not grow with collection size where the event
  changes a bounded number of rows;
- median server time per event is at least ten times lower than `main`'s on each
  workload at its largest measured size;
- rows written per event equal the handler's own writes plus one log record;
- the census finds that at most a tenth of reactive callbacks and handlers need
  a legacy compartment node.

Missing any of them is a result. It is recorded under
`docs/history/development/performance/`, and this document is revised or
archived.

### Later phases

Each phase ends in something that runs and is measured. A later phase does not
start before the earlier one's criteria hold.

1. **The language.** Specify the IR and the pinned operation library. Write the
   reference interpreter and the plan verifier. Add a back end to the existing
   transformer that emits plans, with a legacy compartment node for whatever it
   cannot lower. Criterion: every pattern test passes with pure functions and
   handlers executed from plans, on the current store.
2. **The store and the executor.** The row store, the sequencer, incremental
   operators, demand, and rules, for spaces created on the new engine.
   Criterion: the Phase 0 workloads run from compiled plans and hold the Phase 0
   thresholds.
3. **Views.** Templates, the delta protocol, the client replica, and the binding
   for trusted actions. Criterion: the browser benchmarks for the three
   workloads, and a reviewed-surface test in which a modified client's arguments
   are refused.
4. **CFC parity.** Every enforcement in `docs/specs/cfc-enforcement-matrix.md`
   on the new engine, with the rulings in "CFC specification correspondence"
   obtained first. Criterion: the CFC test suites pass at the semantic level on
   both engines, and `deno task check-cfc-correspondence` covers the new
   sources.
5. **Lifecycle.** Branches, undo, restore, upgrades, and migrations. Criterion:
   an upgrade with a transforming migration is rehearsed on a branch of a
   populated space and merged.
6. **Coexistence and migration** (below).
7. **The verifiable log.** Checkpoints with state roots, receipts as log
   records, and a replay verifier built on the reference interpreter.
8. **A native core**, if measurements after phase 3 show the executor's or the
   store's own overhead dominating.

### Coexistence and migration

- **A space is on one engine.** A one-way mark on the space records which, as
  the mark for instance names does now. New spaces start on the new engine once
  phase 4 holds. Existing spaces stay where they are until migrated.
- **Patterns compile for both.** One source produces today's output and a plan.
  The baselines under `patterns/baselines/` keep checking the former. The legacy
  compartment node is what lets a pattern with one unsupported function move
  without waiting for its rewrite.
- **Links cross engines through a gateway.** To a legacy reader, a record on the
  new engine appears as a document at its entity's identifier with a label
  envelope built from its row's labels. To the new engine, a legacy document
  appears as a row of an opaque-document relation whose labels are interned from
  its envelope. Neither side learns the other's internals, and a cross-engine
  reference is a grant-backed reference like any other across spaces.
- **A space migrates offline, on a copy**, the way `cf space compact` works:
  documents become rows through each pattern's schema, derived documents are
  dropped since they will be recomputed, envelopes become label ids, entity
  identifiers are kept so that stored links resolve, and the ACL carries over
  unchanged. The migrated copy is then compared with the original by exported
  values and first screens before the mark is set.
- **The patterns that need rewriting are few and known**: those that write from
  reactive computations and those that turn identifiers into strings. They are
  the system patterns listed in "Checked against real patterns", and rewriting
  them onto statements is useful before any engine work, because it removes the
  write contention they cause today.

## Risks and open questions

- **Per-row sub-plans with their own state and handlers.** The plan format
  depends on applying a sub-pattern to every row of a collection as one
  operator. Rows that own state, hold per-user state, and embed further
  sub-patterns, as FabriChat message rows do, are the hardest case, and Phase 0
  includes it for that reason.
- **Audience classes can multiply.** When every row's label is derived from its
  own data, as with row-level clearance, each viewer may be a class of one, and
  an aggregate under `skip` is then computed per viewer. That is no worse than
  today and no better.
- **One sequencer per space.** A handler must be short. The fuel budget enforces
  that, and a long computation has to be a derived value or an effect. A space
  with sustained high write rates needs partitioning by disjoint write surfaces,
  which static plans make possible and which this document does not design.
- **Determinism of the JavaScript back end.** Number formatting, sorting, string
  comparison, and regular expressions differ between engines unless every one of
  them goes through the pinned library. Differential testing against the
  reference interpreter is the control.
- **A linear-time regular expression engine in the browser** has to be shipped,
  and patterns that rely on backreferences or lookbehind must change.
- **Template styling.** Confining a template to its box means a restricted style
  vocabulary. How much of today's free-form `style` use that removes is not
  measured.
- **Notices between spaces.** Admission policy, rate bounds, and what a refused
  notice reveals to the sender need a design of their own.
- **The cost of fixed-delay release.** A plan that mixes labels pays up to one
  wave budget of latency at a marked sink. Whether real patterns mix often
  enough for that to matter is unknown.
- **Retention of history conflicts with storage cost.** How long `hist` is kept
  bounds undo, restore, resync by delta, and the recomputation of a trusted
  action's disclosure set. The first three want days, and the last wants
  seconds.
- **Two engines for the length of the transition.** Every runtime feature added
  in that time is added twice or is confined to one side.
