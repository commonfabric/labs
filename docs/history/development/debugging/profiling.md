---
status: historical
created: 2026-08-19
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Profiling a Slowness

Use this when something takes longer than it should, or grows worse as the data
grows, and you need to know why rather than guess. The goal is to turn "this is
slow" into "this function, called this many times, from here" — and then into a
benchmark that moves when the real thing moves.

[`skills/perf-investigation/SKILL.md`](../../../../skills/perf-investigation/SKILL.md)
is the map: which instrument reaches what, what each is blind to, the causes
this runtime has actually produced, and how to keep a measurement honest. This
document is the walkthrough — the order the steps go in, and the commands.

The steps below descend. Each one narrows the window the next one looks at, and
stopping early produces a fix aimed at a symptom.

## 0. Read what is already being measured

Timing is always on. `logger.timeStart()`, `logger.timeEnd()` and
`logger.time()` record into per-key statistics whether or not the logger they
belong to is enabled — `enabled: false` silences log lines, not measurement, and
the counts behind `logger.debug()` and friends increment before that check too.
A logger constructed disabled is quiet, not inert.

So the first move is reading, not instrumenting. The phase timings and call
counts for anything already wrapped exist before you touch the code.

What is _not_ on by default is emission. `CF_TIMING_MEASURES=1` makes every
recorded span also emit a `performance.measure`, which is what puts it on the
timeline of the process that ran it and what step 4 aggregates. It is off
because the volume is meant for a tool rather than for a person: a topics
pattern test emits more than 800,000 spans, and a human opening a timeline wants
the phases someone deliberately named, not every span the runtime recorded. Turn
it on for the length of an investigation and read it with something that
aggregates.

`CF_TIMING_MEASURES_CAP` raises the ceiling. It matters more than it looks:
emission stops at the cap rather than sampling, so a run that hits it leaves an
early-run prefix, and attributing a whole run from its setup is the mistake that
invites.

## 1. Find the phase

```bash
deno task cf test patterns/<pattern>/<name>.test.tsx --verbose --stats-threshold 0
```

No browser, no shell, no rendering — the cheapest rung that can see a read count
explode.

Each row prints `n`, `total`, `avg` and `p95`. Read the count against the
average before forming any theory: a row whose `total` grew because it ran more
often is a different defect from one whose every call got slower, and the two
have disjoint fixes. (`max` and `p50` exist in the statistics but this command
does not render them; the browser summary in step 3 does.)

Two traps in the output itself:

- `--stats-threshold` gates whether a step reports at all. A step faster than
  the threshold prints nothing; `0` means every step.
- `--stats-include <prefixes>` rescues named categories from the **top-ten
  truncation**, not from the threshold. It cannot make a fast step report.
- Rows are ranked by `total`, so a row that records set sizes rather than
  milliseconds sorts above every real timing and evicts it. Read those by name.

`--storage-stats` adds the storage rows; `--stats-action-limit` controls how
many per-step scheduler action deltas print.

The counts this rung prints are exact. Its milliseconds are not the product's:
[`test-runner.ts`](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/cli/lib/test-runner.ts) enables idempotency
verification by default, adding a verification replay. Use
`--no-idempotency-check` for timing experiments; keep the default for
correctness checks. The read-cost report excludes the verification transaction.
It includes work demanded by assertions and render steps, which may be more
expensive than the preceding action.
[The CLI reference](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/cli/README.md#pattern-test-read-costs)
defines the four counters and their measurement boundaries.

## 1b. Define the visible transition before comparing implementations

A browser measurement needs the same work and the same completion condition in
both arms. Pin the selected entity and detail by durable identity, and capture
an independent expected result for the displayed window. Record its size and a
content fingerprint alongside the timings. A position in a recent-items list can
select different work after each load. A stable identity alone also misses
changes to the records behind it; verify the expected window in every arm.

Define completion in terms of the visible result. An implementation that keeps
all detail views mounted and selects one with CSS already has every result node
before the click. Count only nodes inside the visible selected detail and
require the expected transition from the recorded pre-click state. When two
selections have the same number of rows, verify selected identity and content as
well as count. Apply the same display or animation-frame barrier to both arms;
DOM presence and runtime idle alone do not establish that the new result is
visible. Gate the run on actual source readiness before starting its clock.

For a client-only comparison, keep one compatible server process and data store
running while swapping prebuilt client artifacts between repetitions. Record
source revisions and artifact hashes, and check the served bytes after every
swap. Start each arm in a fresh browser context with a new page and worker;
prevent HTTP or service-worker caches from serving the previous artifact, or
verify hashes of the resources actually loaded by the measured page. Record the
same cache posture for both arms. Checking the server alone cannot identify code
already executing in an existing page or worker.

Restarting a server can select a version-keyed store or change cache warmth,
making a client comparison measure server differences too. If the clients
require different server protocols, use explicitly matched server/data arms and
describe the broader comparison instead.

Interleave arms for at least three repetitions, vary their order, and retain raw
values and medians within each block. Record machine load before and after every
observation and run a stable control through the same protocol. A control that
moves with the candidate limits how much of a speedup can be attributed to the
change. Keep builds and owned test processes outside timing blocks; record
external contention and failed attempts rather than silently replacing them. Use
lightweight whole-phase timing for repetitions and separate runs for CPU
sampling, detailed counts, and node timelines.

## 2. Bracket the phase — in the process you are going to profile

A CPU profile is samples over a window. It has no idea what a phase is, so
attributing one means knowing its exact interval.

**Which process emits the marks decides whether they are any use.** `cf test`
runs patterns in a Deno process with no browser in it; a worker CPU profile
comes out of a browser worker over CDP. Marks emitted on one side of that
boundary never appear in a profile taken on the other, so pick the bracket that
matches the capture:

- **Profiling the `cf test` process.** Wrap the phase the way
  [`runtime/cli/lib/test-runner.ts`](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/cli/lib/test-runner.ts)
  does in its `withPhase` helper: multi-segment keys, `logger.timeStart()` /
  `logger.timeEnd()` around the body, `performance.mark()` at both boundaries
  with a `performance.measure()` across the pair, and a `console.timeStamp()` at
  each. The key segments are joined into one path and recorded against that path
  alone — they read as a hierarchy and sort together, but nothing rolls up, so a
  parent's total is its own span rather than the sum of its children's. Run the
  process under `--inspect` and the marks and timestamps land on the DevTools
  timeline beside the samples, so zooming to the phase is a drag rather than
  arithmetic.

  Deno has no `--cpu-prof`: V8 rejects the flag, which is Node's rather than
  V8's. To get a `.cpuprofile` out of the `cf test` process, drive V8's profiler
  from inside it with `node:inspector`, which Deno implements — connect a
  `Session`, `Profiler.enable`, `Profiler.start` around the phase, and
  `Profiler.stop` to a file. It needs `--allow-sys`, of which the `cf` launcher
  passes only `--allow-sys=networkInterfaces,uid`, so run `runtime/cli/mod.ts`
  directly with the launcher's own flag set and `--allow-sys` in place of that
  one. Rank it with the same self-time arithmetic
  `renderProfileReport` uses in
  [`cdp-profiler.ts`](../../../../runtime/integration/cdp-profiler.ts).
- **Profiling the browser worker.** The interval has to come from the capture
  itself: start the profiler when the phase starts and stop it when the phase
  ends, so the profile _is_ the phase. That is what the phase-scoped capture in
  step 3 is for. Marks emitted inside the worker also work; marks emitted by the
  test driving it do not.

Either way, add the bracket to the phase you are narrowing rather than to
everything.

## 3. Attribute the phase to functions

Step wall-clock says how long; it does not say where the time went, and the
scheduler's own spans account for only a fraction of the span they sit inside. A
V8 sampling profile of the runtime worker attributes all of it, by function.

Start the capture when the phase starts and stop it when the phase ends. The
profile is then the phase, and its ranking answers a question about that phase
rather than about the whole run — which is the whole reason to bother scoping
it. The seams are in
[`runtime/integration/cdp-profiler.ts`](../../../../runtime/integration/cdp-profiler.ts):

- `attachWorkerProfiler(wsEndpoint)` — connects and waits for the runtime
  worker, returning `undefined` rather than throwing;
- `startWorkerProfile(profiler, context, { samplingIntervalUs })` — the default
  period suits a single interaction; a window of minutes needs a coarser one to
  stay inside the CDP message limit;
- `writeWorkerProfile(profiler, { pathPrefix, label })` — writes the
  `.cpuprofile` and the ranked self-time report.

[`patterns/integration/default-app.test.ts`](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/integration/default-app.test.ts)
is the maintained example to lift the gating and naming from. Read the ranked
report first; open the `.cpuprofile` in Chrome DevTools or speedscope when the
ranking is not enough.

For the logger's own view of the same run, `collectBrowserLoadSummary` in
[`patterns/integration/cfc-browser-helpers.ts`](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/integration/cfc-browser-helpers.ts)
reads the worker's scheduler, runner and storage rows plus main-thread IPC, with
`count`, `p50`, `p95` and `max` per row. It keeps the top rows by total, so a
row recording set sizes rather than milliseconds will evict real timings — read
those by name instead of widening the summary.

Main-thread `runtime-client/ipc/<type>` rows measure every terminal request
wait. `ipc-outcome/<outcome>/<type>` splits those same waits into `success`,
`error`, `timeout`, `cancelled`, and `send-error`; the two views overlap and
must not be summed. A timeout duration is the caller's abandoned wait, not a
measurement of when the worker finished. The bounded request timeline records
that outcome and its terminal timestamp too. Aggregate outcome rows continue
counting after the boot timeline fills.

`collectBrowserLoadSummary` prints all non-success outcomes in `ipcFailures`,
without top-row truncation. It skips the worker RPC after a timeout. Pass
`{ includeWorker: false }` when collecting diagnostics for another failed
operation; `workerStatus` distinguishes missing worker statistics from zero
activity. Worker-side duration rows describe completed spans, so they cannot
alone account for an operation stuck inside synchronous work.

The storage rows follow one inbound frame in arrival order, each keyed by the
module that pays for the step: `storage.v2.remote/receive/decodeFrame`
(websocket decompression), `memory.v2.client/receive/decodeBoundary` then
`/schemaExpansion` (protocol decoding, and schema expansion only for a frame
carrying a reference), and `storage.v2.remote/receive/dispatchPayload` — the
whole synchronous handling of the frame, which for a pushed effect includes
updating the watch view but not the replica. Two rows time replica application:
`storage.v2/watchRefresh/applySessionSync` covers graph-watch refreshes, and
`storage.v2/watchPush/applySessionSync` covers the subscription consumer. Direct
operation-watch and watch-removal application are outside both spans.

Around a graph-watch refresh, `storage.v2/watchRefresh/watchAddSync` includes
watch-mutation queue wait, the client request, response-order wait in concurrent
mode, and watch-view application. `memory.v2.client/watchAdd/request` covers the
client request, including connection readiness, encoding, the transport round
trip, and response handling; `memory.v2.client/watchAdd/apply` covers watch
bookkeeping and watch-view application. The outer span minus the request span
therefore includes application and scheduling overhead as well as waiting; it
does not isolate queue wait. The rows aggregate different call populations, and
their percentiles cannot be subtracted to recover any of these components.
`watchRefresh/total` brackets the whole refresh, including replica application.
The `runner/start/*Wave` rows bracket each resume pre-sync wave around the
per-cell `runner/start/resume*` spans. `runner/start/resumeCrossSpaceRead` is
one read of one plan's inputs by the cross-space pass, which runs only
against a server that does not report the links its walk follows out of the
space (`syncCrossingsV1`); against one that does, the row is absent, and
`runner/start/resumeCrossSpaceSettle` alone remains: the pre-sync's wait on
the loads the frames' crossings kicked. Both rows come from a serving runtime
alone: a client that isn't serving neither runs the pass nor loads crossings. Where the pass runs, its count is
the reads
the pass made in all, so what it holds beyond the plans a family has is the
plans read again after a load they kicked landed, without saying which plans
or in how many rounds; `runner/start/syncCellsForRunningPattern` counts the name-syncs a load
paid, one per family named, which a cold resume of a nested tree pays once for
the root and once more for each child start that found something absent.

## 4. Split until an explosion has an origin

A count that is too high is visible at the top level. The caller that multiplies
it is not.

Two ways to get there. By hand, keep splitting the phase into subphases and
compare counts between adjacent levels — the counts themselves, not shares of a
total, since each key is timed independently and a child's contribution cannot
be inferred by subtracting it from its parent.

Or let the measures do it. With emission on (step 0):

```bash
deno task cf test <file> --timing-measures-out /tmp/measures.json
deno run --allow-read skills/perf-investigation/scripts/aggregate-measures.ts /tmp/measures.json
```

`aggregate-measures.ts` rolls every span up by key prefix and prints calls,
total, time per call, and the spans recorded at exactly that level. That roll-up
is what the stored statistics cannot give you — a logger records against its
full joined path and nothing shorter, so no row holds a total for a prefix.

Read it for where time concentrates, not for a call explosion. It groups keys by
how they are NAMED, so `calls` counts every span at a prefix or below it and can
only fall as you descend; a count that rises is not something this view can
show. `ms/call` says which level is expensive, and the two `self` columns
separate a level that is itself slow from one that merely contains slow
children.

Only spans a logger recorded reach the file. `withPhase` also emits a measure of
its own, under a `cf-test/` name and without the logger's prefix, and the
capture leaves it on the timeline rather than writing it — so a phase appears
once, under its logger keys, and the counts do not double.

That answers where the time went. It does not answer who asked, and for a key
that runs everywhere it cannot: a logger records against its own key no matter
which caller reached it. `attribute-measures.ts` recovers the caller from the
intervals — spans nest, so whichever span was open when another began is the one
that called it:

```bash
deno run --allow-read skills/perf-investigation/scripts/attribute-measures.ts \
  /tmp/measures.json --key=tx/read              # who calls it
deno run --allow-read skills/perf-investigation/scripts/attribute-measures.ts \
  /tmp/measures.json --key=tx/read --via=traverse   # and how many each does
deno run --allow-read skills/perf-investigation/scripts/attribute-measures.ts \
  /tmp/measures.json --key=tx/read --chains     # the full chains
```

### Attribute refresh frequency to its inputs

When serving runs in workers, `/api/health/serving-loop-realm` answers with
the running workers' `loggerCounts` added up and their `timingStats` mixed,
each key's distribution weighted by its measurements, together with those of
each worker closed in order; what a failed worker's realm logged is lost.
`/api/health/stats` reads only
the memory server's thread, and its `servingLoop` block holds executor counters
rather than worker logger rows. The realm route asks each worker and waits for
its turn, which is why it is not part of `stats`; with the loop on this thread
it answers with the process's own loggers, and with the loop off it answers
404. Collect both routes to account for the serving loop's work.

A serving runtime's type-check, transform and emit run in a compile worker
(`ModuleCompileWorker`). The realm route carries that worker's logger counts
and timing statistics beside the realm's own, under logger names prefixed
`compile-worker:`; `compile-worker:js-compiler`'s `phase/*` keys are the
compiler's phase timings. They are a snapshot taken after the worker's latest
compile, so reading them never waits on the worker. With serving in workers,
the compile workers are the process's (`SERVER_EXECUTION_COMPILE_WORKERS`).
The memory server's thread starts them and keeps their snapshots, and each
compile runs in a compile worker's own thread, so the compiler's CPU time is
on neither the memory server's thread nor a serving worker's. The route adds
their snapshots to the serving workers' own loggers; the second and later
compile workers' names are prefixed `compile-worker[1]:` and on. Their
`performance.now()`
timestamps, `lastTimestamp` and `slowest[].at`, are moved onto the clock of
the realm that holds the compile worker, which for the process's compile
workers is the memory server's thread and not a serving worker's, so they do
not order against a serving worker's own timestamps;
`slowest[].epochMs` stays in epoch milliseconds. A realm `js-compiler`
entry
can appear beside them, from the compiles that stay in the realm (pattern
coverage, or a compile that asks for its transformed program). A compile
worker that dies keeps its last snapshot until a fresh one has compiled,
whose counts start again from zero.

The memory server emits `memory/refresh/batch` for each space processed by a
flush, with its dirty instance keys, derived-key count, and connection count.
`memory/refresh/session/{touched,untouched}` details identify the session,
sequence interval, dirty count, graph count, and tracked-document count. A
touched row whose frame carries documents includes sending that frame, since the
frame goes out in the step that records its documents as delivered. A flush can
process multiple batches; a touched session can refresh multiple graphs. Count
these boundaries separately before dividing traversal counts by them.

`memory/refresh/walk/total` details identify the graph's scope identity, affected
and missed document keys, root-evaluation count, manager reads, updates, and
outcome.
The affected and missed entries are document keys, not root selectors. `reads`
includes partial work on a failed refresh; `updates` describes a successful
refresh. `memory/query/root` brackets root evaluations
during watch extension and incremental refresh, naming the document, selector
path and schema hash, reads, and outcome.
`traverse` carries the same document/path/schema vocabulary on clients and
servers, with schema-call and memo-hit counts. Its outcome distinguishes a
returned validation failure from a thrown exception. Keep the process or worker
name beside every row; equal keys across realms are different work.

`memory/refresh/conflict` names rejected commits whose operations and read sets
are staged for catch-up. A dirty key is an invalidation, not proof of a changed
server version. Batches coalesce these invalidations with writes, so conflict
events and batches do not have a one-to-one relationship.

Occurrence details are JSON in the measure's detail suffix, leaving aggregate
keys fixed. The logger computes them lazily for emitted measures and retained
slowest samples. Use `detailOfMeasure` from `@commonfabric/logger` to decode the suffix,
then group by individual fields when `--detail` is too specific. No document
values are included. Timing measures remain opt-in with `CF_TIMING_MEASURES=1`.
For causal scheduler data, enable both `setTriggerTraceEnabled(true)` and
`setActionRunTraceEnabled(true)`, then compare
`getTriggerTrace()` decisions and changed addresses with `getActionRunTrace()`;
both histories are bounded, so check their retention before treating them as a
whole-run count. A probe that drains or captures them belongs outside the
workload.

Save `performance.timeOrigin` with each realm's measures and the CPU profiler's
clock alignment. Do not concatenate worker-relative timestamps or infer CPU
from summed durations. Asynchronous intervals can overlap without a caller
relationship; explicit session, document, and identity fields constrain what
interval attribution alone can establish.

### Keep asking until the shape stops changing

Each answer here suggests the next question, and the investigation is not
finished when one of them returns a number — it is finished when the shape stops
changing. Drive it yourself rather than stopping at the first table:

1. **What dominates?** Aggregate. If one key is most of the spans, it is the
   subject.
2. **Who calls it?** Attribute. A key that runs everywhere names no caller in
   its own row.
3. **Frequency or width?** Read `--via` for the ratio, not the totals. Many
   callers doing a little each is a frequency problem, fixed by calling less.
   Few doing a great deal each is a width problem, fixed by making one call ask
   for less — and those live at opposite ends of the stack.
4. **Is the unit cost flat?** Compare time per child across the buckets. Flat
   means volume and nothing else; rising with size means a second defect inside
   the heavy calls, and it is worth separating before either is fixed.
5. **Who calls the heavy ones?** `--heavy=N`. This is the question most easily
   skipped, and its answer is routinely different from step 2's — a call site
   can be dominated by a handful of instances whose callers are nothing like the
   typical one.
6. **Repeat on whatever step 5 named**, until either a pattern repeats across
   the heavy instances or the chain reaches uninstrumented ground.

Reaching uninstrumented ground is a result, not a dead end. A large root share
says those spans ran outside every wrapped region, and the next move is to wrap
one level above the thing you were chasing and run again — which is step 2 of
this list with a better vantage point. Say so explicitly rather than reporting
the attributable fraction as though it were the whole.

The same capture usually says where to put that span:

```bash
deno run --allow-read skills/perf-investigation/scripts/attribute-measures.ts \
  /tmp/measures.json --key=traverse --roots --ignore=tx/read
```

Two views, from data already in hand. The first drops the transparency that
attribution applies to the harness phases — for a span nothing else encloses,
they are the only thing that locates it, and they say _when_ in the run it
happened. The second names what finished most recently before each one, which is
a caller nobody wrapped: it ran, returned, and the work followed it.

A name concentrated in both is where a span would attribute the most. The two
disagreeing is worth more than either alone, because they answer different
questions. And `--ignore` matters more than it looks: a key emitted constantly
is always the nearest thing to have ended, so it crowds the second view without
handing off to anything — dropping it is what lets the real predecessor show.
The level where a count stops being proportional to the work and starts being
proportional to the work squared is the level that introduced the multiplication
— that is the caller to fix, and it is frequently not the function the profile
ranked first.

## 4b. Ask where the elapsed time went, which is a different question

Everything above sums spans. Every measure is an elapsed start-to-end duration,
so that sum is cumulative elapsed span time — useful, and not CPU: it already
contains whatever a span waited through, and a nested span counts the same
interval again inside its parent, so the total can exceed the run itself. CPU
attribution is what step 3's sampling profile is for.

Wall time asks about coverage instead — the union of the intervals beneath a
span against that span's own duration:

```bash
deno run --allow-read skills/perf-investigation/scripts/wall-time.ts /tmp/measures.json
```

What is left over is time the span was open and nothing instrumented was
running. That is the shape of waiting: for a server, a timer, a lock, or work
nobody has wrapped. It is invisible to every view that sums, because summing
attributes only what ran.

Two things the output cannot tell you, and one it can. It cannot distinguish a
blocking round trip from uninstrumented compute — both are simply absence — and
a gap is not automatically a problem. What it can say is where the absence is
and how much is at stake. A stretch that keeps following the same span is the
one to chase: that span handed off to something nobody wrapped, and wrapping
what follows is what turns the question into an answer.

## 4c. Attribute shared runtime work to pattern nodes

A function ranking can show that policy preparation or traversal dominates
without identifying which pattern node asks for it. Capture named scheduler
action spans and shared-runtime spans over the same interaction, in the same
process clock. Save the corresponding graph or emitted program so generated
action identities can be mapped to authored computations and view subscriptions.
Record execution counts as well as durations: one expensive builder and hundreds
of small subscription initializations need different fixes.

Start with a non-overlapping accounting of the interaction: input preparation,
actions, result commits, and uncovered time. Within the action bucket, group
spans by node identity. A parent subscription can initialize child
subscriptions; count their inclusive interval once when producing a total.
Attribute shared synchronous work to its enclosing action or commit, then report
that attribution as a breakdown of those buckets. For example, 30 ms of
verification inside a 100 ms view subscription is part of that 100 ms, not
another 30 ms to add. For asynchronous work, interval containment alone does not
establish a caller; use explicit parent or operation identities where intervals
can overlap.

Bracket the complete subsystem entry point before timing its inner helpers.
Input collection and digest construction outside a narrowly named verification
helper can cost more than the check itself. Keep the enclosing phase total and
its call count beside the inner breakdown, and verify that the timeline cap was
not reached. Detailed instrumentation on millions of reads can itself dominate;
use a separate diagnostic to count them and return to lightweight entry-point
timing to verify the optimization.

Use one capture for each reconciled time breakdown. A diagnostic's node times
cannot be assembled into a different run's median, and sampled CPU time is a
separate attribution from elapsed spans. When an optimization moves work before
an interaction, capture both startup and interaction counts to prove the work
moved: a separate reactive derivation can remain lazy until the first selection.

## 4d. Verify narrow reads and reference preservation separately

When a derivation delegates to a helper, inspect its emitted argument and result
schemas before changing its types. The transformer may already narrow some
inputs. Record the schema changes beside actual read counts and timings: lazy
materialization can make a smaller declaration perform the same reads.

A [generic pass-through derivation](../../common/concepts/computed/computed.md)
can declare only the fields it inspects while forwarding the original values.
Test that boundary with a source containing fields outside the constraint. Check
the returned reference's identity, read those extra fields through a downstream
consumer that declares them, and update the source to verify that the consumer
remains reactive. Equality of the initial JSON alone cannot distinguish a live
reference from a detached copy.

For labeled built-in results, also test the persisted field labels. Give source
fields distinct confidentiality and integrity labels, pass their references
through the actual derivations, and inspect the downstream field views. When a
field path crosses a link, use the resolved view from
[`cfcLabelViewForResolvedCellWithStatus`](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/runner/src/cfc/label-view.ts)
and check `readFailed`: a failed metadata read is not an absent label, and a
view of only the intermediate link document can miss the target's labels. Record
the flow-label and enforcement settings with the result. Include a rebuilt
record as a contrast to expose label propagation caused by copying. A flat
pass-through test does not prove a wrapper, grouping, or sorting pipeline;
exercise the composition the candidate uses. Measure selected-detail latency
again if preserving references moves decoding or formatting into that path.

## 5. Isolate, then pin it with a benchmark

You are done narrowing when you can write a benchmark. That is the honest test:
a source you understand can be provoked directly, and one you cannot provoke is
still a hypothesis.

Write it before the fix, and confirm it **correlates** — that it moves with the
real measurement rather than merely being fast. A benchmark that does not track
the thing users feel defends nothing. [`BENCHMARKS.md`](../../../development/BENCHMARKS.md) owns
that lane: where bench files live, which ones CI runs, and how the trend reads
them.

Keep it. A benchmark that pins a fix usually lands as part of it.

## 6. Decide where the fix belongs

Every finding has two fixes available — make the work cheaper, or ask for it
less — and both exist at every level of the stack. A leaf at the edge can often
be made cheaper for every caller at once; a caller can often stop asking. A
pattern investigation usually surfaces the second, while the first is usually a
runtime change.

Look for both before choosing. The perf skill carries the causes this runtime
has actually produced, and the reasons an investigation that ends at the pattern
has often stopped early.

## What the client sent, and what came back

Every rung above measures time. A read that is too wide shows up in them as a
long span and a large upsert count, and neither says which documents were asked
for or which arrived — the question an over-wide sync turns on.
`CF_MEMORY_FRAME_LOG=<file>` answers it from the client's side of the wire: the
memory client appends one JSON line per frame in either direction, with the
frame's type and size, a watch mutation's roots and selectors, a commit's
operations and read-set shape, and every document a response delivered with its
size and top-level keys. The file holds a second kind of line as well: selectors
repeat across roots, so each distinct one is written once as a `dir: "selector"`
record the first time a root uses it, and every root after that names it by that
record's hash. A capture therefore has more lines than frames, and a count of
frames skips the selector lines.

Read it by pairing each outgoing watch with its response by `requestId`, then
asking three things of the pair: how many roots went out, how many documents
came back, and what those documents were. Grouping the delivered documents by
their top-level keys is a heuristic for the last: the record carries at most the
first twelve keys, so it separates a piece's stored result from a rendered tree,
a link, or a schema well enough to size each category, and a key absent from a
record is not evidence the document lacks it. A commit line carries its
confirmed reads split by document kind and path depth, and the count of reads
that asserted a document absent: a commit that walked deep into documents it had
never loaded is visible as depth and absence together, before the server rejects
it.

On a `cf` invocation against the Topics board this is what separated a survey
that produced sixty kilobytes of output from the twenty-five megabytes it
received to produce them, and named the selectors that asked for each part.

## The server side

A toolshed carries the same timing machinery as everything above, and reports it
over HTTP. Start there; a CPU profile of the server is step 3 here as much as it
is above.

### Which arm is this?

Under the `serverExecution` ON arm the server runs the derivations, so where you
point the instruments changes. Two probes settle it, and both belong in the
record beside any number:

```bash
curl -s "$API_URL/api/health/stats" | jq 'has("servingLoop")'
```

```bash
curl -s "$API_URL/api/meta" | jq '{shellServerExecutionDefine, serverExecution: .experimental.serverExecution}'
```

The first is true exactly when that process is serving. The second says what the
browser shell was _built_ with, and what arm the toolshed publishes. A define
baked at build time pins the shell's arm; without one, the shell runs the arm the
toolshed serving it publishes as `experimental.serverExecution`. Where that is
absent, as from a toolshed with no Runtime yet (`experimental: null`) or one that
predates the flag, the shell runs the first-party default, and this document
does not say which arm the server is on: read `servingLoop` instead. Clients declare their own
posture from their own environment too: the integration harnesses announce
`serverExecution=false` unless `EXPERIMENTAL_SERVER_EXECUTION=true` is set for
them as well.

A client on the other arm from its server is worth naming precisely, because it
is more dangerous than a broken instrument. Every probe keeps reporting
faithfully — the server's timing statistics and its serving-loop counters are
true readings of what that server did. What they are readings _of_ is a
configuration that ships in neither arm: an OFF-declared client still commits
its own derivations while the serving loop derives them too, so wave counts, the
settle series and the amplification ratio all describe a system nobody runs. The
numbers look fine. Check both ends before the run rather than trying to discount
them afterwards.

### Read `/api/health/stats`

One request, no harness, and it answers most of step 0 and step 1 for the server
process:

- `timingStats` — the process's logger timing statistics, keyed exactly as the
  `cf test` rows are and carrying `count`, `totalTime`, `min`/`max`, `p50` and
  `p95`. A serving toolshed runs the runtime, so `scheduler/run/action`,
  `traverse` and `runner/start/*` appear here meaning the _server's_ work.
- `logCounts` — the same per-logger counts, which is how a warning storm shows
  up as a number rather than as a log to grep.
- `slowQueries` — the last hundred query, watch, commit, or SQLite read
  operations over `CF_SLOW_QUERY_THRESHOLD_MS` (100 ms unless set; a local investigation sets it
  to `0` to record every operation), with the space; query and watch entries
  also carry the root and watch counts. `graph.query`, `session.watch.set` and `session.watch.add` entries
  attribute the traversal (`rootsVisited`, `rootsElapsedMs`, `slowestRoot`) and
  carry `managerReads`, the engine document reads across the whole request — the
  width a root count cannot show, since one root's declaration can fan out over
  many documents. `session.watch.add` and `session.watch.refresh` entries also
  carry `upserts`, the snapshots the frame delivered: a wide traversal that
  yields few is repeated server work, and a wide frame is transport and
  client-ingest work as well. A refresh by dirty document carries only `watches`
  and `upserts`: it re-evaluates by document rather than by root, so it has no
  traversal to attribute, and absent is the honest answer there. A refresh that
  evaluates a session whole is the exception, attributed as below. A watch set evaluated whole,
  or moved to a view replacement's roots, records an entry per part of the
  session's graphs it evaluated, and each such entry names the session
  (`sessionId`, `principal`), the views it held (`views`, whose roots are among
  the `watches`), the `part` (`demand`, `support`, or `selection` for a planner
  selection checked before it is accepted), and the `cause`. A request is filed
  under its own operation with cause `request`. A refresh pass that evaluates a
  session whole is filed under `session.watch.refresh`, with the reason the
  session owed that evaluation as the cause: `resume`,
  `lost-frame`, `failed-pass`, `routed-restore`, `support-replaced` (a
  selection that dropped a delivered root rebuilds the support part alone), or
  `unscoped-flush` (a pass that names no dirty documents). A request sent while
  the session owes a full evaluation is filed under that reason instead of
  `request`. A planner selection's check is filed under `view.selection`, and
  for a view's first selection it is the one walk the selection costs while
  nothing is committed to the space before the selection is delivered: the
  pass or watch request that delivers it then installs the graphs of that
  check. After a commit in between, the delivery is walked once more as the
  support graph grows. Neither the installation nor that walk has a
  support-part entry of its own: its time is within the entry of the pass or
  request that made the growth, a `session.watch.refresh` by dirty document
  where the pass delivered something, and a pass that delivered nothing
  records none. A
  `transact` entry also
  carries the commit's operation and read counts, its outcome (`ok`, the error
  name, or `threw` — a slow rejected commit records like a slow applied one),
  and `lockWaitMs`: how long the commit waited for the space publication lock
  before evaluating. Flush passes hold that same lock, so a `transact` whose
  `lockWaitMs` dominates its elapsed time was queued behind fan-out, not
  expensive itself. A `sqlite.query` entry carries the database handle's id
  (`db`), its outcome (`ok` or the error name), and the rows a successful read
  returned, recorded once the read's access has been checked again, so a read
  refused at that check records the refusal. The statement itself runs
  synchronously on the event loop, during which no other frame on the server
  runs; the entry's time also covers opening the space's store when it was not
  yet open, which can wait on I/O while other frames run. Read the traversal fields with the query
  evaluation cache's
  coverage in mind. The cache serves only whole, current-state evaluations: an
  eligible `graph.query` (without `atSeq` or keyed snapshots), each branch group
  established by `session.watch.set`, and a `session.watch.add` group when that
  session has no tracked graph for the branch yet. A subsequent
  `session.watch.add` for an already tracked branch extends the session's graph
  through `extendTrackedGraph()` and bypasses the cache because its result
  depends on what the session already covers. A page load that grows its watch
  set in batches therefore re-walks those later batches. Nonzero `rootsVisited`
  there is expected extension work, not evidence of a cache miss.
- `processMemory` — this process's memory in bytes, as `Deno.memoryUsage()`
  reads it at the moment of the request. `rss` is the whole process, a serving
  loop's worker included; `heapTotal`, `heapUsed` and `external` cover the thread
  that answers the request, so they leave a worker's heap out. Reading `rss`
  here measures the server at the address queried, however many other servers
  the machine runs. `rss` also moves with when the collector last ran and with
  which pages the operating system has compressed, by hundreds of megabytes on
  a busy server, so a growth in it smaller than that says nothing about a
  leak. For a reading that a leak moves and collection timing does not, a
  server started with `EXPOSE_GC=true` answers `/api/health/collected-memory`.
  That route runs a full garbage collection of the thread that answers, and of
  the serving loop's worker where the loop runs in one, then reports
  `heapUsed` and `external` for each, as `mainThread` and
  `servingLoopWorker`. Collecting pauses each thread, so the route answers 404
  on a server started without the variable; local development servers and the
  servers CI starts set it. Two readings differ by what the server retained
  between them, give or take a few megabytes of bounded structures still
  filling. `runtime/runner/integration/derive_array_leak.test.ts` reads its
  server this way, and its own isolate the same way, through
  `runtime/runner/src/collected-memory.ts`.
- `documentCaches` — the memory server's decoded-document cache, one entry per
  open space (`Engine.documentCache` in `runtime/memory/v2/engine.ts`) under
  the server's `totalBudgetBytes` (beside it the total `bytes`, and
  `totalBudgetEvictions`: entries given up to hold that total rather than a
  space's own bounds): per space, `entries` and `bytes` against `budgetBytes`
  and `maxEntries`, `held`, and the lifetime `hits`, `heldHits`, `misses`,
  `evictions`, `superseded`, `patchReplays` and `resumes`. `held` counts the decoded
  revisions the engine knows a reader may still hold, cached or not
  (`Engine.heldDocuments`): a read the cache does not serve takes the held
  copy in place of decoding the revision, so sessions watching the same
  documents hold one copy of each between them, and a walk over documents a
  session holds decodes none of them. A decoded revision's label map holds
  one object for each distinct label, shared with the other documents the
  engine has decoded, and one array for each distinct path
  (`Engine.sharedLabelMaps`), so in a heap snapshot a label many entries
  repeat appears once.
  A collected copy leaves `held` shortly after the collection. The occupancy
  figures (`entries`, `bytes`, `held`, and
  which spaces appear at all) are a snapshot of the moment — an exception to
  the paragraph below, as `commitRates` is; the seven counters accumulate. `hits`,
  `heldHits` and `misses`
  count reads of a document and nothing else, and each read that resolved to a
  stored revision lands in one of the three: `hits` for one the cache served,
  `heldHits` for one a held copy served, and `misses` for one that decoded or
  rebuilt the revision. A read of an entity that has no
  revision at all moves none of them, so they do not sum to the reads a space
  served. A corpus is read again by every load and every refresh, so a space in
  good shape shows `hits` and `heldHits` climbing across loads and `misses`
  rising only with
  commits. A commit misses, on the revision it has just written. The lookup of
  the revision before it, where rebuilding that document resumes, is not a read
  of the document and moves `resumes` rather than `hits`. The cache does not
  keep a document's history: caching a revision drops the older revisions of
  the same document, and `superseded` counts those, so it climbs with commits
  to documents that are read again and is not a sign of pressure. Two cases
  leave an older revision cached. A read at an older seq that the cache does
  not serve rebuilds the revision it asks for unless a reader still holds a
  copy of it, and caches it beside
  the newest only while it fits without evicting anything, until a newer
  revision supersedes both. A revision heavier than `budgetBytes` is served
  but not cached, so it supersedes nothing and the revision before it stays.
  `evictions` counts only what the bounds drop, and climbing while a corpus is
  being walked means its working set does not fit the budget.
  Where sessions hold that working set, the walk still decodes nothing and
  `heldHits` climbs with the evictions. Where nothing holds it, as on the
  first walk after a start, `misses` climbs instead and
  every walk is paying decode and deep-freeze for it again — on the Topics
  board that was most of a second of server time per walk. `patchReplays` counts
  the stored patch rows replayed to rebuild a patched document. A rebuild starts
  at the newest of that document's base, its newest snapshot, and the newest
  revision after those that the cache still holds, so a document under a run of
  patch commits costs one row per commit while it stays resident and the whole
  chain since its base or snapshot once it does not. The count climbing is
  therefore ordinary; `patchReplays` far above `misses` is the second case,
  where the document is being lost between the commits that write it and each of
  them is rebuilding it from the chain. Two callers rebuild: a read the cache
  did not serve, and the commit-time check that the pre-state a patch lands on
  carries no reserved schema reference, which reads only in a space whose
  commits or stored rows carry one. `resumes` counts the rebuilds that found a
  revision to start from rather than falling back to the base or the snapshot,
  so it says which of those two regimes a space is in: `patchReplays` close to
  `resumes` means rebuilds are replaying about one row each, and `resumes` near
  zero while `patchReplays` climbs means they are replaying whole chains.
  `resumes` cannot reach the number of rebuilds, because the commit right after
  a snapshot has no row before it to resume from, so roughly one rebuild per
  snapshot interval is a non-resume for a reason unrelated to residency.
- `commitRates` — the memory server's commit rates (`CommitRateTracker` in
  `runtime/memory/v2/commit-rates.ts`): the busiest of the spaces with a
  commit in the last ten minutes, and for each the busiest of the sessions
  that committed to it. A space and a writer both carry `minute` and
  `tenMinutes`, the commits of the last sixty seconds and of the last ten
  minutes, each as `accepted`, `rejected` and `operations`, the operations
  those commits carried whether or not they were applied. The ratio of
  operations to commits is the shape of the traffic: a person's edit is a
  few commits of several operations, and a loop is many commits of one.
  Every commit the engine decides counts, whichever path brought it: a
  client's `transact`, the server's own direct writes under its `server:`
  session, a delegated append, a served access-list change, and the serving
  loop's wave commits under the service session they are recorded under; a
  `transact` the server refuses before it reaches the engine counts too, as
  rejected. A writer is a session together with the principal the commit
  named, so one session reopened under another identity is two writers, and
  a commit from a session the server does not know is counted under its id
  with no principal. `storm` on a space is present while its commits per
  minute have stayed at or over the threshold for the sustained window, and
  names when that run began; a run ends the moment expiry takes the minute
  under the threshold, whether or not anything read the tracker then. The
  thresholds in effect ride along as the report's own `storm`, from
  `CF_COMMIT_STORM_PER_MINUTE` and `CF_COMMIT_STORM_SUSTAINED_SECONDS`
  ([`CONFIGURATION.md`](https://github.com/commonfabric/labs/blob/53830d9873f58354fc7d6b4f3c6b6868516e0a8d/docs/development/CONFIGURATION.md#memory-store)), and `storms` is
  how many retained spaces are in one right now, listed or not. The response
  stays bounded whatever the process serves: `spaces` is the union of the
  top sixteen by the minute and the top sixteen by the ten minutes, ordered
  by the minute's commits and then the ten minutes', a space's `writers` is
  the same union of its top eight, and `activeSpaces` and `activeWriters`
  say how many there were to choose from among the ones retained. The
  tracker keeps at most 1,024 spaces and 256 writers per space, evicting the
  one that committed longest ago past that, so at a cap the count is the
  cap. A count is exact to the second a commit landed in.
  [Alerting on a write storm](#alerting-on-a-write-storm) says what to do
  with it.
- `currencyDelivery` — what passed between the currency indexes of the
  spaces the memory server holds
  ([`serving-loop.md` §3b](../../specs/server-side-execution/v2/serving-loop.md)),
  as `CurrencyDeliveryReport` in `runtime/memory/v2/server.ts` describes it.
  `triggers`, `pulls`, `advancesQueued` and `holds` accumulate since the
  server started: a trigger tells a space that a space it reads changed, a
  pull is that space asking what changed, an advance is the work a commit
  queues in a space another one is waiting to hear from, and a hold is a
  space no other rests on for a while because the same change kept coming
  back to it. `armed` is how many pairs of a space and a space it reads are
  waiting to hear now. `spaces` lists the spaces a change came back to,
  most often held first and fifty at most, each with `laps` since its last
  hold, the `circle` of spaces the change last came round, `holds`, the
  length of its last hold as `gapMs`, and `heldUntil` while it is held.
  Triggers that climb with `holds` at zero are a pipeline doing its work. A
  space listed with `holds` climbing is in a circle of spaces whose pieces
  keep changing each other's inputs; `cf inspect currency-cycles` names the
  pieces and documents on that circle from the stores.
- `sessionReports` — the diagnostics clients reported about their own
  sessions over the memory protocol's `session.report`
  ([`04-protocol.md` §4.14](../../specs/memory-v2/04-protocol.md)), best-effort
  and only from clients whose server advertises `sessionReportV1`, kept by
  `SessionReportLog` in `runtime/memory/v2/session-reports.ts`. The one
  reporter is the scheduler's remote-echo breaker
  ([plan](../../plans/scheduler-remote-echo-breaker.md)): `echoBreaker.trips`
  counts the times a client began deferring an action that kept rewriting a
  document another writer kept rewriting back, and `echoBreaker.clears` counts
  how tripped actions ended — `convergence` when the action wrote the
  document without changing it, `quiet` when it saw no echo for the
  breaker's quiet reset, `retired` when the action was unregistered, `evicted`
  when the breaker's bounded table dropped the pair. Both are lifetime counts.
  `recent` lists the newest 64 reports in full, oldest first, each with the
  `space`, the reporting `session`, its `principal` where the server knows
  one, the `document` (`id`, and `scopeKey`, the scope instance the action
  wrote — on a serving runtime a demanding session's rather than the
  reporter's own), the `action`'s scheduler id, and for a clear
  its `reason`, its `renewals` — echoes after the trip, each renewing the
  backoff — and `trippedMs`. A trip with many renewals and a long
  `trippedMs` is a loop the breaker held; a clear by `convergence` after a
  renewal or two is a disagreement that settled.
- `servingLoop` — the serving loop's counters
  ([`serving-loop.md` §7](../../specs/server-side-execution/v2/serving-loop.md)),
  present only when this process serves. `settle.series` is a ready-made
  per-authored-input latency series: admission to watermark coverage, with the
  wave and cycle counts behind each entry. `actions.entries` lists up to 50
  of the actions the serving runtimes spent the most wall time on, most first,
  each with its `space`, its scheduler id (`action`), and where they are known
  the result cell of its `piece`, its `pattern` and `module` names, and where
  it is authored (`src`); then its `runs`, how many of them a change to its
  inputs caused (`inputRuns`, a retry of such a run included), and its
  `totalMs`, `longestMs` and `lastMs`. `inputRuns` says what causes the runs
  and `longestMs` how slow one of them was; `totalMs` over `runs` is the mean.
  The ranking is bounded rather than exact: each host tracks at most 512
  actions, an action that loses its row to a costlier one and runs again
  starts a new row, and so its counts, from that run, which is the exception to
  the lifetime accumulation described below. `dropped` counts the rows given
  up that way and the rows past the list's bound, and `droppedMs` their time
  and that of every run that never took a row, so an action whose runs never
  took one is in `droppedMs` and in no count. A run is counted when it ends, so
  an action still running, however long, has no entry yet, and an event
  handler has none at all. The first run of an action that takes a second or
  more is also logged, as `slow-action`, with the same identity.

Everything here but `processMemory`, which is a reading of the moment,
`commitRates`, which is a window rather than a lifetime,
`sessionReports.recent`, which keeps only the newest reports, and
`servingLoop.actions`, whose rows can restart as above, accumulates
for the process's whole life, across every space it has served, so
a phase is a difference between two captures rather than any single one — and
**only `count` and `totalTime` subtract**. `min`, `max`, `p50`,
`p95` and the CDF describe the whole lifetime; differencing them yields a number
that looks like a phase percentile and is not one. What a diff of the two
additive fields does give you honestly is the phase's call count and its mean.

For a phase _distribution_, the process has to have seen only the phase, so
start a fresh toolshed and capture once at the end. The logger does carry a
delta reservoir (`resetAllTimingBaselines()`, surfaced on `globalThis` and read
back as the `*SinceBaseline` fields and `cdfSinceBaseline`), but nothing on the
health route sets it, so it is reachable in a browser console and not in a
server you are talking to over HTTP.

Whichever way you capture, capture sparingly: each timing row carries its whole
CDF, which puts the response into the hundreds of kilobytes after even a single
deploy. Read it at phase boundaries — polling it is its own load.

The serving loop's own phases are wrapped as `executor/wave/cycle`, `/drain` and
`/settle`. Read them against `wavesBudgetExhausted`, which is a censored
measurement: a wave that overruns the flush deadline reports that deadline
however far past it the wave ran, so the counter says how often and the span
says by how much.

With the loop in a worker, each request over its port is timed on both sides:
`executor/port/request/<method>` on the side that asked is the whole round
trip, and `executor/port/handle/<method>` on the side that answered is the
handler's own time, so their difference is what the request spent waiting for
the other thread's turn and in transit. A wave commit under the worker is the
`sink.commitWave` request, and its `executor/wave/commit` phase is that round
trip plus the sink's bookkeeping around it. With the commit overlapped with
the next cycle (`SERVER_EXECUTION_OVERLAP_COMMIT`), `executor/wave/commit`
still names the whole round trip, and `executor/wave/commit-wait` is what was
left of it when the loop finished the commit: the remainder after the next
cycle's drain and settle ran over it, or, when nothing but the loop's own
echoes arrived and the committing cycle finished it itself, the whole of it.
The two cases are told apart by `executor/wave/commit-wait` against
`executor/wave/commit`: a wait near the round trip is a quiet cycle, a wait
well under it is the overlap at work.

`memory/frame/queue` against `memory/frame/handle` splits an inbound frame's
time into waiting behind the frames already in flight on its connection and
doing its own work. Only the second is that frame's cost, so a queue time far
above every handle time is head-of-line blocking, and the fix is at the frame in
front rather than at the one that reported it.

`memory/flush/queue` against `memory/flush/refresh` is the same split one level
coarser, on the push side: a flush **pass**, never a frame. `refresh` covers
every dirty space the pass selected and every frame those sessions were owed, so
a large batched fan-out and one expensive send are the same number here and
dividing it to recover a per-frame cost is unsound. Read it as a bound instead —
a client's push waits at least the refresh delay plus these two — and reach for
`servingLoop.push` when the question is which sessions a batch served.

`memory/watchAdd/total` covers each `session.watch.add` handler from admission
through completion, including duplicate or empty additions, rejected requests,
and failures. An addition whose response carries documents sends that response
in the step that records them, so the row includes its outbound schema
preparation, encoding, and hand-off to the transport; any other response goes
out after the row closes. `slowQueries` records successful additions over its threshold, measured from
evaluation through response assembly. `memory/response/prepareSchemas` against
`memory/response/sendRaw` splits each outbound message, response or effect, into
schema-table compression and the hand-off to the transport;
`memory.compression/send/encode` is the websocket compression that follows, on
whichever side is sending; its detail carries the payload's length in characters
and the frame's size in bytes on the wire (UTF-8 for a text frame), so a capture
can say what a costly encode carried.

### Find sessions watching or caching a particular schema

`GET /api/health/document-interests` accepts an exact `space` and `cid:` document
`id` and inspects the co-hosted memory server's existing session indexes:

```sh
curl --get "$API_URL/api/health/document-interests" \
  --data-urlencode "space=$SPACE_DID" \
  --data-urlencode "id=$SCHEMA_DOCUMENT_ID"
```

Query the worker that serves this space; another worker can correctly report
no matches.

The HTTP route accepts only `cid:` IDs; mutable document IDs such as `of:` are
rejected. The lookup uses the shared `space` scope and the main branch (the empty
string); pass `branch` to inspect another branch. It opens no storage, evaluates
no queries, serializes no document
contents, and changes no watches or delivery state. Like `/api/health/stats`,
this route is public today: toolshed applies no authentication or access gate
to it. Anyone who can reach it can see which principals retain a named
content-addressed document and whether their sessions are connected. The
[security roadmap's Diagnostics item](../../../plans/security-privacy-roadmap.md#e-private-operations)
tracks the operator gate and the longer-term private-operations boundary.

Each matching row identifies the `sessionId`, authenticated `principal`,
optional delegated `actingPrincipal`, and owning `connectionId`. Its `client`
report identifies the application, loaded labs Git SHA (or `null`), runtime
instance ID, reserved generation field, and instance start time. The report is
`null` when the client supplied none or a malformed report. This is self-reported attribution, not device or
code attestation; it names no browser or individual tab, and multiple runtime
instances may belong to one process. See
[client attribution](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/memory/README.md#client-attribution)
for host wiring and report lifetime.

The row distinguishes direct watch declarations (`directWatchCount`) from
delivery-cache entries (`cached`) and graph-cache entries (`graphCount`), with
separate view-demand cache fields. Graph entries can arise from following links
or loading schema dependencies. Counts include absence records, so they
attribute interest rather than measure retained bytes; shared object references
are not separate copies.

Use this lookup when an investigation needs session attribution for a known
schema CID. Aggregate retention counts can reveal subscription accumulation,
but cannot identify the sessions responsible for retaining that schema.

The response includes detached sessions still held during their grace period
and marks expired ones not yet pruned. Reading this diagnostic does not prune
them. It reports `totalMatches` but returns at most 100 rows, or a smaller
positive `limit`; `truncated` indicates omitted rows. It scans watch declarations
and graph indexes on demand, so use it for a targeted investigation rather than
automatic dashboard polling.

This is a current snapshot of one process, not a history of requests or a heap
census. It does not attribute the process-wide schema registry or engine caches
to sessions. An old schema in a session does not prove the client runs old code:
a current client can retain a historical subscription. A restart or session
eviction removes the attribution evidence. No registered memory server returns
503; an unknown space returns an empty report without opening it. A missing
document can still match retained watches or absence records.

### Alerting on a write storm

A write storm is one space committed to far faster than any person drives it:
on the Topics space, four sessions re-persisting the same documents ten times
a second between them, which held the instance serving it at full CPU for a
day. `commitRates` is the five-minute diagnosis. The space is at the top of
`spaces`, its `storm` field says when the run began, and its `writers` name
the sessions and principals to look at, with `operations` close to the commit
count where the loop writes one document per commit. Reading it again after a
deploy is what verifies the fix: the space's `minute` falls to its steady rate
while `tenMinutes` still carries the storm, and ten minutes later both do.

`sessionReports` says whether the clients' remote-echo breakers caught the
loop. A breaker that tripped on a storming space reports it on its own
session, so the same server lists a `trip` naming the session `commitRates`
blames and the document it kept rewriting, and that session's `minute` falls
to about one commit per backoff while the breaker holds it, where the tripped
action is most of what that session writes; its other actions' commits still
count. A storm with no trip from its writers is a loop the breaker does not
see, such as a client on a build without it or a loop between two documents
rather than one, or a report that did not arrive, since reporting is
best-effort. The
reports also leave the process as the `ct.memory.echo_breaker` counter on the
same `memory-server` meter, with `space.did`, the `event` (`trip` or `clear`),
and for a clear its `reason`.

The server judges a storm itself, so an alert needs no window arithmetic of
its own: a space whose commits in the last sixty seconds have stayed at or
over `CF_COMMIT_STORM_PER_MINUTE` for `CF_COMMIT_STORM_SUSTAINED_SECONDS`
(120 and 300 unless set) is in one until that count falls under the threshold.
The same decision leaves the process as the `storm` attribute of the
`ct.memory.commits` counter, which every decided commit increments with the
space DID (`space.did`) and its `outcome` (`ok` or `rejected`), on the memory
server's `memory-server` meter beside `ct.memory.operation.*`.
Under Deno's native OpenTelemetry (`OTEL_DENO` with `--unstable-otel`, which
the deployed toolshed runs under) the counter reaches the host's collector
and SigNoz with the rest of the meter; with `OTEL_ENABLED` alone it is an API
no-op, as the runtime bridge's instruments are.

The alert rule itself lives in SigNoz, which this repository does not
configure, so wiring it is a step on the host rather than a change here. Build
it in SigNoz's query builder: a metric-based alert whose query is the metric
`ct.memory.commits` filtered to `storm = 'true'`, aggregated within each
series as `Rate`, which SigNoz picks on its own for a cumulative sum, and
across series as `Sum` grouped by `space.did`, with the threshold "above 0"
matched on the last value (SigNoz's `last` match type, evaluated every
minute). It fires for the spaces with a storm-labelled commit in the trailing
minute, so it raises as soon as the first such commit is exported and can stay
raised for up to a minute after the server clears the storm, plus the
collector's export delay either way; it needs no sustain of its own because
the server has applied one, and it reads zero again once the labelled series
stops moving. The other match types widen that bound: "at least once in the
last five minutes" keeps the alert raised for five minutes after the last
positive sample. Do not write the rule in
SigNoz's PromQL layer. On this counter, which Deno's OpenTelemetry exports as
a cumulative sum, its `rate()` and `increase()` over the quoted dotted name
return a scaled running total rather than the change, so a space that stormed
once reads as storming for as long as its series exists; the builder's `Rate`
reads the change. The same builder query without the storm filter, with a
threshold of 2 a second, the 120 a minute the server judges by, held for the
sustained window, says the same thing with the thresholds in SigNoz rather
than in the server's environment, and is the one to reach for when the two
should differ. The host's netdata and the ops agent watch the
process, not this counter: a CPU alarm from either says an instance is busy,
and `commitRates` on that instance says which space and whose sessions made it
so.

The defaults are held to the Topics space's own history by
`runtime/memory/test/commit-rates-traces.test.ts`, which replays ten-minute
stretches of the space's 2026-08-18 export through the tracker. The densest
stretches of the July 2026 storms ran at four to seven hundred commits a
minute and are reported within the sustained window plus the first minute
needed to reach the threshold. The busiest stretches of the three quiet weeks
after them are cold board loads, which put up to 346
commits into one minute and nothing into the next, and in those weeks the
space never stayed over the threshold for a second minute. One stretch of the
July 22 storm ran at about a hundred commits a minute, touching the threshold
for a few seconds and never holding it: two sessions alternating one result
slot at the cadence a saturated server gave them. The alarm is for the rate at which a space
saturates its server, and a loop under that rate is what the scheduler's
remote-echo breaker, which counts one session's rewrites of one document,
exists for
([`../../plans/scheduler-remote-echo-breaker.md`](../../plans/scheduler-remote-echo-breaker.md)).

### Profile the process

A toolshed is a Deno process, so the recipes in step 2 apply to it: run it under
`--inspect` and attach DevTools, or drive V8's profiler from inside it with
`node:inspector`. Take the profile over a bracketed phase — the marks have to be
in this process, which for a server means the health-stats capture either side
rather than a mark in the test that provoked it.

For a local investigation the dev scripts own the wiring:

```bash
./scripts/start-local-dev.sh --port-offset 2 --inspect
```

starts the toolshed under `--inspect=127.0.0.1:<9229 + offset>`, and
`http://127.0.0.1:<that port>/json` names the WebSocket debugger endpoint.

Attaching DevTools suits a phase you can provoke by hand. A phase another
process provokes — a browser load driven by a harness, a CLI run — wants the
capture scripted so the bracket is exact: connect a WebSocket to the debugger
endpoint, send `Profiler.enable`, `Profiler.setSamplingInterval` and
`Profiler.start`, hold the connection open while the provoking process runs,
then `Profiler.stop` and write the result's `profile` to a `.cpuprofile` file,
which Chrome DevTools and speedscope both load. When the provoker cannot signal
the driver directly, a sentinel file the driver polls for is the honest bracket:
the provoker touches it when its observable effect lands, and the poll's
looseness costs trailing idle samples, never attribution.

To say what ran inside the window, difference `slowQueries` around it the same
way as the timing rows: it is a bounded list, so capture it either side and read
the new tail — each entry names the operation, the space, and the watch counts
behind one server span the profile just weighed.

OTEL spans exist behind `OTEL_ENABLED` with a collector to receive them, and are
the right instrument for a deployed server rather than a local investigation.

### Take a heap profile of a running toolshed

Each serving worker of a toolshed runs V8's sampling heap profiler from its
start, and so does the main thread where `HEAP_PROFILE_MAIN_THREAD=true`, where
the process has sys access to `inspector` (the release binary, and `-A`). An
isolate without it serves unsampled: a worker's entry in the manifest carries
the error that kept sampling from starting, and on the main thread the round
fails with that error in the log. V8 records the stack of about one allocation
in every 512 KiB and keeps the record while the object lives, so a profile
attributes what the heap holds now to the functions that allocated it. At that
interval the sampling costs the sampled thread nothing measurable.

The main thread's sampling is off by default because of what it costs the
workers. The sampler holds an inspector session open on its thread, and Deno
holds every worker started from a thread with an open session for a debugger:
500 ms before the worker loads its module, and 500 ms more when its first
message arrives. The main thread starts the serving and compile workers, so
with its sampling on, each serving worker's `worker.init` takes about 500 ms
in place of a few, and a space placed on a worker that is still starting waits
for it. Turn it on while looking for what fills the main thread's heap.

SIGUSR2 writes the profiles:

```bash
kill -USR2 <toolshed pid>
```

It writes each serving worker's profile, and the main thread's where it
samples, into `HEAP_PROFILE_DIR` (default `toolshed-heap-profiles` under `TMPDIR`, else under
`/tmp`), and beside them a manifest, `heap-<pid>-<time>.json`, naming each file
and the spaces placed on its worker. The log says when the round starts and
where its manifest is. A second signal during a round is ignored. The directory
is created readable by the toolshed's user alone, and each file is made so.

Chrome DevTools' Memory panel loads a `.heapprofile` as an allocation sampling
profile; two taken apart show which code's live allocations grew in between.

A full heap snapshot of a running toolshed is not offered: V8 needed about
twelve times the heap to build one (6 GB for a 449 MB heap), with the file
written whole or in chunks alike, so on a host near its memory limit a snapshot
of a grown process ends it.
