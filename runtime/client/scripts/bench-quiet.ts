/** Waits for a page's background traffic, so that a count of bytes is complete. */

import { delay } from "@std/async/delay";

/**
 * Waits until a page's sockets have been quiet for a second, counted from this
 * call or from the last message, whichever is later. A page goes on loading in
 * the background after it has drawn what a person waits for. `last` gives the
 * time of the last message, by `performance.now()`.
 */
export async function quiet(last: () => number) {
  const from = performance.now();
  const left = () => Math.max(from, last()) + 1000 - performance.now();
  for (let ms = left(); ms > 0; ms = left()) {
    if (performance.now() - from > 60_000) {
      throw new Error("The page's sockets were not quiet for a minute");
    }
    await delay(ms);
  }
}
