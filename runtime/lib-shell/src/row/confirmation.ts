/** User consent in a shell-owned document, including embedded shells. */

import type { Bytes, ReviewedVerb } from "@commonfabric/row-client/protocol";

import { ask } from "../../../row-client/src/trusted/confirmation.ts";

/** Requires the final gesture in a top-level window the host cannot overlay. */
export async function confirmInShell(
  title: string,
  details: string,
  now?: () => bigint,
) {
  if (globalThis.self === globalThis.top) {
    return await ask(document, title, details, "Confirm", undefined, now);
  }
  await ask(document, "Review in a separate window", title, "Open review");
  const popup = globalThis.open("about:blank", "_blank", "popup");
  if (!popup || popup.top !== popup) {
    throw new Error("Review window unavailable");
  }
  try {
    popup.opener = null;
    popup.document.title = location.origin;
    return await ask(popup.document, title, details, "Confirm", undefined, now);
  } finally {
    popup.close();
  }
}

/** Owns the frozen copy of the arguments until the action is sent or discarded. */
export function reviewedAction(
  space: string,
  handler: ReviewedVerb,
  bytes: Bytes,
  createdAtMs: number,
) {
  let disposed = false;
  return Object.freeze({
    space,
    handler,
    get arguments() {
      if (disposed) throw new Error("Reviewed action disposed");
      return bytes.slice();
    },
    createdAtMs,
    dispose() {
      bytes.fill(0);
      disposed = true;
    },
  });
}
