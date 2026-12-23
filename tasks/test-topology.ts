/**
 * Every test surface the Deno lanes run, declared once.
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
import type { CoverageMember } from "@commonfabric/ci/repository";
import type { Suite } from "@commonfabric/ci/suite";
import { LINUX } from "./ci-capabilities.ts";
import { loadBinarySuites } from "./test-topology/binaries.ts";
import { crateMembers, loadCargoSuites } from "./test-topology/cargo.ts";
import { loadGateSuites } from "./test-topology/gates.ts";
import { loadNativeSuites } from "./test-topology/native.ts";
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
    ...loadBinarySuites(),
    ...await loadCargoSuites(root),
    ...await loadNativeSuites(root),
  ].map((suite) => ({ ...suite, needs: [...suite.needs, LINUX] }));
  // Built from the measured sets the suites above declare.
  return [...suites, coverageGateSuite(suites, await allCoverageMembers(root))];
}

/**
 * The coverage members of the tree at `root`, sorted by name: the workspace
 * members, and the runtime's Rust crates.
 */
export async function allCoverageMembers(
  root: string,
): Promise<CoverageMember[]> {
  const members = [...await coverageMembers(root), ...await crateMembers(root)];
  return members.sort((a, b) => a.name.localeCompare(b.name));
}
