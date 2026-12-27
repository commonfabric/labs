/**
 * The records a lane writes about itself, and how everything else knows
 * one when it sees it.
 *
 * A lane measures its own setup and its own batches through the record
 * machinery every test uses, so those measurements arrive as ordinary
 * records and travel the same path. They are not test surfaces: nothing
 * enumerates them, nothing scores them, and no lane can be asked to run
 * one. Every reader that asks the topology where a record belongs asks
 * this first.
 *
 * The surface and the name prefix a measurement is written from come
 * from `@commonfabric/test-support/records`, beside the record schema,
 * so that a reader outside this package recognizes what this composes.
 */

import {
  LANE_MEASUREMENT_PREFIX,
  testIdentityKey,
  testIdentityOfKey,
} from "@commonfabric/test-support/records";

/**
 * How a batch run with coverage on is named apart from one run without.
 *
 * Instrumenting a run costs it time, and how much is a property of the
 * suite rather than a constant, so a measurement records which kind of
 * run it came from.
 */
export const MEASURED_BATCH_SUFFIX = " with coverage";

/**
 * What each of a batch's measurements is, as its name says it: the six a
 * lane writes for a batch that made a pass and whose units the packer
 * priced, the five it writes for another, and the one more it writes for a
 * batch the lane's stop cut short.
 */
const BATCH_MEASUREMENT_KINDS = [
  "spent",
  "ran",
  "units",
  "passes",
  "projected",
  "priced",
  "stoppedFloor",
] as const;

/** One of the kinds a batch measurement is. */
export type BatchMeasurementKind = (typeof BATCH_MEASUREMENT_KINDS)[number];

/**
 * The words a measurement's name carries to say which kind it is.
 * What a batch spent is the one the lane has always written, and it is
 * unmarked. No name a word makes starts the way a name of another kind
 * does, or the way a capability's setup measurement does, so a reader
 * that predates a word reads a name carrying it as no measurement at all
 * rather than as one it knows.
 */
const BATCH_MEASUREMENT_LEAD: Record<BatchMeasurementKind, string> = {
  spent: "",
  ran: "ran ",
  units: "units ",
  passes: "passes ",
  projected: "projected ",
  priced: "priced ",
  stoppedFloor: "stopped floor ",
};

/**
 * What a lane's measurement of one batch is called.
 *
 * A lane writes six of these for a batch that made a pass and whose units
 * the packer priced, and the first five for another: what the
 * batch spent, what its tests and their units' hooks took between them,
 * how many times it opened a unit, how many passes it made, what the
 * packer charged the lane for the batch, and what the packer priced the
 * tests and hooks of the passes it made at, each pass counted whole. A
 * batch that repeats a unit makes one pass per run, each a fresh
 * invocation of the suite's command over the units still running. What it
 * spent, the units it opened, its passes and its priced tests are what the
 * calibration is fitted from, and what its tests took is what it was
 * fitted from before the lanes priced them; what it was charged says how
 * far the calibration it was charged by was out.
 *
 * Where the lane's stop cuts a batch short, those six fail, since they
 * describe only the part it ran, and it writes one more: the floor the
 * longest units of the passes it made set. That one passes where no
 * command of the batch failed by itself, and says that the six, read
 * together, bound what the passes it made take from below.
 */
export function batchMeasurementName(
  suite: string,
  measured: boolean,
  kind: BatchMeasurementKind = "spent",
): string {
  return `${LANE_MEASUREMENT_PREFIX}${BATCH_MEASUREMENT_LEAD[kind]}batch ` +
    suite + (measured ? MEASURED_BATCH_SUFFIX : "");
}

/**
 * The suite one batch measurement names, whether coverage was on for it,
 * and which figure it carries. Nothing else for the name: a
 * reader that took it apart itself would be a second answer to how it is
 * composed, and the two would part company the first time either moved.
 *
 * A suite whose id ended with the suffix would be read as a shorter
 * suite's measured run, and the two would be fitted as one. The suffix
 * holds a space, and `checkSuiteIds()` in `check-test-topology.ts` fails a
 * topology with a suite id that holds one.
 */
export function batchMeasurement(
  name: string,
):
  | { suite: string; measured: boolean; kind: BatchMeasurementKind }
  | undefined {
  for (const kind of BATCH_MEASUREMENT_KINDS) {
    const prefix = `${LANE_MEASUREMENT_PREFIX}` +
      `${BATCH_MEASUREMENT_LEAD[kind]}batch `;
    if (!name.startsWith(prefix)) continue;
    const rest = name.slice(prefix.length);
    const measured = rest.endsWith(MEASURED_BATCH_SUFFIX);
    const suite = measured
      ? rest.slice(0, -MEASURED_BATCH_SUFFIX.length)
      : rest;
    return suite.length === 0 ? undefined : { suite, measured, kind };
  }
  return undefined;
}

/** What a measurement of a unit's hooks is named for. */
const HOOKS_PREFIX = `${LANE_MEASUREMENT_PREFIX}hooks `;

/** What separates the suite from the unit in a hooks measurement's name. */
const HOOKS_UNIT = " in ";

/**
 * What a lane's measurement of the hooks of one unit of a batch is called.
 *
 * A lane writes one each time a pass opens a unit whose report says what
 * its hooks took: what its outermost tests took that no record holds, such
 * as the setup and teardown its `describe`s declare. The publisher reads
 * what a unit's hooks take from these, and the packer charges it each time
 * a pass opens the unit.
 */
export function hooksMeasurementName(
  suite: string,
  measured: boolean,
  unit: string,
): string {
  return `${HOOKS_PREFIX}${suite}` +
    `${measured ? MEASURED_BATCH_SUFFIX : ""}${HOOKS_UNIT}${unit}`;
}

/**
 * The suite, the coverage marker, and the unit one hooks measurement
 * names. A suite id holds no space, as `checkSuiteIds()` holds it to, so
 * the first separator is the one the name was composed with, whatever the
 * unit holds.
 */
export function hooksMeasurement(
  name: string,
): { suite: string; measured: boolean; unit: string } | undefined {
  if (!name.startsWith(HOOKS_PREFIX)) return undefined;
  const rest = name.slice(HOOKS_PREFIX.length);
  const at = rest.indexOf(HOOKS_UNIT);
  if (at === -1) return undefined;
  const unit = rest.slice(at + HOOKS_UNIT.length);
  const named = rest.slice(0, at);
  const measured = named.endsWith(MEASURED_BATCH_SUFFIX);
  const suite = measured
    ? named.slice(0, -MEASURED_BATCH_SUFFIX.length)
    : named;
  return suite.length === 0 || unit.length === 0
    ? undefined
    : { suite, measured, unit };
}

/** What each of a lane's three measurements of itself is. */
export type LaneMeasurementKind = "spent" | "projected" | "bound";

/**
 * What a lane's measurement of itself as a whole is called. What it
 * spent is unmarked, as a batch's is.
 */
const LANE_MEASUREMENT_NAMES: Record<LaneMeasurementKind, string> = {
  spent: `${LANE_MEASUREMENT_PREFIX}lane`,
  projected: `${LANE_MEASUREMENT_PREFIX}projected lane`,
  bound: `${LANE_MEASUREMENT_PREFIX}bound lane`,
};

/**
 * What a lane's measurement of its own work is called.
 *
 * A lane writes three of these once its work is done: the seconds from
 * opening its first capability to the end of its own work, what
 * the packer projected those would come to, and the most they may come
 * to before the job is past the bound the lane was packed to finish
 * inside. Together they say whether the lane ran past its bound, and
 * whether the packer expected it to.
 */
export function laneMeasurementName(kind: LaneMeasurementKind): string {
  return LANE_MEASUREMENT_NAMES[kind];
}

/**
 * What a lane of the full run's measurement of its reruns is called: the
 * seconds it spent running again the units holding a test that failed
 * every time its batch ran it. The packer charges nothing for reruns, so
 * what the lane records as its work leaves them out, and this records
 * them apart.
 */
export const RERUN_MEASUREMENT_NAME = `${LANE_MEASUREMENT_PREFIX}reruns`;

/**
 * What a lane that did not run its platform's share whole records, as a
 * record with no figure: a pull request's lanes, and a push's lanes of a
 * platform run whole only nightly, which run what a pull request would.
 * A reader takes a run of the default branch whose lane records this as a
 * pull request's run, so that what the lane left out is not read as
 * something the default branch stopped running. A lane before this record
 * existed ran its platform whole wherever it ran on the default branch.
 */
export const PARTIAL_MEASUREMENT_NAME = `${LANE_MEASUREMENT_PREFIX}partial`;

/** Which of the three a lane measurement is, from its name. */
export function laneMeasurement(name: string): LaneMeasurementKind | undefined {
  for (const kind of ["spent", "projected", "bound"] as const) {
    if (name === LANE_MEASUREMENT_NAMES[kind]) return kind;
  }
  return undefined;
}

/** The capability one setup measurement names. */
export function setupMeasurement(name: string): string | undefined {
  const prefix = `${LANE_MEASUREMENT_PREFIX}setup `;
  if (!name.startsWith(prefix)) return undefined;
  const capability = name.slice(prefix.length);
  return capability.length === 0 ? undefined : capability;
}

/** What a lane's record of an identity it excused is named for. */
const EXCUSED_PREFIX = `${LANE_MEASUREMENT_PREFIX}excused `;

/**
 * What a lane's record of one excused identity is called: an identity
 * whose failures the lane did not fail the run for, named by its
 * canonical key.
 *
 * A lane writes one for each identity every batch that failed it
 * excused, so that a reader learns what a run did not fail for from the
 * run's own records. The record carries no figure: its `durationMs` is
 * zero, and how often the identity failed is in the identity's own
 * records.
 */
export function excusedMeasurementName(key: string): string {
  return `${EXCUSED_PREFIX}${key}`;
}

/**
 * The canonical key of the identity one excused measurement names, or
 * `undefined` for any other name and for one naming no identity.
 */
export function excusedMeasurement(name: string): string | undefined {
  if (!name.startsWith(EXCUSED_PREFIX)) return undefined;
  const identity = testIdentityOfKey(name.slice(EXCUSED_PREFIX.length));
  return identity === undefined ? undefined : testIdentityKey(identity);
}
