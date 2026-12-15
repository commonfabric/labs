/** User consent in a shell-owned document, including embedded shells. */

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
