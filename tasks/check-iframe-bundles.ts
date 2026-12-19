#!/usr/bin/env -S deno run --allow-read --allow-run
/**
 * Holds every committed iframe guest bundle to the bundle its guest source
 * builds now. A compiled pattern's script includes the guest module in
 * its build. Check the emitted sources as well as the committed bytes
 * so a type-only import cannot stand in for the bridge.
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

import { walk } from "@std/fs/walk";
import {
  basename,
  dirname,
  fromFileUrl,
  join,
  relative,
  resolve,
} from "@std/path";

import {
  bundleIframeGuest,
  GUEST_BUNDLE_ARGS,
  type GuestBundle,
} from "./iframe-guest-bundles.ts";
import {
  isIframeGuestBundle,
  normalizePatternPath,
  PATTERNS_DIR,
  REPO_ROOT,
} from "./pattern-files.ts";
import { runOnRoot } from "./root-argument.ts";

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

/** Finds guest bundles under any pattern name, excluding baselines. */
export async function collectBundles(dir: string) {
  const bundles: GuestBundle[] = [];
  for await (
    const entry of walk(dir, {
      includeDirs: false,
      match: [/(^|[\\/])guest\.js$/],
      skip: [/(^|[\\/])baselines([\\/]|$)/],
    })
  ) {
    if (!entry.isFile || entry.name !== "guest.js") continue;
    const sources = [];
    for await (const sibling of Deno.readDir(dirname(entry.path))) {
      if (sibling.isFile && /^guest\.tsx?$/.test(sibling.name)) {
        sources.push(join(dirname(entry.path), sibling.name));
      }
    }
    bundles.push({
      bundle: entry.path,
      source: sources.length === 1 ? sources[0] : undefined,
    });
  }
  return bundles.sort((a, b) =>
    a.bundle < b.bundle ? -1 : a.bundle > b.bundle ? 1 : 0
  );
}

/**
 * Checks the sources that actually contributed code. Type imports and
 * unused value imports can both disappear from the emitted guest.
 */
async function usesGuestModule(
  source: string,
  frozen: boolean,
): Promise<boolean> {
  const cwd = dirname(source);
  const result = await new Deno.Command(Deno.execPath(), {
    cwd,
    stdin: "null",
    args: [
      ...GUEST_BUNDLE_ARGS,
      ...(frozen ? ["--frozen"] : []),
      "--sourcemap=inline",
      basename(source),
    ],
  }).output();
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  const marker = "//# sourceMappingURL=data:application/json;base64,";
  const comment = decoder.decode(result.stdout).trimEnd().split("\n").at(-1)!;
  if (!comment.startsWith(marker)) throw new Error("Missing guest source map");
  const map: { sources: string[] } = JSON.parse(decoder.decode(
    Uint8Array.fromBase64(comment.slice(marker.length)),
  ));
  const connect = join(
    REPO_ROOT,
    "base",
    "pattern-language",
    "guest",
    "connect.ts",
  );
  return map.sources.some((sourcePath) => {
    if (sourcePath.startsWith("file://")) {
      return fromFileUrl(sourcePath) === connect;
    }
    try {
      return resolve(cwd, decodeURIComponent(sourcePath)) === connect;
    } catch {
      return resolve(cwd, sourcePath) === connect;
    }
  });
}

/**
 * Checks every guest bundle under `dir`, rebuilding the stale ones in place
 * when `write` is set, and reports what was found.
 */
export async function runBundleCheck(
  dir: string,
  write: boolean,
): Promise<BundleReport> {
  const bundles = await collectBundles(dir);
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
      const frozen = !write;
      built = await bundleIframeGuest(source, { frozen });
      // External trees can still hold Cell iframe patterns. All guests in
      // this repository's compiled tree use the row bridge, whatever the name.
      const path = normalizePatternPath(relative(REPO_ROOT, bundle));
      if (
        (path.startsWith(`${PATTERNS_DIR}/`) ||
          !isIframeGuestBundle(bundle, dir)) &&
        !await usesGuestModule(source, frozen)
      ) {
        problems.push({
          bundle,
          detail:
            "Must include `@commonfabric/pattern-language/guest` in the guest build.",
        });
        continue;
      }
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
    `\nCheck each guest's imports and source. To rebuild stale bundles, run ` +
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
