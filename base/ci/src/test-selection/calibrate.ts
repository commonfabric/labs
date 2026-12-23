/**
 * What a lane costs beyond the tests it runs, read from what lanes have
 * measured about themselves.
 *
 * A test's own cost is what the runner measured for it. A lane pays
 * more: it opens the capabilities its batches need, each pass of a batch
 * starts the suite's command afresh, and each unit a pass opens starts a
 * runner and loads a module. None of that is in any test's duration, and
 * all of it is inside the bound a lane is packed to finish within. A
 * runner running its units side by side also spends less than its tests'
 * durations add up to.
 *
 * The packer charges each of those: `setupCost` the first time a lane
 * opens a capability, and for each suite a lane holds, the suite's
 * `overhead` for each pass, its `unitOverhead` for each time a pass opens
 * a unit, and its `correction` times what the batch's tests and the hooks
 * of their units take. What it charges them from is this.
 *
 * The inputs are the lane's own measurements of itself, which travel to
 * the store as ordinary records. A lane writes one per capability it
 * opened and six per batch: what the batch spent, what its tests and
 * their units' hooks took between them, how many times its passes opened
 * a unit, how many passes it made, what the packer priced their tests and
 * hooks at, and what the packer charged the lane for it. Where its stop
 * cut a batch short, those fail and it writes one more, the floor of the
 * passes it made, which says the six bound the suite's charge from below.
 * It writes one more for each time a pass opened a unit whose hooks its
 * report timed, which is what a unit's hooks are charged from.
 * None of the batch's figures can be recovered from the records the batch
 * produced, because a reader cannot tell which of a report's records came
 * from which batch. A lane also writes three figures about its work as a
 * whole. Nothing is fitted from what a batch or a lane was charged, or
 * from a lane's work as a whole; they are read here only to be kept.
 *
 * A capability's setup is charged at the ninetieth percentile of what its
 * openings took. A suite's three figures are fitted to what its batches
 * spent by least squares, so that a batch is charged what a batch of its
 * shape spends on average. A lane's charge is a sum over the batches it
 * holds, and a sum of averages is what that sum comes to on average; the
 * safety margin `LANE_SAFETY_SECONDS` is what absorbs a lane whose
 * batches together spend more than that.
 */

import {
  isLaneMeasurement,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { maxOf, minOf } from "@commonfabric/collections/math";
import { isObjectOrArray } from "@commonfabric/js-values/types";
import type { Calibration, SuiteFit } from "./manifest.ts";
import type { SuiteShape } from "./plan.ts";
import {
  batchMeasurement,
  type BatchMeasurementKind,
  hooksMeasurement,
  laneMeasurement,
  setupMeasurement,
} from "../lane-measurement.ts";
import type { Dials } from "./policy.ts";
import {
  type DaySamples,
  emptySamples,
  mergeSamples,
  percentile90,
  sampledPercentile90,
} from "./score.ts";

/**
 * One thing a lane measured about itself, and the day it measured it:
 * one capability's setup, one batch, or the lane's work as a whole. A
 * batch carries what the packer charged for it, as `projected`, where
 * the lane recorded that. A stored batch may carry figures this reader
 * does not know, which it passes over.
 */
export type LaneObservation =
  | { day: string; capability: string; seconds: number }
  | ({ day: string; projected?: number } & BatchObservation)
  | ({ day: string } & StoppedBatch)
  | ({ day: string } & LaneRun);

/**
 * Whether a stored value is one observation, which is what a stored
 * aggregate is read back through. Every figure the fit reads has to be a
 * finite number, since a single entry moves what every lane is charged
 * for the suite it names, and a batch lacking one is not an observation.
 */
export function isLaneObservation(value: unknown): value is LaneObservation {
  if (!isObjectOrArray(value)) return false;
  const one = value as Record<string, unknown>;
  if (typeof one.day !== "string") return false;
  if (typeof one.capability === "string") return Number.isFinite(one.seconds);
  if (one.stopped !== undefined) {
    return typeof one.suite === "string" &&
      typeof one.measured === "boolean" && Number.isFinite(one.stopped) &&
      Number.isFinite(one.units) && isPassCount(one.passes) &&
      Number.isFinite(one.tests) && Number.isFinite(one.floor);
  }
  if (one.suite === undefined) {
    return Number.isFinite(one.spent) && Number.isFinite(one.projected) &&
      Number.isFinite(one.bound);
  }
  return typeof one.suite === "string" && Number.isFinite(one.ran) &&
    (one.projected === undefined || Number.isFinite(one.projected)) &&
    (one.priced === undefined || Number.isFinite(one.priced)) &&
    Number.isFinite(one.spent) && Number.isFinite(one.units) &&
    typeof one.measured === "boolean" && isPassCount(one.passes);
}

/** Whether a figure is a number of passes: a whole number, one or more. */
function isPassCount(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1;
}

/** One batch, as a lane measured it. */
export interface BatchObservation {
  /** The suite the batch ran. */
  suite: string;

  /** Whether coverage was on for the batch. */
  measured: boolean;

  /**
   * Seconds the tests of the units the batch ran took, and the hooks of
   * those units, summed over every execution of each. The suite's overhead
   * and correction are not in it, because they are what is fitted from it.
   */
  ran: number;

  /** Seconds the batch took. */
  spent: number;

  /**
   * Seconds the packer priced the tests of the units the batch ran at, and
   * their hooks, each pass counted whole: what the suite's correction
   * multiplies, and so what it is fitted against. Absent from a batch
   * stored before the lanes priced their batches, which is fitted against
   * what its tests took instead.
   */
  priced?: number;

  /**
   * How many times the batch's passes opened a unit, a unit counting once
   * for each pass that ran it. A unit's own tests are in `ran`; what this
   * counts is the runner started and the modules loaded to reach them,
   * which no test's duration holds.
   */
  units: number;

  /**
   * How many passes the batch made, each an invocation of the suite's
   * command of its own. A batch that repeated none of its units makes one
   * pass.
   */
  passes: number;
}

/**
 * One batch the lane's stop cut short, which is a bound rather than a
 * measurement: the passes it made, the one the stop cut short counted
 * whole, take at least `stopped`, and the other figures are what the
 * packer charges those passes by.
 */
export interface StoppedBatch extends SuiteShape {
  /** The suite the batch ran. */
  suite: string;

  /** Whether coverage was on for the batch. */
  measured: boolean;

  /** Seconds the batch had run when the stop cut it short. */
  stopped: number;
}

/** What one batch spent, against what the packer charged the lane for it. */
export interface BatchCharge {
  suite: string;
  spent: number;
  projected: number;
}

/** One lane's work as a whole, as the lane measured it. */
export interface LaneRun {
  /** Seconds from opening its first capability to the end of its work. */
  spent: number;

  /** Seconds the packer projected that work to take. */
  projected: number;

  /**
   * The most seconds that work could take with the lane's job still
   * inside the bound the lane was packed to finish inside.
   */
  bound: number;
}

/** Every lane measurement a set of records holds, sorted into its kind. */
export interface Observations {
  /** Seconds each capability's setup took, every time one was opened. */
  setup: Map<string, number[]>;

  /** Each batch a lane both charged for and ran. */
  batches: BatchObservation[];

  /** Each batch the lane's stop cut short, as the bound it sets. */
  stopped: StoppedBatch[];

  /**
   * Each of those batches whose lane recorded what it was charged. Nothing
   * is fitted from these; they say how far the fit a lane was packed by
   * was out.
   */
  charges: BatchCharge[];

  /** Each lane that recorded its work as a whole. */
  lanes: LaneRun[];
}

/**
 * What the aggregate has kept, in the shape the fit reads. The fold
 * pairs a batch's measurements as it reads them, so what is stored
 * is already paired and this only sorts it.
 */
export function laneObservations(
  kept: Iterable<LaneObservation>,
): Observations {
  const setup = new Map<string, number[]>();
  const batches: BatchObservation[] = [];
  const stopped: StoppedBatch[] = [];
  const charges: BatchCharge[] = [];
  const lanes: LaneRun[] = [];
  for (const one of kept) {
    if ("capability" in one) {
      setup.getOrInsertComputed(one.capability, () => []).push(one.seconds);
    } else if ("stopped" in one) {
      const { day: _, ...batch } = one;
      stopped.push(batch);
    } else if ("suite" in one) {
      const { suite, measured, ran, spent, units, passes, projected, priced } =
        one;
      batches.push({
        suite,
        measured,
        ran,
        spent,
        units,
        passes,
        ...(priced === undefined ? {} : { priced }),
      });
      if (projected !== undefined) charges.push({ suite, spent, projected });
    } else {
      lanes.push({
        spent: one.spent,
        projected: one.projected,
        bound: one.bound,
      });
    }
  }
  return { setup, batches, stopped, charges, lanes };
}

/**
 * What one lane's records, `records` of the run `run`, say it measured
 * about itself, in the shape an aggregate stores. The day travels with
 * each observation so that a stored one can be aged the way every other
 * window is.
 *
 * A batch is read only where what it spent, what its tests took, how many
 * units it opened, and how many passes it made are all present. Some of
 * them without the rest say nothing a fit can use, and a batch's figures
 * are read only where those four passed. A batch the lane's stop cut
 * short writes its figures as failed, since they describe only the part it
 * ran, and a passing floor beside them, and is read as a `StoppedBatch`
 * from the four, what its tests were priced at and the floor. What a batch
 * was charged and what its tests were priced at are read where present.
 *
 * A lane's measurements of its work as a whole are read where all three
 * are present, which is where the lane finished every batch it held and
 * every one of them passed.
 *
 * They are keyed by the run, the suite, and whether coverage was on,
 * because several lanes of one run may each run the same suite and
 * adding two lanes' figures would describe a batch neither of them ran.
 * Not by the measurement's name, which is what tells the lanes apart and
 * would therefore keep them apart.
 */
export function laneObservationsOf(
  run: string,
  records: Iterable<TestRecord>,
  day: string,
): LaneObservation[] {
  const setup = new Map<string, number[]>();
  // Each batch's figures, passing or not, by the kind of each.
  const batches = new Map<
    string,
    {
      suite: string;
      measured: boolean;
      figures: Partial<
        Record<BatchMeasurementKind, { value: number; passed: boolean }>
      >;
    }
  >();
  const lane: Partial<LaneRun> = {};
  for (const record of records) {
    if (!isLaneMeasurement(record.test)) continue;
    const passed = record.outcome === "pass";
    const seconds = record.durationMs / 1000;
    const batch = batchMeasurement(record.test.n);
    if (batch !== undefined) {
      // The suite and the coverage marker, not the name: a batch's
      // measurements are named differently, and that is what tells them
      // apart. The marker is in the key so that a batch run with coverage
      // on pairs with the time its own tests took rather than with an
      // uninstrumented batch's.
      const one = batches.getOrInsertComputed(
        `${run}\t${batch.suite}\t${batch.measured}`,
        () => ({ suite: batch.suite, measured: batch.measured, figures: {} }),
      );
      // A count is not a duration. The record format carries one number
      // and calls it a duration, and the name is what says which figure
      // this is, so a count is read back as it was written.
      const count = batch.kind === "units" || batch.kind === "passes";
      one.figures[batch.kind] = {
        value: count ? record.durationMs : seconds,
        passed,
      };
      continue;
    }
    // Only a passing measurement says what the work costs. A capability
    // that failed to open stopped part way through opening, and a lane
    // that went red stopped early; either reads as the work being cheap.
    // The fold draws the same line for a test's own duration and for the
    // same reason.
    if (!passed) continue;
    const capability = setupMeasurement(record.test.n);
    if (capability !== undefined) {
      setup.getOrInsertComputed(capability, () => []).push(seconds);
      continue;
    }
    const whole = laneMeasurement(record.test.n);
    if (whole !== undefined) lane[whole] = seconds;
  }
  const observed: LaneObservation[] = [...setup].flatMap(([capability, all]) =>
    all.map((seconds) => ({ day, capability, seconds }))
  );
  for (const { suite, measured, figures } of batches.values()) {
    const { spent, ran, units, passes, projected, priced, stoppedFloor } =
      figures;
    if (
      spent === undefined || ran === undefined || units === undefined ||
      passes === undefined || !isPassCount(passes.value)
    ) {
      continue;
    }
    // A batch the stop cut short wrote its figures as failed and a passing
    // floor beside them, which says they bound the passes it made.
    if (stoppedFloor?.passed && priced !== undefined) {
      observed.push({
        day,
        suite,
        measured,
        stopped: spent.value,
        units: units.value,
        passes: passes.value,
        tests: priced.value,
        floor: stoppedFloor.value,
      });
      continue;
    }
    // Only a passing batch says what running it costs: one that went red
    // stopped at the first invocation that failed, which reads as the
    // suite being cheap.
    if (![spent, ran, units, passes].every((one) => one.passed)) continue;
    observed.push({
      day,
      suite,
      measured,
      ran: ran.value,
      spent: spent.value,
      units: units.value,
      passes: passes.value,
      ...(projected?.passed ? { projected: projected.value } : {}),
      ...(priced?.passed ? { priced: priced.value } : {}),
    });
  }
  const { spent: took, projected: expected, bound } = lane;
  if (took !== undefined && expected !== undefined && bound !== undefined) {
    observed.push({ day, spent: took, projected: expected, bound });
  }
  return observed;
}

/**
 * The figures that minimize the squared difference between `targets` and
 * each row of `rows` weighted by them, among those with no figure below
 * zero. Every row has the same length, which is small, so this solves the
 * unconstrained problem over every subset of the figures, keeps the
 * solutions with no figure below zero, and returns the one leaving the
 * least squared difference. The least one with no figure below zero is
 * the unconstrained solution over the figures it leaves above zero, so it
 * is among them. Figures outside the subset are zero, and a subset the
 * rows cannot tell apart, such as two figures every row reads alike, is
 * passed over in favor of one of its parts. Of solutions that fit equally
 * well, the one found first is kept, so where the rows cannot tell two
 * figures apart, the earlier one carries what they share.
 */
export function nonNegativeLeastSquares(
  rows: readonly (readonly number[])[],
  targets: readonly number[],
): number[] {
  const width = rows[0]?.length ?? 0;
  let best = new Array<number>(width).fill(0);
  let least = squaredError(rows, targets, best);
  for (let subset = 1; subset < 1 << width; subset++) {
    const chosen = [...Array(width).keys()].filter((i) => subset & (1 << i));
    const solved = solveNormal(rows, targets, chosen);
    if (solved === undefined || solved.some((figure) => figure < 0)) continue;
    const figures = new Array<number>(width).fill(0);
    chosen.forEach((i, at) => figures[i] = solved[at]!);
    const error = squaredError(rows, targets, figures);
    if (error < least) {
      best = figures;
      least = error;
    }
  }
  return best;
}

/**
 * Helper for `nonNegativeLeastSquares()`, which solves the normal
 * equations over the figures `chosen` names, or returns `undefined` where
 * the rows do not determine them.
 */
function solveNormal(
  rows: readonly (readonly number[])[],
  targets: readonly number[],
  chosen: readonly number[],
): number[] | undefined {
  const n = chosen.length;
  const matrix = chosen.map((i) => [
    ...chosen.map((j) => rows.reduce((sum, row) => sum + row[i]! * row[j]!, 0)),
    rows.reduce((sum, row, at) => sum + row[i]! * targets[at]!, 0),
  ]);
  const scale = maxOf(matrix.map((row, i) => Math.abs(row[i]!)));
  for (let column = 0; column < n; column++) {
    let pivot = column;
    for (let row = column + 1; row < n; row++) {
      if (
        Math.abs(matrix[row]![column]!) > Math.abs(matrix[pivot]![column]!)
      ) {
        pivot = row;
      }
    }
    // A pivot this small against the largest diagonal entry is the rows
    // failing to tell the figures apart, whatever rounding left behind.
    if (!(Math.abs(matrix[pivot]![column]!) > 1e-9 * scale)) return undefined;
    [matrix[column], matrix[pivot]] = [matrix[pivot]!, matrix[column]!];
    for (let row = 0; row < n; row++) {
      if (row === column) continue;
      const factor = matrix[row]![column]! / matrix[column]![column]!;
      for (let at = column; at <= n; at++) {
        matrix[row]![at]! -= factor * matrix[column]![at]!;
      }
    }
  }
  return matrix.map((row, i) => row[n]! / row[i]!);
}

/** How far `rows` weighted by `figures` miss `targets`, squared and summed. */
function squaredError(
  rows: readonly (readonly number[])[],
  targets: readonly number[],
  figures: readonly number[],
): number {
  return rows.reduce((sum, row, at) => {
    const fitted = row.reduce((total, x, i) => total + x * figures[i]!, 0);
    return sum + (targets[at]! - fitted) ** 2;
  }, 0);
}

/**
 * What a suite costs a lane, fitted to what its batches spent: `overhead`
 * for each pass, `unitOverhead` for each time a pass opened a unit, and
 * `correction` for each second its tests and their units' hooks were
 * priced at.
 *
 * The correction is fitted against the tests' prices because the packer
 * multiplies it by their prices. Fitted against what the tests took, it
 * says nothing of what slows a run that the prices take no account of:
 * a test's price is read from every run of it alike, so a suite run with
 * coverage on, slower by whatever instrumenting costs, would be charged by
 * a correction near one and run past its charge by that factor. A batch
 * stored before the lanes priced their batches is fitted against what its
 * tests took, the nearest figure it holds, until the suite's batches that
 * say a price could be fitted a correction from by themselves, as
 * `fittedOn()` says, so that one fit never mixes the two.
 *
 * The correction is read far outside the range it was fitted over: a suite
 * whose every batch anybody has seen held six seconds of tests may be
 * charged thousands the first time a lane packs it whole. Inside a narrow
 * range what a batch spends apart from its tests and hooks dominates and
 * the slope is noise, so it is fitted only where at least
 * `MIN_CORRECTION_SAMPLES` batches disagree by `MIN_CORRECTION_SPAN_SECONDS`
 * about what their tests and hooks were priced at. A fit that comes out at
 * zero says
 * a batch grows no dearer the more of the suite it holds, which would let a
 * lane pack the suite without limit, and a manifest carrying a correction
 * of zero is refused whole. Either way the correction is one, which is the
 * reading that needs no evidence, and the other two are fitted to what the
 * batches spent beyond what their tests and hooks were priced at.
 *
 * Batches that open one unit for each pass cannot say whether what they
 * spent beyond their tests and hooks was the pass's or the unit's, and the
 * unit carries it then: that errs high for a lane packing more units than
 * those batches held, where the pass would err low.
 */
export function fitSuite(
  given: readonly BatchObservation[],
  dials: Dials,
): SuiteFit {
  const { batches, tests } = fittedOn(given);
  const spent = batches.map((o) => o.spent);
  if (correctable(tests, dials)) {
    const [unitOverhead, overhead, correction] = nonNegativeLeastSquares(
      batches.map((o, at) => [o.units, o.passes, tests[at]!]),
      spent,
    );
    if (correction! > 0) {
      return {
        overhead: overhead!,
        correction: correction!,
        unitOverhead: unitOverhead!,
      };
    }
  }
  const [unitOverhead, overhead] = nonNegativeLeastSquares(
    batches.map((o) => [o.units, o.passes]),
    batches.map((o, at) => o.spent - tests[at]!),
  );
  return {
    overhead: overhead ?? 0,
    correction: 1,
    unitOverhead: unitOverhead ?? 0,
  };
}

/**
 * Whether batches whose tests and hooks took or were priced at `tests`
 * say enough to fit a correction from: `MIN_CORRECTION_SAMPLES` of them,
 * disagreeing by `MIN_CORRECTION_SPAN_SECONDS`.
 */
function correctable(
  tests: readonly number[],
  dials: Pick<Dials, "MIN_CORRECTION_SAMPLES" | "MIN_CORRECTION_SPAN_SECONDS">,
): boolean {
  return tests.length >= dials.MIN_CORRECTION_SAMPLES &&
    maxOf(tests) - minOf(tests) >= dials.MIN_CORRECTION_SPAN_SECONDS;
}

/**
 * The batches of `given` a suite's fit reads, and the seconds of each's
 * tests and hooks it reads: what they were priced at, or what they took.
 * One fit reads one of the two, so that it never mixes them. It reads the
 * prices wherever any batch says them, since they are what the packer
 * charges the fit against, and what the tests took only where none does.
 */
export function fittedOn(
  given: readonly BatchObservation[],
): { batches: BatchObservation[]; tests: number[] } {
  const priced = given.flatMap((o) =>
    o.priced === undefined ? [] : [{ batch: o, priced: o.priced }]
  );
  return priced.length > 0
    ? {
      batches: priced.map(({ batch }) => batch),
      tests: priced.map(({ priced }) => priced),
    }
    : { batches: [...given], tests: given.map((o) => o.ran) };
}

/**
 * `fit`, with its correction raised to the least at which every batch in
 * `stopped` is charged at least what it was seen to take.
 *
 * A batch the lane's stop cut short is censored: it says only that the
 * passes it made take at least `stopped`, not what they take. Reading it as
 * a batch that finished in `stopped` would fit the suite to a time it was
 * not seen to finish in, and passing it over leaves a suite whose batches
 * the stop always cuts short charged by no evidence for ever, and every
 * lane packed with one cut short again. So a stopped batch bounds the
 * charge from below, and where none binds, the charge stands.
 * `calibrate()` says which stopped batches bound which charge.
 *
 * The correction is the figure the bound moves. It is the one the fit
 * already reads far outside the range its batches held, which is where a
 * batch too long to finish lies, and it is the one that lets the packer
 * spread a suite's tests over more lanes: a larger charge per unit or per
 * pass would be paid in full by every lane that opens one. What a stopped
 * batch spent beyond its passes and units is charged as its tests' charge
 * is, the larger of the corrected tests and the floor their longest units
 * set, so a bound the floor already meets moves nothing. One whose tests are
 * priced at nothing has nothing for a correction to raise, and is passed
 * over.
 */
export function heldToStopped(
  fit: SuiteFit,
  stopped: readonly StoppedBatch[],
): SuiteFit {
  let { correction } = fit;
  for (const batch of stopped) {
    const beyond = batch.stopped - fit.overhead * batch.passes -
      fit.unitOverhead * batch.units;
    if (beyond <= batch.floor || !(batch.tests > 0)) continue;
    correction = Math.max(correction, beyond / batch.tests);
  }
  return correction === fit.correction ? fit : { ...fit, correction };
}

/**
 * What a lane pays beyond its tests, read from what lanes have measured:
 * `observations`, and `hooks`, what each unit's hooks took by the name of
 * the lane measurement and then by day.
 *
 * A unit's hooks are charged at the ninetieth percentile of what they took
 * in the window, the percentile a test's own cost is read at, since the
 * packer counts them with the unit's tests.
 */
export function calibrate(
  observations: Pick<Observations, "setup" | "batches" | "stopped">,
  dials: Dials,
  hooks: Readonly<Record<string, Readonly<Record<string, DaySamples>>>> = {},
): Calibration {
  const setupCost: Record<string, number> = {};
  // The ninetieth percentile of the openings lanes have seen rather than
  // the slowest: the slowest opening in the window is one runner's, and
  // it would otherwise be charged to every lane that opens the capability.
  // Over nine or fewer openings it is the slowest of them.
  for (const [capability, seconds] of observations.setup) {
    setupCost[capability] = percentile90(seconds.toSorted((a, b) => a - b));
  }
  // Each unit's hooks, by whether coverage was on and then by suite.
  const unitHooks = new Map<boolean, Map<string, Record<string, number>>>();
  for (const [name, byDay] of Object.entries(hooks)) {
    const named = hooksMeasurement(name);
    if (named === undefined) continue;
    const units = unitHooks
      .getOrInsertComputed(named.measured, () => new Map())
      .getOrInsertComputed(named.suite, () => ({}));
    units[named.unit] = sampledPercentile90(
      Object.values(byDay).reduce(mergeSamples, emptySamples()),
    ) / 1000;
  }
  // Instrumenting a run costs it time, and how much is a property of the
  // suite, so a suite's batches run with coverage on are fitted apart
  // from the ones run without.
  const batchesBy = new Map(
    [false, true].map((measured) => [
      measured,
      Map.groupBy(
        observations.batches.filter((o) => o.measured === measured),
        (o) => o.suite,
      ),
    ]),
  );
  const fitted = new Map(
    [...batchesBy].map(([measured, bySuite]) => [
      measured,
      new Map(
        [...bySuite].map(([suite, batches]) => [
          suite,
          fitSuite(batches, dials),
        ]),
      ),
    ]),
  );
  // A stopped batch bounds its suite's charge from below where it is
  // larger, in its tests' prices, than every batch of the suite run the
  // same way that finished, by more than the fit can tell two batches
  // apart by, `MIN_CORRECTION_SPAN_SECONDS`: there the fit is read beyond
  // the batches it came from, which is where a batch too long to finish
  // lies. One no larger is a batch that would have finished but for
  // something, such as a test that hung, and is passed over; a fit of
  // averages would otherwise be raised to the slowest such batch for the
  // whole cost window.
  const beyond = [
    ...Map.groupBy(observations.stopped, (o) => `${o.suite}\t${o.measured}`)
      .values(),
  ].flatMap((cut) => {
    const { suite, measured } = cut[0]!;
    const finished = batchesBy.get(measured)!.get(suite) ?? [];
    const most = maxOf([0, ...finished.flatMap((o) => o.priced ?? [])]);
    const past = cut.filter((o) =>
      o.tests > most + dials.MIN_CORRECTION_SPAN_SECONDS
    );
    return past.length === 0 ? [] : [{ suite, measured, cut: past }];
  });
  // A bound is in its tests' prices, so it starts from a charge read from
  // prices: the fit of its finished batches run the same way where that
  // fit read prices, or else the charge such a run falls back on, the
  // other way's, as `pricedCalibration()` says, where that one did, or
  // else the reading that needs no evidence. It is raised twice, so that a
  // suite neither of whose ways has a fit read from prices is bounded from
  // what the other way is charged once its own bounds are in: a run of
  // either kind is then charged no less than the other's bounds, which
  // errs high for one without coverage, rather than letting one way's
  // bound lower what a run of it falls back on.
  const key = (measured: boolean, suite: string) => `${measured}\t${suite}`;
  const fromPrices = new Set(
    [...batchesBy].flatMap(([measured, bySuite]) =>
      [...bySuite].flatMap(([suite, batches]) =>
        batches.some((o) => o.priced !== undefined)
          ? [key(measured, suite)]
          : []
      )
    ),
  );
  const raised = (
    { fits, priced }: {
      fits: ReadonlyMap<boolean, ReadonlyMap<string, SuiteFit>>;
      priced: ReadonlySet<string>;
    },
  ) => {
    const next = new Map(
      [...fitted].map(([measured, own]) => [measured, new Map(own)]),
    );
    const nextPriced = new Set(fromPrices);
    for (const { suite, measured, cut } of beyond) {
      const own = fitted.get(measured)!.get(suite);
      const base = fromPrices.has(key(measured, suite))
        ? own!
        : priced.has(key(!measured, suite))
        ? fits.get(!measured)!.get(suite)!
        : fitSuite([], dials);
      const held = heldToStopped(base, cut);
      // A fit of its own read from what tests took gives way to the bound.
      if (held !== base || (own !== undefined && own !== base)) {
        next.get(measured)!.set(suite, held);
        nextPriced.add(key(measured, suite));
      }
    }
    return { fits: next, priced: nextPriced };
  };
  const charged = raised(raised({ fits: fitted, priced: fromPrices })).fits;
  const suitesOf = (measured: boolean) =>
    Object.fromEntries(
      [...charged.get(measured)!].map(([suite, fit]) => {
        const units = unitHooks.get(measured)?.get(suite);
        return [suite, { ...fit, ...(units ? { unitHooks: units } : {}) }];
      }),
    );
  return {
    setupCost,
    suites: suitesOf(false),
    suitesWithCoverage: suitesOf(true),
    prologue: dials.LANE_PROLOGUE_SECONDS,
  };
}

/** What a run charges its suites, and which of those charges it measured. */
export interface Pricing {
  /**
   * The calibration the run charges by. Each suite's entry in `suites` is
   * what the run charges it, whichever way the run runs its batches, so
   * it carries no coverage fits of its own.
   */
  calibration: Calibration;

  /**
   * The suites whose charge was fitted from batches run the way this run
   * runs them, or raised by those of them the lane's stop cut short. Every
   * other suite is charged what its batches cost when run the other way,
   * or nothing where no lane has run it at all.
   */
  fitted: ReadonlySet<string>;
}

/**
 * The calibration a run charges by, given each suite it runs and whether
 * it runs that suite's batches with coverage on.
 *
 * A suite is charged what its batches have cost when run the way this
 * run runs them. Where no lane has run it that way, it is charged what
 * they cost run the other way: with coverage on that errs high, and
 * without it is short by whatever instrumenting costs, but either is
 * nearer than charging nothing.
 */
export function pricedCalibration(
  calibration: Calibration,
  measuring: ReadonlyMap<string, boolean>,
): Pricing {
  const suites: Record<string, SuiteFit> = { ...calibration.suites };
  const fitted = new Set<string>();
  const covered = calibration.suitesWithCoverage ?? {};
  for (const [suite, measured] of measuring) {
    const [same, other] = measured
      ? [covered[suite], calibration.suites[suite]]
      : [calibration.suites[suite], covered[suite]];
    const charge = same ?? other;
    if (same !== undefined) fitted.add(suite);
    if (charge !== undefined) suites[suite] = charge;
  }
  return {
    calibration: {
      setupCost: calibration.setupCost,
      suites,
      prologue: calibration.prologue,
    },
    fitted,
  };
}
