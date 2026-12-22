/**
 * Holds what `./manifest.ts` reads from a workspace's manifests to what
 * `cargo metadata` says of the same workspace: its packages, their targets
 * and features. Reading the manifests is what lets a repository list its
 * Rust tests without a toolchain, and this check, run where there is one, is
 * what keeps that reading Cargo's.
 *
 * Usage: deno run -A base/ci/src/cargo/metadata.ts <workspace>
 *
 * `<workspace>` is the directory holding the workspace manifest. The check
 * prints each difference and exits with status one where there is any.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import * as path from "@std/path";
import { type Exec, run } from "../ci-capabilities.ts";
import {
  type DeclaredPackage,
  type DeclaredTarget,
  isStringList,
  isTargetKind,
  pathDependencies,
  readWorkspace,
} from "./manifest.ts";

/** The `cargo metadata` kinds of a library, which `cargo test` takes as one. */
const LIBRARY_KINDS: ReadonlySet<string> = new Set([
  "lib",
  "rlib",
  "dylib",
  "cdylib",
  "staticlib",
  "proc-macro",
]);

/**
 * What one package comes to, as lines both readings are compared by: its
 * features, and each target the kinds of `cargo test` choose, with whether
 * `cargo test` builds it and the features it requires.
 */
type Facts = Map<string, Set<string>>;

/**
 * The facts `cargo metadata` gives of the workspace in `workspace`, by
 * package. Cargo is handed the manifest by path rather than run inside the
 * workspace, so that reading it installs no toolchain the workspace pins.
 *
 * @throws where Cargo fails, or prints what format version 1 does not.
 */
export async function metadataFacts(
  workspace: string,
  exec: Exec = run,
): Promise<Facts> {
  const metadata: unknown = JSON.parse(
    await exec("cargo", [
      "metadata",
      "--no-deps",
      "--format-version",
      "1",
      "--manifest-path",
      path.join(workspace, "Cargo.toml"),
    ]),
  );
  if (!isObjectNotArray(metadata) || !Array.isArray(metadata.packages)) {
    throw new Error("`cargo metadata` printed no list of packages");
  }
  const facts: Facts = new Map();
  for (const described of metadata.packages) {
    if (
      !isObjectNotArray(described) || typeof described.name !== "string" ||
      !isObjectNotArray(described.features) ||
      !Array.isArray(described.targets) ||
      !Array.isArray(described.dependencies)
    ) {
      throw new Error("`cargo metadata` printed a package it did not describe");
    }
    const lines = new Set<string>();
    const features: Record<string, string[]> = {};
    for (const [feature, implied] of Object.entries(described.features)) {
      if (!isStringList(implied)) {
        throw new Error(`\`cargo metadata\` printed an unreadable feature`);
      }
      features[feature] = implied;
      lines.add(featureLine(feature, implied));
    }
    const dependencies = described.dependencies.map((dependency) => {
      if (
        !isObjectNotArray(dependency) || typeof dependency.name !== "string" ||
        !isStringList(dependency.features) ||
        typeof dependency.uses_default_features !== "boolean"
      ) {
        throw new Error("`cargo metadata` printed an unreadable dependency");
      }
      return {
        name: typeof dependency.rename === "string"
          ? dependency.rename
          : dependency.name,
        ...typeof dependency.path === "string" ? { at: dependency.path } : {},
        turnsOn: [
          ...dependency.uses_default_features ? ["default"] : [],
          ...dependency.features,
        ],
      };
    });
    for (
      const [at, turned] of Object.entries(
        pathDependencies(dependencies, features),
      )
    ) {
      lines.add(dependencyLine(workspace, at, turned));
    }
    for (const target of described.targets) {
      if (
        !isObjectNotArray(target) || typeof target.name !== "string" ||
        !isStringList(target.kind) || typeof target.src_path !== "string" ||
        typeof target.test !== "boolean"
      ) {
        throw new Error(
          "`cargo metadata` printed a target it did not describe",
        );
      }
      const kind = target.kind.map((name) =>
        LIBRARY_KINDS.has(name) ? "lib" : name
      ).find(isTargetKind);
      if (kind === undefined) continue;
      const required = target["required-features"] ?? [];
      if (!isStringList(required)) {
        throw new Error(
          "`cargo metadata` printed unreadable required features",
        );
      }
      lines.add(targetLine(workspace, {
        kind,
        name: target.name,
        root: target.src_path,
        test: target.test,
        requiredFeatures: required,
      }));
    }
    facts.set(described.name, lines);
  }
  return facts;
}

/** The facts `packages`, as the manifests give them, come to. */
export function manifestFacts(
  workspace: string,
  packages: readonly DeclaredPackage[],
): Facts {
  return new Map(packages.map((declared) => [
    declared.name,
    new Set([
      ...Object.entries(declared.features).map(([feature, implied]) =>
        featureLine(feature, implied)
      ),
      ...declared.targets.map((target) => targetLine(workspace, target)),
      ...Object.entries(declared.dependsOn).map(([at, turned]) =>
        dependencyLine(workspace, at, turned)
      ),
    ]),
  ]));
}

/** One path dependency, as both readings write it. */
function dependencyLine(
  workspace: string,
  at: string,
  turned: readonly string[],
): string {
  return `depends on ${path.relative(workspace, at)}, turning on ` +
    (turned.length === 0 ? "nothing" : turned.join(", "));
}

/** One feature, as both readings write it. */
function featureLine(feature: string, implied: readonly string[]): string {
  return `feature ${feature} = ${[...implied].sort().join(", ")}`;
}

/** One target, as both readings write it. */
function targetLine(
  workspace: string,
  target: Omit<DeclaredTarget, "harness">,
): string {
  const { kind, name, root, test, requiredFeatures: required } = target;
  return `${kind} ${name} at ${path.relative(workspace, root)}` +
    `${test ? "" : ", not tested"}` +
    `${required.length === 0 ? "" : `, needing ${[...required].sort()}`}`;
}

/**
 * Every way the two readings of the workspace differ, as lines a person
 * reads, sorted.
 */
export function differences(manifests: Facts, cargo: Facts): string[] {
  const found: string[] = [];
  for (const name of new Set([...manifests.keys(), ...cargo.keys()])) {
    const ours = manifests.get(name);
    const theirs = cargo.get(name);
    if (ours === undefined) {
      found.push(`${name}: a package the manifests leave out`);
      continue;
    }
    if (theirs === undefined) {
      found.push(`${name}: a package Cargo does not have`);
      continue;
    }
    for (const line of ours) {
      if (!theirs.has(line)) {
        found.push(`${name}: only the manifests say ${line}`);
      }
    }
    for (const line of theirs) {
      if (!ours.has(line)) found.push(`${name}: only Cargo says ${line}`);
    }
  }
  return found.sort();
}

/** Runs the check, and returns the status to exit with. */
export async function main(
  args: readonly string[],
  exec: Exec = run,
): Promise<number> {
  const [workspace] = args;
  if (workspace === undefined || args.length !== 1) {
    throw new Error("usage: metadata.ts <workspace>");
  }
  // Both readings see the workspace by one path, with its symbolic links
  // resolved, so that they print its files alike.
  const at = await Deno.realPath(workspace);
  const found = differences(
    manifestFacts(at, await readWorkspace(at)),
    await metadataFacts(at, exec),
  );
  for (const line of found) console.log(line);
  if (found.length === 0) {
    console.log("The manifests say what Cargo says of every package.");
  }
  return found.length === 0 ? 0 : 1;
}

if (import.meta.main) Deno.exit(await main(Deno.args));
