#!/usr/bin/env -S deno run --allow-read --allow-run
/**
 * Holds every committed iframe guest bundle to the bundle its guest source
 * builds now. A `guest.js` is build output the pattern reads as a data file,
 * and it inlines everything the guest imports: `@commonfabric/iframe-sandbox`,
 * part of the data model's codec, and pinned `npm:` modules. A change to any of
 * those leaves the committed bundle running the guest as it was, and no other
 * check sees it, because nothing compiles the bundle again.
 *
 * Each bundle is built with `iframe-guest-bundles.ts`, the one command every
 * guest bundle is built with, and compared byte for byte with the committed
 * file. The build is deterministic for a given tree, lockfile and Deno
 * version, so a difference is the bundle being stale, never noise. A Deno
 * upgrade that changes the bundler's output fails this too, and is answered
 * the same way.
 *
 *   deno task check-iframe-bundles    # check (what CI runs; cannot write)
 *   deno task bundle-iframe-guests    # rebuild every stale bundle
 *
 * Either takes a directory to check in place of `patterns`.
 *
 * The check writes nothing: `deno bundle` writes each bundle to its standard
 * output, and is held to the lockfile as it stands.
 */

import { basename } from "@std/path";

import { runOnRoot } from "./root-argument.ts";
import { PATTERNS_DIR } from "./pattern-files.ts";
import {
  bundleIframeGuest,
  collectGuestBundles,
} from "./iframe-guest-bundles.ts";

/** One bundle the check found wrong, and what is wrong with it. */
export interface Problem {
  bundle: string;
  detail: string;
}

/** What one pass over a patterns tree found, and what it changed. */
export interface BundleReport {
  /** Every guest bundle examined. */
  examined: number;

  /** Bundles `--write` rebuilt, in walk order. */
  written: string[];

  /** Bundles that differ from their build, or cannot be built. */
  problems: Problem[];
}

/**
 * Checks every guest bundle under `dir`, rebuilding the stale ones in place
 * when `write` is set, and reports what was found.
 */
export async function runBundleCheck(
  dir: string,
  write: boolean,
): Promise<BundleReport> {
  const bundles = await collectGuestBundles(dir);
  const problems: Problem[] = [];
  const written: string[] = [];

  for (const { bundle, source } of bundles) {
    if (source === undefined) {
      problems.push({
        bundle,
        detail: "has no single `guest.ts` or `guest.tsx` beside it to be " +
          "built from.",
      });
      continue;
    }
    let built: Uint8Array;
    try {
      built = await bundleIframeGuest(source, { frozen: !write });
    } catch (error) {
      // A source that does not build is reported with the build's own
      // diagnostics, and the walk goes on to the remaining bundles.
      problems.push({
        bundle,
        detail: error instanceof Error ? error.message : String(error),
      });
      continue;
    }
    if (sameBytes(built, await Deno.readFile(bundle))) continue;
    if (write) {
      await Deno.writeFile(bundle, built);
      written.push(bundle);
      continue;
    }
    problems.push({
      bundle,
      detail: `differs from the bundle \`${basename(source)}\` builds now.`,
    });
  }

  return { examined: bundles.length, written, problems };
}

/** Helper for `runBundleCheck()`, which compares two byte sequences. */
function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let at = 0; at < a.length; at++) {
    if (a[at] !== b[at]) return false;
  }
  return true;
}

/**
 * Checks `dir`, reports to the console, and returns the exit status. Returns
 * the status rather than exiting so a test can call it.
 */
export async function main(
  dir: string = PATTERNS_DIR,
  write: boolean = false,
): Promise<number> {
  const { examined, written, problems } = await runBundleCheck(dir, write);

  if (written.length > 0) {
    console.log(`Rebuilt ${written.length} guest bundle(s):`);
    for (const bundle of written) console.log(`  ${bundle}`);
  }

  if (problems.length === 0) {
    console.log(
      `Every iframe guest bundle matches its build (${examined} examined).`,
    );
    return 0;
  }

  for (const { bundle, detail } of problems) {
    console.error(`  ${bundle}\n    ${detail}`);
  }
  console.error(
    `\nA guest bundle is build output, and inlines everything its guest ` +
      `imports, so a change to the guest, to \`@commonfabric/iframe-sandbox\`, ` +
      `or to the data model leaves it stale until it is rebuilt. Run ` +
      `\`deno task bundle-iframe-guests\` and commit the bundles it rewrites.`,
  );
  return 1;
}

/**
 * Runs the check the command line `args` asks for, `--write` and at most one
 * directory, and returns the exit status.
 */
export function command(args: readonly string[]): Promise<number> {
  const write = args.includes("--write");
  return runOnRoot(
    args.filter((arg) => arg !== "--write"),
    "check-iframe-bundles.ts [--write] [dir]",
    (dir) => main(dir, write),
  );
}

if (import.meta.main) Deno.exit(await command(Deno.args));
