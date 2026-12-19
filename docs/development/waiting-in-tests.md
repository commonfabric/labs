# Test waits: prefer events over polling `waitFor`

## Why avoid `waitFor`

`waitFor(predicate, { timeout, delay })` (in `runtime/integration/utils.ts`)
re-runs `predicate` every `delay` milliseconds (50 by default) and throws once
`timeout` (60 seconds by default) elapses. In a browser test each tick is also a
DevTools Protocol round-trip. Two problems follow. The timeout puts a ceiling on
success: anything slower than the timeout can never be observed, even when it
would have completed. The fixed delay puts a floor on latency and, in
performance measurements, quantizes timings to the poll interval.

## Wall-clock time is not a measure of progress

The ceiling above assumes the bound is exceeded because the work was slow.
There is a worse way to exceed it: the clock jumps forward while the work made
no progress and nothing was wrong. A timeout counts wall-clock time, and
wall-clock time diverges from real progress whenever the world outside the
process pauses — a closed laptop lid, a paused or live-migrated CI virtual
machine, a frozen container, a clock stepped by NTP. Each advances wall time,
sometimes by a large, arbitrary amount, while the timed operation did not run
at all, so a timeout fires on it exactly as it would on a genuine hang. It
cannot tell "stuck" from "everyone was stopped," padding the bound does not
help — no fixed bound survives an arbitrary jump — and no choice of clock
closes every case. The full argument, including which clocks count which
pauses, is in [the rationale
document](../history/development/waiting-in-tests-rationale.md#why-a-bounded-timeout-is-never-a-guarantee).

So a bounded timeout is never a guarantee, only a heuristic with a real
false-positive mode, and the test for whether one is acceptable is not "is the
bound comfortably large" but "is firing early safe." Does the code still reach
a correct outcome when the bound trips on a healthy operation? A bound whose
early fire only repeats cleanup work is tolerable. A bound whose early fire
fails a passing test, drops a real result, or corrupts state is not — and
wanting one there is the signal to make the wait event-driven instead.

## The async package: a fake clock the test imports

The timer tests in `base/async/test/sleep.test.ts` control time locally.
They use `FakeTime` from `@std/testing/time`, opened
with a `using` declaration so it restores the clock when the block ends:

- `using time = new FakeTime()` freezes the real timer that `sleep` or `timeout`
  arms, so nothing resolves until the test advances the clock.
- `await time.tickAsync(ms)` advances the fake clock by `ms` and settles the
  promises the fired timers resolve.
- `Date.now()` reports the faked time, so a `sleep(5)` is observed as still
  pending after `tickAsync(4)` and resolved after a further `tickAsync(1)`, with
  the elapsed time reading exactly five milliseconds — an exact assertion with no
  real waiting and no flake.

Nothing global is installed for the package, so the other suites in the same file
need no exception list: `yieldToEventLoop` and `unrefTimer` open no `FakeTime` and
run on the real clock, which is what they need — `yieldToEventLoop`'s timer-turn
budget is measured against the real `performance.now` and its test drives a real
CPU-bound spin, and `unrefTimer` detaches a real Deno timer from the event loop's
ref-count. This is the lighter tool: reach for the preload harness when a whole
suite should be held to controlled time, and for a directly-imported `FakeTime`
when only a test or two measures a delay.

## The primitives to use instead

For a shell test, await the view with `ShellIntegration` in
`runtime/integration/shell-utils.ts`. For an element, wait for a
[locator](UI_TESTING.md) in the page. For an event, register the listener
before the action and remove it during cleanup. A test of elapsed time
should control the clock and advance it to the boundary under test.

## A wait the initial state already satisfies establishes nothing

Read the starting value. Send an action with a distinct observable result,
then wait for that result in the intended session. A bakery count that
starts at zero will pass a check for zero even if the reset never ran.
Start with a nonzero count to exercise reset.

## Proving a negative

Wait for a positive completion signal that necessarily follows the operation.
For a refused write, assert the refusal, then read the unchanged value.
A delay only establishes that nothing happened during that interval.

## Guard against new usage

`deno task check-no-waitfor` checks integration imports. Use a browser or
runner timeout to report a stuck test. Keep it separate from the signal
that proves the assertion.
