/**
 * How far a change is from the crates of a Cargo workspace, which decides the
 * Rust tests that can find a fault in it.
 */

import { type ReachedBy, reachedByChange } from "../test-topology/suite.ts";
import type { CargoCrate, CargoTarget } from "./targets.ts";

/**
 * How many steps each crate is from a change to `changed`, by the name of its
 * package. A crate the change does not reach is absent.
 */
export type CrateReach = (
  changed: ReadonlySet<string>,
) => ReadonlyMap<string, number>;

/** What a {@link CrateReach} is read from. */
export interface CrateReachOptions {
  /** The directory holding the workspace manifest, repository-relative. */
  workspace: string;

  /** The workspace's crates, as `cargoCrates()` reads them. */
  crates: readonly CargoCrate[];

  /** All the workspace's test targets, as `cargoTargets()` reads them. */
  targets: readonly CargoTarget[];

  /**
   * The paths outside a crate's directory that its build reads, by the name
   * of its package.
   */
  reads?: ReadonlyMap<string, ReachedBy>;
}

/** The files of a workspace that decide how each of its crates is built. */
const WORKSPACE_FILES = [
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  ".cargo/",
];

/**
 * The {@link CrateReach} of a workspace.
 *
 * A crate is one step from a change to a file in its directory or to a file
 * outside that its build reads, and a crate that depends on it is one step
 * further. The dependencies are those of the manifests, a crate's
 * dependencies for its tests among them, so a crate can be reached whose code
 * the change does not alter. A file that only integration tests, examples or
 * benchmarks are written in reaches no crate, because no other target is
 * built from it. A crate's `README.md` reaches the crate alone. A change to
 * the workspace's manifest, lockfile, toolchain or Cargo configuration
 * reaches every crate.
 */
export function crateReach(options: CrateReachOptions): CrateReach {
  const { crates, targets } = options;
  const workspaceFiles = WORKSPACE_FILES.map((file) =>
    `${options.workspace}/${file}`
  );
  const shared = new Set<string>();
  const ownToTests = new Set<string>();
  for (const { kind, sources } of targets) {
    const files = kind === "lib" || kind === "bin" ? shared : ownToTests;
    for (const file of sources) files.add(file);
  }
  // A crate can lie inside another, and a file belongs to the inner one.
  const deepestFirst = crates.toSorted((a, b) =>
    b.directory.length - a.directory.length
  );
  const users = new Map<string, CargoCrate[]>();
  for (const crate of crates) {
    for (const directory of crate.dependsOn) {
      users.set(directory, [...users.get(directory) ?? [], crate]);
    }
  }
  return (changed) => {
    if (reachedByChange(workspaceFiles, changed)) {
      return new Map(crates.map((crate) => [crate.package, 1]));
    }
    const steps = new Map<string, number>();
    const alone = new Set<string>();
    const pending: CargoCrate[] = [];
    const reach = (crate: CargoCrate, at: number) => {
      if (steps.has(crate.package)) return;
      steps.set(crate.package, at);
      pending.push(crate);
    };
    for (const file of changed) {
      if (ownToTests.has(file) && !shared.has(file)) continue;
      const crate = deepestFirst.find(({ directory }) =>
        file.startsWith(`${directory}/`)
      );
      if (crate === undefined) continue;
      if (file === `${crate.directory}/README.md`) alone.add(crate.package);
      else reach(crate, 1);
    }
    for (const crate of crates) {
      const reads = options.reads?.get(crate.package) ?? [];
      if (reachedByChange(reads, changed)) reach(crate, 1);
    }
    // The list grows while it is read, nearest crates first.
    for (const crate of pending) {
      for (const user of users.get(crate.directory) ?? []) {
        reach(user, steps.get(crate.package)! + 1);
      }
    }
    for (const name of alone) steps.set(name, 1);
    return steps;
  };
}
