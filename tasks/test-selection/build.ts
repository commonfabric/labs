/**
 * Turning what the store holds into a manifest.
 *
 * The publisher keeps a rolling aggregate rather than re-reading history
 * every time: a three-week read is a quarter of a million objects, and
 * nothing can afford that every four hours. So each run reads the newest
 * state, folds in the objects whose runs are not already in it, ages the
 * counters, scores everything, and writes a new state beside the new
 * manifest.
 */

import {
  type AliasResolver,
  enclosingNames,
  isDay,
  isMainRun,
  parseCiJob,
  parseReportGroups,
  type RunContext,
  type StoredReport,
  type TestIdentity,
  testIdentityKey,
  testIdentityOfKey,
} from "@commonfabric/test-support/records";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import {
  costSeconds,
  type DaySamples,
  daysBetween,
  daysHeld,
  emptyContext,
  emptySamples,
  emptyState,
  flakeCounts,
  flakeRate,
  type FoldContext,
  foldObservations,
  type IdentityState,
  isDaySamples,
  latestOrdersOnMain,
  MAIN_ORDERS_COUNTED,
  mergeSamples,
  moveHistory,
  NEW_REAL_TEST_FAILURE_RULE,
  type Observation,
  orderDay,
  parseContext,
  readCostsForward,
  readFailuresForward,
  readNewRealTestFailuresForward,
  renameInContext,
  sampleDuration,
  scoreInputs,
  sealDay,
  serializeContext,
  type StoredFoldContext,
  trimContext,
  trimWindows,
  value,
} from "./score.ts";
import { claimsFor } from "../test-topology.ts";
import { hooksMeasurement, isLaneMeasurement } from "../lane-measurement.ts";
import {
  isLaneObservation,
  type LaneObservation,
  laneObservationsOf,
} from "./calibrate.ts";
import { type Suite, unavailableUnits } from "../test-topology/suite.ts";
import {
  type Calibration,
  declaredSchema,
  dialSnapshot,
  digestIdentities,
  type Manifest,
  MANIFEST_SCHEMA_VERSION,
  type ManifestEntry,
  type WithheldEntry,
  writtenAhead,
} from "./manifest.ts";
import { ObservationSpool } from "./observation-spool.ts";
import { COMPACTION_LAG_DAYS } from "../test-records-compact.ts";
import {
  COST_WINDOW_DAYS,
  FLAKE_ANCHOR_EXECUTIONS,
  FLAKE_ANCHOR_RATE,
  FLAKE_EXCLUSION_RATE,
  FLAKE_MIN_EXECUTIONS,
  LANE_PROLOGUE_SECONDS,
  MAX_EXECUTIONS,
} from "./policy.ts";

/** The publisher's rolling aggregate, as one stored object. */
export interface AggregateState {
  schema: typeof MANIFEST_SCHEMA_VERSION;

  /** The day the counters were last aged to. */
  day: string;

  /**
   * The set of rules its new real test failures were credited under (see
   * `NEW_REAL_TEST_FAILURE_RULE`), absent for an aggregate written before
   * the stamps began.
   */
  catchRule?: number;

  /**
   * The reports already folded in, by object name. Object names carry the
   * workflow run, so this is exact rather than a guess from timestamps,
   * and a relay that re-ships an old run is handled correctly.
   */
  folded: string[];

  /**
   * What the two backward-looking rules saw in the runs already folded.
   * Both reach across objects — whether an identity disagreed with itself
   * at a commit, and how many sources a failure spans — and a commit's
   * runs can arrive in two different publisher runs, so the context has
   * to survive between them or those rules silently stop reaching.
   */
  context?: StoredFoldContext;

  /**
   * The source-and-date pairs folded from a rollup rather than from their
   * raw objects, each `"<source>\t<date>"`. A rollup carries its pair's
   * reports whole, so those raw objects are not in `folded` and a later
   * run over a wide window would otherwise fold them on top of it and
   * double every new real test failure in them.
   *
   * Scoped to the source and not only to the date, because rollups cover
   * the continuous-integration area alone. A receipt naming the date by
   * itself would say the day is accounted for, and the local submissions
   * of that day — the evidence the score weighs highest — would never be
   * read.
   */
  compacted: string[];

  /**
   * The last day, as a partition, on or before which every source and
   * date is closed: nothing of it is read again, so neither `folded` nor
   * `compacted` holds anything for it, apart from the first day the history
   * holds (see `firstDay`). Absent where nothing is closed.
   *
   * An incremental run reads from the last day its aggregate read, so
   * every day up to that one has been read, and a day closes once it is
   * `COMPACTION_LAG_DAYS` behind, which is when the store stops expecting
   * late arrivals for it. Closing is what keeps `folded` the size of a week
   * of objects rather than of the whole history. A bootstrap closes every
   * day before the first day it reads, as `coldStart` says.
   */
  closed?: string;

  states: Record<string, IdentityState>;

  /**
   * The file each identity's records from `main` named, by identity key,
   * for the identities whose records from `main` named one at all. No
   * other record says where an identity runs. Everything else about an
   * identity's surface follows from the identity, and an identity absent
   * here is its own invocation unit.
   *
   * Carried so that a manifest holds every identity the aggregate scores
   * rather than the ones that ran lately. A run reads records only from
   * the objects it folds for the first time, so surfaces gathered from
   * those alone name the identities that ran inside that run's window;
   * the publisher keeps the identities it can place, and an identity it
   * has no surface for is not one of them.
   */
  files: Record<string, string>;

  /**
   * What lanes have measured about themselves, against the day each ran.
   * A lane's cost beyond its tests is fitted from this, and the model's
   * health is measured from it, and it is kept
   * here rather than recomputed because a publisher run folds a few
   * hours of objects and a fit wants the window `COST_WINDOW_DAYS`
   * names.
   */
  lanes?: LaneObservation[];

  /**
   * What each unit's hooks took, by the name of the lane measurement that
   * names the unit and then by day, counted by bucket as a test's
   * durations are and aged over `COST_WINDOW_DAYS` as the lane
   * measurements are.
   */
  hooks?: Record<string, Record<string, DaySamples>>;
}

/** A fresh aggregate, for a cold start. */
export function emptyAggregate(day: string): AggregateState {
  return {
    schema: MANIFEST_SCHEMA_VERSION,
    day,
    catchRule: NEW_REAL_TEST_FAILURE_RULE,
    folded: [],
    context: serializeContext(emptyContext()),
    compacted: [],
    states: {},
    files: {},
  };
}

/**
 * The first day an aggregate's history holds, as "yyyy-mm-dd": the
 * earliest day it folded an object or a rollup from. Absent for an
 * aggregate that has folded nothing.
 *
 * Closing a day keeps the names and receipts of this one, because they are
 * what it is read from, here and by every publisher that folds a whole
 * history again from the day this gives.
 */
export function firstDay(
  aggregate: Pick<AggregateState, "folded" | "compacted">,
): string | undefined {
  let first: string | undefined;
  const consider = (day: string) => {
    if (day.length > 0 && (first === undefined || day < first)) first = day;
  };
  for (const name of aggregate.folded) consider(partitionOf(name));
  for (const pair of aggregate.compacted) consider(pair.split("\t")[1] ?? "");
  return first?.replaceAll("/", "-");
}

/**
 * The aggregate a bootstrap folds into: nothing, with every day before
 * `from`, the first day the bootstrap reads, closed. That day is where the
 * history it counts begins, and a run folding an earlier day would fold it
 * after the days that follow it, where the rules that decide whether a
 * failure is a new real test failure read the runs in the order they
 * happened.
 */
export function coldStart(from: string, today: string): AggregateState {
  return { ...emptyAggregate(today), closed: partitionShifted(from, -1) };
}

/**
 * The last day, as a partition, a run folding into an aggregate read: the
 * day it ran on, which it read before the day was over. An incremental
 * run reads from that day, so every day up to it has been read.
 */
export function lastReadDay(aggregate: AggregateState): string {
  return aggregate.day.replaceAll("-", "/");
}

/** The day partition a number of days after another, or before it. */
export function partitionShifted(partition: string, days: number): string {
  const at = Date.parse(`${partition.replaceAll("/", "-")}T00:00:00Z`);
  return new Date(at + days * 86_400_000).toISOString().slice(0, 10)
    .replaceAll("-", "/");
}

/**
 * Moves each day of history the states hold to the identity a record of
 * that day resolves to, which is what the fold does with every record it
 * reads. A state folded under a name before an alias line for that name
 * was written holds history the alias gives to the new name, and moving
 * it here, on every run, is what keeps that history from being stranded
 * under a name nothing records any more and then dropped with it.
 *
 * A day on or after an alias's date stays where it is, as a record of
 * that day would. The file the old name's records named goes with it
 * where the new name has none yet, and the next record naming a file
 * replaces it. Returns how many identities had history moved.
 */
export function resolveHistory(
  states: Map<string, IdentityState>,
  files: Record<string, string>,
  resolver: AliasResolver,
): number {
  if (resolver.empty) return 0;
  let moved = 0;
  for (const [key, state] of [...states]) {
    const test = testIdentityOfKey(key);
    if (test === undefined) continue;
    const targets = new Map<string, string>();
    for (const day of daysHeld(state)) {
      const target = testIdentityKey(resolver.resolve(test, day));
      if (target !== key) targets.set(day, target);
    }
    if (targets.size === 0) continue;
    for (const target of new Set(targets.values())) {
      let into = states.get(target);
      if (into === undefined) {
        into = emptyState();
        states.set(target, into);
      }
      moveHistory(state, into, (day) => targets.get(day) === target);
      const file = files[key];
      if (files[target] === undefined && file !== undefined) {
        files[target] = file;
      }
    }
    if (daysHeld(state).size === 0) {
      states.delete(key);
      delete files[key];
    }
    moved++;
  }
  return moved;
}

/** The submission area an object was written into. */
export const CI_SOURCE = "ci";

/**
 * The area a submission object belongs to: the shared
 * continuous-integration one, or one person's own. It is what a rollup
 * covers and what a receipt is scoped to.
 */
export function sourceOf(objectName: string): string {
  const who = localReporter(objectName);
  return who === undefined ? CI_SOURCE : `local/${who}`;
}

/** The day partition in a submission object's name. */
export function partitionOf(objectName: string): string {
  return objectName.match(/\/v1\/(\d{4}\/\d{2}\/\d{2})\//)?.[1] ?? "";
}

/** How a source and a date name one pair, for a receipt or a lookup. */
export function sourceDateKey(source: string, date: string): string {
  return `${source}\t${date}`;
}

/**
 * Reads a stored aggregate. Returns undefined for anything that is not
 * one, rather than half of a half-understood one.
 *
 * That is a statement about the one body, not about what the publisher
 * has: it folds onto the newest stored state this reads, over a walk
 * back bounded by the days its run covers, and starts from an empty
 * aggregate only in a bootstrap, which the store holding no state any
 * publisher can read is the whole of what allows.
 *
 * Takes the body's text or the value it parses to, as `parseManifest`
 * does, so that a reader asking this and `writtenAhead` about one body
 * parses it once. An aggregate is the whole corpus.
 */
export function parseAggregate(value: unknown): AggregateState | undefined {
  if (typeof value === "string") {
    try {
      value = JSON.parse(value);
    } catch {
      return undefined;
    }
  }
  if (!isObjectOrArray(value)) return undefined;
  const state = value as Record<string, unknown>;
  // An aggregate written under an older shape is read forward, field by
  // field, the way each field below says. Refusing it instead would cost
  // every new real test failure it holds. Those accumulate over unbounded
  // history and cannot be recovered from a window of records.
  if (declaredSchema(state) === undefined || writtenAhead(state)) {
    return undefined;
  }
  if (typeof state.day !== "string" || !Array.isArray(state.folded)) {
    return undefined;
  }
  // An array is an object, and read as one it would give a state set
  // keyed by index. Every such key fails to name an identity, so the
  // aggregate would be read as holding nothing rather than refused.
  if (
    !isObjectNotArray(state.states)
  ) {
    return undefined;
  }
  for (const name of state.folded) {
    if (typeof name !== "string") return undefined;
  }
  // An aggregate written before rollups were read carries no list, and
  // an empty one is the truthful reading of it: nothing was compacted.
  // The context is an optimization rather than a stored fact, so an
  // aggregate written without one, or with a malformed one, simply starts
  // the two cross-run rules from nothing.
  //
  // A receipt written before the source was part of one names a date
  // alone. Reading it forward as the continuous-integration area is
  // exact rather than a guess: that area is the only one a rollup has
  // ever covered, so nothing else could have written the receipt.
  const written = state.compacted ?? state.compactedDays ?? [];
  if (!Array.isArray(written)) return undefined;
  for (const pair of written) {
    if (typeof pair !== "string") return undefined;
  }
  const compacted = state.compacted === undefined
    ? (written as string[]).map((day) => sourceDateKey(CI_SOURCE, day))
    : written as string[];
  // Each lane observation stands alone, so one that will not read is
  // dropped by itself rather than taking the rest with it. What the list
  // holds is a week of measurements, and the fit reads every figure in
  // it as a number.
  const lanes = Array.isArray(state.lanes)
    ? state.lanes.filter(isLaneObservation)
    : undefined;
  // An aggregate written before the files were carried holds none, and
  // an empty map is the truthful reading of it: each identity is then
  // read as its own invocation unit until one of its records names a
  // file again. Anything else in that place is a state this cannot read,
  // and reading it wrongly would decide which identities the manifest
  // holds, so the aggregate is refused instead.
  const files = state.files === undefined ? {} : state.files;
  if (!isObjectNotArray(files)) {
    return undefined;
  }
  for (const file of Object.values(files as Record<string, unknown>)) {
    if (typeof file !== "string") return undefined;
  }
  // An identity whose state is not a record of one is dropped, and the
  // rest of the aggregate is read. Such an identity is then read as one
  // with no history, which is what a test nothing has been recorded for
  // is, and what that costs is the identity running until it has a
  // history again. Refusing the aggregate over it would cost every
  // identity the one thing here that no window of records rebuilds.
  const states: Record<string, IdentityState> = {};
  for (const [key, held] of Object.entries(state.states)) {
    if (typeof held !== "object" || held === null || Array.isArray(held)) {
      continue;
    }
    states[key] = held as IdentityState;
  }
  for (const identity of Object.values(states)) {
    readCostsForward(identity);
    readNewRealTestFailuresForward(identity);
    readFailuresForward(identity);
    // An aggregate written before failures on `main` were counted apart
    // does not say which of its failures were there. That count is read
    // as empty, so the last failure comes from the disagreements alone
    // until `main` fails the test again.
    if (!isObjectNotArray(identity.mainFailuresByDay)) {
      identity.mainFailuresByDay = {};
    }
    // Only what reads as a day is kept, and the next record of the
    // identity on `main` adds to it.
    const held: unknown = identity.ordersOnMain;
    const days = Array.isArray(held) ? held.filter(isDay) : [];
    if (days.length > 0) identity.ordersOnMain = latestOrdersOnMain([], days);
    else delete identity.ordersOnMain;
  }
  // This says which days are not read again, so one that is not a day is
  // a state this cannot read rather than one to guess at: read as later
  // than it is, it would close days nothing has read.
  const { closed } = state;
  if (
    closed !== undefined &&
    (typeof closed !== "string" || !/^\d{4}\/\d{2}\/\d{2}$/.test(closed) ||
      !isDay(closed.replaceAll("/", "-")))
  ) {
    return undefined;
  }
  return {
    schema: MANIFEST_SCHEMA_VERSION,
    day: state.day,
    ...(typeof state.catchRule === "number"
      ? { catchRule: state.catchRule }
      : {}),
    folded: state.folded as string[],
    context: serializeContext(parseContext(state.context)),
    compacted,
    ...(closed === undefined ? {} : { closed }),
    states,
    files: files as Record<string, string>,
    ...(lanes === undefined ? {} : { lanes }),
    ...(isObjectNotArray(state.hooks) ? { hooks: readHooks(state.hooks) } : {}),
  };
}

/**
 * Helper for `parseAggregate()`, which reads what a stored aggregate holds
 * of each unit's hooks, leaving out a day that is not one counted by bucket.
 */
function readHooks(
  stored: Readonly<Record<string, unknown>>,
): Record<string, Record<string, DaySamples>> {
  const hooks: Record<string, Record<string, DaySamples>> = {};
  for (const [name, byDay] of Object.entries(stored)) {
    if (!isObjectNotArray(byDay)) continue;
    const days: Record<string, DaySamples> = {};
    for (const [day, held] of Object.entries(byDay)) {
      if (isDaySamples(held)) days[day] = held;
    }
    hooks[name] = days;
  }
  return hooks;
}

/** The reporting person named by a local submission's object name. */
export function localReporter(objectName: string): string | undefined {
  return objectName.match(/\/submissions\/local\/([^/]+)\//)?.[1];
}

/** The UTC calendar day of an ISO 8601 timestamp. */
export function dayOf(startedAt: string): string {
  return startedAt.slice(0, 10);
}

/**
 * Where one report's executions happened, and who saw them. Undefined for
 * a report a decision must not read: a run with no context cannot say
 * where it came from, a continuous-integration run naming no branch
 * cannot be told apart from any other naming none, and a local object
 * whose name holds no reporter has nobody to attribute it to.
 */
export function provenance(
  context: RunContext | undefined,
  objectName: string,
): { place: Observation["place"]; source: string } | undefined {
  if (context === undefined) return undefined;
  if (context.env === "local") {
    const reporter = localReporter(objectName);
    return reporter === undefined
      ? undefined
      : { place: "local", source: reporter };
  }
  if (context.ci === undefined) return undefined;
  const branch = context.branch ?? "";
  if (branch.length === 0) return undefined;
  // A baseline is a run of code the tree itself carries.
  const place = isMainRun(context) ? "main" : "pr";
  return { place, source: branch };
}

/** What one stored object says, once the parts nothing may read are out. */
export interface ReadReport {
  observations: Observation[];

  /**
   * Where each identity the default branch recorded in it runs, by
   * identity key. See `Fold` for why no other record says.
   */
  surfaces: Map<string, Surface>;

  /**
   * What each unit's hooks took in a passing batch on a lane's runner, by
   * the name of the lane measurement that names the unit and then by day.
   * A test's own durations travel on its observations instead, so that
   * they reach its cost only where its run is counted.
   */
  durations: Map<string, Map<string, number[]>>;

  /** What the lanes in this object measured about themselves. */
  lanes: LaneObservation[];

  /**
   * The day of each lane measurement in a group nothing may read, which
   * the cost model is therefore fitted without. A lane exercised only
   * from runs the fold cannot place records what it measured like any
   * other lane and contributes nothing, and these are what tell that
   * apart from no lane having run at all.
   *
   * The day travels with each of them so that a caller holds them to
   * the same window as the measurements it kept. A group whose start
   * time will not read as one has no day, and contributes none.
   */
  declinedDays: string[];
}

/**
 * Reads one stored object. A report a decision must not read contributes
 * nothing: `provenance()` says which those are, and a group whose start
 * time is not a time has no place in the order the rules read along.
 */
export function readReport(
  report: StoredReport,
  resolver: AliasResolver,
): ReadReport {
  const observations: Observation[] = [];
  const surfaces = new Map<string, Surface>();
  const durations = new Map<string, Map<string, number[]>>();
  const lanes: LaneObservation[] = [];
  const declinedDays: string[] = [];
  for (const group of report.reports) {
    const where = provenance(group.context, report.objectName);
    if (
      where === undefined || group.context === undefined ||
      !Number.isFinite(Date.parse(group.context.startedAt))
    ) {
      // The identity as the lane wrote it, rather than as the resolver
      // would rewrite it: a group this cannot place has no day to
      // resolve an alias against, and no alias renames a measurement a
      // lane writes about itself.
      const startedAt = group.context?.startedAt;
      if (startedAt !== undefined && Number.isFinite(Date.parse(startedAt))) {
        const day = dayOf(startedAt);
        for (const record of group.records) {
          if (isLaneMeasurement(record.test)) declinedDays.push(day);
        }
      }
      continue;
    }
    const day = dayOf(group.context.startedAt);
    const committedOn = group.context.ci?.event === "push"
      ? orderDay(group.context.shuffleSeed)
      : undefined;
    // One object for the job, shared by every observation it recorded,
    // and absent where it is not one a manifest can carry. A workstation's
    // run carries no continuous-integration facts.
    const ci = group.context.ci;
    const job = ci === undefined ? undefined : parseCiJob({
      runId: ci.workflowRunId,
      runAttempt: ci.runAttempt,
      job: ci.job,
    });
    // What a lane spent on its own setup and on each of its batches is
    // not scored, and not discarded either: it is what the packer's
    // charges for both are fitted from. One group is one lane's
    // artifact, so a batch's two halves are here together.
    const observed = laneObservationsOf(report.objectName, group.records, day);
    for (const lane of observed) lanes.push(lane);
    for (const record of group.records) {
      // A lane measuring its own setup or one of its batches is not a test, so
      // nothing here scores it: a new real test failure, a flake observation
      // and a churn rate are all statements about a test, and a lane is neither
      // passing nor failing in the sense they read. It reaches the store as an
      // ordinary record so that it travels the path every record travels, and
      // this is where that path parts. What a record is, is asked of the
      // identity the lane wrote, so no line in the alias file decides whether a
      // measurement is scored as a test.
      if (isLaneMeasurement(record.test)) {
        // Only a passing batch on a lane's runner says what a unit's hooks
        // take, for the reasons only such an execution says what a test
        // costs.
        if (
          record.outcome === "pass" && where.place !== "local" &&
          hooksMeasurement(record.test.n) !== undefined
        ) {
          addDuration(durations, record.test.n, day, record.durationMs);
        }
        continue;
      }
      const test = resolver.resolve(record.test, day);
      const key = testIdentityKey(test);
      // Only the default branch's records say where an identity runs, as
      // `Fold` describes. A record with no file names its own identity as
      // the unit, which is all an unmapped record can say. Where another
      // record of the same identity did carry a file, that is the better
      // answer and the unmapped one must not overwrite it: the suites are
      // mid-migration onto the preload, so one identity can have records
      // of both kinds. The file moves by the path lines as of the record's
      // day, as the identity does.
      if (where.place === "main") {
        const surface = recordSurface(
          test,
          record.file === undefined
            ? undefined
            : resolver.resolvePath(record.file, day),
        );
        const known = surfaces.get(key);
        if (known === undefined || surface.fromFile) {
          surfaces.set(key, surface);
        }
      }
      observations.push({
        test,
        outcome: record.outcome,
        day,
        startedAt: group.context.startedAt,
        commit: group.context.commit,
        ...(group.context.shuffleSeed === undefined
          ? {}
          : { seed: group.context.shuffleSeed }),
        ...(committedOn === undefined ? {} : { committedOn }),
        source: where.source,
        place: where.place,
        dirty: group.context.dirty,
        ...(job === undefined ? {} : { ci: job }),
        // A cost predicts what a lane will spend running this test again,
        // and only a passing execution measures that. A failure ended
        // where the failure was reached, and where a wait's safety net
        // ended it, its duration is that net's bound. And only a lane's
        // runner measures what a lane will spend: a workstation is another
        // machine, faster or slower by however it differs, so its record
        // counts as evidence about the test and not about its cost.
        ...(record.outcome === "pass" && where.place !== "local"
          ? { durationMs: record.durationMs }
          : {}),
      });
    }
  }
  return { observations, surfaces, durations, lanes, declinedDays };
}

/** Helper for `readReport()`, which adds one duration to a key's day. */
function addDuration(
  durations: Map<string, Map<string, number[]>>,
  key: string,
  day: string,
  durationMs: number,
): void {
  let byDay = durations.get(key);
  if (byDay === undefined) {
    byDay = new Map();
    durations.set(key, byDay);
  }
  byDay.set(day, [...(byDay.get(day) ?? []), durationMs]);
}

/** The invocation unit and suite a record belongs to. */
export interface Surface {
  suite: string;
  unit: string;

  /** Whether the unit came from a record's file rather than its name. */
  fromFile: boolean;
}

/**
 * How an identity is grouped, until the topology says. A record's kind
 * and scope name the surface that produced it, and the file the
 * record names is what a runner can be pointed at; an
 * identity with no file is its own invocation unit, which is what every
 * suite outside the unit tests already is.
 */
export function recordSurface(
  test: TestIdentity,
  file: string | undefined,
): Surface {
  return {
    suite: surfaceName(test),
    unit: file ?? test.n,
    fromFile: file !== undefined,
  };
}

/**
 * The surface an identity's own record names: the kind of check, the
 * workspace member that owns it, and the configuration it ran under where
 * that is not the default one.
 */
export function surfaceName(test: TestIdentity): string {
  return test.v === undefined
    ? `${test.k}:${test.s}`
    : `${test.k}:${test.s}:${test.v}`;
}

/** What the topology could not place, and why. */
export interface Unplaced {
  /**
   * Identities whose only claim is on the suite as a whole: the
   * overlapping whole-invocation measurements a script records beside
   * its own steps. They name no unit, so nothing can be asked to run one
   * of them, and summing them with their own steps would count that work
   * twice.
   */
  suiteLevel: string[];

  /**
   * Identities no suite claims. What decides an identity's unit is its
   * own records: the file, for a suite whose units are files, and the
   * recorded name for one whose units are not. An identity whose records
   * say neither is given a unit the first time it records one the tree
   * holds. The lane's measurements of itself are not here: they are not
   * test surfaces, and `isLaneMeasurement` is what says so.
   *
   * These span the aggregate's whole history rather than one run's
   * reads, because the surfaces they are read from do.
   */
  unclaimed: string[];

  /**
   * Identities more than one suite claims, which is a topology defect
   * the drift guard fails on rather than a record that says too little.
   * Apart here because the tree holds the test twice over rather than
   * not at all, and what is done about an identity the tree has lost
   * must not be done about one it holds.
   */
  contested: string[];
}

/**
 * Where each identity runs, as the topology says rather than as its own
 * record surface guesses.
 *
 * Both halves of the system key on the suite identifier and unit a
 * manifest carries: the lane runner asks the topology for the suite by
 * that name, and the packer charges that suite's overhead and its
 * capabilities. A manifest naming a surface derived from the record's
 * own kind and scope matches no suite, so every unit reads as unknown
 * and every selection is dropped for naming a suite the tree does not
 * hold.
 *
 * An identity this cannot place is left out of the manifest rather than
 * carried under a name nothing can run, and is reported so that the two
 * reasons for it stay visible.
 */
export function locateSurfaces(
  suites: readonly Suite[],
  surfaces: ReadonlyMap<string, Surface>,
): { placed: Map<string, Surface>; unplaced: Unplaced } {
  const placed = new Map<string, Surface>();
  const unplaced: Unplaced = { suiteLevel: [], unclaimed: [], contested: [] };
  for (const [key, surface] of surfaces) {
    const test = testIdentityOfKey(key);
    if (test === undefined) continue;
    // A lane's measurement of its own setup or of one of its batches is
    // not a test surface: no suite claims one, and none should.
    if (isLaneMeasurement(test)) continue;
    const claims = claimsFor(suites, {
      test,
      // The unit a record's own surface fell back to is the file where
      // one was recorded, and the identity's own name where none was.
      // Only the first is a file, and only that is what `locate` joins
      // on.
      ...(surface.fromFile ? { file: surface.unit } : {}),
    });
    // Two suites claiming one identity is a topology defect rather than
    // an ambiguity to settle here, and the drift guard is what fails on
    // it. Placing it either way would put the work in whichever suite
    // came first.
    if (claims.length === 1) {
      const unit = claims[0]!.unit;
      if (unit === undefined) unplaced.suiteLevel.push(key);
      else {
        placed.set(key, {
          suite: claims[0]!.suite.id,
          unit,
          fromFile: surface.fromFile,
        });
      }
      continue;
    }
    if (claims.length === 0) unplaced.unclaimed.push(key);
    else unplaced.contested.push(key);
  }
  return { placed, unplaced };
}

/**
 * The placed identities `main` has stopped recording in a unit it still
 * runs, which are tests the unit no longer holds under those names.
 *
 * `main` runs every unit the tree holds, each one whole, and records every
 * test a run reaches, skipped or not. A push to `main` shuffles its tests in
 * the order its seed names, which is the date of the commit it tests, so a
 * later order is a later tree. Only pushes count, since the run of the next
 * day's order runs an earlier tree in a later order. A test `main` has not
 * recorded in `MAIN_ORDERS_COUNTED` orders in which it recorded others of
 * its unit, all later than the last order it recorded the test in, has been
 * renamed or deleted, with an alias line or without one; so has a test it
 * has never recorded while recording others of its unit in that many orders.
 * A branch that has not yet taken the change goes on recording the old name,
 * and those records do not bring the name back; a push to `main` that
 * records it does.
 *
 * More than one order, because a run that stops part way through a unit
 * records only the tests it reached, and every run in one order can stop
 * at the same place. A test that is still there is recorded by the next
 * order that does not stop there. A stop that does not depend on the
 * order, such as a hook that fails in every run, leaves the tests after it
 * here once it has lasted two orders, until a push records them again.
 *
 * A name is held while anything inside it is, since what is inside a
 * name records whether or not the name does: a `describe` is recorded
 * for itself only where it fails on its own account or the runner is
 * told to expect it, and a test's steps are recorded beneath it.
 *
 * A unit is told apart by configuration as well as by suite and path,
 * since each configuration of a unit is recorded by runs of its own.
 */
export function vanished(
  states: ReadonlyMap<string, IdentityState>,
  surfaces: ReadonlyMap<string, Surface>,
): Set<string> {
  // The last order `main` recorded each name or anything inside it in, and
  // every order it recorded anything in, by unit, each as the day its seed
  // names. No order at all is the empty string, which sorts before every
  // day.
  type Runs = { days: Set<string>; names: Map<string, string> };
  const units = new Map<string, Runs>();
  const placedIn = new Map<string, { runs: Runs; name: string }>();
  for (const [key, state] of states) {
    const surface = surfaces.get(key);
    const test = testIdentityOfKey(key);
    if (surface === undefined || test === undefined) continue;
    const unit = `${surface.suite}\t${test.v ?? ""}\t${surface.unit}`;
    let runs = units.get(unit);
    if (runs === undefined) {
      runs = { days: new Set(), names: new Map() };
      units.set(unit, runs);
    }
    placedIn.set(key, { runs, name: test.n });
    const days = state.ordersOnMain ?? [];
    for (const recorded of days) runs.days.add(recorded);
    const day = days.at(-1) ?? "";
    for (const name of [test.n, ...enclosingNames(test.n)]) {
      if (day >= (runs.names.get(name) ?? "")) runs.names.set(name, day);
    }
  }
  const gone = new Set<string>();
  for (const [key, { runs, name }] of placedIn) {
    const held = runs.names.get(name) ?? "";
    let later = 0;
    for (const day of runs.days) if (day > held) later++;
    if (later >= MAIN_ORDERS_COUNTED) gone.add(key);
  }
  return gone;
}

/**
 * The identities the aggregate carries for tests the tree has lost.
 *
 * A test deleted from the repository leaves its records in the store, and
 * the store is what the fold reads, so the aggregate carries its state for
 * good. Nothing can select it, because the manifest holds only what the
 * topology placed, less what `vanished` finds. What it costs is a state
 * read, scored and written back on every publisher run, and a place in the
 * count of identities the topology has no unit for, which is the count that
 * says a surface is recording without saying where it runs.
 *
 * Two things have to hold before one is dropped, and neither is enough
 * alone. The tree has lost it: no suite claims it at all, or it is in
 * `stopped`, the identities `vanished` finds `main` has stopped recording in
 * a unit it still runs. An identity two suites both claim is a topology
 * defect over a test the tree holds twice, and is not here. And no run of it
 * has been recorded inside the longest window a state keeps counters for,
 * which is what `lastRun` having no answer says: the default branch runs
 * every test the tree holds, so a test that is still there and still runs
 * records inside that window whether or not a change selects it.
 *
 * The second is what holds this against a topology that reads the tree
 * wrongly. A suite that enumerates nothing leaves every identity it
 * would have claimed with no unit, and every one of those is running, so
 * none of them is dropped.
 *
 * A skip is not a run, so a test the tree holds that nothing ever runs is
 * dropped like a deleted one. What that costs is new real test failures from
 * before the window: every counter inside it is empty either way, since a skip
 * is the one outcome a state records nothing for.
 *
 * A unit a configuration declares unavailable is kept, under the variant
 * that declared it. The declaration is the tree saying the test is there
 * and does not run in this configuration, which is how the drift guard
 * and `verify` each read one as well.
 */
export function departed(
  suites: readonly Suite[],
  unplaced: Unplaced,
  folded: Pick<FoldResult, "states" | "surfaces">,
  stopped: ReadonlySet<string>,
): string[] {
  // A skip registry belongs to one configuration, and the file it names
  // is a unit of every configuration of that suite. Keyed by the variant
  // as well, so a file skipped in one of them says nothing about the
  // same file's identities in another.
  const declared = new Set<string>();
  for (const suite of suites) {
    for (const unit of unavailableUnits(suite)) {
      declared.add(`${suite.variant ?? ""}\t${unit}`);
    }
  }
  const lost = unplaced.unclaimed.filter((key) => {
    const unit = folded.surfaces.get(key)?.unit;
    const test = testIdentityOfKey(key);
    return !declared.has(`${test?.v ?? ""}\t${unit}`);
  });
  return [...lost, ...stopped].filter((key) => {
    const state = folded.states.get(key);
    return state !== undefined && lastRun(state) === undefined;
  });
}

/**
 * How many times a lane runs an identity, given how flaky it is.
 *
 * A test that has never disagreed with itself runs once. Any rate at all
 * puts it on the line through `FLAKE_MIN_EXECUTIONS` at a rate of
 * nothing and `FLAKE_ANCHOR_EXECUTIONS` at `FLAKE_ANCHOR_RATE`, which
 * carries on past that anchor until `MAX_EXECUTIONS` stops it.
 *
 * The line runs past `FLAKE_EXCLUSION_RATE` on purpose. A test that
 * flaky is not selected, so the only way it reaches a lane is a change
 * that edits it or that its suite maps onto its unit — which is very
 * likely a fix, and the count is what makes it prove itself.
 */
export function executionsFor(rate: number): number {
  if (rate <= 0) return 1;
  const line = FLAKE_MIN_EXECUTIONS +
    (FLAKE_ANCHOR_EXECUTIONS - FLAKE_MIN_EXECUTIONS) *
      (rate / FLAKE_ANCHOR_RATE);
  return Math.min(
    MAX_EXECUTIONS,
    Math.max(FLAKE_MIN_EXECUTIONS, Math.round(line)),
  );
}

/** What a manifest is built from beyond the folded state. */
export interface BuildInput {
  states: Map<string, IdentityState>;

  /** Where each identity runs, by identity key. */
  surfaces: ReadonlyMap<string, Surface>;

  /** The day the score is taken as of. */
  today: string;

  generatedAt: string;
  seed: string;
  commit: string;
  runs: number;
  calibration?: Partial<Calibration>;
}

/**
 * The last day this identity is known to have run. The run counts are
 * kept per day and aged rather than kept forever, so an identity nothing
 * has run inside that reach has no answer, which the exploration draw
 * reads as the longest unrun of all.
 */
export function lastRun(state: IdentityState): string | undefined {
  return latestDay([state.runsByDay]);
}

/**
 * The last day this identity is known to have failed on `main`, for
 * whatever reason, or to have disagreed with itself anywhere. A failure on
 * a pull request or a workstation counts only as part of a disagreement,
 * since on its own it may be the change being worked on breaking the
 * test. A test held back has a disagreement inside the flake window, so it
 * always has an answer here.
 */
export function lastFailure(state: IdentityState): string | undefined {
  return latestDay([state.mainFailuresByDay, state.flakesByDay]);
}

/** The latest day any of `counts` has counted anything on. */
function latestDay(
  counts: readonly Record<string, number>[],
): string | undefined {
  let latest: string | undefined;
  for (const byDay of counts) {
    for (const [day, count] of Object.entries(byDay)) {
      if (count <= 0) continue;
      if (latest === undefined || day > latest) latest = day;
    }
  }
  return latest;
}

/** Builds a manifest from folded state. */
export function buildManifest(input: BuildInput): Manifest {
  const entries: ManifestEntry[] = [];
  const withheld: WithheldEntry[] = [];
  for (const [key, state] of input.states) {
    const test = testIdentityOfKey(key);
    if (test === undefined) continue;
    const surface = input.surfaces.get(key) ?? recordSurface(test, undefined);
    const inputs = scoreInputs(state, input.today);
    const evidence = flakeCounts(state, input.today);
    // Every figure here is written as it was measured. Thresholds are
    // compared against these, so a figure rounded on the way in decides
    // at the rounding rather than at the threshold: a share rounded to
    // four places reaches zero once a test has twenty thousand runs
    // behind one disagreement, and zero is what the execution count
    // steps at. Reading these is what rounds them, and a reader that
    // shows one to a person rounds it there.
    const rate = flakeRate(state, input.today);
    const ran = lastRun(state);
    const failed = lastFailure(state);
    const flaky = rate > FLAKE_EXCLUSION_RATE;
    entries.push({
      test,
      suite: surface.suite,
      unit: surface.unit,
      cost: costSeconds(state, input.today),
      score: value(inputs, input.today),
      inputs,
      flakeRate: rate,
      flakeEvidence: evidence,
      // Only for a test held back, which is the one someone is asked to
      // fix, so that every lane does not download the rest.
      ...(state.disagreements === undefined || !flaky
        ? {}
        : { disagreements: state.disagreements }),
      ...(state.mainFailures === undefined || !flaky
        ? {}
        : { mainFailures: state.mainFailures }),
      ...(failed === undefined || !flaky ? {} : { lastFailure: failed }),
      repeats: executionsFor(rate),
      ...(ran === undefined ? {} : { lastRun: ran }),
    });
    if (flaky) {
      withheld.push({ test, suite: surface.suite, reason: "flaky" });
    }
  }
  entries.sort((a, b) =>
    testIdentityKey(a.test).localeCompare(testIdentityKey(b.test))
  );
  return {
    schema: MANIFEST_SCHEMA_VERSION,
    generatedAt: input.generatedAt,
    seed: input.seed,
    commit: input.commit,
    runs: input.runs,
    dials: dialSnapshot(),
    calibration: {
      setupCost: input.calibration?.setupCost ?? {},
      suites: input.calibration?.suites ?? {},
      ...(input.calibration?.suitesWithCoverage === undefined
        ? {}
        : { suitesWithCoverage: input.calibration.suitesWithCoverage }),
      prologue: input.calibration?.prologue ?? LANE_PROLOGUE_SECONDS,
    },
    entries,
    withheld,
    unavailable: [],
    unschedulable: [],
    lanes: [],
    known: {
      count: entries.length,
      digest: digestIdentities(entries.map((e) => testIdentityKey(e.test))),
    },
    coverageBaselines: [],
  };
}

/**
 * What reading stored objects gives a fold beyond the observations they
 * hold: where each identity runs, what the lanes in them measured, what
 * their passing runs took, which objects they came from, and how many
 * lane measurements had to be declined.
 *
 * A fold holds one of these. A read that has to land whole or not at all
 * reads into a second and merges it in once every object has arrived,
 * which is what leaves the fold as it was when such a read fails part
 * way.
 */
interface Contributions {
  /** Where each identity runs, by identity key. */
  surfaces: Map<string, Surface>;

  /** What the lanes in them measured about themselves. */
  lanes: LaneObservation[];

  /**
   * The passing runs of each identity, by key and then by day, and what
   * each unit's hooks took, by the name of the lane measurement naming it.
   */
  samples: Map<string, Map<string, DaySamples>>;

  /**
   * The objects these came from, which is both what the aggregate
   * persists and what says an object handed over again contributes
   * nothing. A set rather than a list because the question is asked once
   * per listed object per run and the answer grows without bound.
   */
  objects: Set<string>;

  /** Lane measurements read inside the cost window and declined. */
  declined: number;
}

/** What nothing read yet contributes. */
function noContributions(): Contributions {
  return {
    surfaces: new Map(),
    lanes: [],
    samples: new Map(),
    objects: new Set(),
    declined: 0,
  };
}

/**
 * Records where one identity runs. A file names something a runner can be
 * pointed at, and an identity's own name does not, so a surface with no
 * file must not replace one that has it — whether the one with no file
 * arrives in a later report or in a batch merged in afterwards.
 */
function rememberSurface(
  into: Contributions,
  key: string,
  surface: Surface,
): void {
  if (!into.surfaces.has(key) || surface.fromFile) {
    into.surfaces.set(key, surface);
  }
}

/**
 * Merges what one batch contributed into what a fold holds, giving what
 * reading that batch's objects into the fold directly would have given.
 * The duration samples are the part of that which has to be shown rather
 * than assumed: a day's sample counts its runs by bucket, and
 * `mergeSamples` adds the counts of two parts, which is what one
 * accumulation of the whole would have counted, so a day read in parts
 * costs what the day costs.
 */
function absorb(into: Contributions, batch: Contributions): void {
  for (const [key, surface] of batch.surfaces) {
    rememberSurface(into, key, surface);
  }
  // Appended one at a time rather than spread, for the reason a report's
  // observations are: a batch holds a whole day, and spreading that many
  // arguments onto the stack is past what a call can carry.
  for (const lane of batch.lanes) into.lanes.push(lane);
  for (const [key, byDay] of batch.samples) {
    let known = into.samples.get(key);
    if (known === undefined) {
      known = new Map();
      into.samples.set(key, known);
    }
    for (const [day, sampled] of byDay) {
      const held = known.get(day);
      known.set(
        day,
        held === undefined ? sampled : mergeSamples(held, sampled),
      );
    }
  }
  for (const object of batch.objects) into.objects.add(object);
  into.declined += batch.declined;
}

/**
 * A fold in progress, which the caller feeds reports to in time order.
 *
 * Only the default branch says which tests exist and where each one
 * lives: the identities a fold holds, and the file each one's records
 * named, come from `main`'s records alone. A workstation or a pull
 * request may be running a tree that adds, renames, or moves tests, and
 * a manifest that took its word would describe that tree rather than the
 * one the lanes run. So a record from anywhere else is evidence about an
 * identity whose `main` record the fold has already folded, and about
 * nothing else, which is what `foldObservations` holds every batch to. A
 * test a change adds enters once `main` records it, which is once the
 * change lands.
 */
export class Fold {
  readonly #states: Map<string, IdentityState>;
  readonly #context: FoldContext;
  readonly #held: Contributions;
  readonly #compacted: Set<string>;
  readonly #closed: string | undefined;
  readonly #lastRead: string;
  readonly #catchRule: number | undefined;

  /**
   * The source-and-date pairs `folded` holds raw objects from, which is
   * what says a rollup written later would overlap them.
   */
  readonly #rawPairs: Set<string>;
  readonly #resolver: AliasResolver;
  readonly #today: string;
  readonly #resolved: number;
  readonly #spool: () => ObservationSpool;
  #observations = 0;
  #intact = true;

  /**
   * `spool` gives the spool each batch `addUnordered()` folds is read aside
   * into.
   */
  constructor(
    aggregate: AggregateState,
    resolver: AliasResolver,
    today: string,
    spool: () => ObservationSpool = () => new ObservationSpool(),
  ) {
    this.#spool = spool;
    this.#states = new Map(
      Object.entries(aggregate.states)
        // An aggregate written before lane measurements stopped being
        // folded carries a state for each of them. Nothing new adds one,
        // and a state nothing adds to is a state nothing removes either,
        // so an aggregate carrying one carries it for good unless it is
        // dropped on the way in.
        .filter(([key]) => {
          const test = testIdentityOfKey(key);
          return test === undefined || !isLaneMeasurement(test);
        })
        .map(([key, state]) => [key, { ...emptyState(), ...state }]),
    );
    // Every record the aggregate folded is no newer than the last day it
    // read, so a path line dated after that day moves the file a record
    // named the way it would have moved the record's.
    const files = Object.fromEntries(
      Object.entries(aggregate.files).map(([key, file]) => [
        key,
        resolver.resolvePath(file, aggregate.day),
      ]),
    );
    this.#resolved = resolveHistory(this.#states, files, resolver);
    // A record from `main` produces a state and a surface together, and
    // no other record produces either, so an identity the aggregate holds
    // a state for has a surface, and the file its records from `main`
    // named is the only part of that surface the identity does not
    // already say. Seeding these is what makes the manifest hold
    // every identity the aggregate scores rather than the ones whose
    // records this run happened to read.
    this.#held = noContributions();
    for (const key of this.#states.keys()) {
      const test = testIdentityOfKey(key);
      if (test === undefined) continue;
      this.#held.surfaces.set(key, recordSurface(test, files[key]));
    }
    this.#context = parseContext(aggregate.context);
    if (!resolver.empty) {
      renameInContext(this.#context, (key, day) => {
        const test = testIdentityOfKey(key);
        return test === undefined
          ? key
          : testIdentityKey(resolver.resolve(test, day));
      });
    }
    for (const lane of aggregate.lanes ?? []) this.#held.lanes.push(lane);
    // Copied, because a day's sample is counted into where it is held.
    for (const [name, byDay] of Object.entries(aggregate.hooks ?? {})) {
      this.#held.samples.set(
        name,
        new Map(Object.entries(structuredClone(byDay))),
      );
    }
    for (const name of aggregate.folded) this.#held.objects.add(name);
    this.#compacted = new Set(aggregate.compacted);
    this.#closed = aggregate.closed;
    this.#lastRead = lastReadDay(aggregate);
    this.#catchRule = aggregate.catchRule;
    this.#rawPairs = new Set(
      aggregate.folded.map((name) =>
        sourceDateKey(sourceOf(name), partitionOf(name))
      ),
    );
    this.#resolver = resolver;
    this.#today = today;
  }

  /** How many executions have been read into the fold. */
  get observations(): number {
    return this.#observations;
  }

  /**
   * Lane measurements this fold read and had to decline, counted over
   * the objects it folded and over the same window the cost model is
   * fitted across. What that model is fitted from is what a lane
   * measured about itself, so a figure here is a lane that ran inside
   * the window and whose measurement cannot be used, which is a
   * different thing from a lane that has not run.
   */
  get declined(): number {
    return this.#held.declined;
  }

  /**
   * Whether this fold is everything it was before the batch that failed,
   * which is what says whether those records may be read another way.
   *
   * A batch read through `addUnordered` gives what it reads to the batch
   * rather than to the fold, so reports that fail to arrive leave this
   * true. Merging a batch in is what makes it false, and a failure from
   * there on leaves part of the batch counted, so reading the same
   * records again would count that part twice. `add` folds as it reads,
   * so this falls ahead of its first report.
   */
  get intact(): boolean {
    return this.#intact;
  }

  /**
   * How many identities the aggregate held history for under a name an
   * alias has since replaced, which this fold moved to the new name.
   */
  get resolved(): number {
    return this.#resolved;
  }

  /** Whether this object's records are already part of the aggregate. */
  knows(objectName: string): boolean {
    return this.#held.objects.has(objectName) ||
      this.settled(sourceOf(objectName), partitionOf(objectName));
  }

  /**
   * Whether this source and date are closed: folded from a rollup, or on
   * or before the day through which every day is closed. Their raw
   * objects are not in `folded`, so a caller listing them has to ask
   * about the pair instead or it will fold the pair twice.
   */
  settled(source: string, date: string): boolean {
    if (date.length > 0 && this.#closed !== undefined && date <= this.#closed) {
      return true;
    }
    return this.#compacted.has(sourceDateKey(source, date));
  }

  /**
   * Whether any raw object of this source and date is already folded. A
   * rollup written later would overlap those contributions, and nothing
   * in a rollup of this format says by how much, so a pair that answers
   * yes stays on the raw path.
   */
  hasRaw(source: string, date: string): boolean {
    return this.#rawPairs.has(sourceDateKey(source, date));
  }

  /**
   * Records that a source and date came from their rollup, so no later
   * run folds the raw objects the rollup summarizes.
   */
  markSettled(source: string, date: string): void {
    this.#compacted.add(sourceDateKey(source, date));
  }

  /**
   * Folds one batch. The batch must be in ascending time order, and later
   * batches must be later than earlier ones, because the rules that decide
   * whether a failure is a new real test failure look backwards at what
   * `main` last said and forwards at what it says next.
   *
   * An object the aggregate already holds contributes nothing, however
   * often it is handed over. Its executions are in the counters and its
   * durations in the day's samples, and both of those add rather than
   * replace, so folding one a second time would count all of it twice.
   */
  add(reports: readonly StoredReport[]): void {
    this.#intact = false;
    const observations: Observation[] = [];
    for (const report of reports) {
      if (this.knows(report.objectName)) continue;
      const read = readReport(report, this.#resolver);
      // Appended one at a time rather than spread: a rollup shard holds a
      // whole day, and spreading that many arguments onto the stack is
      // past what a call can carry.
      for (const observation of read.observations) {
        observations.push(observation);
      }
      this.#remember(read, this.#held);
      this.#held.objects.add(report.objectName);
    }
    // Sorted here rather than by object, because one object can hold many
    // reports — a rollup holds a whole day of them — and a batch can hold
    // objects whose reports interleave in time. The rules that decide
    // whether a failure is a new real test failure look backwards and
    // forwards along this order, so it has to be the order the runs
    // actually happened in.
    // By the parsed instant rather than the text: these come from two
    // producers, and one writing fractional seconds where the other does
    // not makes the later run sort first, because "." precedes "Z".
    observations.sort((a, b) =>
      Date.parse(a.startedAt) - Date.parse(b.startedAt)
    );
    this.#observations += observations.length;
    this.#fold(observations);
    // The two cross-batch rules reach back a couple of days, so what is
    // older cannot change a verdict and is dropped rather than carried
    // through a bootstrap's whole read.
    const newest = observations.at(-1)?.day;
    if (newest !== undefined) trimContext(this.#context, newest);
    this.#intact = true;
  }

  /**
   * Folds one logical batch from reports arriving in arbitrary order.
   * Each run is spooled to disk, then replayed in time order for every
   * evidence pass and the final classification pass.
   *
   * The batch lands whole or not at all: what the reports give is held
   * aside until the last of them has arrived, and a read that fails part
   * way leaves this fold as it was. That is what lets a caller read the
   * same records another way — a rollup is a read optimization rather
   * than the record of its day, and that day's raw objects are all still
   * in the store — which it could not do if part of the day were already
   * counted.
   *
   * An object the aggregate already holds contributes nothing, the way
   * `add` passes over one.
   */
  async addUnordered(reports: AsyncIterable<StoredReport>): Promise<void> {
    // The spool is released before the fold says it is whole again.
    // Releasing it is a file being closed and removed and can fail on its
    // own, and a fold that had folded the batch and then said it was
    // untouched would offer those records to be read a second time.
    await this.#foldBatch(reports);
    this.#intact = true;
  }

  /** Reads a batch aside and folds it, holding the spool meanwhile. */
  async #foldBatch(reports: AsyncIterable<StoredReport>): Promise<void> {
    using observations = this.#spool();
    const batch = noContributions();
    for await (const report of reports) {
      const name = report.objectName;
      if (this.knows(name) || batch.objects.has(name)) continue;
      for (const group of report.reports) {
        const read = readReport({
          objectName: name,
          context: group.context,
          records: group.records,
          reports: [group],
        }, this.#resolver);
        observations.add(read.observations);
        this.#remember(read, batch);
      }
      batch.objects.add(name);
    }
    this.#intact = false;
    absorb(this.#held, batch);
    this.#observations += observations.count;
    this.#fold(observations);
    if (observations.newestDay !== undefined) {
      trimContext(this.#context, observations.newestDay);
    }
  }

  /**
   * Folds a batch's observations into this fold's states, sampling the
   * duration of each passing run the states count.
   */
  #fold(observations: Iterable<Observation>): void {
    foldObservations(observations, {
      prior: this.#states,
      context: this.#context,
      sampled: (key, day, durationMs) =>
        this.#sample(this.#held, key, day, durationMs),
    });
  }

  /** Adds one passing duration to what `into` holds of a key's day. */
  #sample(
    into: Contributions,
    key: string,
    day: string,
    durationMs: number,
  ): void {
    // A day past the cost window is sealed and then dropped again by the
    // same `finish` that sealed it, so sampling it buys nothing and a
    // bootstrap holds sixty days of it at once.
    if (daysBetween(day, this.#today) > COST_WINDOW_DAYS) return;
    let known = into.samples.get(key);
    if (known === undefined) {
      known = new Map();
      into.samples.set(key, known);
    }
    let samples = known.get(day);
    if (samples === undefined) {
      samples = emptySamples();
      known.set(day, samples);
    }
    sampleDuration(samples, durationMs);
  }

  /**
   * Whether a lane's measurement is recent enough to charge against.
   * Both ends of the fold ask this rather than spelling the comparison
   * out twice, so a day that will not parse as one is dropped at both
   * rather than accepted at one and refused at the other.
   */
  #withinCostWindow(lane: LaneObservation): boolean {
    return daysBetween(lane.day, this.#today) <= COST_WINDOW_DAYS;
  }

  /**
   * Closes the fold, sealing each day's cost and aging the counters.
   *
   * `read` is the window the run read whole, as day partitions. Where it
   * starts no later than the last day the aggregate read, every day up to
   * its end has now been read, and every one of those `COMPACTION_LAG_DAYS`
   * behind is closed, which drops its objects from `folded` and its
   * receipts from `compacted`, apart from those of the first day the
   * history holds. A window that starts later leaves the days before it
   * unread, so nothing more closes.
   */
  finish(read?: { from: string; through: string }): FoldResult {
    const lagged = partitionShifted(this.#today, -COMPACTION_LAG_DAYS);
    const reached = read === undefined || read.from > this.#lastRead
      ? undefined
      : read.through < lagged
      ? read.through
      : lagged;
    const closed = reached === undefined ||
        (this.#closed !== undefined && this.#closed > reached)
      ? this.#closed
      : reached;
    const first = firstDay({
      folded: [...this.#held.objects],
      compacted: [...this.#compacted],
    })?.replaceAll("-", "/");
    const kept = (date: string) =>
      date.length === 0 || date === first || closed === undefined ||
      date > closed;
    for (const [key, byDay] of this.#held.samples) {
      const state = this.#states.get(key);
      if (state === undefined) continue;
      for (const [day, sampled] of byDay) sealDay(state, day, sampled);
    }
    for (const state of this.#states.values()) {
      trimWindows(state, this.#today);
    }
    // Aged the way every other window is, so what a lane cost a week ago
    // stops deciding what the packer charges today.
    const lanes = this.#held.lanes.filter((lane) =>
      this.#withinCostWindow(lane)
    );
    return {
      aggregate: {
        schema: MANIFEST_SCHEMA_VERSION,
        day: this.#today,
        ...(this.#catchRule === undefined
          ? {}
          : { catchRule: this.#catchRule }),
        folded: [...this.#held.objects].filter((name) =>
          kept(partitionOf(name))
        ),
        context: serializeContext(this.#context),
        compacted: [...this.#compacted].filter((pair) =>
          kept(pair.slice(pair.indexOf("\t") + 1))
        ),
        ...(closed === undefined ? {} : { closed }),
        states: Object.fromEntries(this.#states),
        lanes,
        hooks: Object.fromEntries(
          [...this.#held.samples].flatMap(([name, byDay]) => {
            if (hooksMeasurement(name) === undefined) return [];
            const days = [...byDay].filter(([day]) =>
              daysBetween(day, this.#today) <= COST_WINDOW_DAYS
            );
            return days.length === 0 ? [] : [[name, Object.fromEntries(days)]];
          }),
        ),
        files: Object.fromEntries(
          [...this.#held.surfaces]
            .filter(([, surface]) => surface.fromFile)
            .map(([key, surface]) => [key, surface.unit]),
        ),
      },
      states: this.#states,
      surfaces: this.#held.surfaces,
      observations: this.#observations,
    };
  }

  /**
   * Records what one object gives beyond its observations: invocation
   * surfaces, lane measurements, bounded duration samples, and the lane
   * measurements inside the cost window that had to be declined. The
   * declined ones are counted against that window rather than against
   * everything read, because a run reading a wider window — a bootstrap,
   * or a window somebody asked for — would otherwise offer a stale
   * measurement as the reason a current model is empty.
   */
  #remember(read: ReadReport, into: Contributions): void {
    for (const [key, surface] of read.surfaces) {
      rememberSurface(into, key, surface);
    }
    // A day past the cost window is dropped again by the same `finish`
    // that would keep it, so reading one buys nothing and a bootstrap
    // holds sixty days of them at once.
    for (const lane of read.lanes) {
      if (this.#withinCostWindow(lane)) into.lanes.push(lane);
    }
    for (const [name, byDay] of read.durations) {
      for (const [day, sampled] of byDay) {
        for (const durationMs of sampled) {
          this.#sample(into, name, day, durationMs);
        }
      }
    }
    for (const day of read.declinedDays) {
      if (daysBetween(day, this.#today) <= COST_WINDOW_DAYS) into.declined++;
    }
  }
}

/** What a finished fold produced. */
export interface FoldResult {
  aggregate: AggregateState;
  states: Map<string, IdentityState>;
  surfaces: Map<string, Surface>;
  observations: number;
}

/** Folds a whole set of reports at once, for a caller holding them all. */
export function foldReports(
  aggregate: AggregateState,
  reports: readonly StoredReport[],
  resolver: AliasResolver,
  today: string,
): FoldResult {
  const fold = new Fold(aggregate, resolver, today);
  fold.add(reports);
  return fold.finish();
}

/** Parses object text the way the store's reader does, for offline use. */
export function reportFromText(
  objectName: string,
  text: string,
): StoredReport {
  const reports = parseReportGroups(text);
  return {
    objectName,
    context: reports[0]?.context,
    records: reports.flatMap((report) => report.records),
    reports,
  };
}
