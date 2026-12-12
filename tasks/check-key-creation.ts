#!/usr/bin/env -S deno run --allow-read --allow-env --allow-run=git

/**
 * Fails when production code outside `base/identity` creates an Ed25519 or
 * P-256 key, or imports a library that makes one.
 *
 * Every principal's keys come from `base/identity`, which derives an ML-DSA-65
 * key from a seed and signs with it, keeping Ed25519 only for identities made
 * before ML-DSA-65 keys (`docs/specs/hybrid-identity.md`). A key made anywhere
 * else would sign with Ed25519 or P-256 alone, which this repository treats as
 * forgeable, and no verifier would know to refuse it. This check keeps
 * `base/identity` the only place such a key can come from.
 *
 * It flags, in a tracked TypeScript or JavaScript file:
 *
 * - a call to WebCrypto's `generateKey()` or `importKey()`, or to Node's
 *   `generateKeyPair()`, `generateKeyPairSync()` or `createPrivateKey()`,
 *   named directly or by a string, whose arguments spell out an Ed25519 or
 *   P-256 algorithm name (`Ed25519`, `P-256`, `prime256v1`, `secp256r1`) in
 *   any letter case;
 * - an import, static or dynamic, of `@noble/ed25519`, or of the Ed25519,
 *   NIST-curve, generic Edwards-curve, generic Weierstrass-curve or WebCrypto
 *   modules of `@noble/curves`, or of `tweetnacl`.
 *
 * It reads the source as written, so an algorithm name that reaches the call
 * through a variable or another module is not followed. The check holds the
 * line against the direct forms; review holds it against the rest.
 *
 * Tests are exempt, by the repository's naming conventions for them and by the
 * `test` Git attribute, since a test may need a key of exactly that kind to
 * check a container of keys.
 *
 * Usage: deno run --allow-read --allow-env --allow-run=git
 * ./tasks/check-key-creation.ts [root]
 */

import { dirname, fromFileUrl } from "@std/path";
import ts from "typescript";

import { gitIn, gitLsFiles } from "./repository-files.ts";
import { runOnRoot } from "./root-argument.ts";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

/** The one directory allowed to make these keys. */
const IDENTITY_PACKAGE = "base/identity/";

/** The WebCrypto calls that make a key. */
const KEY_CALLS = new Set([
  "generateKey",
  "importKey",
  "generateKeyPair",
  "generateKeyPairSync",
  "createPrivateKey",
]);

/** The algorithm names, compared without regard to case, this check refuses. */
const REFUSED_ALGORITHMS = new Set([
  "ed25519",
  "p-256",
  "prime256v1",
  "secp256r1",
]);

/** The module specifiers this check refuses, less any `npm:` prefix. */
const REFUSED_MODULE =
  /^(?:tweetnacl(?:@[^/]*)?(?:\/.*)?|@noble\/(?:ed25519(?:@[^/]*)?(?:\/.*)?|curves(?:@[^/]*)?\/(?:ed25519|nist|p256|webcrypto|abstract\/(?:edwards|weierstrass))(?:\.js)?))$/;

/** Paths the repository's conventions mark as tests. */
const CONVENTIONAL_TEST =
  /(?:^|\/)(?:test|tests|integration|fixtures)\/|\.(?:test|bench)\.[cm]?[jt]sx?$/;

/** A source file this check reads. */
const SOURCE = /\.[cm]?[jt]sx?$/;

/** One place a file makes or imports a refused key. */
export interface KeyCreation {
  /** The repository-relative path. */
  readonly path: string;
  /** The line, counted from 1. */
  readonly line: number;
  /** What was found there. */
  readonly what: string;
}

/** Returns where `source`, the text of `path`, makes or imports such a key. */
export function keyCreations(source: string, path: string): KeyCreation[] {
  const file = ts.createSourceFile(
    path,
    source,
    ts.ScriptTarget.ESNext,
    /* setParentNodes */ false,
    /x$/.test(path) ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  );
  const found: KeyCreation[] = [];
  const report = (node: ts.Node, what: string) =>
    found.push({
      path,
      line: file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1,
      what,
    });
  const refusedModule = (node: ts.Node | undefined): node is ts.StringLiteral =>
    node !== undefined && ts.isStringLiteralLike(node) &&
    REFUSED_MODULE.test(node.text.replace(/^npm:/, ""));
  const visit = (node: ts.Node): void => {
    if (
      (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) &&
      refusedModule(node.moduleSpecifier)
    ) {
      report(node, `imports ${node.moduleSpecifier!.getText(file)}`);
    } else if (ts.isCallExpression(node)) {
      const callee = node.expression;
      if (
        callee.kind === ts.SyntaxKind.ImportKeyword &&
        refusedModule(node.arguments[0])
      ) {
        report(node, `imports ${node.arguments[0].getText(file)}`);
      } else {
        const called = calledName(callee);
        if (called !== undefined && KEY_CALLS.has(called)) {
          const algorithm = node.arguments.map(refusedAlgorithm).find((
            name,
          ) => name !== undefined);
          if (algorithm !== undefined) {
            report(node, `${called}() for ${algorithm}`);
          }
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(file);
  return found;
}

/**
 * The name a call's callee gives the function it calls: `f` for `f()`,
 * `x.f()` and `x["f"]()`, and `undefined` for any other callee.
 */
function calledName(callee: ts.Expression): string | undefined {
  if (ts.isIdentifier(callee)) return callee.text;
  if (ts.isPropertyAccessExpression(callee)) return callee.name.text;
  if (
    ts.isElementAccessExpression(callee) &&
    ts.isStringLiteralLike(callee.argumentExpression)
  ) {
    return callee.argumentExpression.text;
  }
  return undefined;
}

/** The first refused algorithm name a string literal within `node` spells. */
function refusedAlgorithm(node: ts.Node): string | undefined {
  if (
    ts.isStringLiteralLike(node) &&
    REFUSED_ALGORITHMS.has(node.text.toLowerCase())
  ) {
    return node.text;
  }
  return ts.forEachChild(node, refusedAlgorithm);
}

/**
 * Returns the source files under `root` that this check reads: tracked or
 * untracked but not ignored, still present, outside `base/identity`, and not
 * a test by convention or by the `test` attribute, which git applies itself.
 */
async function productionSources(root: string): Promise<string[]> {
  // Paths are relative to `root`; the identity package is named from the
  // repository's top, so a scan of a subdirectory still leaves it out.
  const prefix = (await gitIn(root)("rev-parse", "--show-prefix")).trim();
  const [listed, deleted] = await Promise.all([
    gitLsFiles(root, [
      "--cached",
      "--others",
      "--exclude-standard",
      "--",
      ".",
      ":(exclude,attr:test)",
    ]),
    gitLsFiles(root, ["--deleted"]),
  ]);
  const gone = new Set(deleted);
  return listed.filter((path) =>
    !gone.has(path) && SOURCE.test(path) &&
    !`${prefix}${path}`.startsWith(IDENTITY_PACKAGE) &&
    !CONVENTIONAL_TEST.test(path)
  );
}

/** Returns every refused key creation in production code under `root`. */
export async function scan(root: string = REPO_ROOT): Promise<KeyCreation[]> {
  const found: KeyCreation[] = [];
  for (const path of await productionSources(root)) {
    const source = await Deno.readTextFile(`${root}/${path}`);
    // Parsing is exact but not free; text naming none of what is refused
    // settles most files without it.
    if (!/ed25519|p-256|256v1|256r1|@noble|tweetnacl/i.test(source)) continue;
    for (const creation of keyCreations(source, path)) found.push(creation);
  }
  return found;
}

/** Runs the check over `root`, reports, and returns a process code. */
export async function main(root: string = REPO_ROOT): Promise<number> {
  const found = await scan(root);
  if (found.length === 0) return 0;
  console.error(
    "These places make an Ed25519 or P-256 key outside base/identity:\n",
  );
  for (const { path, line, what } of found) {
    console.error(`  ${path}:${line}: ${what}`);
  }
  console.error(
    "\nTake keys from `@commonfabric/identity`, which signs with ML-DSA-65" +
      " keys\n(docs/specs/hybrid-identity.md).",
  );
  return 1;
}

if (import.meta.main) {
  Deno.exit(
    await runOnRoot(
      Deno.args,
      "deno run --allow-read --allow-env --allow-run=git ./tasks/check-key-creation.ts [root]",
      main,
    ),
  );
}
