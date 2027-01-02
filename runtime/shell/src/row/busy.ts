/** Waits for a server that cannot open a session now, and says so. */

import { type Deployment, whenAvailable } from "@commonfabric/lib-shell/row";

import { element } from "./controls.ts";

/** The server gives both causes the same refusal (CONN-11). */
export const unavailableNotice =
  "The server is busy or cannot open your Home. Trying again…";

/**
 * Returns what `open` opens. While the server is unavailable, the page says
 * so. Before each further attempt it reads the server's address again, which
 * ends every session of the page. It does not do so while the page has a
 * session. It stops when `wanted` returns false.
 */
export async function openWithNotice<T>(
  server: Deployment,
  open: () => Promise<T>,
  wanted?: () => boolean,
): Promise<T> {
  let notice: HTMLElement | undefined;
  try {
    return await whenAvailable(open, wanted, async (ms) => {
      notice ??= element("output", unavailableNotice);
      // The page can have been drawn again since the last attempt.
      if (!notice.isConnected) document.body.append(notice);
      if (server.channels && !server.channels.inUse) {
        await server.channels.refresh(ms);
      } else await new Promise((resolve) => setTimeout(resolve, ms));
    });
  } finally {
    notice?.remove();
  }
}
