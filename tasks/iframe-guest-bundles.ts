/**
 * The build of an iframe pattern's guest bundle: the `guest.js` the pattern
 * reads with `dataFile()`, which `deno bundle` writes from the `guest.ts` or
 * `guest.tsx` beside it. Every guest bundle in the tree is built by this one
 * command, the one the iframe pattern guides give, and so is every one
 * `scripts/write-iframe-wrapper.ts` writes. The build is deterministic for a
 * given tree, lockfile and Deno version, which is what lets
 * `check-iframe-bundles.ts` hold a committed bundle to building it again.
 */

import { basename, dirname, join } from "@std/path";

import { isIframeGuestBundle, PATTERNS_DIR } from "./pattern-files.ts";

/** The arguments `deno` takes to bundle a guest, ahead of the guest's name. */
export const GUEST_BUNDLE_ARGS: readonly string[] = [
  "bundle",
  "--platform",
  "browser",
  "--minify",
];

/** The guest sources a bundle can be built from, in the order looked for. */
const GUEST_SOURCE_NAMES = ["guest.ts", "guest.tsx"];

/** Options for {@link bundleIframeGuest}. */
export interface BundleOptions {
  /**
   * Whether the build refuses a lockfile that would need changing, rather
   * than updating it. A check sets this, so that it writes nothing.
   */
  frozen?: boolean;
}

/**
 * Bundles the guest source at `guestPath` and returns the bundle's bytes. The
 * build runs in the guest's own directory, as the guides run it, since that is
 * where `deno` looks for the configuration the guest's imports resolve
 * through. Writes nothing beside the guest. Throws with the build's own
 * diagnostics when it fails.
 */
export async function bundleIframeGuest(
  guestPath: string,
  options: BundleOptions = {},
): Promise<Uint8Array> {
  const { code, stdout, stderr } = await new Deno.Command(Deno.execPath(), {
    args: [
      ...GUEST_BUNDLE_ARGS,
      ...(options.frozen ? ["--frozen"] : []),
      basename(guestPath),
    ],
    cwd: dirname(guestPath),
    stdin: "null",
    stdout: "piped",
    stderr: "piped",
  }).output();
  if (code !== 0) {
    throw new Error(
      `Could not bundle ${guestPath} (\`deno bundle\` exited ${code}):\n` +
        new TextDecoder().decode(stderr),
    );
  }
  return stdout;
}

/** One guest bundle in a patterns tree, and the source it is built from. */
export interface GuestBundle {
  /** The bundle, under the tree's root. */
  bundle: string;

  /**
   * The guest source beside the bundle, or `undefined` where there is not
   * exactly one, so the bundle has nothing it can be built from.
   */
  source: string | undefined;
}

/**
 * Every iframe guest bundle under `dir`, a patterns tree, paired with the
 * guest source it is built from, in a stable order. The recorded baselines
 * are passed over, since nothing there is built.
 */
export async function collectGuestBundles(
  dir: string = PATTERNS_DIR,
): Promise<GuestBundle[]> {
  const bundles: GuestBundle[] = [];
  const baselines = join(dir, "baselines");

  async function walk(current: string): Promise<void> {
    const entries = [];
    for await (const entry of Deno.readDir(current)) entries.push(entry);
    entries.sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
    for (const entry of entries) {
      const path = join(current, entry.name);
      if (entry.isDirectory) {
        if (path !== baselines) await walk(path);
        continue;
      }
      if (!entry.isFile || !isIframeGuestBundle(path, dir)) continue;
      const sources = [];
      for (const name of GUEST_SOURCE_NAMES) {
        const source = join(current, name);
        if (await isFile(source)) sources.push(source);
      }
      bundles.push({
        bundle: path,
        source: sources.length === 1 ? sources[0] : undefined,
      });
    }
  }

  await walk(dir);
  return bundles;
}

/** Helper for `collectGuestBundles()`, which says whether `path` is a file. */
async function isFile(path: string): Promise<boolean> {
  try {
    return (await Deno.stat(path)).isFile;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}
