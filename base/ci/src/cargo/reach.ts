/**
 * How far a change is from the crates of a Cargo workspace, which decides the
 * Rust tests that can find a fault in it.
 */

import * as path from "@std/path/posix";
import { reachedByChange } from "../test-topology/suite.ts";
import type { SourceReads } from "./reads.ts";
import type { CargoCrate, CargoTarget } from "./targets.ts";

/** What a change reaches in a Cargo workspace. */
export interface Reached {
  /**
   * How many steps each crate is from the change, by the name of its package.
   * A crate the change does not reach is absent.
   */
  crates: ReadonlyMap<string, number>;

  /**
   * The same for each target that reads a changed file, or starts a program
   * of a reached crate, by its unit.
   */
  units: ReadonlyMap<string, number>;
}

/** What a change to `changed` reaches. */
export type CrateReach = (changed: ReadonlySet<string>) => Reached;

/** What a {@link CrateReach} is read from. */
export interface CrateReachOptions {
  /** The directory holding the workspace manifest, repository-relative. */
  workspace: string;

  /** The workspace's crates, as `cargoCrates()` reads them. */
  crates: readonly CargoCrate[];

  /** All the workspace's test targets, as `cargoTargets()` reads them. */
  targets: readonly CargoTarget[];

  /**
   * What each source file names outside its crate, as `sourceReads()` reads
   * it for a change. It is asked for once while the same set is given.
   */
  reads?: (changed: ReadonlySet<string>) => ReadonlyMap<string, SourceReads>;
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
 * outside that its library or a program of it reads, and a crate that depends
 * on it is one step further. The dependencies are those of the manifests, a
 * crate's dependencies for its tests among them, so a crate can be reached
 * whose code the change does not alter. A crate that builds a program of
 * another counts as depending on it. A file that only integration tests,
 * examples or benchmarks are written in reaches no crate, because no other
 * target is built from it, and what such a file reads or starts reaches its
 * targets alone. A crate's `README.md` reaches the crate alone. A change to
 * the workspace's manifest, lockfile, toolchain or Cargo configuration
 * reaches every crate.
 */
export function crateReach(options: CrateReachOptions): CrateReach {
  const { crates, targets } = options;
  const workspaceFiles = WORKSPACE_FILES.map((file) =>
    path.join(options.workspace, file)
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
  const crateHolding = (file: string) =>
    deepestFirst.find(({ directory }) => file.startsWith(`${directory}/`));
  const byPackage = new Map(crates.map((crate) => [crate.package, crate]));

  /** What targets and crates read, and the programs that targets start. */
  interface Reader {
    crates: readonly CargoCrate[];

    /** The targets that alone read `paths`, or none where the crates do. */
    units: readonly string[];
    paths: readonly string[];
    packages: readonly string[];
  }

  /** The readers, and the crates that use the one in each directory. */
  const readersFor = (changed: ReadonlySet<string>) => {
    const users = new Map<string, CargoCrate[]>();
    const use = (directory: string, crate: CargoCrate) => {
      users.set(directory, [...users.get(directory) ?? [], crate]);
    };
    for (const crate of crates) {
      for (const directory of crate.dependsOn) use(directory, crate);
    }
    const readers: Reader[] = [];
    for (const [file, { paths, packages }] of options.reads?.(changed) ?? []) {
      const holding = targets.filter(({ sources }) => sources.includes(file));
      const crate = crateHolding(file);
      // A file outside every crate belongs to the crates built from it.
      const readBy = crate !== undefined ? [crate] : [
        ...new Set(holding.map((target) => byPackage.get(target.package)!)),
      ];
      // No test is built from an example or a benchmark.
      if (
        crate !== undefined && holding.length === 0 &&
        /^(examples|benches)\//.test(file.slice(crate.directory.length + 1))
      ) {
        continue;
      }
      const units = shared.has(file) || holding.length === 0
        ? []
        : holding.map(({ unit }) => unit);
      if (units.length === 0) {
        for (const name of packages) {
          for (const crate of readBy) {
            use(byPackage.get(name)!.directory, crate);
          }
        }
      }
      readers.push({
        crates: readBy,
        units,
        // A module of the same targets is one of their sources, whose change
        // touches them without this.
        paths: paths.filter((path) =>
          holding.length === 0 ||
          !holding.every(({ sources }) => sources.includes(path))
        ),
        packages,
      });
    }
    return { changed, users, readers };
  };
  let last: ReturnType<typeof readersFor> | undefined;

  return (changed) => {
    if (reachedByChange(workspaceFiles, changed)) {
      return {
        crates: new Map(crates.map((crate) => [crate.package, 1])),
        units: new Map(),
      };
    }
    if (last?.changed !== changed) last = readersFor(changed);
    const { users, readers } = last;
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
      const crate = crateHolding(file);
      if (crate === undefined) continue;
      if (file === `${crate.directory}/README.md`) alone.add(crate.package);
      else reach(crate, 1);
    }
    const units = new Map<string, number>();
    for (const reader of readers) {
      if (!reachedByChange(reader.paths, changed)) continue;
      if (reader.units.length === 0) {
        for (const crate of reader.crates) reach(crate, 1);
      }
      for (const unit of reader.units) units.set(unit, 1);
    }
    // The list grows while it is read, nearest crates first.
    for (const crate of pending) {
      for (const user of users.get(crate.directory) ?? []) {
        reach(user, steps.get(crate.package)! + 1);
      }
    }
    for (const reader of readers) {
      for (const name of reader.packages) {
        const at = steps.get(name);
        if (at === undefined) continue;
        for (const unit of reader.units) {
          units.set(unit, Math.min(units.get(unit) ?? Infinity, at + 1));
        }
      }
    }
    for (const name of alone) steps.set(name, 1);
    return { crates: steps, units };
  };
}
