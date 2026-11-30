# Leaving a started piece's space-key computations unrun while their slice is current

Status: Not built. This is a design to be ruled on; the questions it leaves
open are at its end, none of them ruled. It continues
[`stored-output-currency.md`](stored-output-currency.md), whose terms (slice,
mark, vouch row, epoch, judgment, re-arm) it uses as that plan defines them.

A serving loop that starts a piece runs every demanded computation of it
again: a serving runtime registers each computation it materializes as never
run (`#schedulerRehydrationOptions()` in `runtime/runner/src/runner.ts`,
`subscribePullSchedulerAction()` in
`runtime/runner/src/scheduler/registration.ts`). The currency index decides
whether a root is loaded at all, and has no say once it is.

A root is often refused only for rows at a key narrower than the space. Each
page load opens a new session, and a computation that runs for each session
or each user has no vouch row for a session or a user it has not run for, so
the judgment refuses the root with `unvouched-instance`. The piece's `space`
slice is clean and of the epoch at that moment, and the start still runs
every computation that slice vouches for.

Measured on a Topics board of 3,281 Topics, in a fresh serving runtime: the
board piece's `cardRowsByActivity`, which reads every Topic and sorts them,
runs for 5.8 to 8.3 seconds at the first session's demand, while the piece's
record holds its `space` slice clean and vouches for what that computation
wrote.

The rule of the parent plan holds here: a run that was not needed is
acceptable, and a stored value served as current when it is not is the
failure. Every case this design does not decide runs the computation, as
now.

## The rule

The store serves an unloaded root's outputs on one proof: the piece's
`space` slice is clean and of the epoch, and it holds a vouch row for the
instance. This plan applies the same proof to a piece that starts. A
computation whose every declared write that slice vouches for is registered
clean, and it is invalidated by the same marks that re-arm an unloaded root.
Such a computation is **adopted**.

An adopted computation's stored output is therefore current exactly where
the same output of an unloaded root would be, and no new kind of evidence is
kept.

## When a piece is adopted

The judgment (`judgeCurrencyRoots()` in
`runtime/memory/v2/currency-index.ts`) returns, for a root it refuses or
holds, a **grant** for the root's own piece when all of these hold:

1. the piece's `space` slice has mark `0` and is of the judgment's epoch. A
   slice marked `1`, stale only upstream, gets no grant;
2. the root is space-scoped and its piece's result document is declared at
   the space.

The refusal reason does not matter. A root refused `no-record`, `marked` or
`other-epoch` fails the first condition. A root refused
`unvouched-instance`, `absent-owned` or `owner-not-clean`, and a root a
`skip` loop loads as `stale-upstream`, each qualifies when both conditions
hold, whichever slice or piece the reason came from.

The grant carries the slice's vouch rows (`currency_vouch`): each id with
the paths the row stores for it, and nothing else. No read row leaves the
memory server.

A grant is for the whole slice or for nothing. One mark of the slice ends
the grant and invalidates every computation adopted under it.

`StoreCurrency` (`runtime/runner/src/executor/store-currency.ts`) holds the
grants a judgment returned, by piece, from the moment `judge()` returns. The
loop then loads the root as it does now.

## Which computations are registered clean

While a grant for its piece stands, a computation is adopted at
registration when:

- `#instantiateJavaScriptNode()` registers it, and it is no effect. A lift,
  a `computed` and a `derive` qualify. A builtin (`map`, `ifElse`, a wish, a
  fetch), which `#instantiateRawNode()` registers, does not: a builtin's run
  is what instantiates the pieces beneath, and it runs as now;
- its declared write surface (`resolveRegistrationSurface()`) is not empty,
  and every address in it is in the piece's space, declared at the `space`
  scope, with an id the grant names and a path that one of the paths the
  grant holds for that id covers: the same path or one above it. A row
  stores the root field of each declared path, so this compares root fields
  until rows hold deeper paths.

Any other computation of the piece is registered never run, as now.

A computation's scope key is found by running it, so registration cannot
ask whether a computation is a space-key one. The vouch rows decide it: a
row in the `space` slice was filed by a clean run at the space's key
(`snapshotPieceCurrency()`), and a run for one viewer files its writes under
that viewer's slice. A computation that would read anything narrower for the
new session read nothing narrower in the run the slice recorded, and none of
that run's reads has changed, so it would read the same again.

A vouch row names a document and paths in it, and not a computation. Where
two computations of a piece declare writes under one root field of one
document and only one was live when the record was taken, both are adopted.
An unloaded root's judgment serves that document on the same row, without
comparing paths, so this adds no case the index does not already accept.

An adopted computation takes the branch `subscribePullSchedulerAction()`
takes for a view a client adopts: status `clean`, a committed result, not
pending. It gets no dependency log, and its node record is flagged as
adopted. Two more places read the flag:

- `#rearmForNewDemanders()` in `runtime/runner/src/scheduler/facade.ts`
  re-arms a clean computation with no fan-out record when a demander
  arrives, because such a computation has no known scope. An adopted
  computation's scope is known, since its recorded run was at the space's
  key, so it is left as a computation that fanned out and read nothing
  scoped is. Without this, the first demand key mapped to the root would
  invalidate every adopted computation.
- the snapshot, as "What the record holds", below, says.

A run of an adopted computation, for any reason, clears its flag, and it is
an ordinary computation from then on.

Where the start's follow of the piece's source origin adopts new source,
the grant is dropped before any computation registers.

## How an adopted computation is invalidated

An adopted computation has no read set, and nothing reconstructs one. The
slice's read rows are per slice and not per computation, and the serving
replica does not hold the documents an unrun computation read, so a
scheduler subscription to them would not fire: the feed refreshes only the
documents the replica holds (`#refreshHeldDocuments()`). The index's marks
cover every admitted commit whether or not the replica holds the document,
so they are the one mechanism:

- **A grant is followed like a root left unloaded.**
  `StoreCurrency.followsMarks` is true while a grant stands, so `#serveWave()`
  calls `advance()` after it drains the feed and before the settle.
- **A mark of the piece's `space` slice ends the grant.** Each place that
  receives marks, `advance()`, `store()` and `judge()`, which now pass them
  to `#rearmsFor()` and `markingSeq()`, also ends the grant of each piece
  whose `space` slice a mark names, at mark `1` or `2`. Ending a grant
  before the piece's computations registered leaves them to register never
  run. Ending it after invalidates every adopted computation of the piece,
  as `wakeViewReplication()` invalidates a view whose proof no longer holds:
  marked invalid, added to the pending set, execution queued. They then run,
  and take their own read sets.
- **The watermark.** A wave's watermark covers no input above the batch head
  its drain returned, and the advance in `#serveWave()` runs through the
  store's head before that wave's settle. So every revision the wave's
  watermark could cover has been advanced over, and the computations it
  marks are invalid, before the settle that must end idle. A mark that
  `store()` or `judge()` returns arrives outside that point: the loop
  invalidates at once and re-arms the root's key at the marking seq with
  `#noteRearmed()`, as `onMarked` does for a root left unloaded, so
  `#visibleInputHead()` keeps the watermark below that seq until the retry.
- **A mark with no commit in this space.** A slice is also marked when
  another space reports a change to an instance it read, when its record
  expires, and when either happens to a slice upstream of it in its own
  space, which marks it `1` (`markDownstream()`). The store's head does not
  move then, and `advance()` returns early on an unmoved head. So a grant
  counts among what rests on the index (`#restsOnRecords`):
  `noteIndexChanged()` then wakes the loop for it, from
  `noteCurrencyChanged()` and from the expiry timer, and the advance that
  follows calls the memory server whether or not the head moved. The
  advance returns the index's next expiry time, as a judgment does, and
  the loop keeps the timer set from it (`#armCurrencyExpiry()`) while a
  grant stands. A root left unloaded is followed on these paths now, by
  the judgment such a wake brings; a grant's root is loaded and no longer
  judged, which is why the advance takes that part.
- **Between the judgment and the registration.** The judgment advances the
  cursor to the store's head in the call that returns the grant, so the
  grant is proven through that head. A later revision is found by the next
  advance, which ends the grant whether or not the computations have
  registered yet.

One mark reruns every adopted computation of the piece. A change to one
Topic reruns `cardRowsByActivity` and every other adopted computation of the
board, once, which is what a start costs now.

## What the record holds

While any computation of a piece is adopted, a snapshot of the piece
(`snapshotPieceCurrency()`) leaves out every run at the `space` key, adopted
or not, and so names no `space` slice. `storeCurrencyRecords()` then keeps
the slice the store holds while it is clean and of the epoch
(`keepsSpaceSlice`), with the read rows and vouch rows the last full run
left. Those rows are the proof the adoption rests on, and a change to an
instance they name marks the slice as before.

This is required. An adopted computation holds no dependency log, so a
snapshot that named the `space` slice would store it with none of that
computation's reads, and a later change to one of them would mark nothing.

Where the advance that precedes a store marks the slice, the store replaces
it with a slice that read nothing, as it does now for a record that names
no `space` slice, and returns the mark, which ends the grant. The
computations run, none is adopted any longer, and the next snapshot names
the slice in full.

A computation of the piece that runs at the space's key while others are
adopted, a builtin or one the slice did not vouch for, is left out of the
record until the adoption ends. If it writes an instance the slice vouches
for to another value, that revision marks the slice and ends the grant.

## Computations at narrower keys

A computation that runs for a user or a session is registered never run and
runs for each demander, as now. Where it reads an adopted output, it reads
the stored value: the adopted computation is the document's registered
writer and is clean, so the scheduler runs nothing upstream. The record
files those runs under the viewer's slice, whose read row for the adopted
output is answered by the kept `space` slice's vouch row.

## Modes, the switch and the counters

Adoption acts under `skip` and `start-upstream`. Under `record` nothing is
adopted: every computation runs, which is what makes `record` a check.

A policy switch, `SpaceServerPolicy.currencyAdoptCleanSlice`, set from
`SERVER_EXECUTION_CURRENCY_ADOPT` on a toolshed, turns adoption on. It is
off by default until the experiment below has run, and is listed in
`docs/development/EXPERIMENTAL_OPTIONS.md` with the change that adds it.

The existing check already measures what adoption relies on. A piece that
starts runs its `space` computations again, and one that writes an instance
its clean slice vouched for to another value, with no input changed, is
counted in `currency.falseClean`. With the switch off, each start of a piece
that held a grant is such a check, under `skip` as under `record`.

Among the `currency` counters (`serving-loop.md` §7):

- `adoptable`: the grants judgments returned, under every mode and with the
  switch off.
- `adoptableFalseClean`: the pieces counted in `falseClean` that held a
  grant in the tenure. This is the count of adoptions that would have served
  a stale value.
- `adoptedComputations`: the computations registered clean.
- `adoptionEnded`: the grants a mark ended, with `before-registration` and
  `after-registration` apart.

## How this relates to starting only the piece beneath a root

labs #10316 proposes stage 10 of the parent plan: where a root's own piece
passes and only pieces beneath it fail, the root stays unloaded and the
failing pieces start alone. That rule and this one apply to different
roots:

- nested start applies when the root's own piece passes. The root is not
  loaded, so nothing of it registers and nothing is adopted;
- adoption applies when the root is loaded: its own piece fails a demand
  row at a narrower key, or nested start loads the root after all, because
  a failing piece's start did not run or its write marked the root's piece.

Adoption needs no change to the runner's demand chain, which nested start's
stage 10a does. Until nested start is built, adoption also removes most of
the cost of the case nested start is for: the board starts, and its lifts
do not run.

## What changes in the specifications

`serving-loop.md` §3 and §3b say that activation re-marks the dirty frontier
from the `scheduler_basis` rows and skips the computations that are still
current, and §6 step 2 says the same of recovery. The activation scan reads
those rows only to count and log the stale instances
(`selectStaleBasisInstances()`, called at activation in
`runtime/runner/src/executor/space-server.ts`), and seeds no scheduler state
from them. This plan does not read them either: what it leaves unrun is
decided by the currency index's slice, which is per piece and per scope key,
where a basis row is per computation. labs #9911 removes the rows, and
nothing here depends on whether it lands.

The change that carries this plan adds a note to §6 step 2 saying what is
built, and a pointer to it from §3b. The rest of that text is left to
labs #9911.

With stage A:

- §1, "A root the store can serve", says that a root the judgment does not
  pass is loaded with a grant where its piece's `space` slice is clean and
  of the epoch, that the computations the grant covers are registered
  clean, and that a mark of the slice invalidates them and re-arms the
  root.
- §3b's account of the currency index says that a judgment returns grants,
  and that a snapshot of a piece with an adopted computation names no
  `space` slice.
- §6 step 2's note names this as built.
- §7 holds the counters.

## Known limits

- **One mark reruns every adopted computation of the piece.** The index
  keeps reads per slice, so it cannot say which computation read the changed
  instance.
- **A builtin runs at each start.** The board's `map` over every Topic runs
  again, and the pieces beneath the root start and run as now.
- **A write the loop itself makes reaches an adopted computation one cycle
  later.** A handler's write, or a narrower run's write of a slot at the
  space's key, to a document the slice read, is found by the advance that
  follows the wave that committed it. An input that marks the slice before
  the settle, through a recorded piece upstream, is not affected. A root left
  unloaded has the same gap now.
- **The `space` slice is not recorded again while an adoption stands.** A
  computation that first runs at the space's key in such a tenure stays
  unvouched, so a later demand of its output starts the piece. Nothing stale
  is served.
- **A change in another space, or a clock's tick, holds no watermark.** It
  is no input of this space, so the adopted computations it marks run at the
  wake it brings, as a root left unloaded is loaded then.

## Stages

A. **Adoption for the root's own piece.** The judgment returns grants.
   `StoreCurrency` holds them, follows marks while one stands, those that
   arrive with no commit in the space among them, and ends them.
   The scheduler registers the covered computations clean, leaves them alone
   when a demander arrives, and invalidates them when the grant ends. The
   snapshot names no `space` slice while one is adopted. The switch and the
   counters. Tests 1 to 13. This is the smallest stage that removes the
   measured run.
B. **The experiment.** On a clone of a board's space, as under "Measuring
   it" in the parent plan: a tenure that records the board, a restart, and a
   visit that opens a new session, three times over. With the switch off,
   `adoptable` counts the board's piece and `adoptableFalseClean` is zero.
   With it on, `cardRowsByActivity` does not run, `adoptedComputations` is
   above zero, the settled text of the board is byte-identical to that of
   the visit with the switch off, and the time to the first settled view is
   recorded beside it. Test 14. The switch's default changes after this.

Left out on purpose, each to be taken up only if stage B's counts show the
cost: grants for the pieces beneath a root, builtins, read sets per
computation, and the one-cycle gap for the loop's own writes.

## Acceptance tests

Each is written to fail before the change it guards.

For the serving loop, in
`runtime/runner/test/executor/space-server-currency.test.ts`, over a piece
with a space-scoped lift that counts its runs and a per-session computation
that reads the lift's output, recorded by a first tenure for one session:

1. Under `skip` with the switch on, in a new tenure, a new session's demand
   of the per-session computation's output starts the piece, runs that
   computation for the session, and leaves the lift at zero runs. The
   session reads what the computation derives from the lift's stored
   output. This fails now: the lift runs once.
2. In that state, a client's write to the lift's input runs the lift once,
   and the session reads the value derived from the new input. The
   watermark does not reach the write before the store holds that value.
3. A write to the lift's input admitted after the judgment and before the
   piece's computations register: the lift runs, and the session reads the
   value derived from the new input.
4. A write to the lift's input while nothing served the space: the next
   tenure's judgment returns no grant, and the lift runs.
5. After test 1's tenure has recorded the piece, a write to the lift's
   input while nothing served the space is followed by a tenure in which
   the lift runs and a session reads the new value. This guards the record:
   it fails where a snapshot taken during the adoption replaced the slice's
   read rows.
6. After test 1's tenure, with nothing changed, the same session's return
   in a further tenure leaves the root unloaded.
7. A second new session that arrives in test 1's tenure leaves the lift at
   zero runs.
8. A lift whose declared writes include a document the slice does not vouch
   for runs, as does one that writes a root field of a vouched document that
   the row's paths do not cover, and a `map` of the piece, while a vouched
   lift beside them stays at zero runs.
9. With no commit in the piece's space: a change in another space to an
   instance the lift read, the tick after the one a clock's document held
   when the lift read it, and each of the two for a recorded piece of the
   same space whose output the lift read, each run the adopted lift, and the
   session reads the value derived after it.
10. With the switch off, and under `record` with it on, the lift runs once,
    `adoptable` counts the piece, and `falseClean` and `adoptableFalseClean`
    stay zero.

For the judgment, in `runtime/memory/test/v2-server-currency.test.ts`:

11. A refused root whose piece's `space` slice is clean and of the epoch is
    returned with a grant that names the ids the slice vouches for, each
    with its row's paths. A root
    whose slice is marked `1` or `2`, or is of another epoch, is returned
    with none. An advance on an unmoved head returns the slices another
    space's report or an expiry marked, and the next expiry time.

For the scheduler, in `runtime/runner/test/scheduler/`:

12. A computation registered clean on a grant does not run when a
    computation that reads its output runs, nor when a demander arrives at
    its root. It runs once its piece's adoption is invalidated, and is then
    re-armed for a new demander as any other computation is.
13. In `piece-currency.test.ts`: a snapshot of a piece with an adopted
    computation names no `space` slice, and names it once that computation
    has run.

For the experiment:

14. The experiment of stage B, with its counts recorded.

## Questions to rule on

None of these is ruled.

1. **Whether adoption ships behind a switch.** Recommended: the policy
   switch above, off by default, turned on by default once stage B shows
   `adoptableFalseClean` at zero and the measured gain, and removed after.
   The alternative, acting under `skip` as soon as it is built, rests on the
   `falseClean` counts deployments already report.
2. **Marks alone, or a read set for each adopted computation.** Recommended:
   marks alone. A read set would have to be the slice's whole set for each
   computation, sent to the runtime, and the scheduler would still not hear
   of a change to a document the replica does not hold. The cost of marks
   alone is the one-cycle gap for the loop's own writes, which a root left
   unloaded has now.
3. **Whether that gap is accepted for adopted computations.** Recommended:
   yes, for stage A, since it adds no case the index does not already have.
   Closing it for both together is a separate change.
4. **Builtins and the pieces beneath the root in stage A.** Recommended:
   left out. A builtin's run instantiates the pieces beneath, and a grant
   for each of those pieces needs the judgment to return more. Stage B's
   counts say whether either is worth building.
5. **The `space` slice left unrecorded while an adoption stands.**
   Recommended: accepted. The alternative is to end the adoption when a
   computation that was not adopted first runs at the space's key, which
   costs the run this plan removes each time a new space-key computation
   becomes live.

## Related

- [`stored-output-currency.md`](stored-output-currency.md): the index, the
  judgment, the re-arm and the `falseClean` check this plan reuses.
- labs #10316: nested start, stage 10 of that plan.
- labs #10307 and #10308: read rows with paths, which decide when a
  revision marks the slice an adoption rests on.
- labs #9911: removing `scheduler_basis`.
