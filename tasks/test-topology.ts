/**
 * Every test surface this repository has, declared once.
 *
 * Nothing else knows about a test surface: the full run's job matrix is
 * computed from here, the lane runner reads the working tree through here,
 * and the publisher scores what this claims. Adding a test, a kind of test,
 * or a configuration of existing tests is a change to a module under
 * `tasks/test-topology/` and never a change to the continuous-integration
 * configuration.
 *
 * `deno task check-test-topology` is what makes that a checked property
 * rather than a hope: one half walks the tree for things that look like
 * tests and fails on any that no suite claims, and the other reads a
 * `main` run's records and fails on any identity no suite recognizes.
 */

import { coverageGateSuite } from "@commonfabric/ci/coverage-gates";
import type { Suite } from "@commonfabric/ci/suite";
import { LINUX } from "./ci-capabilities.ts";
import { loadBinarySuites } from "./test-topology/binaries.ts";
import { loadCliSuites } from "./test-topology/cli.ts";
import { loadGateSuites } from "./test-topology/gates.ts";
import { loadPackageIntegrationSuites } from "./test-topology/package-integration.ts";
import { loadPatternSuites } from "./test-topology/patterns.ts";
import {
  coverageMembers,
  loadUnitSuites,
  RUNS_WHOLE,
} from "./test-topology/unit.ts";

/**
 * Every suite, read from a working tree, each naming the platform it runs
 * on, which for every suite here is Linux.
 *
 * The suites are built rather than declared, because what a suite can be
 * pointed at is a fact about the tree in front of it: which workspace
 * members exist, which of them can be handed a subset of their own
 * tests, which files each holds. Reading that once and keeping it is
 * what lets `locate` answer without waiting.
 */
export async function loadTopology(
  root: string = Deno.cwd(),
): Promise<Suite[]> {
  const suites = [
    ...await loadGateSuites(root),
    ...await loadUnitSuites(root, RUNS_WHOLE),
    ...await loadPatternSuites(root),
    ...await loadPackageIntegrationSuites(root),
    ...await loadCliSuites(root),
    ...loadBinarySuites(),
  ].map((suite) => ({ ...suite, needs: [...suite.needs, LINUX] }));
  // Built from the measured sets the suites above declare.
  return [...suites, coverageGateSuite(suites, await coverageMembers(root))];
}
