/** Waits for a server that cannot open a session now, and says so. */

import { type Deployment, whenAvailable } from "@commonfabric/lib-shell/row";

import { element } from "./controls.ts";

/**
 * Returns what `open` opens for a page that has no other session. While the
 * server is unavailable, the page says so. Before each further attempt it
 * reads the server's address again. It stops when `wanted` returns false.
 */
export async function openFirst<T>(
  server: Deployment,
  open: () => Promise<T>,
  wanted?: () => boolean,
): Promise<T> {
  let notice: HTMLElement | undefined;
  try {
    return await whenAvailable(open, wanted, async (ms) => {
      if (!notice) {
        notice = element("output", "The server is busy. Trying again…");
        document.body.append(notice);
      }
      if (server.channels) await server.channels.refresh(ms);
      else await new Promise((resolve) => setTimeout(resolve, ms));
    });
  } finally {
    notice?.remove();
  }
}
