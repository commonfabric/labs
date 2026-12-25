/** Refuses a program of a page that the oldest supported browser cannot read. */

import { transformSync } from "esbuild";

/**
 * The oldest WebKit that opens a page: the one of macOS 26.0 and iOS 26.0,
 * the oldest systems that the Weaver app installs on. Safari there is 26.0.
 */
export const OLDEST_WEBKIT = "safari26.0";

/**
 * Throws if `code` has syntax that `OLDEST_WEBKIT` lacks. A browser refuses a
 * whole module for one unknown statement, so the page would stay empty.
 *
 * esbuild rewrites what its target lacks and leaves everything else as it is,
 * so the program must come out the same for that target as for the newest one.
 * That finds the syntax that esbuild knows. It says nothing about functions and
 * objects that the browser lacks, such as `Symbol.dispose`.
 */
export function requireOldestWebKit(name: string, code: string) {
  const lines = (target: string) =>
    transformSync(code, { target, format: "esm", logLevel: "silent" })
      .code.split("\n").map((line) => line.trim());
  const older = lines(OLDEST_WEBKIT);
  const plain = lines("esnext");
  if (plain.join("\n") === older.join("\n")) return;
  const same = new Set(older);
  const first = plain.find((line) => !same.has(line)) ?? "";
  throw new Error(
    `${name} has syntax that ${OLDEST_WEBKIT} lacks: ${first.slice(0, 200)}`,
  );
}
