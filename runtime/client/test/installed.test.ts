/** Whether Playwright finished unpacking a browser. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { browserInstalled } from "../integration/installed.ts";

describe("installed", () => {
  describe("browserInstalled()", () => {
    // `installed/` is a cache holding WebKit at revision 2215 alone, unpacked.
    const cache = (file: string) =>
      fromFileUrl(new URL(`installed/${file}`, import.meta.url));

    it("returns true for a revision whose unpacking finished", () => {
      expect(browserInstalled(cache("webkit-2215/bin/pw_run.sh"))).toBe(true);
    });

    it("returns false for a revision the cache does not hold", () => {
      expect(browserInstalled(cache("webkit-2413/bin/pw_run.sh"))).toBe(false);
    });
  });
});
