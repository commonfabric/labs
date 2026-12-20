#!/usr/bin/env -S deno run --allow-read
//
// Verifies that deno.lock resolves a single copy of each package that only
// works when the whole process shares one copy of it.
//
// A Lit directive and the template that consumes it must share the same
// implementation. The same holds for context consumers and providers.
//
// Usage: deno run --allow-read ./tasks/check-single-copy-deps.ts

import { dirname, fromFileUrl, join } from "@std/path";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

const LOCKFILE = "deno.lock";

// The packages that must resolve to exactly one copy, each with what breaks
// when they do not.
export const SINGLE_COPY_PACKAGES: Record<string, string> = {
  "lit": "component definitions and directives share one Lit runtime",
  "@lit/reactive-element":
    "all Lit components share the same reactive base class",
  "@lit/context": "providers and consumers share one context protocol",
};

/**
 * Extracts the package name from a deno.lock npm entry key.
 *
 * Keys are `name@version` with an optional `_peer@version` suffix, and the
 * name may itself be scoped: `ai@7.0.30_zod@3.25.76` and
 * `@ai-sdk/provider-utils@5.0.10_zod@3.25.76` both appear. The separator is
 * therefore the first `@` after a leading scope `@`, not the first or last one
 * in the key.
 */
export function packageNameOf(key: string): string {
  const separator = key.indexOf("@", key.startsWith("@") ? 1 : 0);
  return separator === -1 ? key : key.slice(0, separator);
}

/** The npm entry keys in `lockfile` that resolve `name`. */
export function copiesOf(lockfile: { npm?: Record<string, unknown> }): Map<
  string,
  string[]
> {
  const copies = new Map<string, string[]>();
  for (const key of Object.keys(lockfile.npm ?? {})) {
    const name = packageNameOf(key);
    const existing = copies.get(name);
    if (existing) existing.push(key);
    else copies.set(name, [key]);
  }
  return copies;
}

/**
 * Checks each package in `packages` against `lockfile`, returning a
 * description of every one that does not resolve to exactly one copy. An empty
 * result means they all do.
 */
export function findProblems(
  lockfile: { npm?: Record<string, unknown> },
  packages: Record<string, string> = SINGLE_COPY_PACKAGES,
): string[] {
  const problems: string[] = [];
  const copies = copiesOf(lockfile);

  for (const [name, reason] of Object.entries(packages)) {
    const resolved = copies.get(name) ?? [];
    if (resolved.length === 0) {
      problems.push(
        `${name}: not in ${LOCKFILE} at all, so this check no longer covers ` +
          `it (${reason})`,
      );
    } else if (resolved.length > 1) {
      problems.push(
        `${name}: resolved ${resolved.length} times, must be 1 — ${reason}\n` +
          resolved.map((key) => `      ${key}`).join("\n"),
      );
    }
  }

  return problems;
}

export async function main(root: string = REPO_ROOT): Promise<number> {
  const lockfile = JSON.parse(await Deno.readTextFile(join(root, LOCKFILE)));

  const problems = findProblems(lockfile);
  if (problems.length > 0) {
    console.error(
      `${LOCKFILE} resolves more than one copy of a package that needs one:`,
    );
    for (const problem of problems) {
      console.error(`  - ${problem}`);
    }
    console.error(
      "\nRoll the Lit packages together so they agree on a single copy.",
    );
    return 1;
  }

  console.log(
    `Single-copy packages resolve once each: ${
      Object.keys(SINGLE_COPY_PACKAGES).join(", ")
    }`,
  );
  return 0;
}

if (import.meta.main) Deno.exit(await main());
