/**
 * The coverage gates: one verdict per measured set, as a suite of its own.
 *
 * A measured set is one suite's units over one coverage member's lines,
 * and the suite that runs those units declares it. Its gate is the
 * comparison of what the set's units reached in that member against what
 * the same set reached on the default branch. No lane runs a gate. A lane
 * runs the set's units with coverage on, and the job that joins the lanes
 * reaches the verdict from the reports they wrote and records it. A gate
 * is still a test in every other sense: it has an identity, a record per
 * run, and a score, and a change runs it when the score chooses it.
 */

import { utf8Compare } from "@commonfabric/text/utf8";
import {
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";
import type { CoverageMember } from "../repository.ts";
import {
  claimsIdentity,
  coverageMemberDirectory,
  type Judged,
  type MeasuredSet,
  reachedByChange,
  type RecordSurface,
  type Suite,
  unavailableUnits,
} from "./suite.ts";

/** The suite the coverage gates make up. */
export const COVERAGE_GATE_SUITE = "coverage-gate";

/** One measured set, and the suite that declared it. */
export interface MeasuredSetRef {
  suite: string;
  set: MeasuredSet;
}

/**
 * Every measured set the topology declares that this configuration can
 * run, in a stable order.
 *
 * A set every one of whose units the suite declares unavailable is left
 * out. Keeping it would mean scoring a set nothing ran, so the count
 * would be whatever some other lane happened to leave in the directory.
 */
export function measuredSets(
  suites: readonly Suite[],
): MeasuredSetRef[] {
  const sets: MeasuredSetRef[] = [];
  for (const suite of suites) {
    const unavailable = unavailableUnits(suite);
    for (const set of suite.measured ?? []) {
      if (set.units.every((unit) => unavailable.has(unit))) continue;
      sets.push({ suite: suite.id, set });
    }
  }
  return sets.sort((a, b) =>
    utf8Compare(a.suite, b.suite) || utf8Compare(a.set.member, b.set.member)
  );
}

/**
 * How a measured set is named in a summary or a metric, and which unit of
 * the coverage-gate suite its gate is.
 */
export function measuredSetName(ref: MeasuredSetRef): string {
  return `${ref.suite}/${ref.set.member}`;
}

/** Where one measured set's coverage profiles and report live. */
export function measuredSetDirectory(ref: MeasuredSetRef): string {
  return `${ref.suite}/${coverageMemberDirectory(ref.set.member)}`;
}

/** The measured sets `changed` reaches, in the order `measuredSets()` gives. */
export function reachedSets(
  suites: readonly Suite[],
  changed: ReadonlySet<string>,
): MeasuredSetRef[] {
  return measuredSets(suites)
    .filter((ref) => reachedByChange(ref.set.reachedBy, changed));
}

/**
 * The identity one measured set's gate records under: a gate, in the scope
 * of the member whose lines it counts, named for the task that judges it
 * and for its set as `measuredSetName()` names it. The name holds the
 * member as well as the suite, since two members can share a scope.
 *
 * @throws where `members` holds no member of the set's name, since a gate
 * recorded under a scope nobody declared is one no history follows.
 */
export function coverageGateIdentity(
  ref: MeasuredSetRef,
  members: readonly CoverageMember[],
): TestIdentity {
  const member = members.find((member) => member.name === ref.set.member);
  if (member === undefined) {
    throw new Error(
      `${measuredSetName(ref)} measures ${ref.set.member}, which is no ` +
        "coverage member of the repository",
    );
  }
  return {
    k: "gate",
    s: member.scope,
    n: `${COVERAGE_GATE_SUITE} ${measuredSetName(ref)}`,
  };
}

/**
 * The suite of every measured set's gate in `suites`, one unit for each
 * set, named as `measuredSetName()` names it, each recording under the
 * scope `members` gives the member its set counts.
 *
 * A change reaches a gate by the paths its set declares. Each unit judges
 * the units of its set that its suite runs in this configuration. Nothing
 * here builds a command, since no lane runs a gate; a lane asked to run
 * one has been handed a plan that placed a verdict as work, and says so.
 *
 * @throws where two sets come to one identity, which two sets of one name
 * do, since one gate's record would then stand for both and the other's
 * verdict would be no gate's.
 */
export function coverageGateSuite(
  suites: readonly Suite[],
  members: readonly CoverageMember[],
): Suite {
  const refs = measuredSets(suites);
  const units = refs.map(measuredSetName);
  const byIdentity = new Map<string, string>();
  for (const ref of refs) {
    const key = testIdentityKey(coverageGateIdentity(ref, members));
    const claimed = byIdentity.get(key);
    if (claimed !== undefined) {
      throw new Error(
        `the gates of ${claimed} and ${measuredSetName(ref)} both record ` +
          `as ${key}: a suite declares one member's set once`,
      );
    }
    byIdentity.set(key, measuredSetName(ref));
  }
  const unavailable = new Map(
    suites.map((suite) => [suite.id, unavailableUnits(suite)]),
  );
  const judges = new Map<string, Judged>(
    refs.map((ref) => [measuredSetName(ref), {
      suite: ref.suite,
      units: ref.set.units.filter((unit) =>
        !unavailable.get(ref.suite)?.has(unit)
      ),
      identity: coverageGateIdentity(ref, members),
    }]),
  );
  const recordSurfaces: RecordSurface[] = [
    ...new Set(refs.map((ref) => coverageGateIdentity(ref, members).s)),
  ].sort().map((scope) => ({ kind: "gate", scope }));
  return {
    id: COVERAGE_GATE_SUITE,
    recordSurfaces,
    needs: [],
    units,
    unavailable: [],
    // Each gate is one identity, and nothing writes it a skip list.
    whole: units,
    judges,
    unitsForChange(changed) {
      return reachedSets(suites, changed).map(measuredSetName);
    },
    locate(record) {
      if (!claimsIdentity({ recordSurfaces }, record.test)) return undefined;
      const unit = byIdentity.get(testIdentityKey(record.test));
      return unit === undefined ? undefined : { level: "unit", unit };
    },
    command(requests) {
      return Promise.reject(
        new Error(
          `a lane was asked to run the coverage gates of ` +
            `${requests.map((request) => request.unit).join(", ")}, and no ` +
            `lane runs a gate: choosing one runs the units it judges`,
        ),
      );
    },
  };
}
