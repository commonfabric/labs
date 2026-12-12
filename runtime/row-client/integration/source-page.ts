/** Publishes the mounted host only in the browser test's entry module. */

import { host } from "../src/boot/browser.ts";

declare global {
  interface Document {
    /** The session used by the filled screen. */
    sourceHost: typeof host;
  }
}

document.sourceHost = host;
