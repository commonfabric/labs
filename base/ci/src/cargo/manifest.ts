/**
 * A Cargo workspace's packages and targets, read from its manifests, so
 * that listing a workspace's tests needs no Rust toolchain.
 *
 * The reading follows the part of Cargo's rules the workspaces it serves
 * use, and throws for any manifest that reaches past that part, naming the
 * field, so that a workspace is never read differently from how Cargo reads
 * it without a word: such a field is a reason to extend this module.
 * `./metadata.ts` is the check that holds what it reads to `cargo metadata`.
 */

import {
  isBoolean,
  isObjectNotArray,
  isString,
} from "@commonfabric/js-values/types";
import { exists } from "@std/fs/exists";
import * as path from "@std/path";
import { parse } from "@std/toml";

/** The kinds `cargo test` selects targets by, the library's first. */
export const TARGET_KINDS = ["lib", "bin", "test", "example", "bench"] as const;

/** How `cargo test` is asked for a target: by kind, and by name for most. */
export type CargoTargetKind = (typeof TARGET_KINDS)[number];

/** Whether `value` is a list of strings. */
export function isStringList(value: unknown): value is string[] {
  return Array.isArray(value) &&
    value.every((item) => typeof item === "string");
}

/** Whether `value` is a target kind. */
export function isTargetKind(value: unknown): value is CargoTargetKind {
  return TARGET_KINDS.some((kind) => kind === value);
}

/** One target of a package, as its manifest and Cargo's defaults make it. */
export interface DeclaredTarget {
  kind: CargoTargetKind;
  name: string;

  /** Its root source file, absolute. */
  root: string;

  /** Whether `cargo test` builds it as a test binary. */
  test: boolean;

  /** Whether its binary is Rust's test harness. */
  harness: boolean;

  requiredFeatures: string[];
}

/** One package of a workspace. */
export interface DeclaredPackage {
  name: string;

  /** The directory holding its manifest, absolute. */
  directory: string;

  /**
   * Its features, each with what turning it on turns on, including the
   * implicit feature of each optional dependency no feature names with
   * `dep:`.
   */
  features: Record<string, string[]>;

  targets: DeclaredTarget[];

  /**
   * The members it depends on by path, by their directories, absolute, each
   * with the features of it this package can turn on: those its declarations
   * of the dependency name, `default` unless one sets `default-features =
   * false`, and those its features name as `dependency/feature`.
   */
  dependsOn: Record<string, string[]>;
}

/** A table of a manifest, read as TOML. */
type Table = Record<string, unknown>;

/** A target Cargo finds without a declaration. */
interface Found {
  name: string;
  root: string;
}

/**
 * Each kind other than the library: where Cargo finds the targets that are
 * not declared, and whether `cargo test` builds them.
 */
const KINDS: readonly {
  kind: Exclude<CargoTargetKind, "lib">;
  home: string;
  test: boolean;
}[] = [
  { kind: "bin", home: "src/bin", test: true },
  { kind: "test", home: "tests", test: true },
  { kind: "example", home: "examples", test: false },
  { kind: "bench", home: "benches", test: false },
];

/** The keys of the root's `[workspace]` table the reading follows. */
const WORKSPACE_KEYS = new Set(["members", "resolver"]);

/** The keys of `[lib]` the reading follows. */
const LIBRARY_KEYS = new Set(["crate-type"]);

/** The keys of a declared target the reading follows. */
const TARGET_KEYS = new Set([
  "name",
  "path",
  "test",
  "harness",
  "required-features",
]);

/** The keys of `[package]` that change what Cargo finds. */
const UNFOLLOWED_PACKAGE_KEYS = [
  "autobins",
  "autotests",
  "autoexamples",
  "autobenches",
  "autolib",
  "workspace",
];

/** The tables a package's dependencies are declared in, at one level. */
const DEPENDENCY_TABLES = [
  "dependencies",
  "dev-dependencies",
  "build-dependencies",
];

/** The old spellings of those tables, which Cargo still reads. */
const OLD_DEPENDENCY_TABLES = ["dev_dependencies", "build_dependencies"];

/**
 * Every package of the workspace whose root manifest is in `workspace`, an
 * absolute directory: the members its `[workspace]` names.
 *
 * @throws where a manifest cannot be read, says what Cargo would refuse, or
 * reaches past what the reading follows.
 */
export async function readWorkspace(
  workspace: string,
): Promise<DeclaredPackage[]> {
  const root = await readManifest(workspace);
  if (root.workspace === undefined) {
    unfollowed(workspace, "no `[workspace]`");
  }
  for (const key of ["package", "project"]) {
    if (root[key] !== undefined) unfollowed(workspace, `a root \`[${key}]\``);
  }
  const declared = tableOf(root, "workspace", workspace);
  for (const key of Object.keys(declared)) {
    if (!WORKSPACE_KEYS.has(key)) unfollowed(workspace, `\`workspace.${key}\``);
  }
  const members = stringsOf(declared.members, "members", workspace);
  for (const member of members) {
    if (/[*?[\]{}]/.test(member) || member.split(/[\\/]/).includes("..")) {
      unfollowed(workspace, `the member \`${member}\``);
    }
  }
  const directories = new Set(
    members.map((member) => path.resolve(workspace, member)),
  );
  const packages: DeclaredPackage[] = [];
  for (const directory of directories) {
    const declared = await packageOf(directory, await readManifest(directory));
    for (const at of Object.keys(declared.dependsOn)) {
      if (!directories.has(at)) {
        unfollowed(directory, `a path dependency on ${at}, no member`);
      }
    }
    packages.push(declared);
  }
  return packages;
}

/**
 * Throws for `what`, a part of the manifest in `directory` the reading does
 * not follow.
 */
function unfollowed(directory: string, what: string): never {
  throw new Error(
    `${directory}/Cargo.toml has ${what}, which the manifest reading ` +
      "(base/ci/src/cargo/manifest.ts) does not follow: extend the reading " +
      "to follow it as Cargo does",
  );
}

/**
 * The manifest in `directory`.
 *
 * @throws where it is missing or is not TOML.
 */
async function readManifest(directory: string): Promise<Table> {
  const file = path.join(directory, "Cargo.toml");
  try {
    return parse(await Deno.readTextFile(file));
  } catch (error) {
    throw new Error(`${file} cannot be read as a Cargo manifest`, {
      cause: error,
    });
  }
}

/**
 * `value`, which `key` names in the manifest in `at`, where `is` holds of it,
 * and nothing where it is absent.
 *
 * @throws where it is something else, which `what` says it should be.
 */
function checked<T>(
  value: unknown,
  key: string,
  at: string,
  is: (value: unknown) => value is T,
  what: string,
): T | undefined {
  if (value === undefined || is(value)) return value;
  throw new Error(`\`${key}\` in ${at}/Cargo.toml is not ${what}`);
}

/** The table `key` of `table`, or an empty one where there is none. */
function tableOf(table: Table, key: string, at: string, label = key): Table {
  return checked(table[key], label, at, isObjectNotArray, "a table") ?? {};
}

/** The list of strings `value` is, or an empty one where it is absent. */
function stringsOf(value: unknown, key: string, at: string): string[] {
  return checked(value, key, at, isStringList, "a list of names") ?? [];
}

/** The string `key` of `table`, if it has one. */
function stringOf(table: Table, key: string, at: string): string | undefined {
  return checked(table[key], key, at, isString, "a string");
}

/** The boolean `key` of `table`, or `fallback` where it has none. */
function flagOf(table: Table, key: string, fallback: boolean, at: string) {
  return checked(table[key], key, at, isBoolean, "true or false") ?? fallback;
}

/**
 * The package `table`, the manifest in `directory`, declares.
 *
 * @throws where it declares no name, a target Cargo would refuse, or
 * anything the reading does not follow.
 */
async function packageOf(
  directory: string,
  table: Table,
): Promise<DeclaredPackage> {
  if (table.project !== undefined) unfollowed(directory, "`[project]`");
  const declared = tableOf(table, "package", directory);
  const name = stringOf(declared, "name", directory);
  if (name === undefined) {
    throw new Error(`${directory}/Cargo.toml names no package`);
  }
  for (const key of UNFOLLOWED_PACKAGE_KEYS) {
    if (declared[key] !== undefined) {
      unfollowed(directory, `\`package.${key}\``);
    }
  }
  // The first edition, which a package naming none is of, finds targets
  // by other rules.
  const edition = stringOf(declared, "edition", directory);
  if (edition === undefined || edition === "2015") {
    unfollowed(directory, "the 2015 edition");
  }
  const library = await libraryOf(directory, table, name);
  const others = await Promise.all(
    KINDS.map((kind) => targetsOf(directory, table, name, kind)),
  );
  const dependencies = dependenciesOf(directory, table);
  const features = featuresOf(directory, table, dependencies);
  return {
    name,
    directory,
    features,
    targets: [...library === undefined ? [] : [library], ...others.flat()],
    dependsOn: pathDependencies(dependencies, features),
  };
}

/** One dependency of a package, as {@link pathDependencies} takes it. */
export interface Dependency {
  /** Its name in the package, which `dependency/feature` uses. */
  name: string;

  /** For a path dependency, its directory, absolute. */
  at?: string;

  /** Its features the declaration turns on, `default` among them. */
  turnsOn: readonly string[];
}

/**
 * Each member a package with `dependencies` and `features` depends on by
 * path, with the features of it the package can turn on, as
 * {@link DeclaredPackage.dependsOn} gives them.
 */
export function pathDependencies(
  dependencies: readonly Dependency[],
  features: Readonly<Record<string, readonly string[]>>,
): Record<string, string[]> {
  const on = new Map<string, Set<string>>();
  const named = new Map<string, Set<string>>();
  for (const { name, at, turnsOn } of dependencies) {
    if (at === undefined) continue;
    const turned = on.get(at) ?? new Set();
    for (const feature of turnsOn) turned.add(feature);
    on.set(at, turned);
    named.set(name, turned);
  }
  for (const implied of Object.values(features)) {
    for (const one of implied) {
      const slash = one.indexOf("/");
      if (slash < 0) continue;
      named.get(one.slice(0, slash).replace(/\?$/, ""))?.add(
        one.slice(slash + 1),
      );
    }
  }
  return Object.fromEntries(
    [...on].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)
      .map(([at, turned]) => [at, [...turned].sort()]),
  );
}

/**
 * Each dependency the manifest `table` in `directory` declares, its
 * platform-specific ones included: its name, whether it is optional, the
 * features of it the declaration turns on, and, for a path dependency, its
 * directory, absolute.
 *
 * @throws where a dependency is neither a version nor a table, or is
 * inherited from the workspace or written with `default_features`, the old
 * spelling, which the reading does not follow.
 */
function dependenciesOf(
  directory: string,
  table: Table,
): (Dependency & { optional: boolean })[] {
  const platforms = tableOf(table, "target", directory);
  const levels: [string, Table][] = [
    ["", table],
    ...Object.keys(platforms).map((platform): [string, Table] => [
      `target.${platform}.`,
      tableOf(platforms, platform, directory, `target.${platform}`),
    ]),
  ];
  const declared = levels.flatMap(([prefix, level]) => {
    for (const key of OLD_DEPENDENCY_TABLES) {
      if (level[key] !== undefined) {
        unfollowed(directory, `\`${prefix}${key}\``);
      }
    }
    return DEPENDENCY_TABLES.flatMap((key) =>
      Object.entries(tableOf(level, key, directory, `${prefix}${key}`)).map((
        [name, value],
      ) => ({ key, where: `${prefix}${key}`, name, value }))
    );
  });
  return declared.map(({ key, where, name, value }) => {
    if (typeof value === "string") {
      return { name, optional: false, turnsOn: ["default"] };
    }
    if (!isObjectNotArray(value)) {
      throw new Error(
        `the dependency \`${name}\` in ${directory}/Cargo.toml is neither a ` +
          "version nor a table",
      );
    }
    if (value.workspace !== undefined) {
      unfollowed(directory, `the inherited dependency \`${name}\``);
    }
    if (value.default_features !== undefined) {
      unfollowed(directory, `\`default_features\` of \`${name}\``);
    }
    const at = stringOf(value, "path", directory);
    const optional = flagOf(value, "optional", false, directory);
    const turnsOn = [
      ...flagOf(value, "default-features", true, directory) ? ["default"] : [],
      ...stringsOf(value.features, `${where}.${name}.features`, directory),
    ];
    if (optional && key === "dev-dependencies") {
      throw new Error(
        `the dependency \`${name}\` in \`${where}\` of ${directory}/Cargo.toml ` +
          "cannot be optional",
      );
    }
    return {
      name,
      optional,
      turnsOn,
      ...at === undefined ? {} : { at: path.resolve(directory, at) },
    };
  });
}

/** The package's features, its optional dependencies' implicit ones too. */
function featuresOf(
  directory: string,
  table: Table,
  dependencies: readonly { name: string; optional: boolean }[],
): Record<string, string[]> {
  const features = Object.fromEntries(
    Object.entries(tableOf(table, "features", directory)).map((
      [feature, implied],
    ) => [feature, stringsOf(implied, `features.${feature}`, directory)]),
  );
  const named = new Set(
    Object.values(features).flat().filter((one) => one.startsWith("dep:"))
      .map((one) => one.slice("dep:".length)),
  );
  for (const { name, optional } of dependencies) {
    if (optional && !named.has(name) && !Object.hasOwn(features, name)) {
      features[name] = [`dep:${name}`];
    }
  }
  return features;
}

/**
 * The package's library, the one Cargo finds at `src/lib.rs`, or nothing
 * where there is none.
 *
 * @throws where `[lib]` holds what the reading does not follow, or is
 * declared with no `src/lib.rs`.
 */
async function libraryOf(
  directory: string,
  table: Table,
  name: string,
): Promise<DeclaredTarget | undefined> {
  const declared = tableOf(table, "lib", directory);
  for (const key of Object.keys(declared)) {
    if (!LIBRARY_KEYS.has(key)) unfollowed(directory, `\`lib.${key}\``);
  }
  const root = path.join(directory, "src", "lib.rs");
  if (!await exists(root)) {
    if (table.lib !== undefined) {
      unfollowed(directory, "a `[lib]` with no `src/lib.rs`");
    }
    return undefined;
  }
  return {
    kind: "lib",
    name: name.replaceAll("-", "_"),
    root,
    test: true,
    harness: true,
    requiredFeatures: [],
  };
}

/**
 * The package's targets of one kind: those its manifest declares, and
 * those Cargo finds that it declares by neither name nor path.
 *
 * @throws where a declared target holds what the reading does not follow,
 * or gives no path and Cargo finds no one file for it.
 */
async function targetsOf(
  directory: string,
  table: Table,
  name: string,
  { kind, home, test }: (typeof KINDS)[number],
): Promise<DeclaredTarget[]> {
  const found = await foundTargets(directory, name, kind, home);
  const listed = table[kind] ?? [];
  if (!Array.isArray(listed)) {
    throw new Error(`\`${kind}\` in ${directory}/Cargo.toml is not a list`);
  }
  const targets = listed.map((declared): DeclaredTarget => {
    if (!isObjectNotArray(declared) || typeof declared.name !== "string") {
      throw new Error(`a \`${kind}\` of ${directory}/Cargo.toml has no name`);
    }
    for (const key of Object.keys(declared)) {
      if (!TARGET_KEYS.has(key)) unfollowed(directory, `\`${kind}.${key}\``);
    }
    const given = stringOf(declared, "path", directory);
    // Cargo compares a declared path with what it finds without resolving
    // `..`, which the reading does not follow.
    if (
      given !== undefined &&
      (path.isAbsolute(given) || given.split(/[\\/]/).includes(".."))
    ) {
      unfollowed(directory, `the ${kind} path \`${given}\``);
    }
    const matching = found.filter((one) => one.name === declared.name);
    if (given === undefined && matching.length !== 1) {
      throw new Error(
        `the ${kind} \`${declared.name}\` of ${directory}/Cargo.toml gives ` +
          `no path, and Cargo finds ${matching.length} files for it`,
      );
    }
    return {
      kind,
      name: declared.name,
      root: given === undefined
        ? matching[0]!.root
        : path.join(directory, given),
      test: flagOf(declared, "test", test, directory),
      harness: flagOf(declared, "harness", true, directory),
      requiredFeatures: stringsOf(
        declared["required-features"],
        `${kind}.required-features`,
        directory,
      ),
    };
  });
  const names = new Set(targets.map((target) => target.name));
  const roots = new Set(targets.map((target) => target.root));
  for (const one of found) {
    if (names.has(one.name) || roots.has(one.root)) continue;
    targets.push({ kind, ...one, test, harness: true, requiredFeatures: [] });
  }
  return targets;
}

/**
 * The targets of `kind` Cargo finds without a declaration: each `.rs` file
 * and each directory holding a `main.rs` directly under the kind's
 * directory, and for binaries `src/main.rs`, named for the package.
 *
 * @throws where that directory holds a symbolic link, which Cargo reads by
 * rules the reading does not follow.
 */
async function foundTargets(
  directory: string,
  name: string,
  kind: CargoTargetKind,
  home: string,
): Promise<Found[]> {
  const found: Found[] = [];
  const main = path.join(directory, "src", "main.rs");
  if (kind === "bin" && await exists(main)) found.push({ name, root: main });
  const at = path.join(directory, home);
  if (!await exists(at, { isDirectory: true })) return found;
  for await (const entry of Deno.readDir(at)) {
    const root = path.join(at, entry.name);
    // Cargo passes over names that start with a dot, such as an editor's
    // files beside the sources.
    if (entry.name.startsWith(".")) continue;
    if (entry.isSymlink) unfollowed(directory, `\`${home}/${entry.name}\``);
    if (entry.isDirectory) {
      const main = path.join(root, "main.rs");
      if (await exists(main)) found.push({ name: entry.name, root: main });
    } else if (entry.name.endsWith(".rs")) {
      found.push({ name: entry.name.slice(0, -".rs".length), root });
    }
  }
  return found;
}
