/** The bounds that can stop a view, by name. */

import type { RefusalMessage } from "./messages.ts";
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
  "daily-calls",
  "delegation-lifetime-ms",
] as const;

/** A withheld view stays subscribed and can be drawn again. */
export const withheldViewMessage = "This page is temporarily unavailable.";

/** Explains a refused view, with the limit that the server names, if any. */
export function viewRefusalMessage(
  bound?: Bound,
  code?: Extract<RefusalMessage, { reason: "refused" }>["code"],
): string {
  if (bound) {
    return "The server could not load this view, because it reached the limit " +
      `“${bound.limit}” (${bound.value}).`;
  }
  switch (code) {
    case "unavailable":
      return "This page is unavailable.";
    case "not-supported":
      return "Opening a page on another server is not supported yet.";
    case "no-view":
      return "This page has no view to show.";
    case "budget":
      return "This page reached a limit of the server.";
    case "unknown":
      return "The server refused this for a reason that this version of the page does not know.";
    default:
      return "This page does not exist, or you cannot open it.";
  }
}
