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
inputs, and rendering from templates. One engine, written in Rust, runs those
plans on the server and in the browser, and existing patterns are rewritten
for it where they use something its language leaves out.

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

### What an author writes

Authors write TypeScript and JSX, checked by the ordinary TypeScript compiler.
Most of how a pattern reads stays as it is:

- a pattern is a function of its inputs that returns its outputs, its verbs,
  and a view;
- a handler is a function of an event and of handles to state, with ordinary
  records, arrays, and loops in its body;
- a view is JSX, with the existing components and their bindings;
- a sub-pattern is applied per row by mapping over rows;
- state has one of the three scopes: space, user, or session.

Four rules decide what the surface looks like.

**Use what JavaScript and TypeScript already have.** Types declare things: a
row type is an interface, a field typed as another row type is a reference to
that row, a collection is an array type, and a scope, a default, or a label is
a type wrapped around a field's type. Code uses the standard library:
`title.trim()`, `Math.max`, `rows.filter(...)`, `rows.find(...)`,
`rows.toSorted(...).slice(0, 50)`, `rows.push(...)`. The compiler maps each
standard method it supports to the pinned operation library, and a method it
does not support is a compile error. A name is added to the language only
where JavaScript has nothing for the job: a statement and its issuer, removing
a row from a collection by identity, a reference into another space, and
labels.

**The source means what it means as JavaScript.** A derived value is an
ordinary expression over collections, and its value is what that expression
gives when run over arrays of the rows the viewer may read. The engine may
evaluate it another way: a `filter` on a field becomes an index lookup, a
count of a filtered collection inside a `map` becomes a maintained aggregate,
and a sort followed by a slice becomes a window. Those are optimizations, and
a derived value the compiler cannot give such a form is recomputed. The
compiler reports where that happens over a collection without a bound, so the
cost is visible to the author.

**The system mints identity.** Every row has an opaque identifier that the
system mints and that cannot be forged or guessed, as [Data](#data) describes.
An author declares no key field and builds no key, and a value that a person
or a client can type is never an identity. A handler reaches a row through a
reference it was given, or by finding it among rows it may read. "At most one
rating per taster per flavor" is kept by the handler that looks before it
writes, which is safe because a space's handlers run one at a time. The
compiler turns that lookup into an index.

**Every value has a static type.** The language is strictly typed, so that a
function can later be compiled to WebAssembly or machine code and not only
interpreted. The compiler can lay out every value a function touches.
`number` is a JavaScript number. A 64-bit integer is a `bigint` with a stated
bound, and a decimal is a library type with explicit rounding, so each numeric
type has one representation and a mixed operation needs a conversion. `any`, a
type the checker cannot resolve, and an unchecked cast are compile errors. A
value from outside is decoded against a type where it enters, or kept as an
opaque value that holds no reference and that no query selects on. An absent
row, a field that holds no value, and a field left out of an update are three
different things, and the types keep them apart.

An invented example shows the shape. A bakery asks its tasters which flavors
to make. Each taster rates each flavor at most once, and rating a flavor the
same way twice withdraws the rating. The added names (`Statement`, `remove`)
are placeholders that the language survey settles.

```tsx
// Shown for illustration only.
interface Flavor { name: string }
type Mark = "yes" | "maybe" | "no";

// A statement: the system records who issued each rating.
interface Rating extends Statement { flavor: Flavor; mark: Mark }

interface Input {
  title: string;
  flavors: PerSpace<Flavor[]>;
  ratings: PerSpace<Rating[]>;
}

const rate = handler<{ flavor: Flavor; mark: Mark }, { ratings: Rating[] }>(
  ({ flavor, mark }, { ratings }, { issuer }) => {
    const mine = ratings.find((r) =>
      r.issuer === issuer && r.flavor === flavor
    );
    if (mine === undefined) ratings.push({ flavor, mark });
    else if (mine.mark === mark) ratings.remove(mine);
    else mine.mark = mark;
  },
);

export default pattern<Input>(({ title, flavors, ratings }, { viewer }) => {
  const board = flavors
    .map((flavor) => {
      const marks = ratings.filter((r) => r.flavor === flavor);
      return {
        flavor,
        yes: marks.filter((r) => r.mark === "yes").length,
        no: marks.filter((r) => r.mark === "no").length,
        mine: marks.find((r) => r.issuer === viewer),
      };
    })
    .toSorted((a, b) => b.yes - a.yes)
    .slice(0, 50);

  return {
    rate: rate({ ratings }),
    [UI]: (
      <section>
        <h2>{title.trim()}</h2>
        {board.map((row) => <FlavorCard {...row} onRate={rate({ ratings })} />)}
      </section>
    ),
  };
});
```

`FlavorCard` is a sub-pattern applied to each row of the window, and it may
keep session state of its own. Nothing in the example builds a key, and
`r.flavor === flavor` compares two references. The only names that are not
JavaScript or TypeScript are `Statement`, `issuer`, and `remove`.

A handler that holds a row writes a field through the row, as `mine.mark =
mark` does here and as `state.count += 1` would for a pattern's own count.
Assigning to a binding that was destructured from a row would change a copy,
so it is a compile error. A handler that was passed one field of a row, and
not the row, holds a reference to that field and writes through the
reference's `set`. Both forms are the same write to one field of one row.

What a pattern may use inside these functions is a defined language: records,
arrays, optional values, strings and numbers through a pinned library,
closures passed to operators, loops, and sub-patterns applied per row with
their own state and handlers. A construct outside the language is a compile
error that names the construct. The compiler never replaces one or leaves one
out, and there is no second way to run a function it cannot lower. An existing
pattern is rewritten where it builds its own keys or uses something outside
the language.

The language is settled by writing the hardest existing patterns in it first,
and it grows when a pattern needs something that cannot be said. A pattern
that has to encode a list as a string is a sign that the language is too
small.

### Source and plan

The compiler is built on the existing transformer, because it needs the
TypeScript type checker. It runs at build time and is not trusted. It
evaluates the pattern body once and emits a content-addressed _plan_:

- **Relations**: the record types and collections the pattern owns, each with a
  schema, a scope, declared labels, indexes, and permanent field identifiers.
- **Inputs**: typed parameters, each a value, a reference, or a query that
  takes parameters. For each reference the plan states the fields it reads
  and the fields it writes.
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
and not on its data. [State owned by a row](#state-owned-by-a-row) says where
that sub-pattern's state is kept. Instantiating a pattern writes rows. It
compiles and evaluates nothing, and a plan is loaded once per process by its
hash.

A pure function has no clock, no entropy, no I/O, and no state outside its
arguments. It may use loops, recursion, and mutation of values it created, all
bounded by fuel. A handler may also read through its references, write rows,
create entities, instantiate a pattern, send an event to a verb, enqueue an
effect request, read the coarse time of its event, and draw random numbers
from a seed the runtime reserves once for that event. It may not wait.

Two exits keep everything else expressible:

- **A guest frame.** A `cf-iframe` guest stays unrestricted browser code.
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

The IR is executed in two ways, both inside the core that
[The core and its hosts](#the-core-and-its-hosts) describes. One is the
reference interpreter, for replay and for differential testing. The other is
the executor that serves requests, which evaluates an operator over columns
for a batch of rows. The two are written separately, so that neither repeats
the other's mistakes. The same core runs on the server and in the browser, so
a function has one implementation on both sides.

The executor is part of the engine that holds the rows, so evaluating an
operator crosses no boundary. A host enters the core once per message,
gesture, commit, or frame, and never once per row.

Compiling a function to WebAssembly or to machine code, in place of
interpreting its IR, is one more optimization under the same rule, and the
static types are what make it possible. The IR stays the contract, and the
interpreter stays the default and the oracle. A compiled function is admitted
when a measurement shows that interpreting the function, and not entering the
engine or moving rows, is where the time goes.

Four tests hold the compiler, the executor, and every optimization to the
reference:

- **Paired worlds.** Run a program on two states that differ only in data a
  viewer may not read. Every observation that viewer can make must be the
  same in both.
- **Recomputation.** An evaluator that computes every view from the current
  rows, with no kept state, must agree with the incremental one after every
  event.
- **Two builds.** The server's build and the browser's build of the core must
  make the same observations on one recorded sequence of events.
- **Plain evaluation.** A derived value's source, run as ordinary JavaScript
  over arrays of the rows a viewer may read, must give the value the engine
  gives that viewer. This tests the compiler, which the verifier does not
  check for meaning.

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

A reference names one entity, collection, or field. It cannot be made from a
string, a number, or a hash. A natural key, such as a topic number, becomes a
reference only through a directory relation that someone owns. Entity
identifiers are derived at commit from a per-space secret, the creating event,
the allocation site, and a logical key, so they are stable across a retry and
cannot be guessed.

A reference designates and grants nothing. Whether its holder may read what
it names is decided by the holder's access and clearance. Whether the holder
may write is decided as
[Writing through a reference](#writing-through-a-reference) describes.

Relations keep the three scopes that
[scoped cell instances](../specs/scoped-cell-instances.md) define. Session
rows are held by the client and are not written to the server's durable store.

### State owned by a row

A sub-pattern applied to each row of a collection is one plan, and not one
instance per row. Its state is one relation with a column that references the
row it belongs to, in the scope the sub-pattern declares. A row of that
relation is written the first time a handler writes it, and a missing row
reads as the declared defaults, so a collection whose rows have no local state
stores nothing for them. The sub-pattern's handlers take the owning row as an
argument the runtime supplies, and an event names the verb and the row. Its
derived values are columns of a join between the collection and the state
relation, evaluated for the rows in the window. Removing the owning row
removes its state, through the inverse index on the reference column.

An element of a derived collection has no stored row of its own. Its identity
is derived from the stored rows it came from: the input row for a filter, a
map, or a sort, the pair of rows for a join, and the grouping value for a
group. State owned by such an element is keyed by that identity and by the
place in the source where the sub-pattern is applied. Where the compiler
cannot trace an element to stored rows, the element has no stable identity,
and applying a sub-pattern with state to it is a compile error.

A collection can hold instances of different patterns, as a Home holds
pieces. It is a collection of references to instances. A reader states the
interface it needs from each, such as a name and a view, and any plan that
exports that interface can be listed, including one installed after the
reader was written. A read groups the references by plan and evaluates each
plan once over its instances, so its cost grows with the number of distinct
plans and not with the number of rows.

### Where a value comes from

A reader states the shape it wants and nothing about where the values are
kept. A field of that shape may be stored in the row, computed by the pattern
that owns it, or kept somewhere else and referred to. The engine knows which,
for each column, before it reads any row:

| Indirection | When it is known | Cost at a read |
| --- | --- | --- |
| A pattern returns a record built from its inputs, its stored fields, and its derived values | When the pattern is compiled. The output is a view whose columns each have a stated source. | None. The reader's query is merged with the view's definition. |
| An input is wired to another instance's output, by the pattern that instantiates it or by a person who links the two | When the instance is created or relinked. There is one binding row per input per instance. | One lookup per instance, kept with the instance |
| A field holds a reference that a handler wrote | From the owner's types. The column is a reference column and names its target relation. | One batched index lookup per hop, for all rows in the window |
| One row's stored field is redirected after the fact | From the _override relation_: a sparse relation of row, field, and source, with a mark per column that says whether any override exists | Nothing for a column with no override. One more lookup per window for a column that has one. |

When a reader's plan is bound to a source, the engine builds the query from
the reader's shape and the source's columns. A reader therefore declares no
field as possibly redirected, and a column with no redirect is read as a
plain column. The first override on a column replans the queries bound to it
and rebuilds the views maintained over it, once.

A reference can sit only where a type says one may, and a value kept as
opaque holds none.

The number of hops a read takes is fixed by the reader's shape. A recursive
shape, such as a thread of replies, is read level by level with one batched
lookup per level, and stops at rows it has already visited. It needs a window
where a flat list of the same size would, and a stated depth or a mirror
where its levels are on different servers.

An input can also be a query that takes parameters: a function from
parameters to rows of an agreed shape, which another pattern supplies. Passing
one passes a reference to an exported view together with the values it
captured. The reader's call is merged into the reader's own query and
evaluated where the rows are, with the parameters and the fields the reader
asked for, so the source's indexes serve it. Two providers that store their
rows differently satisfy the same input.

When a binding is made, the engine checks the source's exported shape against
the reader's: field identifiers, types, which fields are optional, and
whether a row-set read may skip withheld rows. A source that refuses a read,
and a binding with no source, are reported to the reader as a refusal and
never as an empty collection.

### Writing through a reference

Holding a reference gives no permission to write, and passing one passes
none. A plan declares, for each reference it takes as input, the fields it
writes: an input typed as writable, or a write in a handler's body. The plan
verifier checks that the declaration covers the body. A pattern may pass
another a reference that it only reads itself, and the recipient may declare
that it writes through it.

Each write is decided at commit by integrity. The write's integrity is that
of the acting principal, the handler's plan, the values that flowed into what
is written, and the supplier of the reference it is written through. It has
to satisfy requirements that can be stated in three places:

| Where | Stated by | What it requires |
| --- | --- | --- |
| The field | The schema of the pattern that owns it | What any write to the field must carry |
| The reference | Whoever passes it | What a write through this reference must carry, in addition. A reference passed for reading only states a requirement its recipient cannot meet. |
| The input | The recipient's plan | What the supplier of a reference must carry before the recipient writes through it |

Counting the supplier's integrity keeps code that is trusted to write from
lending that trust to an untrusted supplier's choice of target. It applies
whether or not the recipient states a requirement on its input. The
requirement on the input lets the same condition be checked when the input is
bound, before any event.

A requirement that depends only on the plan and on the class of principal is
evaluated when the input is bound, so a view can disable an action that would
always be refused. One that depends on a row's own label is evaluated at
commit, by the memoized check in [Labels](#labels).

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

### The core and its hosts

The engine is one Rust library, the _core_, built twice: as native code for
the server and as WebAssembly for the browser. It holds:

- the plan verifier, the reference interpreter, and the executor;
- the CFC kernel: joins, flow checks, clearance, and exchange rules;
- rows, the memory image, indexes, the sequencer, and the commit;
- operators, views, demand, and rules;
- in the browser, the session's rows, its pending events and their rebase,
  and the view state that produces deltas for the screen.

A _host_ supplies what the core does not do, and passes bytes in and out:

- The **server host** supplies transport, identity, the assignment of spaces
  to threads, and delivery of effects to connectors. The first server host is
  the existing server process with the native build loaded into it, which
  keeps the existing transport, identity, connectors, and test harness. A
  standalone Rust server replaces it if measurement shows the host's own cost
  in the way.
- The **browser host** is JavaScript. It carries messages between the network
  and the core, applies the core's view deltas to elements, binds existing
  components, forwards gestures, and hosts guest frames. The core runs in a
  worker.

The compiler is outside the core. Connectors are outside the core.

The reasons for one core in Rust:

- A function, a label check, and a view have one implementation, on the
  server and in the browser.
- Rows live outside a garbage-collected heap. A collection pause is longer
  than several of the server budgets at the 95th percentile.
- The server's build shares memory between threads, so a read of another
  space is a memory read, and it calls SQLite without a binding in between.
- Label decisions are written with closed sets of cases that the compiler
  checks for completeness, and with no implicit conversion between kinds of
  identifier.

The CFC kernel in the core is written from the specification's pseudocode,
function by function, and not ported from another implementation.
[The correspondence procedure](../development/cfc-spec-correspondence.md) and
`check-cfc-correspondence` are extended to the core's sources before its first
kernel function is merged. While the existing runtime is also in use, both
implementations run one shared set of test vectors, and a difference between
them is a finding against one of them, decided by the specification.

The core forbids unsafe code outside its storage binding. Its two builds must
agree, so it uses fixed-width integers, a pinned hash function, ordered maps
wherever an order can be observed, and the pinned operation library for
strings, numbers, and regular expressions. It is built with a pinned toolchain.
The WebAssembly build is produced in continuous integration and compared with
the committed one, and the core's tests, lint, and coverage run under the
repository's gates.

### Labels

A label is an interned identifier. Confidentiality classes, which are few, are
interned apart from per-row integrity and provenance records, which are many
and are reclaimed when their row is overwritten. An expiry time is kept beside
the label and not inside it, so a sliding expiry creates no new label. The
components the specification distinguishes in §8.12.8 have separate places in
the row header: declared, derived, link-carried, and existence. Joins and
checks are memoized by identifier, and a memo entry is keyed on the policy and
grant positions it was computed at, so a revocation invalidates it.

A field whose declared label differs from its row's keeps its own label
identifier. A projection carries the labels of the fields it returns. The
labels of whatever decided which rows appear and in what order (predicates,
join keys, order keys, and the references followed) go to the existence
component of each output row. A viewer who may read an order's flavor and not
its delivery note can therefore read a list of flavors, unless the note
decided which orders are listed or how they are sorted.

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

In the browser the core holds the session's rows, the events not yet
acknowledged, and the state of each mounted view. It hands the browser host a
list of changes per frame, each naming a hole and its new value, and the host
applies them. A gesture enters the core as one event. The size of the
WebAssembly build counts against the cold-open budget.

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

A space is on one engine, recorded by a one-way mark. A pattern is rewritten
for the new engine, and the rewritten pattern must pass the tests of the
original before a space moves to it. Links cross engines through a gateway in
the server host, in which a row appears to a legacy reader as a document with
a label envelope, and a legacy document appears to the new engine as a row of
an opaque relation. A space migrates offline on a copy, following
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
| Guest frames as opaque functions | An output label equal to the join of everything delivered so far |
| A requirement stated on a reference, and the supplier's integrity counted in a write through it | Both change which writes are admitted. Whether the link-carried component of §8.12.8 already covers them has to be checked. |
| Membership and order labels kept apart from value labels in a projection | A list of public fields, taken from rows that also hold confidential fields, is released only if the existence component carries everything that decided membership and order |

## Phase 0: the experiment that decides

Phase 0 builds no compiler and no storage engine. It runs hand-written plans
in the first version of the core: SQLite tables, a memory image, an
evaluator, and view deltas, in Rust. The native build is loaded into a test
server host and the WebAssembly build into a browser, both outside the
product's code paths, against current `main`.

The items below are done in the order listed, apart from the language survey,
which runs alongside. A workload is started when the one before it holds its
targets in the real harness, and the tests in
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
      operation written by hand in Rust with no engine: an indexed query in
      SQLite, a pass over column arrays in memory, and one transaction with
      one sync. Each is run to a median and a 95th percentile, in the native
      build and, for what a browser does, in the WebAssembly build. Every
      figure the engine reports is shown beside its floor, and an engine
      figure more than a few times its floor is investigated before anything
      is built on it.
- [ ] **Language survey.** Write Lunch Poll, a FabriChat room with its
      message rows, Home, and Topics in the proposed language, on paper, and
      list what they need from it. Then a checker built on the existing
      transformer reports, for every reactive callback and handler that
      `deno task cfcheck` compiles, each construct that falls outside the
      language. The result is the language's definition and the size of the
      rewrite: how many patterns change, and by how much. It also counts, in
      existing patterns, the fields redirected after the fact that their
      owner's types do not declare as references, the handlers that write a
      field they were passed and not its row, and the sub-patterns with state
      that are applied to a derived collection. It needs no engine and starts
      at once.
- [ ] **One vote.** A cast and a recast in Lunch Poll, with the keyed vote,
      the tally and its labels, and three viewers in browsers. This covers the
      four shared-edit targets. The paired-worlds test starts here, with a
      handler that returns early on a comparison with a field the caller may
      not read, one that assigns in only one arm of such a branch, and one
      that asserts on it.
- [ ] **A room.** Opening a FabriChat room and sending a message, at 30 and
      120 messages. Message rows own state and embed sub-patterns, which is
      the hardest case for per-row sub-plans, and one message is of a pattern
      the room's plan does not name. This covers the cold-open target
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

- both oracles agree on every workload, the paired-worlds test finds no
  observation that differs, and the two builds of the core agree;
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
- the four workload patterns are written in the language with nothing
  encoded around it, and the survey finds no existing pattern that needs
  something the language, a guest frame, or a connector cannot express.

A target missed while its counts of work are as designed is a constant
factor. It is compared with its floor: a figure near the floor means the
target needs a different design, and a figure far from it means the engine
has overhead to remove.

If indexed rows alone account for most of the gain, that part is carried
forward and the compiler, the store, and the renderer are evaluated
separately. Missing the gate is a result: it is recorded under
`docs/history/development/performance/`, and this document is revised or
archived.

## Later phases

Each phase ends in something that runs and is measured against the targets.

- [ ] **Phase 1: the language.** Specify the pattern language, the IR, and
      its pinned operation library. Write the reference interpreter, the plan
      verifier, and the CFC kernel in the core, the kernel under the
      correspondence gate and the shared test vectors. Add a back end to the
      existing transformer that emits plans. A construct outside the language
      is a compile error; it is never replaced with a placeholder, and a test
      over every pattern in the tree asserts that. A plan's hash covers what
      executes and excludes its file name and diagnostics, and the core
      recomputes it on load. Rewrite the patterns the survey listed. File the
      rulings above. Criterion: every rewritten pattern passes the tests of
      its original with its functions and handlers executed by the core.
- [ ] **Phase 2: the store and the executor**, with labels enforced from the
      first commit. Rows, the memory image, the sequencer and its batches,
      incremental operators, demand, rules, and reads across spaces on one
      server, for spaces created on the new engine. Criterion: the Phase 0
      workloads run from compiled plans and hold the gate, including the
      server targets within one space, on demand, and across spaces on one
      server.
- [ ] **Phase 3: views.** Templates, the delta protocol, the WebAssembly
      build and the browser host, the first-load option Phase 0 selected,
      bindings for existing components, and trusted actions. Criterion: the
      end-to-end targets hold in a browser, and a modified client's arguments
      to a reviewed surface are refused.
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
- [ ] **A standalone server host**, if measurement after Phase 3 shows the
      first host's transport or scheduling in the way of a target.

## Risks and open questions

- **Per-row sub-plans with their own state and handlers** are the hardest
  case for the plan format, and Phase 0 includes them for that reason.
- **State owned by an element of a derived collection.** Its identity is
  derived from the stored rows the element came from. How many existing
  patterns apply a sub-pattern with state to a collection the compiler cannot
  trace is not known until the survey runs.
- **The first override on a column.** It replans the queries bound to the
  column and rebuilds the views maintained over it. On a large relation that
  rebuild may not fit a write target, and it is not measured.
- **Three places for an integrity requirement.** A refusal has to tell an
  author which requirement a write did not meet, without revealing a label
  the author may not read.
- **The 95th percentile on one sequencer.** A handler queued behind another on
  the same space, or behind another space on the same thread, spends the whole
  budget, and the server targets leave less than a millisecond of it. Fuel
  bounds a handler, and reads do not queue behind writes. How spaces are
  assigned to threads, and how one space's load is kept from another's
  latency, is not designed here.
- **Sub-millisecond targets.** The two-hop join and the wide commit check
  allow about 100 ns per item, and the floors say whether the design holds
  them. In the first server host a message passes through JavaScript on its
  way to the core, and a collection pause there is longer than several of the
  budgets.
- **The size of the rewrite.** How many patterns change, and how much of each,
  is not known until the survey runs. Every rewritten pattern needs the tests
  of its original as its acceptance, and patterns without tests need them
  first.
- **A language that is too small.** Authors work around a missing construct,
  and the workaround costs more than the construct would have. The four
  workload patterns are the first check, and each later rewrite is another.
- **Two implementations of the kernel.** While both engines are in use, the
  CFC kernel exists in TypeScript and in Rust. The shared test vectors find a
  difference only where a vector exists.
- **A native library in the server process.** A fault in the core takes the
  process down, and the boundary has to stay at bytes in and bytes out.
- **The WebAssembly build's size and start.** It is downloaded and compiled
  inside the cold-open budget on a first visit, so it has a byte budget that
  continuous integration enforces.
- **Reading another space's memory image from another thread.** The core can
  share memory between threads. How a snapshot of one space's image is read
  from another thread without blocking that space's sequencer is not
  designed, and the 0.3 ms join across two spaces depends on it.
- **Sync time.** The durable targets depend on storage that syncs in about a
  millisecond. A developer's laptop may take several times that, so those
  targets are judged on the reference hardware only. On macOS a sync does not
  reach stable media unless SQLite's `fullfsync` is on, so a figure taken
  there without it is not a durable figure.
- **Loading a relation.** Reading rows from SQLite has a cost per row, which
  the floors measure. If loading 10,000 rows takes much of the budget for a
  wake from disk, a handler or a join that needs a large relation in a parked
  space needs the relation stored in chunks, or the wake to load only the rows
  its keys reach.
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
- **Agreement between the two builds.** Number formatting, sorting, string
  comparison, and regular expressions go through the pinned library, and the
  two-builds test is the control.
- **Template styling.** Confining a template to its box restricts style. How
  much of today's free-form `style` use that removes is not measured.
- **Retention.** How long batch records are kept bounds undo, recovery, and
  resync by delta.
- **Two engines for the length of the transition.** Every runtime feature
  added in that time is added twice or confined to one side.
