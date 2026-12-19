---
status: historical
created: 2026-10-09
archived: 2026-12-19
reason: "Implementation proposal tied to the retired Cell stack."
---

# A scheduler breaker for remote-echo write loops

A trigger-independent bound on the write loop in which a derivation writes a
document, a remote change to that same document re-triggers it, and it writes
again without end, because another session is doing the same from the other
side.

This is the backoff Robin McCollum named as the prerequisite for revisiting
the sticky output placement (Topic 911), and the first of the three guardrails
Topic 913 lists against a runaway writer on a shared space. It sits in the
scheduler, where the loop runs, so it holds on both the client arm and the
server-execution serving arm.

## The shape of the loop

A reactive computation `A` reads a document `D` and writes `D`. In the storm
of 2026-10-07 the read is the write path's own diff base: the scope-narrowing
write reads `D`'s redirect slot and the value it holds, so `D` is in `A`'s read
set and in `A`'s write set at once. `A` commits a value to `D`. A second
session runs the same computation, holds a different instance state, and
commits a different value to the same space-scoped `D`. That commit arrives on
the first session as foreign novelty. Because `D` is in `A`'s read set, the
change re-triggers `A`. `A` re-runs, reads the foreign value as its diff base,
and writes its own differing value back over it. The second session sees that
and does the same. The deep-equal guard on writes does not help, because the
two values genuinely differ. Each run succeeds, commits cleanly, and is
re-triggered by the other side.

The investigation record is
[`../history/development/performance/2026-10-07-topics-space-write-storm.md`](../development/performance/2026-10-07-topics-space-write-storm.md).
The placement bug that made the two sides disagree is fixed in
commonfabric/labs#8553. This breaker is trigger-independent: it bounds the loop
whatever made the two sides disagree, so it holds for the three triggers the
shared Topics space has already seen (Topic 271's cross-version identity
collisions, the 2026-10-05 sweep, and the scope-placement split) and for the
next one.

### Why the existing bounds do not see it

The scheduler already carries three bounds, and the loop slips past all three
because every individual run of `A` is healthy:

- **The reactive retry budget** (`MAX_RETRIES_FOR_REACTIVE`, `run.ts`) counts
  *failed* commits. Each echo run commits successfully, so the budget is never
  charged.
- **Committed-write backpressure**
  ([`../features/committed-write-backpressure.md`](../features/committed-write-backpressure.md))
  bounds *conflict* retries. An echo run reads the foreign value as its fresh
  basis and commits without conflict, so backpressure never engages.
- **Convergence backoff** (§7.7 of
  [`../history/specs/scheduler-v2/README.md`](../specs/scheduler-v2/README.md),
  `PASS_RUN_BUDGET` and the settle cap) bounds a single settle pass that will
  not converge *locally*. Each echo run converges in one pass; the re-trigger
  arrives from outside, between passes, as a fresh remote notification.

The own-commit-source skip (`invalidation.ts`, `isOwnCommitSource`) already
stops `A` re-running for the echo of its *own* commit. A foreign session's
write is not own-commit-source, so it re-triggers legitimately. That is the
gap this breaker fills: a bound on re-runs that each succeed but are driven by
a remote party writing the same document back.

## 1. Detection

### Echo and convergence steps

After each successful run of `A`, the breaker classifies the documents that
triggered the run and that the run read. Such a document `D` satisfies:

1. `D` is among the addresses that triggered this run (the run's invalid
   causes — `A` ran *because* `D` changed, not because an unrelated input did).
2. `D` is in the run's read set, deep or shallow (`A` read `D` — the
   self-referential shape; the diff-base read satisfies this).

The run is an **echo step** for `D` when it also changed `D` where `D`
triggered it: a write detail under `D` holds a value that differs from the
value it replaced, and reaches the path whose change triggered the run. A write
at or below that path reaches it when it changes anything; a write above it,
when its value differs at that path; a write beside it, to another field of
`D`, never does. In the loop the replaced value is the other session's: `A`
read it as its diff base and wrote its own over it. A derivation that reads
one field of `D` and writes another is re-triggered by `D` but overwrites
nothing the other writer wrote, so it is not an echo, however often the field
it reads changes. A run triggered at the whole of `D` cannot be told apart that
way, and any changing write to `D` counts for it, unless the server confirms
that every operation on `D` was elided.

Otherwise the run is a **convergence step** for `D`. Storage drops a write of
an equal value before it reaches the transaction's write details, so a run that
wrote `D`'s current value again leaves no write behind, exactly as a run that
did not write `D` at all. Both are convergence: this run did not overwrite
anything. A staged write also converges when the server reports every wire
operation on that document in `elidedOpIndexes`: another writer already
published the same result. That verdict overrides the staged difference and
clears the pair's count or backoff. Elision of another document, or only some
operations on this document, proves no such agreement. Missing elision metadata
leaves the staged classification in force; an empty revision list alone does
not establish convergence.

Sealed commits from the co-hosted executor report a sequence number without
elision metadata, so their runs use the staged classification.

Fresh input changes can arrive alongside an output change in the same run.
They do not exempt a differing output from detection: concurrent input progress
can coexist with a real disagreement. Server-confirmed identity writes provide
the evidence that repeated computations agree.

Every address is compared by its complete identity — space, scope instance, and
id, the scheduler's `entityKey` — resolved against the one identity the
transaction serves: the demanded instance on a serving runtime, the runtime's
own session everywhere else. Write details name a scope but not its instance,
so they resolve through the same identity. Matching on less would let the same
id in two spaces, or two session instances of one document, pass for one
document.

Which triggers the run changed is read at commit kickoff, while the
transaction's write details are still staged. The steps are formed once the
commit has succeeded, using the source transaction's per-document elision verdict
and the pairs the breaker holds then, since another run of the action may have
opened one while this run committed. An action the
breaker holds no pair of can only begin counting, which takes an echo step, so
for it only the changed triggers are classified, and a run that changed none
yields no step at all; for a tracked action every trigger the run read is
classified, since one it did not change is the convergence step that clears a
pair. A
counter of echo steps is kept per pair `(action id, document identity)`: the
storm wrote one shared space-scoped document, so the pair that oscillates is a
single key, while two demanded instances of one node write distinct documents
and stay apart.

### Trip condition

An untripped pair trips when its echo-step count reaches `ECHO_TRIP_THRESHOLD`
within `ECHO_WINDOW_MS`. The window opens at the pair's first counted echo
step, and once it has run out the next echo step opens a new one with the count
at one, so a steady cadence trips only when it fits the threshold into one
window. Before a trip, a convergence step clears the pair. The count is of
sustained oscillation: an eventually-consistent derivation that writes `D` once
or twice and then agrees resets long before it trips.

Proposed defaults, to be tuned against the health-route rate signal (Topic
913) once that exists:

| Constant | Value | Why |
| --- | --- | --- |
| `ECHO_WINDOW_MS` | 60000 | One minute. The pair counts one session's rewrites of one document, and a loop's cadence per session is set by its round trip through the server rather than by the space-wide rate: the Topics social space's loops ran between three and sixty echoes per session per ten seconds. Forty seconds is the shortest window that holds twelve of the slowest at the cadence it sustained for hours; a minute leaves margin for a window that opens between two of its echoes. A human alternation is a handler's writes, which are never counted. |
| `ECHO_TRIP_THRESHOLD` | 12 | Twelve oscillation steps on one document inside the window. A convergent derivation reaches one or two and resets; in three quiet weeks of the Topics space no derivation changed one document more than five times in a minute. |

The storm traces and the quiet weeks that set the window and the threshold are
replayed through the detector by
`runtime/runner/test/scheduler-remote-echo-breaker-traces.test.ts` against
the fixture extracted from the space's 2026-08-18 export, so a change to either
is held to every loop that space has run and to its busiest ordinary traffic.
The backoff bounds and the quiet reset are not set by that replay.

### Telling it from legitimate work

The conditions together are what separate the loop from collaboration, and each
rules out a specific honest case:

- **Two people typing into one document.** A collaborative edit is an event
  handler appending or patching, not a reactive computation re-triggered by its
  own output. A handler is not a reactive run, and is not re-triggered by the
  document it wrote, so no step is ever counted for it.
- **A derivation whose inputs genuinely change often.** A clock, a counter, a
  fast sensor: `A` reads input `S` and writes `D`. A change to `S` re-triggers
  `A`, which writes a new, correct `D`. The trigger is `S`, not `D`, so `D` is
  never a candidate, and `S`, which `A` does not change, is a convergence step —
  the breaker never trips, however fast `S` moves.
- **A cold load re-persisting a derived label per item.** Topic 913 records one
  session writing 663 commits in a minute on a cold board load, doing nothing
  wrong. Those are 663 *distinct* documents written once each, each written
  because of an input rather than because of itself. The breaker is keyed per
  `(action, document)`; the loop rewrites the *same* document and a bulk load
  does not.
- **A genuine convergence over a few runs.** Two sessions settling on one value
  write differing values for a run or two and then agree. The agreeing run is a
  convergence step, which clears the pair before the threshold.

## 2. Response

### Backoff

On a trip, the breaker defers `A`'s re-runs with capped exponential backoff.
It rides the scheduler's existing time-gate primitive (§8.1 of the
scheduler-v2 spec): a gate field `echoBackoffUntil` folded into
`eligibleAt(N) = max(debounceReadyAt, throttleReadyAt, backoffUntil,
echoBackoffUntil)`. A time-gated action is not selected as a settle seed until
it is eligible, and the single wake is armed for the deadline that stands.

The threshold governs only the entry into the tripped state. Once a pair has
tripped, every further echo step renews the backoff at once, one step longer,
from `ECHO_BACKOFF_BASE_MS` doubling to `ECHO_BACKOFF_MAX_MS`. The loop never
gets a fresh burst after a deadline passes: each wake allows one run, and if
that run echoes again the next backoff is already in place.

| Constant | Value |
| --- | --- |
| `ECHO_BACKOFF_BASE_MS` | 500 |
| `ECHO_BACKOFF_MAX_MS` | 30000 |
| `ECHO_QUIET_RESET_MS` | 120000 |

At the cap, `A` re-runs at most once every thirty seconds in response to a
remote echo, so each looping pair's commit rate falls to ~0.03/s, against the
0.3/s to 6/s per pair the Topics loops ran at. The system gets slower under a
sustained loop rather than busy-looping — the same principle as committed-write
backpressure, applied to a loop of *successful* commits.

Distinct from the convergence backoff: `echoBackoffUntil` is a separate field
so that clearing one does not clear the other, and so that the idle semantics
stay correct. `isConvergenceBackoffDeferred` reads only `backoffUntil`, so an
echo-deferred re-run is treated like a throttle window — a freshness bound on
an already-ran computation that does **not** hold `idle()` open. An echo re-run
is not idle-relevant work a caller must observe; a reader sees the last
committed value, which stands.

A retry the scheduler owes after a conflict releases the debounce and throttle
but not this backoff, as it does not release the convergence backoff: each
bounds a loop, and a retry inside one waits its turn like every other run.

### What stands, and what stops

The run's last committed value stands. It is durable and valid — the loop is
not a correctness failure on either side, only a disagreement about which of
two valid values wins, and neither write is rolled back. The breaker does not
stop `A` writing; it rate-limits how often `A` re-runs while it keeps echoing.
A real change to another input still marks `A` invalid and is served when the
backoff ends.

Eventual consistency is preserved: once the other side agrees or goes away,
`A`'s next run reads the now-stable value, leaves it as it is, and that
convergence step clears the pair and lifts the backoff.

### The loud line

When a pair trips, the breaker logs one line at error level through a counted
channel, naming the action, the document, the threshold, and the window:

```
remote-echo-breaker-tripped action <id> rewrote document <space>/<scope>/<id>
12 times within 60000ms against a remote writer; backing off its re-runs,
starting at 500ms
```

Counted regardless of log level (via `getLoggerCountsBreakdown()`), and emitted
once per trip rather than per renewal — the same discipline as
`reactive-retry-not-converging` — so a permanent loop does not flood the log.

### Reset

An untripped pair is cleared by a convergence step and has its count reset by
a lapsed `ECHO_WINDOW_MS`. A tripped pair is cleared, and its backoff lifted,
by:

- a **convergence step** for `D` — the loop has ended;
- `ECHO_QUIET_RESET_MS` with no echo step — the loop ended without a run that
  could observe it, for instance because the other session went away. The
  quiet stretch is longer than the backoff cap, so a loop still running at the
  cap never looks quiet, and longer than the window. The window does not
  reset a tripped pair, since it would cancel a backoff before its deadline;
- `A`'s registration being retired — the pair state is dropped, and the gate
  on the node record, which outlives the registration, is cleared so a later
  registration of the same action does not inherit it.

The per-pair state lives in a bounded map (`MAX_ECHO_PAIRS`, oldest-evicted),
so a space that touches very many documents cannot grow the table without
bound.

## 3. Observability

A tripped breaker is visible without a log search through three surfaces, in
rising order of plumbing:

1. **The counted log channel** — `getLoggerCountsBreakdown().scheduler[
   "remote-echo-breaker-tripped"]` returns the cumulative trip count in any
   process, reachable from the browser console summary
   (`commonfabric.getLoggerCountsBreakdown()`) with no new wiring. The prototype
   ships this.
2. **A scheduler stat** — `scheduler.getEchoBreakerStats()` returns
   `{ active, trips, cyclesObserved }`: the pairs whose backoff is in force
   right now, the cumulative trip count, and the echo steps counted. `active`
   counts deadlines rather than tripped pairs, so a loop that ended without a
   convergence step stops counting once its last backoff runs out. The
   prototype ships this.
3. **The memory server's health route** — every trip, and every clear of a
   tripped pair, is reported on the space's own memory session
   (`session.report`, memory protocol §4.14) to the server holding the space,
   which lists it on `/api/health/stats` under `sessionReports`, beside the same
   sessions' `commitRates`, and counts it as `ct.memory.echo_breaker`. A
   browser, the `cf` CLI, and a serving runtime all report this way, since each
   already holds an authenticated session routed to that server. A report names
   the document's scope instance, so a serving runtime's reports for different
   demanding sessions stay apart, and a clear says how the loop ended
   (`convergence`, `quiet`, `retired`, or `evicted`) with its renewals and how
   long it was held. The reports are what judge the breaker in production: a
   trip followed by the session's commit rate falling to one per backoff is a
   loop held, a long hold ending in convergence is a loop that settled, and a
   short one is a candidate false trip. Reporting is best-effort: a server
   without `sessionReportV1` gets none, and a report lost to a dropped
   connection is not resent, so a missing report is not evidence that no loop
   formed.

## 4. Interaction with the existing bounds and with server execution

**The retry budget and backpressure** are orthogonal and compose cleanly. They
act on *failed* commits (transient conflicts, terminal refusals); the echo
breaker acts on *successful* commits that re-trigger. A run the breaker is
spacing out still commits normally, and if that commit conflicts, backpressure
engages on top. The breaker never charges the retry budget and never rolls a
write back.

**Server execution** (the ON arm, serving-loop.md) runs the derivations in the
one serving runtime rather than on the clients, so under it the serving loop is
the writer. The breaker lives in the scheduler, which the serving loop hosts,
so it applies unchanged. Three points make it correct there:

- The serving loop already skips its own derived commits by commit class and
  holder (serving-loop.md §3's self-echo rule), so the server never counts an
  echo step against its own wave output. A counted echo step on the serving arm
  comes from a genuine foreign writer (a client still writing the space, or a
  second instance of the node), which is exactly the loop to bound.
- Keying by complete identity, resolved against the run's demanded instance,
  keeps two demanded instances of one fanned-out node apart: they write
  distinct scoped documents, so neither counts against the other. The storm's
  shared space-scoped document is one key, which is what trips.
- `echoBackoffUntil` behaves like a throttle for the wave's idle probe
  (`isIdle`, `hasArmedGateWake`): a deferred echo re-run does not hold a wave
  open, and the SpaceServer's parking policy already treats an armed gate wake
  as not-idle, so a backed-off re-run is a scheduled wake rather than a lost
  one.

The breaker is the client-and-server guardrail; it does not reach a client
running stale code that never re-runs through this scheduler path (Topic 907's
mixed-version case), which is why Topic 913's server-side commit cap is a
separate, complementary guardrail that bounds a writer the runtime cannot
reach.

## 5. Always on

The breaker has no switch. It runs in every runtime — a browser tab, the `cf`
CLI, and a serving runtime alike — because the loops it bounds run wherever a
derivation runs, and a setting that has to reach each of those surfaces is
configuration the runtime does not need. Two things make that safe to do
without a staged rollout:

- **It costs almost nothing where there is no loop.** The classifier runs
  after every successful reactive commit, but for an action the breaker holds
  no pair of it looks only at the run's writes against its triggers — both
  small — and stops there unless the run overwrote what re-triggered it. The
  scan of the run's reads happens only for an action the breaker is already
  tracking, or for an untracked one whose run overwrote a trigger, and the
  convergence check only for a tracked one.
- **What it does is visible where reporting reaches.** Trips and clears are
  reported, best-effort, to the health route beside the same sessions' commit
  rates (§3), so a false trip shows up as a short hold ending in convergence,
  and the thresholds can be tuned against what the reports and the rates show.
  A server without the capability, or a report lost to a dropped connection,
  leaves a gap, so the reports bound the breaker's behavior from below rather
  than counting it exactly.

## 6. Tests

`runtime/runner/test/scheduler-remote-echo-breaker.test.ts` holds both
levels. Waits are on scheduler drains and the fake clock's `settle` and `tick`,
never a sleep or a poll, per
[`../development/waiting-in-tests.md`](../../development/waiting-in-tests.md).

- **The classifier and the breaker.** `captureEchoRun()` and
  `computeEchoSteps()` against a stand-in transaction: an echo step for a
  changed self-read trigger, a convergence step when nothing was written, no
  echo step for an output that was not the trigger, no match across spaces for
  one id, distinct keys for two session instances, no change for a write
  beside the field that triggered the run or above it but equal there, and a
  convergence step for a tracked action only when the run is classified as
  tracked. The breaker fed synthetic steps at chosen instants: the threshold
  trips, every later echo renews one step longer up to the cap, a lapsed window
  resets only an untripped pair, a quiet stretch starts a tripped pair afresh, a
  convergence step lifts the backoff unless another document of the action is
  still backing off, `active` follows deadlines, and the table is bounded.
- **Two sessions over one emulated server** with manual fan-out, each running
  an effect that reads a shared document and writes its own tag to it. The
  breaker trips on both sides and the commit sequence stops while logical time
  is held. The same loop with the effect's explicit read removed, so that the
  write's own diff-base read is the only dependency on the document, trips at
  the same exchange: that implicit read is the self-referential shape the
  storm had. With time advanced through repeated backoffs, each session re-runs
  at most once per cycle while the disagreement continues. Once the two agree,
  the session that reads the agreed value writes it again, storage drops the
  write, and that convergence step clears its pair; commits stop and nothing is
  active. A derivation re-run past the threshold by another session's edits to
  its input does not trip, whether its output is a separate document or another
  field of the input's document. With input and output changing together,
  a competing derivation that publishes the same result before each commit
  makes the server elide those commits, and the breaker counts no echoes.
  Durable overwrites under the same input progression still trip it. A
  re-subscribed action does not inherit the retired registration's backoff.

Each of the renewal, convergence, identity, field-path, and unsubscribe
behaviors has been checked to fail its test when reverted.

`runtime/runner/test/scheduler-remote-echo-breaker-traces.test.ts` replays
the Topics space's own history through the detector: two minutes of each of
the five documents most rewritten in the July 2026 storms, the slow three at
the cadence they sustained for hours, and every document written four or more
times in the three quiet weeks that followed, from
`fixtures/topics-echo-traces.json.gz`. Every storm document trips and no quiet
space- or user-scoped document does.

`runtime/runner/test/scoped-output-convergence.test.ts` runs the October
storm's own pattern shape, a derivation over a per-session input in two
sessions: with the placement fix in, the sessions converge, the commit
sequence stops moving, and the breaker counts no cycle.

## Stages

1. [x] **The breaker.** The `RemoteEchoBreaker` module, the
   `echoBackoffUntil` gate field and its `eligibleAt` fold, the `run.ts`
   finalize hook that computes the steps and applies the backoff, and the unit
   tests.
2. [x] **The two-session tests** manufacturing the loop and proving the trip,
   the sustained rate bound, the convergence reset, and the no-trip on
   legitimate re-derivation.
3. [x] **The health-route reports.** Trips and clears reported over the
   memory session and listed beside the per-session commit rates on
   `/api/health/stats`.
4. [x] **Always on.** The flag removed and the classifier's untracked path
   made cheap, so the breaker runs in every runtime (§5). Revisiting the
   sticky placement (Topic 911) is unblocked.
5. [ ] **Tuning:** set the thresholds from the health route's trip reports
   and the commit rates beside them.
