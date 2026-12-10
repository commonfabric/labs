# A compiled, row-based runtime

Status: proposal. Nothing here is built.
[Phase 0](#phase-0-the-experiment-that-decides) is a bounded experiment against
current `main`, and its gate is the set of latency targets below, end to end
and on the server. No later phase starts until that gate holds.

The profiles on record attribute about 0.1% of CPU time to a pattern's own
JavaScript
([Topic creation](../history/development/performance/2026-08-topics-create-off-screen.md),
[serving benchmarks](../history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md)).
The rest is runtime work that exists because the runtime learns what a pattern
is while running it: it walks schemas at each read, records reads to find
dependencies, derives labels from that record at each commit, and stores
derived values and view trees as documents. This plan removes that work by
compiling a pattern to a static plan, storing state as typed rows, logging only
inputs, and rendering from templates.

The Contextual Flow Control (CFC) specification stays the authority on what is
allowed. This plan changes where label work happens and how much of it there
is. [Specification rulings needed](#specification-rulings-needed) lists each
place where it needs a ruling before code depends on it.

## Targets

The aim is an improvement of one to two orders of magnitude on workloads that
runtime overhead dominates. The gate is stated end to end, as median and 95th
percentile.

| Scenario | Measured from, to | Median | p95 |
| --- | --- | --- | --- |
| Cold open of an existing Home or room | Navigation, to an interactive first screen | 250 ms | 500 ms |
| First-time Home creation | Navigation, through durable creation, to a usable onboarding action | 500 ms | 1 s |
| Shared edit, second viewer | The author's gesture, to a second viewer seeing the committed result | 100 ms | 250 ms |
| Shared edit, local feedback | The author's gesture, to the author's own screen | One frame | 50 ms |
| Shared edit, durable confirmation | The author's gesture, to the author holding the durable outcome | 100 ms | 200 ms |
| Shared edit, convergence | The author's gesture, to all three viewers showing the result | 150 ms | 300 ms |

What a first screen is: a Home shows the correct profile and selectable rooms,
and a room shows the latest messages in order, with author badges and a
working composer. The committed result of a shared edit includes whatever it
changes for the viewer: a tally, an ordering, or the contents of a page.

Conditions:

- CFC is enforced, the space's access-control list is enforced, and commits are
  durable on a file-backed store.
- The round-trip time between client and server is 50 ms.
- The connection is already open and authenticated when the clock starts.
- A cold open starts with the space parked on disk on the server and with the
  client holding nothing about the content being opened. The client may hold
  the shell's code and caches for other content. A template the client has
  never received counts as unseen content, so the target covers delivering it.
- A shared edit starts with the views already open on three clients.
- The visible window is held fixed, and each target holds as unrelated history
  in the space grows.

### Server targets

Some computations run entirely on servers, where no client round trip hides
the server's cost. For these the aim is an improvement of at least a
hundredfold over today's runtime wherever it has a counterpart, and the gate
is the figures below, as median and 95th percentile.

A view is _maintained_ when it has a consumer and is kept current at each
commit, _parked_ when it keeps its state and the position it was computed at
but is not touched by writes, and _cold_ when nothing is kept for it. A space
is _parked on disk_ when the server holds nothing for it in memory and has no
file open for it.

Within one space:

| Operation | Median | p95 |
| --- | --- | --- |
| One event: its handler, its CFC check, and one incremental derivation step | 0.2 ms | 0.8 ms |
| The same, through the durable commit | 1.5 ms | 4.0 ms |
| A burst of 100 concurrent events aimed at one pattern, until all are durably settled, with no commit rolled back for a conflict | 25 ms | 60 ms |
| A two-hop join or walk over 2,000 rows, with no state kept for it | 0.4 ms | 1.0 ms |
| The CFC check of a commit with 800 reads and 200 writes | 0.1 ms | 0.3 ms |

Reads on demand:

| Operation | Median | p95 |
| --- | --- | --- |
| Read a 50-row window of a maintained view | 0.1 ms | 0.4 ms |
| Read a board summary of about 200 rows from a maintained view | 1.5 ms | 4.0 ms |
| Read a parked view that has not changed | 0.02 ms | 0.1 ms |
| Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not | 1.0 ms | 3.0 ms |
| Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning | 1.5 ms | 4.0 ms |
| Wake a space parked on disk, and return a read or fire a rule | 15 ms | 40 ms |

Across spaces on one server:

| Operation | Median | p95 |
| --- | --- | --- |
| A join across two spaces, or following a statement into another space | 0.3 ms | 1.0 ms |
| A rule in one space fired by a commit in another, through both durable commits | 3.0 ms | 8.0 ms |
| Read a summary and its labels from 100 spaces in parallel | 5 ms | 15 ms |
| The same when all 100 spaces start parked on local solid-state storage | 40 ms | 100 ms |

Across servers, with a 50 ms round trip between them:

| Operation | Median | p95 | Sequential round trips between servers |
| --- | --- | --- | --- |
| Read from a mirror of a remote projection, held under a current lease | 0.5 ms | 1.5 ms | None |
| A write on a remote server, until a local view or rule has been updated from it and committed | 30 ms | 65 ms | Half: one push |
| A read that reaches 1 to 20 spaces on remote servers, through several hops, from parked or cold views | 55 ms | 90 ms | At most one, with all requests sent together |
| The same when the remote spaces start parked on disk | 70 ms | 130 ms | At most one |
| A commit that depends on remote state being current | 55 ms | 100 ms | One, with all requests sent together, then the local durable commit |

Conditions:

- CFC is enforced on every path, and every committing path syncs to disk.
- Each operation has a count of work fixed by its plan: rows read, pages read,
  syncs, and sequential round trips between servers. Each target and each
  count holds unchanged as unrelated history grows from 100 rows to 10,000 and
  beyond.
- A space parked on disk starts with none of its own state in memory. State
  the process shares among spaces, such as a plan's code loaded by its hash,
  may already be present.
- The durable figures assume storage whose sync reaches stable media in about
  a millisecond, so the reference hardware is part of the target and is named
  in [Phase 0](#phase-0-the-experiment-that-decides).

### What the budgets leave

At 50 ms per round trip, most of each budget is network time, so the number of
sequential round trips is the first design constraint.

| Target (median) | Network | Left for server and client |
| --- | --- | --- |
| Second viewer, 100 ms | 50 ms: one hop in, one hop out | 50 ms for the durable commit, fan-out, and render |
| Durable confirmation, 100 ms | 50 ms | 50 ms, including the sync to disk |
| Cold open, 250 ms | 50 ms for one round trip | 200 ms for waking the space, computing the first screen, and rendering it |
| Home creation, 500 ms | 50 to 100 ms | About 400 ms |

Four constraints follow:

1. **A first screen is one request and one response.** The response carries
   every template the client lacks, the rows, and their labels. The client
   never fetches a template and then its rows, or a row and then its children.
2. **An edit is one hop in and one hop out.** The server commits and sends the
   result to every viewer without a further exchange.
3. **Waking a space costs the same whatever its history.** No pattern is
   compiled or evaluated, and no log is replayed, to open a space.
4. **Local feedback does not wait for the server.** The client predicts the
   result of the author's own gesture.

### What the server budgets leave

The server targets are in the range where a single call, sync, or hop is a
large part of the budget.

| Target (median) | Arithmetic | What it forces |
| --- | --- | --- |
| One durable event, 1.5 ms | 0.2 ms of computation leaves 1.3 ms | One sync, on storage that completes it within that time |
| Burst of 100, 25 ms | 100 events at 0.2 ms is 20 ms, which leaves 5 ms | A few syncs for the whole burst. One per event would take 130 ms. |
| Two-hop join over 2,000 rows, 0.4 ms | 4,000 hops, 100 ns each | Following a reference is a memory read, not a keyed lookup in the store |
| Check of 800 reads and 200 writes, 0.1 ms | 1,000 items, 100 ns each | No per-row work beyond reading a label identifier |
| Parked view unchanged, 0.02 ms | 20 µs in total | A comparison of positions, with no read of rows |
| Catch-up of 50 among 10,000, 1.0 ms | 20 µs per relevant change | The 50 are found by an index, and the 10,000 are not scanned |
| Wake from disk, 15 ms | Open a file, read, return | No plan compiled, no log replayed, no operator rebuilt that the request does not use |
| Rule across two spaces, 3.0 ms | Two durable events at 1.5 ms is 3.0 ms | Nothing is left for the hand-off, so no tick or queue sits between the two commits |
| 100 spaces from disk, 40 ms | 0.4 ms per space in sequence, against 15 ms for one wake | Reading a summary from a parked space costs a few pages, or the reads run in parallel, or both |
| Read across servers, 55 ms | 50 ms of network leaves 5 ms | One round trip, so every remote request leaves at once |

Eight constraints follow:

1. **A warm space reads from memory.** Handlers, operators, and checks make no
   call into the store. The store is written at commit, and read when a
   relation is first loaded or when an index answers a read in a space that
   has nothing loaded.
2. **A burst is one batch.** Events queued together are ordered, run, checked,
   and written with one sync, and each still has its own outcome.
3. **A check costs per distinct label, not per row.**
4. **A parked view knows whether it is current without reading its inputs**,
   and finds the changes that concern it without reading the others.
5. **A read that is asked for once leaves nothing behind**: no subscription,
   no durable write, and no operator state.
6. **Waking a space reads a bounded number of pages**, and a rule can be due
   in a space that has nothing in memory.
7. **A read does not queue behind another space's writes.** Reading a space
   needs no event in that space's sequencer.
8. **A query that crosses servers has one remote stage.** Its number of
   sequential round trips between servers is fixed by its plan, and no
   response is needed to decide where the next request goes.

## Design

### Source and plan

Authors keep writing TypeScript and JSX with the pattern API as it is. The
compiler evaluates the pattern body once and emits a content-addressed _plan_:

- **Relations**: the record types and collections the pattern owns, each with a
  schema, a scope, declared labels, keys, and permanent field identifiers.
- **Inputs**: typed parameters, each a value or a reference with stated rights.
- **Operators**: scan, lookup by reference, map, filter, join, group and
  aggregate, sort and window, union, and per-row application of a sub-plan.
- **Functions**: the bodies of pure functions and handlers in a small typed
  intermediate representation (IR) that charges fuel per operation.
- **Handlers and verbs**: named transactions with input and result schemas.
- **Rules**: a trigger query and the handler it fires.
- **Effect nodes**: a sink name, a request expression, and a response schema.
- **View templates**: static element trees with holes, keyed lists, and event
  bindings.
- **Label derivations**: for each operator output, handler write, and sink
  request, an expression over the labels of its inputs.
- **Interface**: the shapes of the outputs and verbs it exports, with their
  effects and resource bounds.

A `.map()` over a collection with a sub-pattern is one operator applied to all
rows, so the number of operators in a running pattern depends on its source
and not on its data. Instantiating a pattern writes rows. It compiles and
evaluates nothing, and a plan is loaded once per process by its hash.

A pure function has no clock, no entropy, no I/O, and no state outside its
arguments. It may use loops, recursion, and mutation of values it created, all
bounded by fuel. A handler may also read through its references, write rows,
create entities, instantiate a pattern, send an event to a verb, enqueue an
effect request, read the coarse time of its event, and draw random numbers
from a seed the runtime reserves once for that event. It may not wait.

Three exits keep everything else expressible:

- **A guest frame.** A `cf-iframe` guest stays unrestricted browser code.
- **A legacy node.** A function the compiler cannot lower runs as it does
  today, in a compartment. Its output label is the join of all its inputs, and
  it is recomputed whole. Every existing pattern therefore runs on the new
  engine from the start, and gets faster as its functions leave this form.
- **A connector.** Code that holds a credential or waits on a network stays
  outside patterns and is reached through a sink.

### Meaning and execution

The compiler is not trusted. A separately written _plan verifier_ checks each
plan before it is installed: the IR is well typed, every reference has a
permitted origin, pure functions contain no excluded operation, each handler's
declared reads and writes cover its body, and each label derivation is at
least as restrictive as the conservative join of what its function reads.

The IR has one meaning, given by a small reference interpreter. That meaning
includes the record of observations a run makes, not only its result. The
reference interpreter tracks a label beside every value, and one _branch
label_ for each run of a function. The branch label only grows: once a run has
branched on a value, everything it returns, writes, or faults with afterward
carries that value's label, whether or not the branch assigned it. A value
that an untaken arm would have assigned, an early return, and a failed
assertion are therefore all covered. Ending a branch's contribution where the
branch ends is a narrowing, and is admitted like any other optimization below.

An observation is anything a caller can tell apart: a result, a refusal, a
fault and its code, the fuel a run used, a count of rows read or withheld, and
an audit record. Each carries the label of what it depends on, and a caller
who may not read that label receives one uniform refusal in its place.

A static label derivation, a fused pipeline, a pushed-down predicate, or a
shared operator is an optimization. Each is admitted with an argument that it
produces the same observations and decisions as the reference, and is tested
differentially against it. Where no such argument applies, the reference plan
runs.

Two back ends execute the IR to begin with. One turns each function into a
plain JavaScript function, for browsers and for the server; because the
verifier has shown the function closed, it needs no compartment. The other is
the reference interpreter, for replay and for differential testing. The two
are written separately, so that neither repeats the other's mistakes. A native
executor is a third back end, and
[The data plane and native code](#the-data-plane-and-native-code) says where
it goes and when.

Whatever executes functions is entered once per operator for a batch of rows,
over columns. It is never entered once per row across a boundary that copies
the row in and the result out, because that copy then costs more than the
function.

Two tests hold every back end and every optimization to the reference:

- **Paired worlds.** Run a program on two states that differ only in data a
  viewer may not read. Every observation that viewer can make must be the
  same in both.
- **Recomputation.** An evaluator that computes every view from the current
  rows, with no kept state, must agree with the incremental one after every
  event.

### Data

An _entity_ is an identity. Its content is rows of two kinds:

- A **record** is what an owner keeps about an entity, written under the
  owner's authority.
- A **statement** is a row an issuer writes about entities it may not own. It
  belongs to its issuer, is stored in the issuer's space or scope partition,
  carries the issuer's label and integrity, and is keyed by issuer so that two
  issuers making the same claim do not overwrite each other.

A set or a relation between things is a query over statements, not a stored
array. For an invented example, a bakery and a delivery driver each record
that an order belongs on a route. Each writes its own statement, neither needs
write authority on the route, and a reader decides which issuers it accepts.
Backlinks are the inverse query, read from an index the store keeps over every
reference column. An annotation is a statement relation keyed by its subject,
and a joined record keeps the subject's labels on the subject's fields and the
annotator's labels on the annotation's fields.

A query is complete within the collections the reader holds references to.
Holding a reference to an entity does not grant a list of everything that
refers to it. A private statement stays in its issuer's partition and appears
only in the issuer's own joined view.

A reference names one entity or collection and carries rights. It cannot be
made from a string, a number, or a hash. A natural key, such as a topic
number, becomes a reference only through a directory relation that someone
owns. Entity identifiers are derived at commit from a per-space secret, the
creating event, the allocation site, and a logical key, so they are stable
across a retry and cannot be guessed.

Relations keep the three scopes that
[scoped cell instances](../specs/scoped-cell-instances.md) define. Session
rows are held by the client and are not written to the server's durable store.

### Store

A space has one sequencer and one SQLite database, and the engine adds no
storage format of its own. The database holds three things:

- **Rows.** Each relation is a table. The fields a plan selects, orders, or
  joins on are table columns, and so are the row's label identifiers. The
  remaining fields are one packed column in schema order, which is decoded
  without walking a schema. The plan declares the indexes: one for each key a
  view selects or orders on, each led by the label class, and one inverse
  index for each reference column.
- **The batch log.** One record per batch: its events, each event's outcome,
  and the prior value of each row it changed. Undo, catch-up, and replay read
  prior values from here, so there is no second table of superseded rows.
  Records older than the retention window are removed.
- **Small tables**: the change index, interned labels and atoms, policies,
  plans, instances, and checkpoints of views that are costly to rebuild.

A row is written once per commit, in its table. SQLite maintains the indexes.

A read is served in one of three ways, by the state of what it reads:

| What is read | Served from | Work |
| --- | --- | --- |
| A maintained view | An ordered structure in memory | The rows returned |
| A relation a handler or a join uses | The memory image: arrays per column, loaded per relation | One pass over the rows, in memory |
| A window or a lookup in a space that has nothing loaded | An index in SQLite | The rows returned, plus the index pages on the way |

In the third case SQL chooses rows only: which rows, in what order, and how
many. It evaluates no function of the plan. The chosen rows are handed to the
executor, so a function has one implementation whichever way its rows were
found. Indexed columns use byte order, which is the order of the pinned
library, so SQL and the executor agree on every sort.

The memory image exists for handlers and joins, where a reference column
resolves to its target row without a keyed lookup. It is loaded one relation
at a time, the first time a handler or a join needs that relation, and a
relation nobody reads is dropped. A read that an index can answer does not
load it.

A client sends an event. The sequencer appends it and runs its handler against
current state, so there is no read set to validate and no commit is rolled
back for a conflict. Writes to different rows or columns both apply, and
writes to the same column apply in log order. A shared allocator is a row the
handler increments. A handler that must not overwrite a value the person did
not see states a guard on the row version its event carries.

The sequencer takes every event that is queued when it becomes free as one
_batch_. The handlers run one after another, each against the state its
predecessors left. The operators then run once over the batch's combined
delta. The batch's log record, its changed rows, its change-index entries, and
its policy records are written in one database transaction with one sync,
shared and per-user rows together. Each event keeps its own outcome, and its
acknowledgment is sent after the sync. A batch is an optimization under the
rule in [Meaning and execution](#meaning-and-execution): its rows, labels,
refusals, and rule firings are those of the same events committed one at a
time.

Operator state is not written at commit. A count or a sum that has to be
readable from a space with nothing loaded is the exception: it is kept as rows
of a derived relation, keyed by group and by label class, and the commit
applies the batch's delta to it in the same transaction. Whether an aggregate
is kept that way or recomputed is decided per view by the size of its input.

A read does not pass through the sequencer. It runs against a snapshot at a
stated position, on whichever thread asks.

When a space parks, it writes a checkpoint for each view that an index cannot
answer, with its position, and closes its file. Waking it reads its head
position and the pages the request needs. The server keeps a directory,
outside any space, of each parked space's next scheduled rule and of the
spaces whose commits its rules watch, so a rule can come due in a space that
has nothing in memory.

Three things are left out until a measurement asks for them: a hash chain over
rows or batches, which belongs to the verifiable log in the last phase; a
write-behind image, in which only the log is synced and tables follow later;
and a storage engine other than SQLite. The disk layout is judged by four
targets only: the durable commit, the wake from disk, the read of 100 parked
spaces, and recovery. Every other target is decided in memory.

### The data plane and native code

The server is divided by what a part does, and the division is the same
whatever language a part is written in.

- The **data plane** holds rows, the memory image, and indexes. It commits
  batches, evaluates operators over columns, runs lowered functions, and
  compares label identifiers.
- The **control plane** decides policy, compiles and verifies plans, runs
  legacy nodes, and handles transport and effects.

The control plane enters the data plane once per batch, per commit, or per
read, and never once per row. Policy reaches the data plane as a table: for
each pair of label identifiers in use, whether the first may flow to the
second, and what their join is. A pair the table does not hold stops the
operation and is put to the control plane. It has no default.

Both planes start in TypeScript. The data plane is the part that may move to
Rust, as a native library loaded into the server process. It is not
WebAssembly on the server, because a native library can share memory between
threads, call SQLite directly, and keep its rows outside the garbage-collected
heap. Three costs make it likely to move:

- A handler that authors write allocates, and a garbage collection pause is
  longer than several of the server budgets at the 95th percentile.
- Two spaces on different threads cannot read each other's column arrays in
  JavaScript without shared buffers.
- Reading rows through the SQLite binding costs about a microsecond per row.

The control plane stays in TypeScript. Policy decisions are code held to the
specification by
[the correspondence procedure](../development/cfc-spec-correspondence.md), and
a second implementation of them would be new trusted code. A legacy node needs
a JavaScript engine. The browser keeps the JavaScript back end in either case.

A part of the data plane moves when two things are true: its counts of work
are as designed, and the same operation written by hand in JavaScript still
misses its target at the median or at the 95th percentile. Until then a faster
language would only hide a mistake in structure. A native part is one more
back end under [Meaning and execution](#meaning-and-execution): the reference
interpreter defines what it must do, and the two tests there apply to it.

### Labels

A label is an interned identifier. Confidentiality classes, which are few, are
interned apart from per-row integrity and provenance records, which are many
and are reclaimed when their row is overwritten. An expiry time is kept beside
the label and not inside it, so a sliding expiry creates no new label. The
components the specification distinguishes in §8.12.8 have separate places in
the row header: declared, derived, link-carried, and existence. Joins and
checks are memoized by identifier, and a memo entry is keyed on the policy and
grant positions it was computed at, so a revocation invalidates it.

Label identifiers are local to a space. The dictionary that maps them to their
atoms is stored in the space's database, and a row that crosses to another
space or server is given the receiver's identifiers through that dictionary.
The ceiling of a sink is a property of the sink and is checked at the
boundary. It is not interned as a class, because classes would otherwise
multiply with every combination of viewers.

Checks run in four places: at compile time where both operands are static, at
commit for each written row, at delivery for each row sent to a session, and
at each consumption point for exchange rules, which never change a stored
label.

The cost of a commit check depends on the number of distinct labels in the
commit and not on the number of rows. Reads are grouped by label identifier as
they happen, a written row takes its label from its handler's derivation, and
each distinct pair of source and destination label is one memoized lookup.
Where a derivation is static, the pairs are known before the handler runs. An
integrity floor is checked against the class of record a write site produces,
which the plan fixes, and not against each row's record.

### Sharing work across viewers

A clearance filter does not commute with every operator. Filtering after a
left join, a sort with a limit, or a distinct can hide a public row or return
a short page.

| Operator | May be computed once and filtered per viewer |
| --- | --- |
| Filter, map, inner join | Yes |
| Left join | No. The missing-match case is decided per viewer. |
| Sort with a limit | No. The order is shared as one index per label class. A viewer's window merges the classes it may read, so its cost is the window size times the number of classes and does not grow with hidden rows. |
| Distinct | No. It is evaluated over the rows a viewer may see. |
| Aggregate | No, unless every contributor is readable by the whole audience. Partial results are kept per label class and a viewer's result combines the classes it may read. Sums are over integers or fixed-point values, so adding and removing a contribution is exact. |

Row-set reads fail by default when a contributor is withheld, as §8.17
requires. Dropping withheld rows is a declared, policy-permitted, audited
`skip`, and its result carries the join of the rows that did contribute. The
permission is declared on the relation's schema, and a request cannot widen
it. The audit record of a `skip`, and any count of withheld rows, go to the
audit log and are not returned to the viewer. An aggregate keeps its
contributors' labels with their multiplicities, so removing the last
contributor that carried a clause removes the clause.

A statement whose existence is confidential is stored in its issuer's
partition, so one member cannot make a shared read fail for everyone by adding
a private row to it.

Sharing starts conservative: one operator instance serves two viewers only
when their scope, capabilities, trust context, and source version give the
same labeled output. Wider sharing is an optimization under the rule in
[Meaning and execution](#meaning-and-execution).

### Derived values and demand

A value is logged if and only if it could not be recomputed from earlier log
entries. A person's gesture, a model's response, a fetched page, and a clock
tick are inputs. A filter, a tally, a formatted string, and a view are not. A
value an interface promises to keep as it was, such as an invoice as issued,
is written by a handler and is therefore an input.

The first evaluator computes a view from the current rows and keeps nothing.
It is the definition of every view, the oracle for every other evaluator, and
the way a view runs until its operators have an incremental form. Over the
memory image it costs tens of nanoseconds per row for a filter and a window,
so a relation of a few thousand rows needs nothing more. Before it runs, the
plan is reordered where that is provably the same: a window whose order key is
a stored column is taken before the map, so the map runs on the rows returned
and not on every row.

Incremental maintenance is added per operator, where the count of work would
otherwise grow with the relation: a window over a large relation, a group
aggregate, a count of backlinks, and a join on a key.

Operator state is a cache that can be deleted at any time, and a view is in
one of three states. A _maintained_ view has a consumer and is updated by
deltas at each commit. Its output is kept as state, per label class and not
per viewer, and its subscribers are sent the changes to that output and never
the whole result. Reading it after a write, or as a new viewer of a class that
is already served, costs what a repeated read costs. A _parked_ view has no
consumer: writes do not touch it, and it keeps its state and the position it
was computed at. A _cold_ view keeps nothing.

Reading a parked view compares its recorded position with the current position
of each input, which is one comparison per input. If they are equal, the
stored result is returned. If not, the view reads the entries after its
position from the change index. That index is ordered by relation, then by the
keys a view selects on, then by position, so a view finds the changes in its
own key range by a seek, and its work is proportional to those changes and not
to the commits made since. When the index no longer reaches back to the view's
position, the view is recomputed.

Reading a cold view once runs the query as one fused pass over rows, in
memory if the relation is loaded and through an index if it is not. It
registers no subscription, writes nothing, and keeps no state after it
returns.

Demand is a subscription to a query with a cursor. A new subscription pins a
snapshot and its log position together and applies later entries in order, so
no change falls between the snapshot and the stream. A view that depends on
the date, a time zone, an expiry, or another space's state records those in
the position it compares, because such a view can change without a local
write.

### Rules

Work that must happen while nobody is looking is a declared _rule_: a trigger
query, a handler, a principal it runs as, and a budget. At commit the executor
tests written rows against the rule predicates on those relations. The
principal's access is checked at each firing. A rule's event carries the label
of everything that triggered it, including triggers that later canceled within
a coalescing window. Budgets are kept per rule and per label class, so secret
firings cannot starve public ones.

A rule declares whether it fires for every occurrence or for the latest state.
Within a batch, the first kind is tested against each event's writes and the
second against the batch's combined delta. A rule's event is internal: it
enters its space's sequencer as soon as the commit that triggered it is
durable. A trigger query may read another space, as
[Across spaces and servers](#across-spaces-and-servers) describes.

### Across spaces and servers

A plan reads another space through a reference backed by a grant. The query is
the same whether the other space is on the same server or on another one. What
differs is where the rows come from.

**On one server.** A query reads the other space's rows from a snapshot at a
stated position, under the reader's own principal and grant. It puts no event
in the other space's sequencer and serializes no rows between the two spaces.
The label check is the reader's ordinary delivery check. A query over many
spaces issues its reads in parallel, and a read of a space parked on disk uses
the wake path in [Store](#store).

A rule fired by a commit in another space is two durable commits. Run one
after the other they take two syncs, which is the whole of that target, so
Phase 0 also measures overlapping them. The second space runs on the first's
sequenced commit before it is synced, its own commit record names that
dependency, nothing from either is released until both are synced, and
recovery discards a commit whose dependency did not survive. Neither commit
was acknowledged, so discarding it reverts nothing a reader was given.

**On another server.** Three mechanisms cover the targets.

- A _mirror_ is a copy, on the reading server, of a projection that a remote
  space exports to a grant holder. The remote server pushes each committed
  delta with its rows and labels, so applying one needs no call back. The
  mirror is valid while a _lease_ on the grant is current, and the remote
  server extends the lease with each push or heartbeat. A read against a valid
  mirror is local. When the lease lapses the mirror returns nothing until it
  is renewed.
- A _remote stage_ is the part of a query that a remote server evaluates. The
  planner gives a query at most one. It sends each remote server one request
  covering all of that server's spaces, every request leaves together, and the
  reader joins the results. A later hop whose target is known only from a
  result on a different remote server would need a second round trip, so the
  reader has to hold the reference columns for that hop already, in a mirror.
  The number of sequential round trips between servers that a query can take
  is computed from its plan and stated in its interface.
- A _freshness fence_ is for a commit whose admission depends on remote state
  being current, such as a grant not having been revoked. Before it commits,
  the sequencer sends each remote authority the positions it relied on, all
  together, and commits only if each confirms that nothing it relied on has
  changed. This is one round trip however many authorities there are. A read
  for display takes no fence. A commit that spends authority does.

A revocation in the source space takes effect on a mirror when the reading
server acknowledges it or when the lease expires, whichever comes first, so
the lease length bounds how long a revoked reader can still be shown mirrored
rows. A subscription also tells the source that the reader is interested,
which is a flow from the reader to the source. Both are listed under
[Specification rulings needed](#specification-rulings-needed).

A mirror can also be kept between two spaces on one server, where it turns a
read of many spaces into one local read at the cost of maintenance on every
source commit. The starting point on one server is direct snapshot reads, with
a mirror added where measurement requires it.

### Views and the first screen

JSX compiles to a template: a static element tree with numbered holes, regions
that switch between sub-templates, lists keyed by row, and event bindings that
name a verb. A mounted view is a template, a binding, and one subscription per
visible query. The server sends rows and then deltas, and the client applies
each delta to the element that holds the hole. A list subscribes to a window,
and scrolling moves the window. Existing `cf-*` components bind to holes
through handles that keep their debounce and input-method behavior.

With an open connection the cold-open budget leaves about 200 ms for the
server and the client together, so the server can do substantial work at open.
Which side does what is a measured choice, and Phase 0 compares these:

| Option | The server at open | The client at open | Cost elsewhere |
| --- | --- | --- | --- |
| Compute on open | Wakes the space, evaluates the first-screen queries through indexes for this viewer, and sends templates and rows | Instantiates templates and fills holes | None. Nothing is stored. |
| Resolved first frame | As above, and also evaluates the per-user and per-session stages and fills the templates | Displays the frame, then takes over the session stage | The server runs the client's stage once per open |
| Stored first screen | Reads first-screen rows kept per audience class | Instantiates templates and fills holes | Maintenance at write or park time, storage, and invalidation |
| Warm ahead | Starts waking the spaces a first screen links to before they are opened | Nothing extra | Work for opens that do not happen |

The starting point is to compute on open and send a resolved first frame,
because it stores nothing and needs no invalidation. A first screen is stored
only where measurement shows computing it exceeds the server's share of the
budget. Every option keeps the same bounds: one response, work proportional to
the visible window, and no dependence on history.

Values from other spaces, such as author badges, follow the same choice. The
server may read them at open, in parallel and under a deadline: directly when
the other spaces are on the same server, and from a mirror or in one round
trip when they are not, as
[Across spaces and servers](#across-spaces-and-servers) describes. It may also
display the value the reading space last recorded as an input and correct it
when the other space responds.

### Trusted actions

A reviewed surface is a template hash and an action node within it, endorsed
by a trust statement over the hash. The template declares the action's
_disclosure set_: the bindings a person must have seen for the action to mean
what the surface says.

The first implementation follows the specification as written (§6, §18.4): the
server materializes a canonical labeled review tree at a specific version,
computes the snapshot digest over that tree, and verifies a gesture bound to
it. This is the one case in which a rendered tree is stored.

Whatever the mechanism:

- The server builds the action's arguments from the template's bindings and
  its own state. It accepts no client value for anything bound to rows.
- Authorization, grants, and labels are evaluated at commit against current
  state.
- A change to a reviewed binding after the cited version refuses the action
  and returns the new value. A change outside the disclosure set does not.
- An action whose policy requires it is confirmed in a surface the shell draws
  outside any pattern's box.

What a server cannot establish is stated to policy as a lower assurance level:
that the values were drawn as specified, that nothing covered them, and that a
person made the gesture. A platform authenticator proves presence and nothing
about what was displayed.

### Effects

An effect request is a row, and its response is a later input. A request
leaves only from committed state. The order is: reserve an attempt bound to
the endpoint, payload digest, authorization, and idempotency key; verify again
at dispatch; send; write the create-only egress record; clear the outbox
entry. The record can understate and never overstate, as §8.10.7 requires. A
send with an unknown outcome at a sink without idempotency stays fenced for
reconciliation.

Model token streams go to the cleared viewer's display without waking pattern
code and without a commit per token. The settled turn is one input.

### Timing

Pattern code observes converged values and nothing else. It has no clock, its
cost is fuel, and fuel is a function of its inputs. A handler reads the time
of its event coarsened to one second. Scheduling does not depend on labels,
and each scope partition has its own sequence numbers.

The latency targets fix one choice. Row deltas to viewers cleared to see them
are released on a tick of about one frame. Shaping to a sustained rate, which
[the timing side-channel requirements](../specs/sandboxing/TIMING_SIDE_CHANNELS.md)
describe for today's runtime, applies only to input that wakes pattern code,
and within that only to the input named below. A release sent at the first
tick after its wave completes reveals at most log2(1 + _W_/_t_) bits, where
_W_ is the wave's budget in real time and _t_ is the tick. A sink that can
receive, in one wave, data whose label does not flow to it may be given a
fixed delay instead, and whether it is given one is decided from the plan
alone.

The server targets fix two more choices. First, a rule fired by a commit is an
internal event and is not shaped, as internal and relayed sends are not shaped
today, so a rule in one space follows a commit in another without waiting for
a tick. Second, an event made by a person's own gesture is delivered as it
arrives, however many arrive at one pattern together. Today's requirement
gives each pattern an allowance of about ten input events and then one
delivery per second, which would hold ninety of a hundred concurrent events
until the next one-second window. That delay is not kept. A person's gestures
have limited precision, so they make a poor reference clock, and the risk that
remains is accepted. A handler also cannot wait, reads only its event's coarse
time, which is fixed when the event is created, and uses fuel determined by
its inputs, so the number of events it sees in one coarse second does not
depend on how long any computation took.

The acceptance covers gestures and nothing else, so three things follow:

- Input that a machine paces stays capped: key autorepeat, a stream of
  pointer positions, and events from a guest frame. The size of that cap is
  open.
- A server cannot tell a gesture from an event a modified client sends on a
  schedule. It can bound how many events one principal sends to one pattern
  per second, at a rate a person can reach, and it holds what exceeds that
  bound.
- Several principals acting together can still interleave their events into
  a faster stream than one of them could send. This is part of the accepted
  risk.

### Policy state, undo, branches, and recovery

Grants, revocations, the access-control list, consumed claims, attempt and
egress records form a _monotone plane_. No mechanism reverts it. Every change
to ordinary data is a new write that passes current policy.

| Mechanism | What it does |
| --- | --- |
| Abort | A handler that refuses writes nothing. The log keeps the input and its outcome. |
| Client rollback | The client keeps authoritative rows and a list of pending events. On a result it drops the event and recomputes. A dependent event names the pending events it observed and is canceled if one is refused. |
| Undo and redo | A new event by the person undoing. A column is restored only if it still holds what the original event wrote. Integrity that was bound to the earlier value or its provenance is not restored. |
| Branch and merge | A copy-on-write overlay with its own log. Its effects do not send. Merging replays its events on the main line through the ordinary commit path. |
| Recovery | A new input that writes ordinary rows back to their values at an earlier position, under the join of their old label and the location's current declared label. |

### Evolution

A field's identifier is permanent and never reused. An additive change
rewrites nothing. A transforming change carries a migration function, which is
a pure function subject to the same label derivation as any computation, so it
cannot launder a label. It runs as logged batches followed by one cutover
input, so indexes and the state a verifier checks do not depend on which rows
happened to be read. A declared label may only tighten. Raising a required
integrity floor is never a metadata-only change: existing rows are verified by
a migration or checked at each read.

Because both versions of a plan are static, compatibility of verbs and
exported relations is computed by comparing them, which makes the promises in
[Designing verbs so they can change](verb-evolution.md) a check at
installation.

### Coexistence

A space is on one engine, recorded by a one-way mark. One pattern source
compiles for both engines. Links cross engines through a gateway in which a
row appears to a legacy reader as a document with a label envelope, and a
legacy document appears to the new engine as a row of an opaque relation. A
space migrates offline on a copy, following
[the rehearsal procedure](../development/space-clone-rehearsal.md).

Three cases need care. A pattern-owned SQLite table commits atomically with
cell writes ([SQLite builtin](../specs/sqlite-builtin/README.md)), so the
whole group moves together or stays. A legacy caller holding a handle to a
derived value must still read what that interface promised. History that
cannot be verified is imported under a named trust assumption, with its
original bytes kept.

## Specification rulings needed

Under [the correspondence procedure](../development/cfc-spec-correspondence.md)
most of this plan is host arrangement or conforming implementation. These
items are, or may be, semantic gaps. None is assumed in Phase 0.

| Item | Why it needs a ruling |
| --- | --- |
| The plan verifier as the trusted component for flow precision | §8.9.1 requires the component asserting a label narrower than the conservative join to be trusted |
| Labels on rows and columns in place of paths in a document | The envelope of §4.6.4 is defined over paths |
| Statements, acceptance rules, and private statements kept in the issuer's partition | §8.5 and §8.17 cover collections and row-set reads, not a set formed across issuers and partitions. A reader's permission is not inferred from where a row is stored. |
| Fields of a joined annotation keeping separate labels | The claim that a subject's integrity is unaffected needs to follow from §8.6 |
| A rule's event carrying its trigger's label | Flow-path confidentiality applied to a state-triggered event |
| Undo, recovery, and merge as fresh writes | The reading here, that a restored value is a new write under the join of its old label and the location's declared label, is an inference from the store monotonicity rules of §8.12 and has to be confirmed against them |
| Declared-policy changes that are local to a branch | A rehearsal needs to test a tightened policy without changing the main line, while revocations and consumed claims stay global |
| Verifying a trusted action by recomputing its disclosure set | §6 and §18.4 specify retrieving a render snapshot |
| Release on a frame tick to cleared viewers | The specification puts timing outside the label model, and the timing requirements describe shaping per event |
| Delivering a person's gestures without a per-pattern cap, and rule wakes that are not shaped | The timing requirements cap a pattern's sustained input deliveries at about one per second after an allowance of about ten. The decision in [Timing](#timing) replaces that cap, for gestures, with a bound per principal, and the requirements are changed to say so when the engine implements it. |
| A mirror of another space's rows, held under a lease | A revocation reaches a mirror at acknowledgment or at lease expiry. What a read for display may rely on in that interval, and what a commit must verify again, has to be stated. |
| A cross-space subscription as a flow to the source | The source learns that the reader is interested, and when |
| Guest frames and legacy nodes as opaque functions | An output label equal to the join of everything delivered so far |

## Phase 0: the experiment that decides

Phase 0 builds no compiler, no storage engine, and no native executor. It
runs hand-written plans over SQLite tables, a memory image, an evaluator, and
a template renderer, in TypeScript and outside the product's code paths,
against current `main`. Rust is written only for the floors and for the check
on constant factors that the gate describes.

The items below are done in the order listed, apart from the census, which
runs alongside. A workload is started when the one before it holds its
targets in the real harness, and the two tests in
[Meaning and execution](#meaning-and-execution) pass for a workload before any
latency is reported for it. Within a workload, the evaluator that recomputes
comes first, and an operator is given an incremental form only when a count of
work or a target requires it.

- [ ] **Controls.** Confirm that
      [the vote-burst benchmark](../../patterns/integration/lunch-poll-vote-burst.bench.ts)
      runs at ten voters and ten options with server execution on, and fix it
      if it does not. Add an
      injected 50 ms round trip, enforced access control, a file-backed store,
      and a parked start to
      [the harness](../../patterns/integration/multi-runtime-harness.ts).
      Record `main` under those conditions for each scenario in
      [Targets](#targets), at one commit, as a record under `docs/history/`.
      For [Server targets](#server-targets), record `main` for each operation
      it has a counterpart for, and list the operations it has none for. Name
      the reference server hardware and the sync call, and confirm that the
      call reaches stable media.
- [ ] **Floors.** For each read and write in [Targets](#targets), the same
      operation written by hand with no engine: an indexed query in SQLite, a
      pass over column arrays in memory, and one transaction with one sync.
      Each is written twice, in JavaScript and in Rust, and run to a median
      and a 95th percentile, once without allocating and once allocating as a
      handler would. Every figure the engine reports is shown beside its
      floor, and an engine figure more than a few times its floor is
      investigated before anything is built on it. The difference between the
      two languages' floors, per target, is the evidence for which parts of
      the data plane move to Rust.
- [ ] **Census.** A checker built on the existing transformer reports, for
      every reactive callback and handler that `deno task cfcheck` compiles,
      whether it lowers to the IR, and the reason when it does not. It runs
      the lowering and reports what the lowering produced; a callback counts
      as lowered only if no part of it was replaced or left out. It needs no
      engine and starts at once.
- [ ] **One vote.** A cast and a recast in Lunch Poll, with the keyed vote,
      the tally and its labels, and three viewers in browsers. This covers the
      four shared-edit targets. The paired-worlds test starts here, with a
      handler that returns early on a comparison with a field the caller may
      not read, one that assigns in only one arm of such a branch, and one
      that asserts on it.
- [ ] **A room.** Opening a FabriChat room and sending a message, at 30 and
      120 messages. Message rows own state and embed sub-patterns, which is
      the hardest case for per-row sub-plans. This covers the cold-open target
      and the first-load options in
      [Views and the first screen](#views-and-the-first-screen).
- [ ] **A Home.** First-time creation and a cold open, which cover
      instantiation as row writes and values from other spaces.
- [ ] **A board.** Creating a topic and loading a board at 100, 1,000, and
      10,000 topics, with a private backlink and two concurrent creates.
- [ ] **Server operations.** One benchmark for each row of the first two
      tables in [Server targets](#server-targets), run in one process with no
      client. Each reports its latency and its counts: rows read, pages read,
      syncs, and bytes retained after it returns. Each runs with 100, 1,000,
      and 10,000 rows of unrelated history. The burst aims all hundred
      events at one pattern, ten from each of ten principals. A second run,
      in which one principal sends on a fixed schedule faster than a person
      can, confirms that the bound in [Timing](#timing) holds the excess.
- [ ] **Many spaces.** A join across two spaces; a rule in one space fired by
      a commit in another, with the two syncs in sequence and overlapped; and
      a read of 100 spaces, in memory and parked on disk, by direct reads and
      through a mirror.
- [ ] **Two servers.** Two server processes with an injected 50 ms round trip
      between them: a mirror under a lease, a pushed delta that fires a rule,
      a read across 20 remote spaces, a fenced commit, and a revocation
      racing each of these. Each reports its count of sequential round trips
      between servers.
- [ ] **Attribution.** For each workload, measure indexed rows alone, then
      with incremental operators, then with labels enforced, so the gain is
      attributed to a cause.
- [ ] **Recovery.** Commit with an effect request outstanding, lose the
      acknowledgment, restart, and reconnect a client with a dependent pending
      event.

**The oracle.** Two references, on one recorded sequence of events per
workload. An independent evaluator that recomputes everything from scratch
must agree with the incremental one on every viewer's values, order, labels,
and refusals, across insert, delete, relabel, revoke, expiry, a date change,
and restart. A batch must agree with the same events committed one at a time,
and a mirror with a direct read at the same position. Current `main` must
agree on every exported output and rendered text. A label that differs from
`main`'s in either direction is listed with a verdict grounded in the
specification; a more restrictive label is not accepted without one.

**Measurement.** Alternate arms on one machine, as
[the performance investigation skill](../../skills/perf-investigation/SKILL.md)
prescribes. Report every target, the counts of work for each server operation,
rows and bytes written per event, bytes sent per viewer, and heap per instance
and per session, each against collection size. These rules apply to every
figure:

- A read is reported three times: the first read, the read after a write, and
  the first read by another viewer. A repeated identical read is a fourth row
  and is labeled as one.
- A delay is injected on a socket between processes. No constant is added to a
  measured time.
- Round trips, rows read, pages read, and syncs are counted by instrumenting
  the transport and the store. The code under test does not report its own
  counts.
- A 95th percentile is taken from at least 300 samples.
- A figure that ends at a screen is taken in a browser.
- One script produces the whole results table at one commit. No figure is
  copied by hand into a document.
- Results are written to a record under `docs/history/`, which says for each
  figure what it exercises and what it leaves out. This document holds the
  targets and not the results.

**The gate.** Later phases start only if all of these hold:

- both oracles agree on every workload, and the paired-worlds test finds no
  observation that differs;
- for every read target, the read after a write and another viewer's first
  read hold it as well as the repeated read does;
- every target in [Targets](#targets), end to end and on the server, holds at
  median and at the 95th percentile, under the stated conditions;
- each target holds as unrelated history grows by a factor of ten and of one
  hundred with the visible window fixed;
- each server operation's counts of work are the same at 100 and at 10,000
  rows of unrelated history;
- rows written per event equal the handler's own writes plus one log record;
- a relation with no consumer and no rule costs nothing per write;
- the census finds that at most a tenth of reactive callbacks and handlers
  need a legacy node.

A server target can be missed on the TypeScript prototype while its counts of
work are as designed. That miss is a constant factor, and the floors say
whether Rust removes it. The part of the data plane concerned is then built
in Rust and measured before the gate is judged, and a target that holds only
in that build moves that part into Phase 2.

If indexed rows alone account for most of the gain, that part is carried
forward and the compiler, the store, and the renderer are evaluated
separately. Missing the gate is a result: it is recorded under
`docs/history/development/performance/`, and this document is revised or
archived.

## Later phases

Each phase ends in something that runs and is measured against the targets.

- [ ] **Phase 1: the language.** Specify the IR and its pinned operation
      library. Write the reference interpreter and the plan verifier. Add a
      back end to the existing transformer that emits plans, with a legacy
      node for whatever it cannot lower. A construct the back end does not
      lower becomes a legacy node that runs, or a compile error; it is never
      replaced with a placeholder, and a test over every pattern in the tree
      asserts that. A plan's hash covers what executes and excludes its file
      name and diagnostics, and the runtime recomputes it on load. File the
      rulings above. Criterion: every pattern test passes with functions and
      handlers executed from plans, on the current store.
- [ ] **Phase 2: the store and the executor**, with labels enforced from the
      first commit. Rows, the memory image, the sequencer and its batches,
      incremental operators, demand, rules, and reads across spaces on one
      server, for spaces created on the new engine. Criterion: the Phase 0
      workloads run from compiled plans and hold the gate, including the
      server targets within one space, on demand, and across spaces on one
      server.
- [ ] **Phase 3: views.** Templates, the delta protocol, the first-load
      option Phase 0 selected, bindings for existing components, and trusted
      actions. Criterion: the end-to-end targets hold in a browser, and a
      modified client's arguments to a reviewed surface are refused.
- [ ] **Phase 4: across servers.** Mirrors and leases, pushed deltas, remote
      stages, and the freshness fence. Criterion: the targets across servers
      hold between two deployed servers, and a revocation racing a mirrored
      read, a pushed delta, and a fenced commit ends as the rulings require.
- [ ] **Phase 5: lifecycle.** Branches, undo, recovery, upgrades, and
      migrations. Criterion: an upgrade with a transforming migration is
      rehearsed on a branch of a populated space and merged.
- [ ] **Phase 6: coexistence and migration.** The gateway and offline
      migration. Before any production write: revoke at prepare and at
      dispatch, crash before and after the egress record, and restore a
      backup older than an acknowledged revocation, each ending in at most one
      logical effect and no newly usable grant.
- [ ] **Phase 7: the verifiable log.** Checkpoints with state roots, receipts
      as log records, a replay verifier built on the reference interpreter,
      and witnesses for freshness, as
      [verifiable execution](../specs/verifiable-execution/README.md)
      describes.
- [ ] **A native data plane**, part by part, as
      [The data plane and native code](#the-data-plane-and-native-code)
      describes: in Phase 2 for the parts the Phase 0 gate required, and
      otherwise when measurement after Phase 3 shows the data plane's own
      overhead dominating. The control plane does not move.

## Risks and open questions

- **Per-row sub-plans with their own state and handlers** are the hardest
  case for the plan format, and Phase 0 includes them for that reason.
- **The 95th percentile on one sequencer.** A handler queued behind another on
  the same space, or behind another space on the same thread, spends the whole
  budget, and the server targets leave less than a millisecond of it. Fuel
  bounds a handler, and reads do not queue behind writes. How spaces are
  assigned to threads, and how one space's load is kept from another's
  latency, is not designed here.
- **Sub-millisecond targets on a JavaScript executor.** A garbage collection
  pause is longer than several of the server budgets, so the paths they cover
  have to allocate almost nothing. An operator over columns can be written
  that way. A handler that an author wrote cannot be relied on to, so handler
  execution is the most likely part to need native code, followed by the
  two-hop join and the wide commit check, which allow about 100 ns per item.
- **Two languages in one process.** A native data plane adds a build, a
  toolchain to pin, and a boundary to keep narrow. A crash in it takes the
  server process down, and a function implemented on both sides can drift,
  which the recomputation test has to catch.
- **Reading another space's memory image from another thread.** A JavaScript
  worker cannot read another worker's arrays unless they are in shared
  memory. The choices are shared column arrays, placing spaces that read each
  other on one thread, reading through a second SQLite connection, or a
  native data plane that holds every space's image, and the 0.3 ms join across
  two spaces decides among them.
- **Sync time.** The durable targets depend on storage that syncs in about a
  millisecond. A developer's laptop may take several times that, so those
  targets are judged on the reference hardware only. On macOS a sync does not
  reach stable media unless SQLite's `fullfsync` is on, so a figure taken
  there without it is not a durable figure.
- **Loading a relation.** Reading rows through the SQLite binding costs about
  a microsecond per row, so loading 10,000 rows takes most of the budget for a
  wake from disk. A handler or a join that needs a large relation in a parked
  space may need the relation stored in chunks, or the wake to load only the
  rows its keys reach.
- **Indexes per label class.** Leading each index with the label class makes a
  viewer's window cost the window size times the number of classes it may
  read. A relation in which every row has its own class loses that bound.
- **Selection in SQL.** Choosing rows by an index is a second implementation
  of filtering and ordering. It is limited to comparisons on stored columns in
  byte order, and the recomputation test covers it like any other evaluator.
- **The lease window.** A shorter lease narrows the interval in which a
  revoked reader is still shown mirrored rows, and costs more heartbeats and
  more reads that find the mirror lapsed.
- **Round trips a plan cannot bound.** A walk whose next server is known only
  from the previous server's result takes one round trip per hop unless the
  reader mirrors the reference columns. How many existing cross-space reads
  have that shape is not measured.
- **Viewers that share nothing.** When every row's label derives from its own
  data, each viewer's first screen and each `skip` aggregate is computed per
  viewer.
- **Other spaces at open.** Reading author badges from many parked spaces
  inside one cold open depends on waking each of them cheaply.
- **Gestures as a clock.** Gestures are delivered without a per-pattern cap,
  on the judgment that a person's timing is too imprecise to serve as a
  reference clock. A modified client, or several principals acting together,
  can supply a more regular stream than one person can, up to the bound per
  principal. What rate that bound allows, and how large the cap on
  machine-paced input is, are not decided.
- **The cost of a frame tick.** Releasing to cleared viewers each frame gives
  a weaker timing bound than shaping per second, and the ruling may attach
  conditions.
- **Determinism of the JavaScript back end.** Number formatting, sorting,
  string comparison, and regular expressions go through the pinned library,
  and differential testing against the reference interpreter is the control.
- **Template styling.** Confining a template to its box restricts style. How
  much of today's free-form `style` use that removes is not measured.
- **Retention.** How long batch records are kept bounds undo, recovery, and
  resync by delta.
- **Two engines for the length of the transition.** Every runtime feature
  added in that time is added twice or confined to one side.
