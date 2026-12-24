/** The bounds that can stop a view, by name. */

import type { Bound } from "./outcome.ts";

/** The bounds a `budget` reason can name, in wire order. */
export const limits = [
  "event-bytes",
  "fuel",
  "commit-pages",
  "elements",
  "value-bytes",
  "rows",
  "hops",
  "call-depth",
  "value-depth",
  "delegation-lifetime",
] as const;

/** Explains a refused view, with the limit that the server names, if any. */
export function viewRefusalMessage(bound?: Bound): string {
  return bound
    ? "The server could not load this view, because it reached the limit " +
      `“${bound.limit}” (${bound.value}).`
    : "Pattern subscription refused";
}
