/**
 * Questions asked of a repository's whole topology: the list of suites its
 * `Repository.topology()` returns.
 */

import type { TestIdentity } from "@commonfabric/test-support/records";
import type { Capability, FullRun } from "./ci-capabilities.ts";
import type { Judged, Suite } from "./test-topology/suite.ts";

/**
 * What each suite needs opened before it can run, which is what the packer
 * charges a lane for the first time it puts one of a suite's identities
 * there.
 */
export function capabilitiesBySuite(
  suites: readonly Suite[],
): Map<string, readonly string[]> {
  return new Map(suites.map((suite) => [suite.id, suite.needs]));
}

/**
 * Every unit whose runner runs each identity in it whatever it is asked,
 * written as `<suite>\t<unit>`. The packer places each of these as one choice.
 */
export function wholeUnits(suites: readonly Suite[]): Set<string> {
  return new Set(
    suites.flatMap((suite) =>
      suite.whole.map((unit) => `${suite.id}\t${unit}`)
    ),
  );
}

/** One suite's claim on a record. */
export interface Claim {
  suite: Suite;

  /** The unit the record belongs to, for a unit-level claim. */
  unit?: string;
}

/**
 * Every suite that recognizes a record. More than one is a topology
 * defect rather than an ambiguity to resolve here, so this reports them
 * all and the drift guard is what fails on the second.
 *
 * A record is matched on its complete identity, the variant included, so
 * an unmarked record reaches only a default suite and a marked one only
 * the suite carrying that exact marker. The same source file may be a
 * unit of a default suite and of a variant suite; those are separate
 * execution surfaces with separate histories.
 */
export function claimsFor(
  suites: readonly Suite[],
  record: { test: TestIdentity; file?: string },
): Claim[] {
  const claims: Claim[] = [];
  for (const suite of suites) {
    const location = suite.locate(record);
    if (location === undefined) continue;
    claims.push(
      location.level === "unit" ? { suite, unit: location.unit } : { suite },
    );
  }
  return claims;
}

/** One platform's share of a topology. */
export interface PlatformShare {
  fullRun: FullRun;

  /**
   * The suites naming it, and every verdict suite cut down to the verdicts
   * it reaches over them, in the topology's order.
   */
  suites: Suite[];
}

/**
 * Why `suite` breaks the rule that a suite a lane runs names one platform
 * among its needs, or undefined where it keeps it. A verdict suite runs in
 * no lane, and its verdicts belong to the platforms of what they judge.
 */
export function platformProblem(
  suite: Suite,
  registry: ReadonlyMap<string, Capability>,
): string | undefined {
  if (suite.judges !== undefined) return undefined;
  const named = platformsNamed(suite, registry);
  return named.length === 1
    ? undefined
    : `${suite.id} names ${
      named.length === 0
        ? "no platform"
        : `the platforms ${named.map(({ name }) => name).join(", ")}`
    } among its needs, and a suite a lane runs names exactly one`;
}

/** The platforms among a suite's needs. */
function platformsNamed(
  suite: Suite,
  registry: ReadonlyMap<string, Capability>,
): Array<{ name: string; fullRun: FullRun }> {
  return suite.needs.flatMap((name) => {
    const platform = registry.get(name)?.platform;
    return platform === undefined ? [] : [{ name, ...platform }];
  });
}

/**
 * Every platform the suites name, by name, in the order of the names, each
 * with its share of the suites.
 *
 * @throws where a suite a lane runs names no platform or more than one,
 * since its units would be packed into no platform's lanes or into two.
 */
export function platformShares(
  suites: readonly Suite[],
  registry: ReadonlyMap<string, Capability>,
): Map<string, PlatformShare> {
  const platformOf = new Map<string, string>();
  const fullRuns = new Map<string, FullRun>();
  for (const suite of suites) {
    const problem = platformProblem(suite, registry);
    if (problem !== undefined) throw new Error(problem);
    for (const { name, fullRun } of platformsNamed(suite, registry)) {
      platformOf.set(suite.id, name);
      fullRuns.set(name, fullRun);
    }
  }
  return new Map(
    [...fullRuns].sort(([a], [b]) => a < b ? -1 : 1).map((
      [name, fullRun],
    ) => [name, {
      fullRun,
      suites: suites.flatMap((suite) =>
        suite.judges === undefined
          ? platformOf.get(suite.id) === name ? [suite] : []
          : [
            judgingOnly(
              suite,
              suite.judges,
              (judged) => platformOf.get(judged.suite) === name,
            ),
          ]
      ),
    }]),
  );
}

/** The verdict suite `suite`, judging `all`, holding those `keep` accepts. */
function judgingOnly(
  suite: Suite,
  all: ReadonlyMap<string, Judged>,
  keep: (judged: Judged) => boolean,
): Suite {
  const judges = new Map([...all].filter(([, judged]) => keep(judged)));
  const held = (unit: string) => judges.has(unit);
  const { unitsForChange } = suite;
  return {
    ...suite,
    units: suite.units.filter(held),
    unavailable: suite.unavailable.filter((entry) => held(entry.unit)),
    whole: suite.whole.filter(held),
    judges,
    ...(unitsForChange === undefined
      ? {}
      : { unitsForChange: (changed) => unitsForChange(changed).filter(held) }),
    locate(record) {
      const location = suite.locate(record);
      return location?.level === "unit" && !held(location.unit)
        ? undefined
        : location;
    },
  };
}
