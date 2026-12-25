/**
 * The test targets of a Cargo workspace, read from its manifests, which are
 * the units a suite of Rust tests is built from.
 */

import * as path from "@std/path";
import { type CargoTargetKind, readWorkspace } from "./manifest.ts";
import { modulesOf } from "./modules.ts";

export type { CargoTargetKind } from "./manifest.ts";

/**
 * One target `cargo test` builds as a test binary, as its manifest
 * declares it or Cargo would find it. A target is one unit: its tests are recorded under its root
 * source file, whichever of its files declares them.
 */
export interface CargoTarget {
  /** The target's root source file, repository-relative. */
  unit: string;

  /** The name of the package holding it, as `cargo test -p` takes it. */
  package: string;

  kind: CargoTargetKind;

  /** Its name, as `--bin`, `--test`, `--example` and `--bench` take it. */
  name: string;

  /**
   * The features without which Cargo does not build it, by their names in its
   * package, or as `dependency/feature`.
   */
  requiredFeatures: readonly string[];

  /**
   * Its package's features, each with what turning it on turns on, as the
   * manifest's `[features]` table and Cargo's implicit features of optional
   * dependencies give them.
   */
  packageFeatures: Readonly<Record<string, readonly string[]>>;

  /**
   * The features of its package that the workspace's other members can turn
   * on through their dependencies on it, wherever Cargo builds them with it.
   */
  memberFeatures: readonly string[];

  /**
   * Whether its binary is Rust's test harness, which lists its tests and
   * runs one when asked. A target its manifest gives `harness = false` runs
   * whole, as one test named for the target.
   */
  harness: boolean;

  /**
   * Each of its modules whose body is in a file of its own, by its path
   * from the root (the root itself under ""), and the repository files its
   * items are written in, as `modulesOf()` in `./modules.ts` reads them. A
   * test is written in the files of the nearest of these modules enclosing
   * it.
   */
  modules: ReadonlyMap<string, readonly string[]>;

  /** The files among those of its modules that hold a test. */
  tested: readonly string[];

  /**
   * The repository files a change to which reaches the target: the files
   * of all its modules. A change elsewhere, such as to the library an
   * integration test calls, does not reach it here. `crateReach()` in
   * `./reach.ts` follows those.
   */
  sources: readonly string[];
}

/** A crate of a workspace, and the crates of the same workspace it uses. */
export interface CargoCrate {
  /** The name of its package. */
  package: string;

  /** The directory holding its manifest, repository-relative. */
  directory: string;

  /**
   * The directories of the workspace's crates it depends on by path,
   * directly, repository-relative.
   */
  dependsOn: readonly string[];
}

/**
 * Every crate of the workspace whose manifest is in `workspace`, a
 * directory relative to `root`, with the crates it depends on, read as
 * {@link cargoTargets} reads them.
 *
 * @throws where a manifest cannot be read or reaches past what the reading
 * follows, or a crate lies outside `root`.
 */
export async function cargoCrates(
  root: string,
  workspace: string,
): Promise<CargoCrate[]> {
  return (await readWorkspace(path.join(root, workspace))).map((declared) => ({
    package: declared.name,
    directory: relativeInside(root, declared.directory),
    dependsOn: Object.keys(declared.dependsOn).map((at) =>
      relativeInside(root, at)
    ),
  }));
}

/**
 * Every target that `cargo test`, given the target's kind and name, builds
 * as a test binary in the workspace whose manifest is in `workspace`, a
 * directory relative to `root`, sorted by unit. The manifests are read
 * without Cargo, by `./manifest.ts`, so listing a workspace's tests needs no
 * toolchain, and `./metadata.ts` is the check that the reading is Cargo's.
 *
 * @throws where a manifest cannot be read or reaches past what the reading
 * follows, or a target's root source file lies outside `root`.
 */
export async function cargoTargets(
  root: string,
  workspace: string,
): Promise<CargoTarget[]> {
  const targets: CargoTarget[] = [];
  const packages = await readWorkspace(path.join(root, workspace));
  for (const declared of packages) {
    const memberFeatures = [
      ...new Set(
        packages.flatMap((other) =>
          other === declared ? [] : other.dependsOn[declared.directory] ?? []
        ),
      ),
    ].sort();
    for (const target of declared.targets.filter(({ test }) => test)) {
      const unit = relativeInside(root, target.root);
      const tree = await modulesOf(target.root);
      const modules = new Map(
        [...tree.modules].map(([module, files]) => [
          module,
          files.map((file) => relativeInside(root, file)),
        ]),
      );
      targets.push({
        unit,
        package: declared.name,
        kind: target.kind,
        name: target.name,
        requiredFeatures: target.requiredFeatures,
        packageFeatures: declared.features,
        memberFeatures,
        harness: target.harness,
        modules,
        tested: [...tree.tested].map((file) => relativeInside(root, file))
          .sort(),
        sources: [...new Set([...modules.values()].flat())].sort(),
      });
    }
  }
  return targets.sort((a, b) => a.unit < b.unit ? -1 : a.unit > b.unit ? 1 : 0);
}

/**
 * The slash-separated path of `file` relative to `root`.
 *
 * @throws where `file` lies outside `root`.
 */
function relativeInside(root: string, file: string): string {
  const relative = path.relative(root, file);
  if (path.isAbsolute(relative) || relative.split(path.SEPARATOR)[0] === "..") {
    throw new Error(`${file} is outside the repository at ${root}`);
  }
  return relative.split(path.SEPARATOR).join("/");
}

/**
 * The features `target` requires that Cargo leaves off when its tests are
 * built with `features` and `cargoArgs`, as `cargo test --features` and its
 * other arguments take them. Cargo builds a target only where this is empty.
 * A required feature of a dependency is the dependency's to resolve, and is
 * not among them.
 *
 * @throws where another member of the workspace can turn on one of them, so
 * that whether Cargo builds the target depends on which packages a build
 * selects with it.
 */
export function featuresOff(
  target: CargoTarget,
  features: readonly string[],
  cargoArgs: readonly string[] = [],
): string[] {
  if (cargoArgs.includes("--all-features")) return [];
  const on = enabledFeatures(
    target,
    features,
    !cargoArgs.includes("--no-default-features"),
  );
  const off = target.requiredFeatures.filter((feature) =>
    !feature.includes("/") && !on.has(feature)
  );
  const elsewhere = enabledFeatures(target, target.memberFeatures, false);
  const unsure = off.filter((feature) => elsewhere.has(feature));
  if (unsure.length > 0) {
    throw new Error(
      `${target.unit} requires ${unsure.join(", ")}, which another member ` +
        "of its workspace can turn on, so whether Cargo builds it depends on " +
        "which packages a build selects with it",
    );
  }
  return off;
}

/**
 * The features of `target`'s package that Cargo turns on, given the suite's
 * `features` and whether the package's default features are on: those named
 * for the package, and everything they turn on in it.
 */
function enabledFeatures(
  target: CargoTarget,
  features: readonly string[],
  defaults: boolean,
): Set<string> {
  const on = new Set<string>();
  const pending = [
    ...defaults ? ["default"] : [],
    ...features.flatMap((feature) => {
      const [owner, name] = feature.includes("/")
        ? feature.split("/", 2)
        : [target.package, feature];
      return owner === target.package && name !== undefined ? [name] : [];
    }),
  ];
  for (
    let feature = pending.pop();
    feature !== undefined;
    feature = pending.pop()
  ) {
    if (!Object.hasOwn(target.packageFeatures, feature) || on.has(feature)) {
      continue;
    }
    on.add(feature);
    for (const next of target.packageFeatures[feature] ?? []) {
      // `dependency/feature` turns on the optional dependency's own implicit
      // feature too, unless it is written `dependency?/feature`.
      const slash = next.indexOf("/");
      const owner = slash < 0 ? next : next.slice(0, slash);
      pending.push(owner.endsWith("?") ? next : owner);
    }
  }
  return on;
}
