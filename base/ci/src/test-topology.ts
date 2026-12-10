/**
 * Questions asked of a repository's whole topology: the list of suites its
 * `Repository.topology()` returns.
 */

import type { TestIdentity } from "@commonfabric/test-support/records";
import type { Suite } from "./test-topology/suite.ts";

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
