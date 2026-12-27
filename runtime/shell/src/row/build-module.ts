/** Files of a verified build, as the shell's own page loads them. */

import type { PatternAssets, VerifiedBuild } from "@commonfabric/lib-shell/row";

/** The part of a verified build that names its files. */
type Listing = Pick<VerifiedBuild, "manifest">;

/** Finds a file every build has. */
function file({ manifest }: Listing, name: string) {
  return manifest.files.find((f) => f.name === name)!;
}

/** Keeps the worker and core together when the entry uses a signed listing. */
export function buildAssets(build: Listing): PatternAssets {
  return {
    worker: file(build, "worker.js").path,
    wasm: file(build, "commonfabric_core_wasm.wasm").path,
  };
}

/**
 * Runs the main module of a verified build and returns its exports. The page's
 * policy admits a script only from the server, so the browser fetches the
 * module again and refuses bytes that differ from the manifest's digest.
 *
 * @param current Location of the main module that is running. That module is
 *   still evaluating while it awaits this call, so an import of it here would
 *   never settle.
 * @returns Nothing when the build's main module is the running one.
 */
export async function importMainModule(
  build: Listing,
  current: string,
): Promise<{ startRowShell?: unknown } | undefined> {
  const { path, sha256 } = file(build, "main.js");
  const url = new URL(path, location.origin).href;
  if (url === current) return;
  const script = document.createElement("script");
  script.type = "module";
  script.integrity = "sha256-" + Uint8Array.fromHex(sha256).toBase64();
  script.src = url;
  const loaded = new Promise((resolve, reject) => {
    script.onload = resolve;
    script.onerror = () => reject(new Error("Build main module refused"));
  });
  document.head.append(script);
  try {
    await loaded;
  } finally {
    script.remove();
  }
  // The document keeps one module for each location, so this fetches nothing.
  return await import(url);
}
