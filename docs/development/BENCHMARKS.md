# Benchmarks

How the repository's `deno bench` files run in CI, where their results are
charted, and the constraints a bench file must satisfy for that tracking to
work.

It also holds the measurement helpers and the demonstration that share those
files' subject matter without being bench files themselves — the Topics browser
measurement and the Topics board demo below are both of that kind — so that a
reader looking for how a workload is measured finds all of it in one place.

## Report the measured boundary

Record the revision, resolved runtime posture, machine and tool versions, fixture
size, and demanded outputs with the result. Report the observed sample count from
benchmark JSON; a requested iteration count is not necessarily the number of
samples the harness collects. Keep warmup and diagnostic invocations distinct
from the samples included in the reported timing statistic.

Name each timer's actual start and end. An explicit timer around an awaited
operation includes call setup and promise resumption that an internal timer may
exclude. Nested phase timers are not an additive decomposition of wall-clock
time. Collect read accounting separately with instrumentation disabled for timing;
stable read counts alone establish neither stable latency nor a speedup.

Use repeated interleaved arms and matched fresh fixtures for comparative latency
claims. For retention claims, warm the runtime and take repeated post-GC samples
that separate surviving state from setup garbage; one cold-runtime heap delta
cannot establish retained memory cost.

## The pipeline

The Benchmarks workflow (`.github/workflows/benchmarks.yml`) runs every four
hours on a schedule, on the dedicated runner group. It runs `deno bench --json`
over `runtime/runner/test/*.bench.ts` plus explicitly listed benchmarks in
`base/collections`, `base/js-values`, `runtime/fuse`, `runtime/memory`,
`base/data-model`, `runtime/piece`, `dashboard`, and
`patterns`. It uploads JSON stdout and a copy of stderr in the `bench-results`
artifact with 90-day retention. A bench file outside those paths does not run in
CI until it is added to the workflow. The workflow's manual trigger measures a
specific commit.

The team ops dashboard charts benchmark trends on its `/bench` page, and its
trend reads one completed run per four-hour window from those artifacts. Each
benchmark is identified by its origin file, group, and name. The report's CPU
field divides that benchmark into one line per processor. The dashboard never
connects measurements from different processors. A report without a CPU
identity is unusable for trends because its measurements cannot be assigned to
a processor.

The trend compares the 75th percentile of each benchmark between runs, not its
average. `deno bench` measures a benchmark for a roughly fixed wall-clock
budget, so a single stalled sample raises the reported average by the length of
the stall divided by that budget, no matter how many samples the run collected.
The runners stall for a fifth of a second often enough to matter, and against a
budget of half a second that is a quarter added to the average — the size of
the moves the trend exists to find.

The 75th percentile is far enough up the distribution to move when a change
makes some but not all of an operation's runs slower, and far enough down that
a stalled sample or two cannot reach it. The fastest sample survives a stall
equally well, but it is the floor of the distribution and so is blind to a
change that leaves the floor alone and widens everything above it — a slow path
taken only sometimes moves nothing it can see. That is why the trend does not
read `min`.

How much protection that is depends on how many samples the run collected,
because the 75th percentile ignores the slowest quarter of them and no more. A
benchmark that fits 31 samples into the budget absorbs seven stalls before one
reaches the figure the trend reads; one that fits 11 absorbs two. The slowest
benchmarks in the repository are down at that end, so a benchmark written to
take tens of milliseconds per iteration is buying less of this protection than
one written to take tens of microseconds.

What the trend still cannot see is a change confined above the 75th percentile,
and on a user-facing timing that tail is what a person actually notices. Reading
it from these runs would first need the runner's stalls told apart from the tail
the code itself produces, which the current sample counts do not allow: on the
busiest processor `p99` puts 11% of neighboring run pairs more than a quarter
apart with no change behind them, against 2% for the 75th percentile. Until
that is separable, the drill-down's ladder from `min` to `max` is where the tail
is visible. A benchmark that measures a whole user-facing journey rather than
one operation has a different balance here, because its tail is the thing being
measured.

The runner group does not make two runs comparable, and the processor field
only goes part of the way. Over a forty-five day stretch the group served six
processor models, and within one model two runs have measured a fifth apart on
work that touches no repository code, because a run gets whatever share of a
shared host the other tenants leave it. So every run also measures the machine,
through the benchmarks in `dashboard/machine-calibration.bench.ts`,
which call no repository code. The dashboard divides their geometric mean out of
each step of its index, and leaves them out of the index, the benchmark count
and the drill-down. See
[the investigation](../history/development/performance/2026-08-benchmark-headline-machine-noise.md)
for what an uncorrected run did to the tile.

That correction reaches as far as the machine and no further. A host that is
busy for the whole job is measured and divided out. Anything that slows one
phase of the job and not another is not, because the calibration is one
measurement taken at one point. The browser benchmarks below are the case to
hold in mind: they run against a toolshed this same job started, and contention
between the browser and that server sits inside their numbers with nothing to
subtract it against.

Which point of the job the calibration is taken at is `deno bench`'s to choose,
not the workflow's. It does not run files in the order they are listed: listing
the same files in reverse produces the identical report, and the two browser
files run first rather than last where the list puts them. The order it picks
is stable — repeated runs of one file set agree — and stability is what the
calibration actually needs, because a ruler read at the same point of every job
compares across jobs. Adding a bench file to the list does not place it, so
neither the calibration's position nor any other file's can be arranged from
here.

Benchmark results are not gated, and neither is CI wall time. The counts CI
gates on include the measured-set coverage gate (`tasks/coverage-gate.ts`, a step
of `Status`), the read limits of the headless lunch-poll render fixtures
([below](#headless-render-read-limits), tests of the `pattern-unit` suite), and
the Topics read and graph limits ([below](#the-read-budget), tests of the
`pattern-integration` and `pattern-integration-opposite` suites). None of them ingests benchmark results, so a bench
regression shows up as trend drift on the dashboard rather than as a failing
check.

The dashboard (https://dashboard.saga-castor.ts.net/, on the tailnet) serves
the numbers behind its benchmark tiles and `/bench` page as JSON, read from
what it already holds, so reading them costs no GitHub requests:
`/bench/tiles.json`, `/bench/runs.json` and `/bench/steps.json`. "Benchmark
data as JSON" in `dashboard/README.md` describes them, and how to read them to
find the commits behind a rise a tile reports. Download `bench-results`
artifacts from GitHub only for what the dashboard does not hold: runs older
than its 45-day window, and the raw report with its sample counts.

Most packages with benches define a `bench` task for running them locally
(see `runtime/runner/deno.jsonc`); otherwise invoke `deno bench` on a
single file.

`runtime/state-inspector/test/reconstruct-range.bench.ts` is a local replay
benchmark. It holds the replay suffix fixed while growing the preceding history
from 100 to 10,000 revisions, covering snapshot-backed reads and exact-row reads
within a multi-operation commit. Fixture construction and output assertions are
outside the timed interval. Run it with `deno bench -A` and the file path.

`runtime/runner/test/view-replication.bench.ts` measures view selection through
chains of 100, 300, and 1,000 computations, each mixed with an equally large
unrelated chain. Fixture construction stays outside timing; index construction
and selection are measured together. The selected action count and exclusion of
the unrelated chain are checked outside the timed interval.

`runtime/runner/test/demand-pass.bench.ts` measures the demand read a serving
loop's demand pass makes, for one client session whose watch reaches 1,000,
5,000, and 20,000 documents: the memory server's `demandForSpace()` and the
fold of its result into the loop's `DemandMirror`. `unchanged` reads demand
nothing has written since the last read, and stays flat across the sizes;
`one watch added` rebuilds the session's share and folds in a change of one
key, and grows with the session's closure. The fixture's watch evaluation stays
outside timing.

`runtime/runner/test/view-producer-proof.bench.ts` measures a client's currency
proof over 10, 14, 18, and 36 producers, where each producer reads the preceding
two outputs. This shared ancestry exercises repeated paths to the same upstream
value. Replica setup and plan indexing stay outside timing; the timed interval
covers one proof against unchanged values.

`runtime/runner/test/eager-link-read.bench.ts` measures an eager schema read of
a list of 200 and of 2,000 links to row documents, each row linking to one
shared subject that the schema reads as a handle, so each row crosses two
links. Nothing in the fixture is labeled, so the timing includes the read of
each crossed document's stored labels that a read makes whether or not any
exist. Fixture construction and opening the transaction stay outside timing;
the timed interval is the one `get()`.

`runtime/runner/test/executor-sustained-input.bench.ts` measures how long the
serving watermark takes to cover an input while input keeps arriving. Each
iteration opens a fresh served space outside the timed interval, then starts a
stream that commits one input at every settle barrier and stops after eight wave
cycles. The timed interval runs from the stream's start, which commits its first
input, to the watermark document covering that input. Each iteration writes the
per-input admission-to-coverage times and cycle counts, summarized as P50, P90
and maximum over every streamed input, and the loop's exhaustion counters, to
stderr.

`runtime/runner/test/materializer-writers.bench.ts` measures
`collectMaterializerWritersForLog()` over logs of 100, 1,000, and 3,500 deep
reads of one document, the entity eight materializers write, each materializer
overlapping only a read near the end of the log. Index registration and log
construction stay outside timing; the timed interval covers one collection, and
the writer count is checked after it.

## Constraints on bench files

**Stdout must stay pure JSON.** The workflow redirects all of stdout to
`results.json`. One stray line printed by any bench file corrupts the
artifact for every benchmark in the run, not just the offending file. A
validation step (`tasks/check-bench-report.ts`) fails the run when stdout
carried no report, a report that will not parse, or anything besides the
report, and when the report is missing what every tile needs of it: the
processor identity, a product measurement, the machine calibration, and each
of the key benchmarks. That last is a set rather than the whole report — a
product benchmark that stopped reporting passes it, and shows up as its own
series ending on the chart — and each of these shows up as a red run in the
Actions tab. What keeps a corrupt artifact off the charts is the dashboard
dropping one it cannot parse, rather than the run's color: a red run's
measurements are charted like any other run's. This applies to
module-scope code as well as bench bodies. Write diagnostics to stderr.
Module-scope
diagnostics may use `console.error`. The JSON reporter
captures console output from benchmark bodies, so body diagnostics that need
to reach the workflow must write to `Deno.stderr` directly. The workflow copies
stderr to `diagnostics.log` in the uploaded artifact and also shows it in the
workflow log. A stray diagnostic once corrupted every benchmark artifact for
five weeks before anyone noticed.

The `cf-bench/no-lost-diagnostics` lint rule (`tasks/lint-bench-console.ts`,
registered in the root `deno.jsonc`) holds both halves of that in place, so a
plain `deno lint` catches either mistake. In a `*.bench.ts` file, outside a
benchmark body, the four `console` methods that write to stderr — `error`,
`warn`, `trace`, `assert` — are the whole of what it allows, and every other one
is rejected. Naming the permitted four rather than enumerating the ones that
write to stdout is what makes that safe: a method nobody thought of, `dirxml`
say, is rejected rather than let through. Inside a benchmark body it rejects any
`console` call at all, written there or in a helper of the same file that a body
calls, however many hops away. A helper in another module is past what one
file's syntax tree shows, so write those with `Deno.stderr` too. The runner's
benchmarks do that through `benchDiagnostic()` in
`runtime/runner/test/bench-diagnostics.ts`.

**Read a transaction's journal before it commits.** A benchmark that reports
what it wrote reads `tx.journal.novelty(space)`, and a transaction holds that
journal only while it is open: `commit()` releases it on the way to settling,
and the same call afterwards reports nothing. A benchmark that times the commit
cannot afford the read inside its timed window either.
`runtime/runner/test/cell-set-flat-index-list.bench.ts` shows the arrangement.
Each of its write scenarios takes a callback and hands it the transaction just
before committing; the benchmark itself passes no callback, and instead runs the
same scenario once more, untimed, to fill in a report it writes once.
`runtime/runner/test/bench-write-accounting.ts` turns those attestations into a
document count and a byte count — one attestation per written path is not one
document and not one value, so adding them up directly counts some bytes twice
and misses others.

**Names identify chart series.** The dashboard tracks each benchmark by its
origin file, group, and verbatim name. Renaming a bench or its group breaks
the series: history stays under the old name and the renamed bench starts
over. Five of those keys are written out in `KEY_BENCHMARKS` in
`dashboard/bench-report.ts`: the topic board's `journey`, the 100-topic board
load, and the `home cold`, `home warm`, and `room` steps of
[the FabriChat setup benchmark](#setup-steps). The key benchmarks tile trends
those and nothing else, so moving or renaming one of them costs that tile a
fifth of what it reads, and moving the FabriChat setup file or renaming its
group costs three fifths at once. Two things hold that in place:
`deno task check-bench-workflow` fails a change that leaves one of those files
out of the workflow's `deno bench` list, and the validation step fails a run
whose report is missing any of them, which together keep such a change to a red
check or one red run instead of a hole in the history. So:

- Keep names stable. Never interpolate values that change as unrelated commits
  land: content hashes, byte counts, module counts, dates. If a name must
  identify a module, derive a label from its source filename, not from its
  content. Log volatile sizes to stderr instead.
- Keep names short. The dashboard has little horizontal room for series
  labels, and the origin file and group already carry context, so the name
  should not repeat them.
- Keep names unique within a group. `Deno.bench` accepts duplicate names in the
  same group without an error and reports them as a single benchmark whose
  results array holds one entry per duplicate. A consumer reading one result
  per group and name silently drops the rest.

`runtime/runner/test/esm-verifier.bench.ts` shows the pattern: short stable
names, per-module labels derived from source paths, sizes logged to stderr.

**Time only the operation the name promises.** `Deno.bench` times the whole
body unless the body takes the context argument and calls `b.start()` and
`b.end()` around the part under test. A body that builds a runtime, a storage
manager, or a fixture of documents, and then measures without that bracket,
reports the fixture as though it were the operation. Two costs follow. The
first is that the benchmark cannot see what it is named for: before its
measurement was bracketed, `Cell equals - comparison operations (100x)` in
`runtime/runner/test/cell.bench.ts` spent 93% of its reported time building
and tearing down a runtime, so doubling the cost of `Cell.equals()` would have
moved it by 7%. The second is the reverse — a change to runtime construction or
to commit moves every benchmark shaped like that one, which reads on the chart
as a regression in whatever each is named for. The two `Cell getAsLink`
benchmarks in the same file show the bracket in place.

Many bench bodies in the repository still measure their fixture along with
their operation, so this is a rule for new benches rather than a description of
the tree. Bracketing an existing one changes the number it reports, which the
dashboard reads as a one-off step in that benchmark's line; the name stays the
same, so the series continues rather than restarting.

**The calibration bodies stay as they are.** The bodies in
`dashboard/machine-calibration.bench.ts` are the ruler every other
benchmark is measured against, so editing one moves its timings and the
dashboard reads that move as the machine changing under a processor that did
not change. Adding a benchmark to that file is safe, and so is removing one:
each pair of runs is compared over the calibration benchmarks they share, so
one present on only one side takes no part. Rewriting one is not. Two things
keep those bodies honest, and both are easy to undo by accident. Each runs long
enough — a few hundred microseconds — that the just-in-time compiler has
settled before the measurement, because a body of a few tens of microseconds is
measured partly interpreted and partly compiled, and which it is varies between
runs by more than the machine does. And each takes an explicit warmup, so that
settling happens before the timings start.

## The end-to-end navigation benchmark

`patterns/integration/topic-board-navigation.bench.ts` measures what a
person waits for rather than what a component costs: a browser loading a topic
board carrying dozens of topics, signing in, the cards appearing, opening a
topic, and following a crossref to a sibling. Its `topic board` group charts
each of those as its own series plus a `journey` series for the whole sequence,
so a regression lands on the segment that caused it.

The opened card is selected by the newest seeded topic's title. The board sorts
cards by last activity, and topics with equal timestamps can put a topic without
citations first. Only the newest seeded topics carry the citations navigation
follows.

Two further series in that group measure the Topics derivations rather than the
navigation over them, for the browser tier of [the Topics computation
plan](../plans/topics-computation-cost.md). Each charts a timed interval and
writes one read-accounted sample of the same operation to stderr; the reads and
the graph sizes are there rather than on a chart because a sample taken with
accounting on carries its overhead in the elapsed time and is not a latency
measurement.

- `comment` is a warm update: sending a comment on an open topic, which moves
  that topic's comment count and its last activity. It runs against a board of
  its own, in its own space, so its durable writes leave the navigation
  fixture's counts, activity, and card order unchanged. Each iteration
  comments on a topic that has none, so every iteration measures the same
  thing.
- `backlink` opens the topic the most siblings cite and waits for every row the
  topic's backlink derivation produces. `crossref` cannot measure that: it
  follows a citation outward from the newest seeded topic, which nothing cites.
  The segment reaches its topic through the shell's own navigation rather than
  by clicking, because a topic in the middle of the board is on no card or link
  the page is showing.

Under server execution the serving runtime computes those derivations, and with
web view-scoped replication on the page shows what it delivers without running
any of them, so the browser's worker may complete no run at all during either
operation. Both segments' timed samples declare `mayRunNothing` when the
deployment serves with server execution on, which permits that zero rather than
asserting it; with server execution off the browser computes the derivations,
and the guard stays. Neither segment takes its read-accounted sample under
server execution, and each writes a line saying so instead: the sample
attributes the browser's reads to the derivations, and what the browser runs
there is its echo of them, or nothing.

The comment segment needs the viewer to have a Profile, since the composer's
send button is disabled until `#profile` resolves to a named one. The field
beside it is not gated, so the draft is typed either way and it is the send that
waits. The first session of a run creates one through the wish's own create
surface; later sessions find it already there. One wait tells those two states
apart, so nothing races and nothing polls.

The `load` segment ends after the shell publishes its ready application and
selects the requested board route. Shell readiness is an explicit notification
from bootstrap; selecting the route does not require its topic data to have
rendered. This keeps the segment boundary independent of DOM mutation timing.

Each segment reaches its starting point with the timer stopped — `Deno.bench`'s
`b.start()` and `b.end()` bracket only the segment itself — so every iteration
measures one segment of a fresh navigation, and no benchmark depends on another
or on the order Deno runs them in.

Three things follow from it being an end-to-end measurement:

- **It needs more than Deno.** The workflow builds the toolshed binary, starts
  it, and relaxes the AppArmor restriction Astral needs, all before the
  benchmark step. Locally, start the dev servers and pass `API_URL` and
  `FRONTEND_URL`.
- **A failure is a red run, but not a lost window.** `deno bench` exits
  non-zero when a benchmark throws, and this one throws when the shell raises an
  uncaught exception or a navigation never completes. The report still lists
  every other benchmark, the workflow still uploads it, and the dashboard reads
  it: the run is red in the Actions tab and drops only the series it could not
  measure. A failed attempt also writes its phase, elapsed time, error, and
  main-thread IPC diagnostics to stderr, without requesting another reply from
  a possibly stalled worker. Successful latency samples and failed attempts
  remain separate. Each segment waits on the event it is waiting for, with no
  deadline of its own, so it fails when something is genuinely broken rather
  than when the runner is busy.
- **The `sign in` segment reads coarser than the others.** It calls the shared
  `login` helper from `@commonfabric/integration/shell-utils`, which polls the
  page on a 50ms interval, and a wall-clock measurement taken around a poll is
  quantized to its interval. Against a segment that runs in a couple of hundred
  milliseconds that is visible resolution, not rounding. The other segments
  wait on notifications and are unaffected.
- **The board's size is part of the measurement.** Changing it starts every
  series in the group over at a new scale, exactly as renaming a benchmark
  would. `CF_TOPIC_BOARD_TOPICS` overrides it for a local run that asks how a
  segment scales; CI leaves it unset, and the size in force is written to
  stderr and so into `diagnostics.log`.

`patterns/integration/topic-board-seed.ts` builds a board on its own,
which is how to get one for a profiling session without running the benchmark.
The seeder holds a subscription to the board's index using its durable result
schema. This keeps the current list demanded without subscribing to each
topic's full result. Set `CF_TOPIC_BOARD_DEMAND=full` in either board benchmark,
or pass `--demand=full` to the seeder, to run the full-result stress workload.
The fixture records `seedDemand`, and diagnostics name it. Both seeding modes
use the same benchmark groups; compare execution arms with the same setting.
These subscriptions do not bound every seeding read: controller writes also
pull their result to complete, and citation creation addresses the topics.

## The board scaling benchmark

One board of one size catches a regression but says nothing about shape: a
change that is flat at thirty topics and quadratic at three hundred looks the
same on the navigation benchmark's `board` series.
`patterns/integration/topic-board-scale.bench.ts` measures that same
thing — a signed-in cold load, timed until the board's first page of cards has
rendered — across board sizes of 100, 1000, and 10000, in a `topic board scale`
group whose series are named for the sizes. A user is shown the board's 50 most
recently active topics until they ask for more, and the benchmark never asks,
so every size renders 50 cards and what grows is the board behind them. The
boards carry no crossrefs, so the numbers describe the cost of the list rather
than of the join over it.

Rendered means every card of the page shows its title and its number badge
(`waitForBoardCards()` in `patterns/integration/topic-board-session.ts`). The
badge arrives a wave after the title, so a load ends at the last badge, later
than the last title, and the series takes a one-off step up where the wait
begins to require badges. Every iteration signs in as the one fixture
identity, and the board stores the page a user is shown per user, so only the
first load of a board by that identity is a first visit: every later one,
which includes every measured one since `Deno.bench` drops the first
invocation, is a returning user's load, served the page an earlier load
stored. The navigation benchmark's `board` series ends at the same wait, under
one identity of its own, and both points hold for it too.

`CF_TOPIC_BOARD_DEMAND=full` selects full-result seeding. The navigation
fixture's citations and the scale fixture's lack of citations are distinct
workloads, so their timings do not form a size-only comparison.

A second series per size, named `reopen <size>`, measures a reopen for the
browser tier of [the Topics computation
plan](../plans/topics-computation-cost.md): a topic this page has already opened
once, opened again, so that what it measures is reaching the topic rather than
computing it for the first time. It asks whether that cost grows with the board
behind the topic, which is the question this file exists for and which the
navigation benchmark's single board cannot answer. Reopening writes nothing, so
both series of a size share its one seeded board, and a size skipped for one is
skipped for the other.

It charts a timed interval and writes two samples per size to stderr: the timed
one, carrying that operation's graph size and timing, and a read-accounted one
of the same operation, paired with it as the lunch-poll read-scaling benchmark
pairs its diagnostic vote with its timed vote. What the read-accounted half
records is a zero — a row per lift reading no runs — and the zero is the
finding. It is recorded rather than omitted so that a reopen which begins doing
lift work shows up as rows, instead of as an unexplained shift in the timing
beside it.

The sample declares `mayRunNothing`, which waives one failure and only one: an
operation completing no run that carried an authored source location. A run
carrying a location the helper cannot parse still fails the measurement,
declared or not, because that is a reading it cannot place rather than an
absence of work.

Three measurements stand behind that shape, and
[the baseline report](../history/development/performance/2026-09-20-topics-computation-cost-baseline.md)
records them: a survey of four operation boundaries, a classification of the
runs a reopen completes against first-open controls, and the outcome once the
two refusal paths were told apart. They are trial counts from particular runs
in a particular environment, which is why they sit in that record rather than
here. What they establish, and what governs this series, is that a reopen's
runs carry no source location at all rather than one the helper fails to parse
— so the attribution check, which fails a sample only when everything it is
given fails to parse, has nothing to refuse, while the no-runs guard does. That
is the distinction `mayRunNothing` is scoped to.

Widening the interval would not recover a lift run worth having. Of those four
boundaries only the whole round trip yields one, and for the return leg:
measuring the return to the board on its own records no run of a topic's own,
since a topic's last activity is a stored value the board reads, while the
reopen beside it records none. Charging this series for a board render is what
widening that far would do, and the `<size>` series already measures it, at a
hundred topics costing an order of magnitude more than the reopen.

The sample reports `runsWithoutSource` beside its zero so that a zero taken
next to such runs does not print identically to one taken next to no runs at
all.

What does not apply to this workload is separating producer from consumer work,
there being no lift work to separate; [the
plan](../plans/topics-computation-cost.md) records that.

A reopen may run nothing in the worker at all, and the series declares
`mayRunNothing` because that was observed rather than to quiet the check in
advance: on a 100-topic board one iteration recorded a single scheduler run and
a later one recorded none, and a third visit to one topic recorded none.
What the interval times is the shell reaching a topic whose values are already
computed, so the worker having nothing to do is the substance of the
measurement. Each sample records the declaration beside its run count, so a
reopen that starts doing work again is visible rather than hidden.

What `reopen` does not measure is worth stating, because the plan's phrase is
"reopen or reconnect" and only the first half of it is measured here. The page,
its shell, its worker and its runtime client stay up throughout, so this is not
a runtime restart and not a reconnect. Neither is measured here. A page reload
is out of the helper's reach outright, discarding the realm that holds the
sample; a transport reconnect is not induced at all, since that needs a storage
relay the Benchmarks workflow does not run. Cold initialization is
measured separately, by the navigation benchmark's `load`, `sign in`, `board`
and `open topic` segments, and a warm update by its `comment` segment.

Only the 100-topic board runs today. The other two are declared and skipped,
because a board of that size cannot be built:

- Seeding cost grows faster than the topic count, because the board recomputes
  its whole crossref join and index on every write and every topic holds the
  board's own list. Measured on an Apple M3 Max seeding against a local
  toolshed: thirty topics take 33 seconds and 0.95GB of peak resident memory,
  sixty take 143 seconds and 1.6GB, and a hundred take 274 seconds — four and a
  half minutes — and 2.6GB. Three and a third times the topics costs eight
  times the time.
- Time and memory do not grow the same way, and only one of them is what
  actually stops a larger board. Peak memory is close to linear at roughly
  26MB per topic, so a thousand needs on the order of 26GB — more than a runner
  has, which is the binding constraint. Time extrapolates to several hours
  rather than to anything a scheduled job could absorb, and ten thousand is out
  of reach on both counts.
- Crossrefs are not the cause, and neither is the benchmark. Creating the same
  topic pieces standalone is linear and flat in memory — a hundred in
  twenty-five seconds, holding at about a gigabyte — but attaching them to a
  board in a single write is refused by the board's element schema, so there is
  no route that avoids the per-write cost.

Declaring the skipped sizes rather than leaving them out keeps the curve they
belong to written down, and turning them on is one edit:
`CF_TOPIC_BOARD_SCALE_LIMIT` raises the ceiling. A skipped benchmark is absent
from the report entirely, so the dashboard simply has no series for it and the
run stays green.

Because that ceiling is the board's cost and not a property of the benchmark,
the two skipped sizes should be enabled as part of whatever lowers it.

## Topics browser measurement

`patterns/integration/topics-browser-measurement.ts` is a helper that
measures one operation a caller drives in a Topics board's browser page, for the
browser tier of [the Topics computation
plan](../plans/topics-computation-cost.md). A caller invokes it around the
operation. Five benchmark series use it: `comment` and `backlink` in the
navigation benchmark, and one `reopen <size>` per declared board size in the
scale benchmark. Three of the five run by default: the two navigation series,
and `reopen 100`. The scale limit defaults to the hundred-topic board, so the
larger two are skipped with their load counterparts until
`CF_TOPIC_BOARD_SCALE_LIMIT` raises it.
Each charts the interval `timeTopicsOperation()` brackets, and each writes a
`measureTopicsReads()` sample of the same operation to `diagnostics.log`
alongside it. `reopen` declares `mayRunNothing` on that sample, because a reopen
completes no run for the call to attribute and the zero is what it has to
record; it writes its timed sample as well, for the graph and timing the
read-accounted half's elapsed time cannot speak for. Under a deployment serving
with server execution on, the two navigation series declare it on their timed
samples instead and write no read-accounted sample, for the reasons their
section gives.

### The posture a sample is labeled with

Every sample carries the server-execution posture the deployment under
measurement ran, printed in square brackets after the sample's label as
`[<mode> via <source>]`, so a diagnostics line says which mode produced it and
which statement of the posture that came from, without a reader knowing how the
run was started. `topics-browser-posture.ts` reads it from the deployment
rather than from the benchmark process's own `EXPERIMENTAL_SERVER_EXECUTION`,
which would label whatever it was told: the toolshed reports the posture it
serves at on `/api/meta`, and the shell it serves states its own through the
build define, where one is baked; without one, the shell runs the arm its
deployment publishes, and the reading below treats that bundle as stating
nothing. The worker refuses to initialize when its resolved posture
disagrees with the shell's declaration, so a page that loaded at all ran the
posture its shell declared.

The shell's define has two possible statements and they are not
interchangeable. The bundle served to the browser is the artifact the run
loads; `shellServerExecutionDefine` on `/api/meta` describes the shell its own
toolshed serves, which is the same artifact only when `FRONTEND_URL` and
`API_URL` name one origin. Both are read on every run, and what settles the
shell's posture is:

- both stating a define and agreeing — the posture, read from both;
- both stating one and disagreeing — refused, since they describe different
  artifacts and neither says what this run loaded;
- the bundle alone — the posture, whichever host served the shell, because the
  script the browser loads answers for itself;
- `/api/meta` alone, with the toolshed serving the shell — the posture;
- `/api/meta` alone, with another host serving the shell — undeclared, that
  define describing a shell this run never loads;
- neither — undeclared.

A bundle states nothing whether it could not be read or was read and carries
no define; that changes none of the above, and shows only in the reason an
undeclared posture records.

Reading a deployment has three outcomes. Where both halves state a posture and
agree, that is the mode. Where both state one and disagree, reading refuses,
because a client and a server on opposite postures exercise neither. Where the
deployment states the shell's half nowhere — a bundle with no define, or no
bundle that can be read — the posture is `undeclared`: a recorded fact about
the deployment, never the first-party default, which is a constant compiled
into the benchmark process rather than something the deployment said. So no
path labels a run from an assumption.

Whether `undeclared` is usable belongs to the caller, because strictness is a
property of what a measurement is for. A benchmark comparing two postures needs
a declared one and reads through `readDeclaredTopicsBrowserPosture()`, which
refuses the rest; the Benchmarks workflow builds its toolshed binary with
`EXPERIMENTAL_SERVER_EXECUTION` set, so the shell it serves carries a define
and the read succeeds. A test exercising these helpers does not care what
posture it ran under, reads through `readTopicsBrowserPosture()`, and carries
whatever it finds into its samples; the pattern-integration lane serves a shell
built with no posture defines, which is an ordinary configuration rather than a
fault. A sample taken under an undeclared posture prints `[posture undeclared]`
rather than a mode, so it cannot later be read as a measurement of either.

### What a sample records

`measureTopicsReads()` turns telemetry and body read accounting on in the
shell's runtime client, runs the operation, waits until the view has settled and
the runtime is idle, and turns both off again. From the `scheduler.run.complete`
markers it sums runs, `durationMs`, proxy accesses, the largest single run's
accesses, link resolutions, distinct documents, and registered dependencies, in
one row each for the board's pivot (`crossrefTable`) and its index by topic
number (`crossrefIndexOf`), the producers, one for the per-topic consumer
(`backlinksOf`), and one for every other run. It also records the scheduler
graph's node and edge counts before and after, the operation's elapsed time, and
the timing statistics the main thread and the worker accumulated over it, less
the helper's own requests. A timing row sums spans that can overlap, so its
total can exceed the elapsed time. Accounting is on for that elapsed time and
timing, and the sample says so. `timeTopicsOperation()` turns telemetry and read
accounting off before its interval and records that it did, then records the
same graph, elapsed time, and timing and no reads. Given a `Deno.bench`
interval, it starts the interval just before the operation and ends it at the
settled boundary, or where the operation or that wait throws. Both samplers need
the runtime client that signing in creates, so neither brackets cold
initialization, and a sample whose client is replaced during the operation
fails; a measured sample first turns telemetry and read accounting off on the
client it enabled them on.

A measured sample is taken against a program that `prepareTopicsProgram()`
compiles from the sources the board was seeded from, on an emulated runtime and
with `patterns` as the program root, as the topic board fixture deploys
it. The compile takes about a second, so a caller prepares one program and
passes it to each measurement. A lift is found by name: the helper parses the
module with the TypeScript compiler's parser, finds the one
`const <name> = lift(...)` declaration in it, and takes the position where that
call's first argument starts, so a candidate whose lines moved is measured
under the same names. For the one-argument `lift(<function>)` the Topics lifts
are written as, that argument is the function, whose position is the one a
run's `src` names. A lift written `lift(<schema>, <function>)` would yield the
schema's position instead, which the runs do not carry. The helper reads a
lift's compiled function out of the emitted module the same way, so a bracket
or a declaration inside a string, a comment, a template literal, or a regular
expression is read as part of that literal or comment rather than as code.
Three checks then tie the running code to the compiled program, and each
failure names the check that failed.
Every Topics module an action's `src` names must carry the compiled module's
content identity, the `<identity>` in `cf:module/<identity>/topics/...`; any
other identity means the sources read are not the program the board runs. The
page's worker must collect no pattern coverage, and no implementation preview
may hold a coverage hit call, because coverage instrumentation rewrites every
lift's code. Each running lift's preview in a graph snapshot, the first 200
characters of its function's source, must equal the first 200 characters of the
lift's function in the compiled module; a failure names the lift and the first
character that differs. A name not declared as above fails the measurement, as
does a lift's module that is running but holds no action at the lift's position
or runs in two versions. A lift is reported as not running, with zero runs, only
when its module has not started during the operation and no action's `src` names
the module's file under any path. A `src` naming that file under another path,
or the module itself under another root, fails the measurement instead.

A measured operation fails when it completes no run carrying an authored source
location, when an event commit fails, or when the page raises an error. The
first of those is waived by declaring `mayRunNothing`, which permits a zero
rather than asserting one: an operation that does complete such runs is
attributed as usual, and the sample records the declaration, so a measured zero
is distinguishable from an operation nobody measured. A run whose marker carried
no source location is counted apart, as `runsWithoutSource`, and reported beside
the zero so that a zero taken next to runs the sample could not place reads
differently from one taken next to no runs at all.

It also fails when its runs cannot be attributed by position: when the runs that
did carry a source location all carry one the helper cannot parse, or when the
board's pivot module is not running, since a measurement is taken on a page
showing the board. Neither of those is waived — a location that cannot be read
is a measurement that cannot be placed rather than an absence of work, and
`mayRunNothing` does not reach it. `topics-browser-measurement.test.ts` holds
that case with the declaration in force. A timed operation fails on a
page error, and when the worker's `scheduler/run` timing records no run, unless
the caller declares with `mayRunNothing` that the operation may run nothing; the
sample records that declaration. The count is of action runs the worker's
scheduler times with `runSchedulerAction`'s `scheduler/run` span; runs that
overlap share that span's timer, so it is a lower bound, and timing without that
span fails the sample. With telemetry off, a timed operation cannot observe
event commit errors. A measured sample of the same operation checks them, which
the caller pairs with the timed one, as the rendered lunch-poll benchmark pairs
its diagnostic vote with its timed vote; the timed sample's notes say so.

The helper does not record:

- Transaction-attempt reads. The runtime client's read-stats request enables
  body accounting only, so attempt reads come from the headless tier.
- Rendering apart from the spans the shell already times. The sample's
  `vdomApply` row is the main thread's `vdom-applicator/apply-batch`, applying
  worker VDOM batches' operations to the DOM. The main thread also records
  `vdom-renderer` mount and unmount spans, which wait on the worker,
  `vdom-renderer` batch spans around applying a batch, `vdom-applicator` dispose
  and remove-node spans, and `runtime-client/ipc/*` waits on the worker. Lit
  element updates, style, layout, and paint have no timing of their own and
  appear only in the elapsed time.
- Network bytes or subscription events, which it does not count, and storage
  work, which it does not attribute as body reads. Timing rows can still include
  the durations of subscription requests and of worker storage spans.

`topics-browser-measurement.test.ts` runs both samplers on a two-topic board in
which one topic cites the other: opening a topic and returning to the board runs
each named lift at least once with reads recorded, attributed to its own
implementation; an operation that demands nothing fails the measurement; a page
whose worker collects pattern coverage fails it with a message naming coverage;
a runtime client replaced during a measured operation fails it after telemetry
and read accounting are turned off on the client they were turned on in; and the
timed sampler turns off telemetry a caller left on. The decisions that need no
browser live in `topics-browser-measurement-core.ts` beside the helper, and
`patterns/dev/test/topics-browser-measurement-core.test.ts` tests them
under a plain `deno test`, partly against compiled text, previews, and module
identities recorded from the Topics sources in a fixture beside that test.
That fixture is a recording, and nothing recompiles the Topics sources to check
it, which is what lets those cases hold still as the sources move. It is taken
again by hand, when a case needs material the recording does not hold. The
compiled half comes from one command:

```bash
deno task cf check patterns/apps/topics/main.tsx --json --no-check \
  --root patterns
```

It prints a JSON document, and the whole compiled program is the string at
`files[0].output`: every module of it, each preceded by the
`// cf:module/<identity>` comment naming the identity that module compiles to,
which is the identity the helper's own compile reports for it. A lift's
`const <name> = (0, <alias>.lift)(...)` declaration is where to find the lift
in that text, and what the fixture records is the function the declaration
passes, which is what `compiledLiftText()` returns and what a preview begins.
The fixture's shifted identity is what the same command reports for
`/topics/main.tsx` after adding lines at the top of
`patterns/apps/topics/main.tsx`, as many as the case that reads that
identity names; the added lines come back out once the command has run.

No command prints a preview. A preview is what a running board reports for the
action at a lift's site: the implementation's `toString()` cut to its first 200
characters, carried on that action's node in a scheduler graph snapshot. The
browser helper reads one through `RuntimeClient.getGraphSnapshot()`, and a
headless run built with `topics-headless-fixture.ts` takes the same snapshot
from `runtime.scheduler` without a browser. The instrumented preview is one of
the same kind, from a board whose runtime collects pattern coverage, which
writes a `__cfPatternCoverage?.hit(` call before each statement; that call is
all the cases reading that preview ask of it.

## The Topics board demo

`patterns/integration/topic-board-demo.test.ts` is not a benchmark. It
is the browser demonstration the [Topics computation
plan](../plans/topics-computation-cost.md) asks T0 for and T5 records before and
after a change, so it sits beside that plan's browser tier rather than in the
testing guide.

It shows four actions on one board, as a single journey: the board listing its
topics, a topic opened from its own card, the backlink on that topic followed to
the topic citing it, and a comment added that the thread then shows. Its board
comes from `seedTopicBoard`, shaped so exactly one topic cites exactly one
earlier one. That fixture derives every title and body from the topic's index,
so two runs of the same size build boards holding the same material, and the
demo seeds into a space of its own so nothing else a lane left in the shared
space appears on it. `CF_TOPICS_DEMO_TOPICS` sets how many topics that board
carries; the default is small because CI runs it.

Record it with:

```bash
deno task demo patterns topic-board-demo
```

which needs FFmpeg, as [the demo
command](TESTING.md#recording-browser-integration-tests-as-video-demos)
describes. `deno task integration patterns topic-board-demo` runs the same file
without recording it.

It asserts what it shows, so a broken behavior fails it rather than producing a
recording that looks right. The file itself states which of its properties a
candidate may change without invalidating a before-and-after comparison and
which it may not; read that before weakening an assertion in it.

## The multiplayer contention benchmark

`patterns/integration/lunch-poll-vote-burst.bench.ts` measures what
several people editing one thing at the same moment cost each other: ten voters
each cast a vote on each of ten lunch-poll options, all hundred dispatched
before any settles, timed until every one of the ten clients holds the whole
result. Its `lunch poll` group carries one series, `vote burst 10x10 rendered`,
named for the views its clients hold.

It is the only benchmark in the repository with a second writer. Every other
bench file drives one runtime against storage it alone holds, so a write
conflict cannot arise in one, and the cost of a contended write — the rejected
commit, the rolled-back optimistic write, the re-run — is invisible to all of
them. This one runs ten runtimes, each in its own Deno worker, through
`patterns/integration/multi-runtime-harness.ts`. The benchmark passes
the harness no `apiUrl`, so it hosts an in-process storage server whether or not
`API_URL` is set, matching the resolved posture: a plain one when server
execution resolves OFF, and one with a serving loop attached when it resolves
ON, by `EXPERIMENTAL_SERVER_EXECUTION=true` or by the first-party default. Both
modes use ordinary worker clients with no browser, each holding the worker
reconciler's demand over the piece's view for the run, as a mounted tab does
(`renderView` on the session, with the fixture showing the poll's own view under
its `renderPoll` input), so a client that derives the tallies and cards it would
show has derived them by the measured end. Each client is a web client
(`clientClass: "web"` on the session), so with web view-scoped replication on,
as it is by default under server execution, its view registers as a view
interest and the server selects what it receives, as it does for a browser tab;
hold that flag and server execution constant when comparing arms. Such a client derives
none of the poll itself, and the tallies the server derives from a burst's votes
can reach it a wave after the votes do, which the measured end below does not
wait for, so with that flag and server execution on the end is the votes'
arrival rather than the view's.

A burst's measured interval ends when every client's own vote list, read at
that runtime's quiescence and woken by the list's own changes, holds exactly
the round's rows: each voter's vote on each option at the value cast this
round, and no other row. The predicate runs after that client's `idle()` inside
the timed burst. The rows are locally visible and may include speculation; this
endpoint is not a proof of durable serving coverage. Outside the interval,
`afterBurst()` runs the harness's `settle()`, which waits for every writer's
event consequences to arrive before the replica barriers. Then every replica
must contain the expected vote count and color distribution for every option,
or the run fails.

Four things follow from that shape:

- **Setup runs once, at module scope.** Ten workers, ten joins, ten options and
  two warm-up bursts took four and a half minutes with the loop off on a
  four-core container, the first warm-up burst two and a half of them, so
  paying it per iteration would leave a run with almost no samples. Each
  iteration recolors every vote, so all hundred are real changes and the poll
  holds a hundred votes throughout; no iteration leaves a state the next one
  starts from differently.
- **Few samples.** An iteration took 35.5 seconds on average with the loop off
  on a four-core container, from 29.3 to 40.9, which puts this benchmark at the
  end of the distribution where the 75th percentile buys least — it discards
  the slowest quarter of a dozen samples, so two stalls in a run reach the
  figure the trend reads. Read it across several windows.
- **The wall-clock is half of what it measures.** A contended write is also
  work thrown away, and that half does not appear in a timing. The file writes a
  contention accounting — rejected commits and rolled-back writes over one
  untimed burst — to stderr, and so into `diagnostics.log`. None of the
  commits a burst's sessions refuse writes the vote list, so with the loop off
  what the accounting counts is the clients' derivations: each derives what its
  view shows and commits it, and those commits contend. One burst at 10x10
  counted 1,460 rejected commits and 2,356 rolled-back writes on a four-core
  container, most of the refused commits writing derived documents alone. Over
  clients that hold no view the keyed write's burst counts zero of both, and
  the same burst over a whole-list write measured 430 and 558.
- **The size names the series.** `CF_LUNCH_POLL_VOTERS` and
  `CF_LUNCH_POLL_OPTIONS` resize it for a local run asking how the burst scales.
  Changing either starts a new line rather than continuing this one, exactly as
  the board benchmark's size does. CI leaves both unset, and the size in force
  is written to stderr.

Ten runtimes is a large footprint, and the cost is worth knowing before adding
a voter to it. **Measured with the loop off on a four-core container, the file
takes 1,044 seconds and peaks at 8.73GB resident**, more than half of a default
hosted runner's 15.6GB. The runner group this workflow uses is a larger machine
than that one, so the share it takes there is smaller.

Read that peak as a working set rather than as a requirement. A run over
clients that hold no view completed in 3.5GB under `--max-old-space-size=512`,
at roughly double the per-iteration time, and peaked higher, at 5.4GB, on a
developer machine with far more memory. So the absolute figure rises with the
headroom the heap is offered while the fraction of the host falls, and it is
the fraction that decides whether this belongs beside the other benchmarks.

That peak is a floor under everything measured after it. The workers are
released at process exit — `Deno.bench` offers no seam for "this file's
benchmarks are done", so the file closes the harness from an `unload` listener.
Which benchmarks that floor sits under is therefore a question of where
`deno bench` places this file, and the pipeline section above says that is not
a question the workflow's list answers.

`patterns/integration/lunch-poll-keyed-votes.test.ts` is the assertion
half of the same property: over clients that hold no view it counts rolled-back
writes instead of timing them, bounds them below one a vote, and requires that
no refused commit wrote the vote list, so a regression that this benchmark
shows as trend drift also fails a test.

### The browser copy of the vote burst

`patterns/integration/lunch-poll-vote-burst.browser.ts` measures the
same burst through real browsers, and is a separate series from the worker
benchmark above: the production lunch poll rather than the keyed-votes fixture,
five independent Chromium profiles that create a profile, join the poll and add
its options through the UI, votes cast as trusted CDP clicks, and an endpoint
that is every page's rendered swatches. A burst ends when every page holds the
exact option, name and color tuple for every voter on every option, with no
duplicate row, and two animation frames have passed since the last change, so
the endpoint is a paint opportunity in every browser rather than a runtime's
quiescence. Both are timed from the moment every page's runtime is idle, before
the clicks are prepared and dispatched. The driver's own completion, until it
has seen every page converge, is reported apart from that headline, and the
browsers' teardown comes after both and is not timed. Two warmup bursts precede
the measured rounds.

It is a `deno run -A` script rather than a `Deno.bench` file, so the Benchmarks
workflow does not run it and the dashboard carries no series for it; it is run
by hand, against a source toolshed and a shell build whose
`EXPERIMENTAL_SERVER_EXECUTION`, `SERVER_EXECUTION_WORKER` and
`SERVER_EXECUTION_STORE_READ_THROUGH` match the arm under measurement, with
`API_URL` and `FRONTEND_URL` naming them. `CF_LUNCH_POLL_VOTERS` and
`CF_LUNCH_POLL_OPTIONS` size the poll (five and five unless set),
`CF_LUNCH_POLL_BROWSER_ROUNDS` sets the measured rounds (three unless set), and
`CF_LUNCH_POLL_BROWSER_OUT` names a JSON file for the samples, every client's
logger rows and the server's health snapshots, all captured outside the timed
intervals. The rows a page shows may include that page's own speculation, so a
converged DOM is not a proof of durable serving coverage, and the script, unlike
the worker benchmark, checks none after a burst: the next waits only for every
page's runtime to go idle. Arms compare only within one sitting, for the reason
the worker benchmark gives.

## Rendered lunch-poll read scaling

`patterns/integration/lunch-poll-read-scale.bench.ts` measures a vote
change with the production lunch poll's cards and summary demanded by a browser.
Its three series hold 74, 296, and 1184 votes over 14 options, with 8, 24, and 87
voters respectively. `CF_READ_SCALE_PROFILE_LOCATION` selects `same-space`
(the default) or `cross-space` voter profiles. Both variants use separately
stored profiles with identical names, vote counts, and option counts. The
cross-space variant seeds profiles in a dedicated space before seeding the
poll, so no seed transaction writes across spaces. That seed requires existing
profiles and rejects an unavailable profile instead of creating it. The
benchmark verifies the first vote's resolved voter space and records the
location in its artifacts.
Seeding, navigation, sign-in, viewer selection, warmup, and teardown are outside
the timed interval. The timer includes click-helper readiness, browser/protocol
overhead, and a trusted green-vote click through view
settlement and the matching selected button and summary swatch.

An untimed yellow-vote change collects reactive-body runs, proxy accesses,
maximum per-run accesses, link traversals, and successful/failed event-commit
markers from the browser worker. Accounting and telemetry are disabled before
the timed change. These body counters exclude event-handler and commit-preparation
reads; event-commit markers are counted separately and do not describe every
storage transaction. Diagnostics go to stderr. Missing successful event commits, event-commit
errors, and browser exceptions fail the run.

The benchmark process must set `EXPERIMENTAL_SERVER_EXECUTION` to `true` or
`false` explicitly, and before seeding it checks that the toolshed metadata,
the toolshed's serving loop, and the served shell's build define all name that
same arm. The workflow pins the shell build, toolshed, and benchmark process to
`false`, which keeps its client-execution series stable across changes to the
product default. The contention benchmark remains a separate workload.

For a local run, start matching client-execution dev servers as described in
[Local dev servers](LOCAL_DEV_SERVERS.md), then run:

```sh
EXPERIMENTAL_SERVER_EXECUTION=false \
API_URL=http://localhost:8000 FRONTEND_URL=http://localhost:5173 \
CF_LOG_LEVEL=silent \
deno bench --json -A \
  patterns/integration/lunch-poll-read-scale.bench.ts \
  > /tmp/lunch-read-scale.json 2> /tmp/lunch-read-scale.log
```

To measure the server-execution arm instead, start the dev servers with
`EXPERIMENTAL_SERVER_EXECUTION=true` in their environment, for example
`EXPERIMENTAL_SERVER_EXECUTION=true scripts/start-local-dev.sh`, so that the
toolshed serves on that arm and the shell bakes it into its build define, and
run the same command with `EXPERIMENTAL_SERVER_EXECUTION=true`.

Set `CF_READ_SCALE_ARTIFACT_DIR` to a local output directory to save one screenshot
and the latest diagnostic sample per size, after the timed interval. The fixture
uses a dedicated space and a synthetic viewer. It supplies repeatable local
measurements; comparisons to a deployed board require matching its execution
posture, data, and cross-space links.

### Headless render read limits

The fixture's `main.test.tsx`, `296-votes.test.tsx`, and `1184-votes.test.tsx`
under `patterns/integration/fixtures/lunch-poll-read-scale/` enforce
read budgets for two headless rendering windows: the seeded poll's first render,
and a render after changing one vote to yellow. The harness recursively demands
VDOM cells during each window and removes that demand before the next step.
These limits cover rematerialization, not a continuously mounted browser update;
the browser-worker measurements above remain a separate series.

| Votes | First-render total limit | Updated-render total limit | Per-run limit in each render |
| ----- | ------------------------ | -------------------------- | ---------------------------- |
| 74    | 6,000                    | 1,100                      | 300                          |
| 296   | 76,000                   | 67,000                     | 31,000                       |
| 1184  | 236,000                  | 214,000                    | 96,000                       |

Totals count completed transaction-attempt proxy accesses; per-run limits bound
one reactive body's proxy accesses. The 74-vote limits guard maintained
per-option tallying; the larger fixtures enforce separate scale ceilings. Setup,
vote dispatch, and functional assertions occupy separate intervals with no
declared limits. The fixture creates
keyed vote entities and assigns their membership once during setup, avoiding a
full membership-array update for each seeded vote. No timing limit is added by
these fixtures.

`clock-tick.test.tsx` beside them covers a different window: the poll's clock
advances by one `#now/300` tick inside one local day between two renders of the
74-vote poll, and the second render is held to 100 accesses in total and 50 in
one reactive body. That render measures 11 and 7. The poll filters its votes
down to the current day, so a filter keyed on the tick rather than on the day
rescans every stored vote whenever the tick advances, which measures 234 and
224 there — the ceilings sit between the two rather than close to either. The
clock comes from the fixture rather than from the runner's five-minute timer,
through the poll's `clock` input, so the tick lands inside the measured window
on every run.

Run them all from the repository root:

```sh
deno task cf test patterns/integration/fixtures/lunch-poll-read-scale --verbose
```

The command reports measured totals and per-run maxima for every interval. Keep
the functional assertions, declared collection sizes, and render windows when
adjusting a ceiling; a budget failure should lead to attribution of the added
reads before changing the limit.

## A piece grid of stopped pieces

`patterns/integration/piece-grid-stopped.bench.ts` measures what a
display costs when it starts the piece it shows. `cf-render` opens every piece
it displays, so a `piece-grid` of note tiles starts each note in the viewer's
runtime. Each size, 13 and 60 notes, seeds a space of its own, starts the notes
in the seeding process, and disposes that process's runtime before any browser
opens, so the notes hold stored results and are stopped in the runtime under
measurement.

- `load <n>` runs from signing in on a page already routed to the grid until
  the view has settled and every tile shows its note's body. It holds the
  runtime's start, the grid's render, and every tile's open of its note.
- `first interaction <n>` types one character into the first tile's editor and
  commits it, until the view has settled. Work a start defers past the load
  lands here.

Each iteration launches a fresh browser. For a local run, start the dev servers
as described in [Local dev servers](LOCAL_DEV_SERVERS.md), then run:

```sh
API_URL=http://localhost:8000/ FRONTEND_URL=http://localhost:5173/ \
deno bench -A patterns/integration/piece-grid-stopped.bench.ts
```

## The FabriChat benchmarks

Four bench files measure FabriChat, on the pattern in
`patterns/system/fabrichat/`. Two drive a browser against a running toolshed
as the Topics benchmarks do, one runs many runtimes against one storage server
as the lunch-poll contention benchmark does, and one measures the setup a
headless FabriChat test performs before it asserts anything.

### The seeded room

`patterns/integration/fabrichat-room-fixture.ts` builds a room the way
people come to have one, and `fabrichat-room-seed.ts` runs it in a child Deno so
that the members' runtimes do not stay with the process that drives the
browser. Each member is an identity derived from a passphrase, with a real Home
brought up by `ensureDefaultPattern()` and a profile created through Home's
`createProfile` under its reviewed action. That profile is the root of a space
of its own and carries the `represents-principal` label, as one created in the
browser does. The starter creates the room from their manager's `createGroup`,
naming every other member by address, and the members write in it with trusted
`ChatSend` events. Writing is what joins a member to the room's roster. In a
room of fewer messages than members, a member left with nothing to write joins
the way a visit joins them in the shell, through `joinVisitedRoomOf()` and their
manager's `joinRoom`, so every room has all of its members on the roster
whatever its size.

The profiles are the reason the fixture goes through Home rather than a
stand-in. Every participant chip and every author badge reads a profile in
another space, so a room of twelve members opens thirteen spaces besides its
own, and a stand-in profile would leave all of those reads out.

The room's write policy admits a message only from `ChatSend`, and the room
stamps each message with the time it arrives, refusing a proposed time more
than ten minutes old. So a room cannot be written in bulk or back-dated, and the
seed sends one message at a time. Members write in blocks of consecutive
messages, and a member's runtime runs only while they write their block: every
runtime running the room recomputes it on each message, so a room whose members
all stayed open would cost one recompute per member per message. A second member
stays open throughout, to add a reaction to every third message while it is the
newest, and to write the thread's replies alongside the last writer.

Each act is followed by a wait for its effect in the acting member's copy of
the room. A room handler refuses an act by throwing, which writes nothing, so a
refused act's effect never arrives. The member's runtime reports the handler's
error, and that report ends the pending wait instead: the seed fails with an
error naming the member, the act, and the handler's message, and the child
exits non-zero. The child writes to the benchmark's own stderr as it runs, so
its progress and the reason for a failure reach the workflow log as they
happen, not only once the child has exited.

Every body is derived from its index, so two rooms of one size carry the same
text. Each benchmark process derives its members from a passphrase new to that
process, so each starter's Home lists only that process's room, and a toolshed
that kept an earlier run's spaces does not change what a later run loads.

A seeded room's first load in a browser builds and commits the derived state of
every row, which no later load repeats. Each room is therefore loaded once,
untimed, before any benchmark visits it.

### The fixed-size room

`patterns/integration/fabrichat-room.bench.ts` measures a visit to a
room of twelve members and thirty messages, with one thread of five replies,
signed in as the starter. Its `fabrichat room` group has one series per
segment: `load` (until the shell has routed to the room), `sign in` (until the
runtime is idle), `messages` (until the last message has rendered and a badge
names every member), `send` (a message sent from the composer, until its row
renders), `react` (the viewer's reaction added to one another member left,
until the tally counts both), `thread` (until every reply renders in the thread
pane), and `journey` (`load`, `sign in` and `messages` together). Each segment
reaches its starting point untimed in a browser of its own, as the navigation
benchmark's do.

`send` and `react` write, so each visits a room of its own of the same shape,
and neither changes what another segment measures. Each `send` adds one message
to its room, so the room holds thirty messages before the first send and
thirty-six before the last; each `react` adds one reaction, to a different
message each time, and leaves the messages as they were. The three rooms seed
together, each in a child of its own, and all three finish before the first
segment starts, so no seed child is alive and no setup work runs in a measured
interval. One read-accounted sample each of `messages` and `send`, taken in a
browser of its own, goes to stderr with the same counters the rendered
lunch-poll benchmark records.

`react` adds to an existing reaction's tally rather than picking one from the
row's reaction picker. At the shell's 1024-pixel viewport, the picker the row
opens lays its quick reactions out under the row's author avatar, which takes
the click.

`CF_FABRICHAT_MEMBERS` and `CF_FABRICHAT_MESSAGES` resize all three rooms for a
local run. The `react` segment needs one seeded reaction per invocation, which
a room of fewer than nineteen messages does not carry, and the file says so
before it seeds anything.

### Room size

`patterns/integration/fabrichat-room-scale.bench.ts` measures two of
those segments across rooms of 10, 30, 100 and 300 messages, all with twelve
members, in a `fabrichat room scale` group: `<size>` is `messages`, and
`send <size>` is `send`. A room renders a row for every message of its main
conversation, however many its `latest` holds, so a room of three hundred
messages builds a main-conversation row for each of them except the replies in
the thread the fixture seeds, which render in the thread pane; these curves say
what that costs. Each size seeds two
rooms, one for each series, so that sends do not grow the room `<size>` loads.
The `send <size>` room does grow, by one message per send: it holds `<size>`
messages before the first of its five sends — one per invocation of the body,
`n + 2` of them, and one for its read-accounted sample — and four more before
the last. A
fresh room per send would multiply each size's seeding by five, and against
sizes a factor of three or more apart that growth stays well inside one step of
the curve.
Sizes above 30 are declared and skipped; `CF_FABRICHAT_SCALE_LIMIT` raises
the limit. On the Benchmarks workflow's runner a hundred-message room takes
about seven minutes to seed and over a minute and a half to load, and a send
into it does not settle within the browser driver's five-minute bound, which
fails the run.

### Concurrent sends

`patterns/integration/fabrichat-send-burst.bench.ts` has four members,
each a `MultiRuntimeHarness` session with a profile, send two messages each
into one room, all eight dispatched before any settles, timed until every
member's runtime holds every message. Its `fabrichat` group carries one series,
`send burst 4x2`. The members use the `fabrichat-add-offer` fixture as their
Home: it holds a profile created as Home creates one and a manager the room's
`#chatManager` wish resolves to. The harness hosts its own storage server,
enforcing access.

A message is a keyed write, but the same send also appends to the room's recent
activity, reading the activity list and the counters record every send writes,
and claims its recorded time from the times the room has used. Concurrent sends
from different members therefore collide, which a lunch-poll vote does not. A
contention accounting of rejected commits and rolled-back writes over one
untimed burst goes to stderr; at four members sending two messages each it
counted 30 and 98.

The size is small because larger ones do not complete. At twelve members
sending five messages each, sends conflicted for thirty seconds and more, after
which the runtime drops the message, and the members' runtimes never held the
same messages. At six sending three, a send outlasted the harness's two-minute
call limit. Those runs were on a heavily loaded developer machine, where time
limits are easier to reach, but the conflicts do not depend on load.

The burst is the largest memory footprint in the job, though it has fewer
runtimes than the lunch-poll burst: four members peaked at 8.6GB resident on an
Apple M3 Max, and twelve at 13.75GB. Each iteration's room keeps running in
every member's runtime, so the footprint grows over a run. The file releases
the runtimes after the last of the `n + 2` invocations `Deno.bench` makes of its
body, so they are not a floor under the benchmarks measured after it; the file
throws if it is invoked once more than that, rather than run on released
workers. A run stopped early releases them at process exit instead.

A burst adds eight messages, so each iteration sends into a room of its own,
created outside the measurement by the first member, into which each member has
written one message. Every burst therefore lands in a room of four messages and
four participants. `CF_FABRICHAT_BURST_MEMBERS` and
`CF_FABRICHAT_BURST_MESSAGES` resize it for a local run, and the size names the
series.

### Setup steps

`patterns/integration/fabrichat-setup.bench.ts` measures the steps a headless
FabriChat integration test spends almost all of its time in: the ones the
`fabrichat-room-list-*` tests repeat many times before they assert anything,
and the Home and profile the seeded room above brings up for every member. Its
`fabrichat setup` group has one series per step:

- `home cold` brings up a new person's Home with `ensureDefaultPattern()`, with
  the client, and the serving loop when it runs in this process rather than in
  a worker of its own, compiling into one compile cache that starts empty, so
  the Home pattern compiles from source once. What the process keeps beyond
  that cache, the compiler's own modules and its parse memos among them, is
  already warm by then, so the one-time cost the first Home in a process also
  pays is not part of this series.
- `home warm` is the same with the compile caches holding what earlier
  bring-ups compiled, as for every later person.
- `profile` creates the person's profile through Home's `createProfile`, sent
  as a click on its reviewed action, until Home lists it.
- `room` creates a group room the way the room-list tests do, through
  `RoomListServer.createGroup()`: the manager's `createGroup`, sent the same
  way, until the request reports done, then a read of the new room's link.
- `reopen` starts a fresh client of a Home that holds a profile and a room the
  way the room-list tests do, through `RoomListServer.bootClient()`: from
  starting its controller through `ensureDefaultPattern()` and
  `adoptCatalogRooms()`, keeping the record of every document it loads that
  those tests keep.

Because `room` and `reopen` time those helpers whole, a change to what a helper
does beyond the runtime's own work moves these series as well.

Each step ends once the client has settled, which is what the room-list tests
wait for between steps (`RoomListServer.settle()`): the client's runtime idle,
its writes on the server, and, with server execution on, the serving loop
quiescent and the client caught up with what it wrote.

Every invocation starts a `RoomListServer` of its own, the in-process storage
server the room-list tests use, and generates new people. Whatever the step
needs before it, a Home or a profile or a room, is done with the timer stopped.
The posture resolves from `EXPERIMENTAL_SERVER_EXECUTION` as the tests' does,
so the Benchmarks workflow measures these steps with server execution off; a
local run without that variable measures them with it on, serving from a
serving memory server. Nothing in the file needs a toolshed or a browser:

```sh
CF_LOG_LEVEL=silent deno bench -A patterns/integration/fabrichat-setup.bench.ts
```

`home cold`, `home warm`, and `room` are key benchmarks. Bringing up Homes and
creating rooms is what a FabriChat integration test spends most of its setup
on, so these three say whether a runtime change makes those tests faster or
slower, and which of the steps moved.

### Running the browser benchmarks locally

Start client-execution dev servers as described in
[Local dev servers](LOCAL_DEV_SERVERS.md), then run, for example:

```sh
EXPERIMENTAL_SERVER_EXECUTION=false \
API_URL=http://localhost:8000 FRONTEND_URL=http://localhost:5173 \
CF_LOG_LEVEL=silent \
deno bench --json -A \
  patterns/integration/fabrichat-room.bench.ts \
  > /tmp/fabrichat-room.json 2> /tmp/fabrichat-room.log
```

The browser benchmarks read the server-execution posture the deployment declares
and refuse one that declares none; the send burst resolves its posture from
`EXPERIMENTAL_SERVER_EXECUTION` as the contention benchmark does. To build a
room by hand for profiling, run `fabrichat-room-seed.ts` directly; its header
gives the flags.

## Consumed CFC source collection

`runtime/runner/test/cfc-consumed-source-dedup.bench.ts` calls
`collectConsumedLabel()` over real emulated-storage transaction reads at 128,
458, 916, 1,832, and 2,668 consumed sources. Each address contributes two
distinct confidentiality atoms; all addresses share one document and have
four-segment logical paths. The source count measures provenance entries,
while the joined confidentiality label contains only two atoms.

The `root label` arm keeps metadata width at one entry. The `field labels`
arm labels each read path separately, holding reads and resulting source counts
fixed while increasing label-map width. This pair distinguishes source
deduplication cost from the collector's per-read metadata work. It does not
measure pattern compilation, `lift`/`.map()` execution, or browser startup.

Each sample opens a fresh transaction and reads the values outside timing.
The timed interval contains one collector call, including its verifier reads,
metadata validation, overlap checks, and atom joins. Untimed checks verify
read, source, and joined-atom counts; fixture construction and transaction
cleanup are also outside timing. Exact counts go to stderr, and stdout remains
the benchmark JSON report:

```sh
deno bench --no-lock -A --json runtime/runner/test/cfc-consumed-source-dedup.bench.ts
```

The [local measurement report](../history/development/performance/2026-09-14-cfc-consumed-source-dedup.md)
records an alternating source-count sweep and the limits of that measurement.
The [metadata-width measurement](../history/development/performance/2026-09-14-cfc-consumed-label-index.md)
uses the same fixture to compare per-document validation and indexed path
lookup. Index construction remains inside the collector timer.

## Prepared CFC digests

`runtime/runner/test/cfc-prepared-digest.bench.ts` records 5, 50, or 200
write policy inputs with 1 or 10 KiB payloads, plus 300 read activities and
dereference traces. Each sample uses a fresh emulated-storage transaction.
Construction, initial hashing for warm cases, validation, and abort are outside
the timed interval. Policy names are distinct, so sorting does not repeatedly
hash large records to break name ties.

The six series measure the activity snapshot alone, the first digest read, an
unchanged second read, a second read after one additional write, direct
hashing over warmed records in a fresh input wrapper, and a first read plus
its unchanged second read in one interval. The snapshot series is what a
transaction pays toward a digest nothing reads, which is the scheduler's
shape: `prepareForCommit()` seals the snapshot, and a commit whose activity
epoch has not moved accepts it without hashing. The first-read series adds
canonicalization and the hash, which a caller reading `prepareCfc()`'s result
or the prepared state's `digest` pays. The direct-hashing series bypasses the
transaction epoch memo. Diagnostics on stderr report the immutable-object
hash-cache hits during the measured interval for the series that hash; an
epoch-memo hit performs no hashing. Stdout remains the benchmark JSON report.

```sh
deno bench --no-lock -A --json runtime/runner/test/cfc-prepared-digest.bench.ts
```

Prepared digests are process-local equality tokens over canonical activity.
The transaction keeps one frozen snapshot of its activity per activity epoch,
and computes that snapshot's token when something first reads it;
decision-input recorders and write paths advance the epoch. A snapshot whose
token is read is canonicalized and hashed in full, once. The token belongs to
one transaction: a fresh transaction prepares independently even when its
effective CFC label is unchanged.
[CFC commit preparation](../specs/cfc-commit-preparation.md#the-prepared-digest-and-the-commit-time-recheck)
describes the arrangement.

Compare cache designs over preparation plus recheck as well as individual
calls: a cold setup cost must be recovered within the requests a transaction
actually makes. Include repeated executions of the same reactive nodes with
fresh transaction records. Stable labels can accompany changed write values
and newly allocated records, so neither label equality nor runtime uptime
establishes that an identity-keyed cache is warm. For retention comparisons,
probe live keys and discarded graphs separately across garbage collection.

## CFC path index queries

`runtime/runner/test/cfc-path-index.bench.ts` measures `PathPrefixIndex` and
`ConsumedLabelIndex` over 50, 250, and 1,000 sources with wildcard fractions
of 0, 0.05, and 0.3 (rounded down to a whole source count). Templates end in
`"*"` at segment depths 2–5. Concrete queries have 2–7 segments and mix hits,
misses, and ancestor reads. The same corpus checks both indexes against
`isPrefix` in unit tests, including label-map encounter order.

Each timed sample performs 8,192 queries after explicit warmup. Divide the
reported nanoseconds by 8,192 for per-query cost. Index construction and
scan-equivalence checks stay outside timing. The fixture spreads templates
across distinct container prefixes; wildcard tails sharing one prefix still
require a scan of that bucket, and overlap queries returning many entries
still pay for collecting and ordering them. The wildcard-query scan fallback
and index construction are measured separately in
`runtime/runner/test/cfc-dereference-coverage.bench.ts`.

## CFC flow-join lookup

`runtime/runner/test/cfc-flow-join.bench.ts` measures one `deriveFlowJoin`
pass at every combination of 100, 300, and 1,000 label entries and 50, 200,
and 800 read activities. Concrete paths have three to six segments. Each
map also carries the three value, shape, and followRef wildcard templates
minted for a collection container. The reads overlap concrete entries and
those templates; the benchmark asserts both confidentiality contributions.

Runtime construction, seeding, journaling, assertions, and aborts stay outside
timing. Each sample uses a fresh transaction and includes the pass's metadata
resolution and index construction. Entry count and read count vary independently
so the grid separates per-document preparation from per-read lookup. This
synthetic pass benchmark does not measure mapped rendering or a browser.

The index returns matching entries in label-map order. Concrete queries cost
path traversal plus wildcard candidates under matching container prefixes and
the entries returned. Recursive root reads and wildcard queries can still
consume the whole map; the grid measures narrow concrete reads.

## CFC authoritative label coverage

`runtime/runner/test/cfc-authoritative-cover.bench.ts` compares a plain scan
with the prefix-only `ConsumedLabelIndex` lookup used to protect carried link
labels from longest-prefix shadowing. It uses the path-index source grid and
8,192 concrete queries per sample. Each query selects all deepest matching
entries; wildcard queries are covered by unit tests and use the scan fallback.

The timer includes index construction and candidate selection. Divide the
reported nanoseconds by 8,192 for amortized per-query cost. Label merging,
fixture creation, and scan-equivalence assertions are outside this benchmark;
persistence tests verify the final labels. Construction is paid once per link
write that has a usable carried entry, so the amortized result depends on the
number of queries per write.

## Scoped snapshot memo reuse

`runtime/runner/test/snapshot-memo.bench.ts` measures repeated CFC label-view
requests within an ambient metadata scope, both at the current instant and at a
historical read epoch. Each sample opens a fresh transaction and makes 74, 296,
or 1,184 requests for one labeled address. Setup and transaction cleanup are
outside the timed interval.

The reused-memo case includes its first miss. The cleared-memo control clears
only the active snapshot memo before each request; storage read caches remain
active. That control includes clearing the map and journaling the additional
reads. The memo holds each dereference's merged view as well as the view at
each address, so the reused-memo case merges label views once and the
cleared-memo control merges them for every request. They measure the cost of
repeated derivation in this fixture, not a whole-pattern speedup.

Untimed diagnostics verify one metadata read with reuse and one per request
with clearing. These are transaction read activities, not proxy-access counts
or storage network requests. Run with `deno bench -A --json
runtime/runner/test/snapshot-memo.bench.ts`; the JSON timing report goes to
stdout and the exact read counts go to stderr.

## Index maintenance count probe

Run `deno run -A scripts/collection-index-cost.ts` from the repository root to
measure `groupBy` and `keyBy` at 32, 128, and 512 independently linked rows, with
unique keys and four duplicate-key buckets. Each case measures initialization,
unrelated and selected payload edits, a selected key edit, membership insertion,
reordering and removal, and lookup retargeting as separate phases on one evolving
fixture per case. Assertions check the resulting values after every phase, zero enumeration runs for these
lookup-only consumers, and no action reruns for an unrelated payload edit. A
complete run ends with `COLLECTION_INDEX_COST_COMPLETE`. The probe uses the
shared collection occurrence-identity helper and UTF-8 comparison to check the
canonical winner and group order after every
phase, including winner removal and lookup retargeting.

The JSON records sum `scheduler.run.complete` action bodies and their proxy
accesses and link resolutions. They exclude compilation, external transaction
setup, storage synchronization, and scheduler work outside completed bodies.
Result validation runs after each record is captured. The probe fixes client
execution and lazy materialization on; it reports counts, not elapsed time.
Membership edits replace the source membership array, while payload and key
edits address one linked row. The group consumer reads all matching titles; the
unique-key consumer reads its winner's title. These different consumption widths
are part of their respective measurements.

The [phase measurement report](../history/development/performance/2026-09-11-index-maintenance-phases.md)
records the validated local count matrix and its limits.

## Topics computation cost probe

Run `deno run -A --frozen scripts/topics-computation-cost.ts` from the
repository root to measure the Topics board's mention pivot and each topic's
backlink lookup over the headless fixture in
`patterns/integration/topics-headless-fixture.ts`. The fixture writes synthetic
topics straight to emulated storage and runs the unmodified Topics lifts —
`crossrefTable`, `crossrefIndexOf` and `backlinksOf` — with no browser and no
server. A topic's comment count and last activity are stored values its verbs
keep in the write that changes them, so there is no derivation of theirs to
measure.
Each case runs in a process of its own, started with `--frozen` as well, so no
process in a run writes `deno.lock`.

The options select what runs:

- `--small` runs only the small cases, which make the smoke run.
- `--filter=<regexp>` runs the cases whose ID the expression matches.
- `--repeat=<n>` runs every selected case `n` times, in rounds, so that repeated
  samples of one case alternate with the others rather than running back to
  back.
- `--max-old-space-size=<megabytes>` sets the heap each case's process runs
  under.
- `--mode=<name>` runs every case under that measurement mode, which defaults
  to `lazy-materialization-on`. [The modes](#the-modes) below list them.
- `--derive-limits` runs the read-budget cases instead and prints their limits,
  as [the read budget](#the-read-budget) describes. It takes no other option
  but `--max-old-space-size`, so the limits are derived under the default mode
  and refuse `--mode`: the limits go into one table that carries no mode, and
  three of the five counts a limit gates are proxy accesses, which a run with
  lazy materialization off has been measured to leave at 0 in every phase.

### The modes

A mode is an experimental posture the run's runtimes are given, and every
record the run writes — `environment`, `sample`, `limit` and `complete` — is
labeled with it, so a result file says which semantics produced it without a
reader consulting where the file sits.
`TOPICS_FIXTURE_MODES` in the fixture holds them:

- `lazy-materialization-on` pins `lazyMaterialization` on, which is the posture
  a runtime takes by default.
- `lazy-materialization-off` pins it off, so that a lift's body reads the whole
  of what its schema selects rather than the paths it touches.

Both pin `serverExecution` off. A measurement's runtime runs over an emulated
storage manager in one process, with no memory server and no serving loop,
where the ON posture needs a toolshed carrying an `ExecutorHost` over its
memory server; see
[`serverExecution`](EXPERIMENTAL_OPTIONS.md#serverexecution). Server execution
is measured in the browser tier, which has a toolshed to serve.

A measured case's label comes from the flags its runtime reports back once it
has resolved what it was given, not from the option asked for, so the label
reads the same field the runner acts on. Every mode sets both flags explicitly
and a runtime keeps an explicit value, so the two cannot part today; the probe
checks them against each other anyway, against a flag that later resolves
against an ambient control point. A `board` case starts no runtime at all, so
its sample carries the mode the run was given rather than one a runtime
reported.

### The heap the 512-topic cases need

V8's default heap can be too small for the `all-backlinks` cases at 512 topics,
so pass `--max-old-space-size=8192` to any run that includes them. The probe
starts each case's process with a larger heap only when that option is given. A
case whose process exhausts its heap is recorded as a `limit` line rather than a
sample:

```sh
deno run -A --frozen scripts/topics-computation-cost.ts --max-old-space-size=8192
```

### The matrix

The pivot cases hold 32, 128, and 512 topics under the `low-degree`,
`high-degree`, and `single-bucket` mention graphs, at four mentions per source.
At 32 and at 128 topics a sweep varies mentions per source over 0, 1, 4, and
16, where 0 is the `none` graph: 32 topics is the size the read budget gates,
and 128 is the size the probe reports the effect of mention degree at. The
small pivot cases hold 4 topics, with as many mentions per source, up to four,
as each graph allows. The fixture's documentation of `MentionGraph` says how
each graph spreads its mentions.

Every topic in those cases is wired as `addTopic` wires one, to the pivot and to
the pivot's index by topic number, so each numbered topic's lookup reads its row
by number. One more case, the 32-topic `high-degree` case at four mentions per
source, holds unbound topics instead: each lookup is handed the pivot and no
index, as a topic filed before its board published an index is until it is
bound, so every lookup scans the pivot.

The pivot cases are recorded under three demand workloads. The first topic is
the focus topic: the one `topic-open` opens. The mention phases change which
topics mention it, and the comment and link phases edit it; the unrelated
sibling edit changes a different topic, the last one.

- `board`: a board loaded before any topic is opened, which demands neither
  lift. The probe does not measure it: each `board` case writes a sample
  recording `measured: false` and the reason, and starts no process.
- `topic-open`: the board with the focus topic open, which demands the pivot
  and the focus topic's backlinks.
- `all-backlinks`: the pivot and every topic's backlinks. This is a scaling
  probe, not what a board in use demands.

The `board` and `topic-open` definitions come from one browser measurement of a
small Topics board, with client execution, lazy materialization on, and card
values already stored. Loading the board, before any topic was opened, ran
neither lift, since the cards read their stored values. Opening a topic ran the
pivot and that topic's backlinks. That is one small sample. Server execution,
and lazy materialization off, were not measured.

A case's ID names all of that, as
`pivot/<graph>/mentions-<count>/topics-<count>/<workload>`, with `/unbound`
before the workload for the case whose topics are unbound.

### The phases

Initialization runs from the transaction that starts the demanded lifts through
settlement. Compiling the Topics sources and writing the fixture come before it
and are not measured. The warm updates then run in turn on the same fixture,
each measured from the start of its edit through settlement:

- mention removal, in which the first topic that mentions the focus topic drops
  every entry naming it;
- mention insertion, in which that topic appends one entry naming the focus
  topic again;
- a same-count retarget, in which that topic points its one entry naming the
  focus topic at a topic it does not yet mention, leaving the focus topic's
  mentioners and joining that topic's. Where it already mentions every other
  topic, the entry points at one it mentions, and the phase's `edit` record says
  the target gained no mentioner;
- comment append, edit, and retraction on the focus topic;
- link removal, which stamps the focus topic's first present link as removed;
- an unrelated sibling edit, which writes the last topic's `title` and nothing
  else. Neither measured lift reads a title.

Where nothing mentions the focus topic, as in the `none` graph, mention removal
is not measured and insertion starts from the second topic. The warm updates
write storage directly, so what a live edit costs beyond those writes is not in
the counts: dispatching its handler, running `mentionsOf`, which derives the
mention list the pivot reads, and the reads of the edit's own transaction.

The last phase, `reopen`, disposes the runtime without closing its storage,
opens a fresh runtime over the same storage manager, and starts the demanded
lifts again over the fixture and the outputs the case has stored. It is measured
from the transaction that starts the lifts through settlement, as initialization
is; disposing the old runtime and compiling the sources for the new one come
before it. Both runtimes share one storage manager, so the phase reopens storage
the process holds open; it does not measure a new client connecting to that
storage. Initialization's `other` bucket counts runs that reopen does not
repeat, so comparing the two phases' totals takes in that difference as well as
the lifts' own work. After reopen the probe also checks that every lift the
workload demands completed at least one action.

A phase the fixture cannot give records `measured: false` and a `reason` saying
why; every other phase record carries `measured: true`. After every phase the
probe checks that the measurement holds exactly the outputs its workload demands
and checks each of them, the pivot when demanded included, against values
computed from the fixture data. It also checks that no lift outside the
workload's demand completed an action in the phase. It fails the run on a
mismatch, on a lift outside the demand completing an action, or on an error the
runtime reports.

### The output

Standard output carries JSON lines. Standard error carries progress and
everything a case's process prints.

- The first line has the `kind` `environment`: the git revision and whether the
  tree is dirty, the Deno, V8, and TypeScript versions, the platform, the
  processor count, the `mode` the run was given and the experimental options
  that mode pins, the arguments, the V8 flags each case's process starts with,
  the `repeat` count, and the selected case IDs.
- A `sample` line is one case in one `round`: its `mode`, the case, its `family`
  (always `pivot`), its series, the `size` its series scales, its
  `workload`, the fixture's options with its mention count, the `focusTopic` and
  its `focusMentioners` count, and `demandedActions`, how many actions of each
  lift the workload starts. A measured sample adds `measured: true`, the heap
  limit its process ran under, and a record per phase; a `board` sample adds
  `measured: false` and the `reason` instead.
- A `limit` line records a case whose process exhausted its heap, which the
  probe recognizes by V8's out-of-memory message on the process's stderr. It
  names the run's `mode`, the case, its series (the ID with the scaled count
  written as `*`), the `size` that failed, `largestBuilt` (the largest smaller
  size of the series with a sample, or `null`), the heap limit the process ran
  under, how long it ran, the signal or exit code that ended it, and the
  out-of-memory message. No size of the series from `size` up runs again, and
  `skipped` lists the larger ones; an earlier round may already have sampled
  them.
- The last line has the `kind` `complete`, with the run's `mode`, the number of
  `samples` the run wrote, and the `limitedSeries` that recorded a limit. A case
  that fails in any other way ends the run with an error and no `complete` line.

A measured phase records:

- `edit`, for a warm update, the topic and entry indices its edit touched, with
  `removedEntries` for a mention removal and `targetGainsSource` for a retarget;
- `elapsedMs`, from the start of the phase through settlement;
- `bodies`, the completed-body reads that
  [read accounting](../features/read-accounting.md) defines, attributed to a
  lift by the authored source each run reports and grouped by role: `producer`
  holds the pivot, `consumer` the backlink lookup, and `other` every remaining
  run, sinks and builtins included. `total` sums them all. Each entry counts runs, actions, proxy
  accesses, link resolutions, and per-run sums of distinct documents and
  registered dependencies, with the most proxy accesses of any one run;
- `attempts`, the transaction-attempt reads through settlement, of every kind,
  grouped by the same roles. An attempt counts toward a lift when its action
  completed a run of that lift in the same phase, and toward `other` when its
  action completed some other run there or when it names no action, as the
  initialization attempt does. An attempt whose action completed no run in the
  phase, such as one aborted because a read was unavailable, is under
  `unattributed`. `total` sums them all;
- `graph`, the scheduler's node and edge counts once settled;
- `memory`, the heap used, heap total, resident set size, and external memory,
  with `collected` saying whether a full collection ran before they were read.

The complete settled operation is the unit a comparison decides on:
`bodies.total` and `attempts.total` cover all of it, and the role groups show
where the work sits. Elapsed times are local wall-clock samples, for comparison
across `--repeat` rounds; nothing gates on them.

### The read budget

The read-budget tests hold a fixed set of probe cases to limits on their read
and graph counts, in continuous integration. Each case is measured in the test's
own process through the same fixture, phases, checks, and phase records the
probe uses, with no browser and no server.
`patterns/integration/topics-read-budget.ts` names the cases and holds
the rules below, and `topics-read-budget-limits.ts` beside it holds the limits.
The cases are divided into groups, and each group runs in a test file of its
own, `topics-read-budget-<group>.test.ts`, so that no one file takes too large a
share of a lane.

The gated cases are:

- the 4-topic `low-degree` pivot cases under `topic-open` and `all-backlinks`;
- the 32-topic pivot cases under both workloads for the `high-degree` and
  `single-bucket` graphs at four mentions per source, and for the `low-degree`
  graph at 16;
- the 32-topic `high-degree` case whose topics are unbound, under both
  workloads, which gates the scan every unbound topic's lookup makes.

No `board` case is gated, since the probe measures none. Every gated case holds
32 topics or the small case's 4; the larger sizes run only from the probe. A
regression that appears only above 32 topics is one the probe finds, not
continuous integration. The `small-and-threads` group keeps the name its test
file has carried: the thread cases it once held measured a topic's
comment-count and last-activity lifts, which stored values replaced.

Every measured phase of a gated case has a limit on each of five counts, read
from its phase record:

| Count          | Phase record field                 | What it counts                                                                                                                       |
| -------------- | ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `attemptTotal` | `attempts.total.proxyAccesses`     | Proxy accesses of every transaction attempt from the start of the phase through settlement, each counted through its commit or abort |
| `bodyTotal`    | `bodies.total.proxyAccesses`       | Proxy accesses of every reactive body that completed in the phase, each counted from the start of the body to its end                |
| `bodyPerRun`   | `bodies.total.maxRunProxyAccesses` | The most proxy accesses any one of those bodies made                                                                                 |
| `graphNodes`   | `graph.nodes`                      | The scheduler graph's nodes once the phase settled                                                                                   |
| `graphEdges`   | `graph.edges`                      | The scheduler graph's edges once the phase settled                                                                                   |

The two read boundaries are the attempt and body boundaries that
[read accounting](../features/read-accounting.md#execution-boundary) defines,
and each count covers the complete settled operation: the pivot, lookup, and
every other run together. A limit is the largest count five runs
of the case observed, plus 10%, rounded up to an integer. A phase in which the
case read nothing has a limit of zero on that count: the unrelated sibling edit
is such a phase in every gated case, since neither measured lift reads a title. A
change that adds any read there exceeds the limit.

Each limit has a negative control: a regression variant that grows the count the
limit gates, and that must exceed it. `--derive-limits` runs the controls, on
the limits it has just derived, so that every limit is shown to gate a count a
regression grows. The variants are built in `topics-read-budget-variants.ts`
over the unmodified Topics sources, and each starts its work beside the demanded
lifts, in the same transaction:

- `scan`, assigned every read count, is one lift over the board that reads each
  topic's title, the titles of the topics it mentions, and every stamp on its
  comments and links. Each warm update writes one of those, so the scan runs
  again in every phase.
- `duplicate-demand`, assigned the graph counts, starts a second instance of
  each demanded lift, the pivot among them.

Every limit is an upper bound, so the budget catches a change that reads more
and is blind to one that reads differently. Lazy materialization turned back
into eager traversal is the case that matters: it makes fewer proxy accesses,
not more, while every unbound topic's `backlinksOf`, which scans the pivot, runs
again on each mention edit. A keyed lookup reads only the positions filed under
its number and re-runs only for its own row in either mode.
`patterns/integration/topics-lazy-lookup-reruns.test.ts` holds the property
directly, under lazy materialization, on the 32-topic `high-degree`
`all-backlinks` case with its topics unbound and with them wired to the index: a
mention edit re-runs the lookups of the topics whose pivot row changed, and no
other. The same file holds that a numbered topic's lookup, which reads its row
through the pivot's index, registers the same reads at 4 and at 32 topics, and
that filing a topic re-runs only its own lookup and those of the topics it
mentions.

A case's test fails when a count exceeds its limit, when a measured count has no
limit, or when a limit names a phase the case did not record. The failure names
the workload, case, phase, count, observed value, and limit. Run one group from
`patterns` with:

```sh
deno test --v8-flags=--max-old-space-size=4096 -A \
  ./integration/topics-read-budget-high-degree.test.ts
```

Continuous integration runs these files as units of the `pattern-integration`
and `pattern-integration-opposite` suites, packed into lanes by what each has
cost before.

To derive the limits again, run from the repository root:

```sh
deno run -A --frozen scripts/topics-computation-cost.ts --derive-limits \
  > topics-read-budget-limits.derived &&
  mv topics-read-budget-limits.derived \
    patterns/integration/topics-read-budget-limits.ts
```

The command runs every gated case five times, in rounds, each run in a process
of its own as the probe runs a case, and prints the limits module. It imports
the module it prints, through the read-budget rules, so its output goes to a
file of its own and replaces the table only once the command succeeds;
redirecting it straight into the table empties the table before the command
can load it. A count that does not repeat identically across the five runs is
printed as ungated, with the value each run observed, and is not checked; the
command then fails, naming it, and leaves `topics-read-budget-limits.derived`
holding what it printed. `.gitignore` covers that file; delete it once you have
read it.

The control pass runs only when every count repeated. The command then runs
each gated case once more under every variant its limits are assigned to, and
fails when a variant leaves one of those limits unexceeded, naming the workload,
case, phase, count, variant, observed value, and limit of each.

A failing read-budget test has found a count that grew. Attribute the added
reads or graph size to a phase and a role in the probe's records before
changing anything else. A limit moves only when the table is derived again, and
not to let a change pass: as
[the plan's measurement protocol](../plans/topics-computation-cost.md#measurement-and-acceptance)
says, a candidate that exceeds a limit is revised or deferred rather than the
limit moved, and a new tradeoff needs a documented decision and rationale.
Nothing here limits startup time or latency.

## Engine current-state reads

`runtime/memory/test/v2-engine-read.bench.ts` measures reading 256 documents
through the memory engine, once each, when every decoded revision is already in
the engine's document cache. What a read costs past that cache is resolving its
branch and finding its revision row in SQLite, so the case tracks the per-read
statement cost. One case reads at the default branch's head; the other reads on
a fork that holds no rows of its own, so every read falls through to the parent
as of the fork point. The fixture is written once per run, and checking what the
reads returned is outside the timed interval. Run with:

```sh
deno bench --no-lock -A runtime/memory/test/v2-engine-read.bench.ts
```

## JSON Pointer encoding

`runtime/memory/test/v2-path.bench.ts` measures encoding 256 distinct paths and
looking each result up in a prebuilt Map. The lookup consumes the encoded
string, including hashing or flattening deferred by string construction. Fixture
construction and checksum validation are outside the timed interval.

The plain-path cases sweep depths 1, 4, and 12. Separate depth-4 cases use long
segments or both JSON Pointer escape characters in every segment. These
synthetic controls distinguish segment traversal from character scanning and
escaping; their proportions do not estimate a deployed workload. Run with:

```sh
deno bench --no-lock --json runtime/memory/test/v2-path.bench.ts
```

The
[local encoding measurement](../history/development/performance/2026-09-14-encode-pointer.md)
records interleaved comparisons and their limits.

## Watch coverage and schema churn

`runtime/memory/test/v2-query-coverage.bench.ts` measures cold graph tracking,
extending covered and overlapping roots, and refreshing dirty leaves, stable
roots, and retargeted roots. `V2_QUERY_COVERAGE_DOCS` sets the corpus size
(default 1,000) and `V2_QUERY_COVERAGE_DIRTY_PERCENT` sets the changed share
(default 1%). Untimed traversal counters go to stderr; set
`V2_QUERY_COVERAGE_STATS=false` to omit them. Counter values stay out of series
names so changing the work an operation performs preserves its timing history.

`runtime/memory/test/v2-query-churn.bench.ts` holds one base watch over 1,000
linked documents while adding and removing a temporary watch 100 times. One
series repeats a schema; the other uses a distinct schema each cycle. Each
sample creates its own graph and warms it with five cycles outside the timer.
The timed interval covers the whole add/remove sequence, including its natural
allocation and collection costs. Fresh-evaluation equivalence, delivery of a
subsequent write, and final-root cleanup are checked outside the timer.

Separate diagnostic runs collect the surviving heap after warm-up and every
ten cycles, recording the final cycle even when it falls between checkpoints.
The JSON diagnostic lines go to `diagnostics.log`, alongside sampled heap and
resident-memory maxima. Heap samples cover the benchmark isolate, and resident
memory covers the process; sampled maxima can miss transient peaks. Explicit
collections belong only to the diagnostics.
The timing dashboard does not chart the heap samples or gate on them; the
`query-retention.test.ts` unit test separately bounds retained growth.

`V2_QUERY_CHURN_DOCS` and `V2_QUERY_CHURN_CYCLES` change the workload; both sizes
are part of the series name. Both files run in the scheduled Benchmarks workflow.
For an isolated local measurement:

```sh
deno bench --json -A --v8-flags=--expose-gc \
  runtime/memory/test/v2-query-coverage.bench.ts \
  runtime/memory/test/v2-query-churn.bench.ts
```

These synthetic graph workloads measure watch processing and retention. The
[FabriChat send-burst benchmark](#concurrent-sends) measures replication to every
participant; its end point is separate from a browser's send-confirmation
indicator.

## Refresh schema-closure walk

`runtime/memory/test/v2-refresh-schema-closure.bench.ts` measures a push
refresh of a tracked graph after a commit to a tally document whose one link
schema references a schema document the graph already holds, for a graph
already delivered 10, 100, or 1,000 schema documents through a carrier whose
links reference each of them. Each sample commits the next tally value and then
times `refreshTrackedGraph()` over that one dirty document; fixture
construction, the commit, and the check that the refresh delivered only the
tally are outside the timed interval.

The tally's schema reference is a root of the refresh's schema-closure walk.
The walk covers only the closures its changed documents reference and stops at
schema documents the graph already established, so its cost should not grow
with the schema count. The documents one untimed refresh reads go to stderr per
fixture — one, the tally, at every size — which is the count to compare when a
timing moves. Run with:

```sh
deno bench -A --json runtime/memory/test/v2-refresh-schema-closure.bench.ts
```

## Letting go of one referrer of a shared record

`runtime/memory/test/v2-refresh-shared-record.bench.ts` measures a tracked
graph of 100, 1,000, or 10,000 topic roots that each link to one board document
under the same selector, so every topic's record attributes the board's one
record. One group times a refresh after a commit that moves one topic's link
off the board; the other times releasing one topic's root. Either leaves the
board's record with walkers and makes it a suspect of the cycle sweep, which
searches back from it for a root. The search follows one referrer at a time and
stops at the first root, so it reads one topic's record rather than every
topic's: the sweep visits two records at every size. The timings still rise
with the topic count (on an Apple M5 Max, the refresh from 54 µs at 100 topics
to 131 µs at 10,000, the release from 6 µs to 32 µs), from work the refresh
and release do besides the sweep, but no longer in proportion to it, as they
did when the sweep visited every topic's record. Each sample makes
the change, times the refresh or the release, and undoes the change; the commit,
the undo, fixture construction, and the check that the board stayed delivered
are outside the timed interval. The records one untimed sweep visits go to
stderr per fixture — two, the board's record and one topic's, at every size —
which is the count to compare when a timing moves. Run with:

```sh
deno bench -A --json runtime/memory/test/v2-refresh-shared-record.bench.ts
```

## String tuple keys

`base/collections/test/string-tuple-key.bench.ts` measures encoding 256 distinct
string tuples and looking up their values in a prebuilt Map. The cases cover
two-field document identities, three-field cache slots, five-field consumed
sources, and fields containing escape characters or Unicode. Construction and
checksum checks stay outside the timed interval; the lookup includes string
hashing and flattening.

`stringTupleKey` is available through `@commonfabric/collections/string-tuple-key`.
It preserves string and tuple boundaries, including empty strings and embedded
NULs. Its opaque output is for internal Map and Set identities whose components
are all strings. A caller with a fixed string prefix and one trailing path can
spread that path into the tuple. Multiple variable-length arrays need explicit
boundaries; structured or nullable identities need their own encoding contract.
Existing persisted and wire key formats keep their protocol-defined encoding.

The collector and scheduler effects are tracked by
`runtime/runner/test/cfc-consumed-source-dedup.bench.ts` and
`runtime/runner/test/scheduler-invalid-causes.bench.ts` respectively.

## JSON codec escapes over linked inputs

The `links` groups of
`base/data-model/bench/codec-json.bench.ts` measure encoding
and decoding the inputs of a computation bound to 1, 10, and 100 links. Each
link is written the way a `data:` document carries one: a plain object under a
`/` key, holding its schema inline. A link comes to about 470 values, eight of
them further `/`-keyed objects nested inside it. Every subject is built before
any measurement, so the timed interval is the one call.

The JSON format escapes a `/`-keyed object, and here each escape covers a large
plain subtree, where the other subjects of that file escape objects of a
handful of values. The `plain-links` groups are the control: the same trees
with each link under a key the format does not reserve, so that nothing in them
is escaped. A `links` encode row and the `plain-links` encode row of the same
size differ by what choosing and applying the escape costs, and by nothing
else. The encoder decides an escape from a count it keeps while walking, and
replaces a nested escape where it sits, so a `links` row is expected within
about a tenth of its control. A `links` row well above that means the encoder
is walking an escaped subtree more than once.

The `realm-links` groups of
`base/data-model/bench/codec-realm.bench.ts` measure the
`links` subjects under the format that carries a `/` key as an ordinary key. Run
with:

```sh
deno bench --no-check --allow-read base/data-model/bench/codec-json.bench.ts --filter links
```

## Cold-runtime piece operations

`runtime/piece/test/piece-cold-runtime.bench.ts` measures two
`PiecesController` calls on a runtime that has never run the space it opens.
Each sample first seeds a fresh emulated store: one runtime compiles a default
pattern into a new space, runs it, links it as the space's default pattern, and
runs pieces of a one-field pattern beside it. A second runtime and controller
then open the same store, and only the call is timed.

- `getDefaultPattern(runIt=true, fresh runtime)` times opening the space's root:
  loading its pattern from the compiled closure stored in the space, and
  starting it. Its seed runs 128 pieces and disposes its runtime before the
  call, leaving the store open. The benchmark throws when the call finds no
  default pattern, so an empty lookup cannot pass for a measurement.
- `add(single persisted piece, fresh runtime)` times registering one persisted
  piece. That loads and starts the root the same way, then sends its `addPiece`
  event and waits for the commit. The seeding runtime is still running over
  the store while the call is timed.

Seeding, runtime construction, and teardown are outside the timed interval. The
default pattern holds only the registry and its handler, so both numbers follow
the fixed cost of loading and starting a root rather than the size of a real
default app. The 128 pieces are never added to the registry, so the root starts
with an empty one. Run with:

```sh
deno bench -A --json runtime/piece/test/piece-cold-runtime.bench.ts
```

## Labeled pattern-test mapped render

`runtime/cli/test/fixtures/cfc-flow-labels/mapped-render.test.tsx` is the shared
headless regression fixture for CFC preparation over mapped SQLite rows. It
seeds 150 rows with a confidential title column, queries 11, 50, and 150 rows,
and demands each full mapped VDOM through the worker reconciler. It needs no
connector, browser, or external store. After each render, a labeled-copy action
reads every title and writes plain row values into an ordinary writable store,
exercising writer-fit preparation separately from generated view outputs.
The file stays identical between arms;
only the CFC flags change. Both arms run on the server-execution OFF arm, which
CFC disabled requires and where the test's CFC posture governs every handler
(served handlers run under the serving runtime's posture instead):

```sh
# Arm A: enforcement disabled, flow labels off.
EXPERIMENTAL_SERVER_EXECUTION=false deno task cf test runtime/cli/test/fixtures/cfc-flow-labels/mapped-render.test.tsx --cfc-enforcement-mode disabled --cfc-flow-labels off --verbose --stats-threshold 0 --no-idempotency-check

# Arm B: shell enforcement and flow-label posture.
EXPERIMENTAL_SERVER_EXECUTION=false deno task cf test runtime/cli/test/fixtures/cfc-flow-labels/mapped-render.test.tsx --cfc-shell-posture --verbose --stats-threshold 0 --no-idempotency-check
```

The output names the resolved posture and each N. `render_1`, `render_2`, and
`render_3` correspond to N=11, 50, and 150. Their intervals exclude compilation,
seeding, and the preceding query assertion's row materialization. They include
mounting and removing the worker reconciler's demand and settling its synchronous
mapped work. There is no DOM or browser paint. The assertions verify row counts;
the CLI's regression test verifies both postures and nonzero arm-B flow/digest
spans, without gating elapsed time. `action_3`, `action_5`, and `action_7` are
the corresponding labeled copies. Their following assertions verify the copied
row counts. A separate storage test reads the stored source and destination
labels with enforcement fixed to `enforce-explicit`, checking that column labels
survive the query with flow labels off and that only `persist` propagates them
to the copy. Zero counts remain visible for operations a
phase does not call.

For comparisons, alternate A/B for at least five rounds on the same machine and
revision, preserve complete output, and report the size, posture, machine,
Deno version, and idempotency setting with each number. Compare matching render
steps across arms and revisions, recording distributions as well as minima.
Ordinary mapping and reconciliation scale with rows in arm A too; the control
is the absence of flow-derivation work, not a promise of constant render time.
No elapsed-time threshold belongs in the functional test.

Add `--timing-measures-out /tmp/mapped-B.json` (a distinct path per run) for
unrounded spans and `cf:runTestPattern/step/render_N/materialize#...` boundaries.
Use the aggregation and attribution tools in
[profiling](debugging/profiling.md) to locate the CFC work inside each interval.
Nested timing totals overlap: `prepareCfc` includes its derivation, and a
digest only where `prepareCfc()` itself was called, which hashes the one it
returns; `prepareForCommit()` hashes none, and a commit recheck whose
activity moved hashes outside preparation. The spans measure elapsed time,
not CPU attribution.

This `cf test` probe runs on demand, outside the scheduled `deno bench` suite.
Keep its source and step order stable across the optimizations it measures.
The [CLI guide](../../runtime/cli/README.md#pattern-test-cfc-posture-and-labeled-fixtures)
documents the dials, labeled table declaration, and reporting boundaries.
