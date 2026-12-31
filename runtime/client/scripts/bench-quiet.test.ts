import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { quiet } from "./bench-quiet.ts";

describe("bench-quiet", () => {
  describe("quiet()", () => {
    it("waits a second after a message that comes during the wait", async () => {
      let last = performance.now();
      setTimeout(() => last = performance.now(), 600);
      const start = last;
      await quiet(() => last);
      expect(last).toBeGreaterThan(start);
      expect(performance.now() - last).toBeGreaterThanOrEqual(1000);
    });

    it("waits a second when the last message is old", async () => {
      const start = performance.now();
      await quiet(() => start - 5000);
      expect(performance.now() - start).toBeGreaterThanOrEqual(1000);
    });
  });
});
