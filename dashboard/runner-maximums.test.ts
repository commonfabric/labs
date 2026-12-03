import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { RUNNER_MAXIMUMS } from "./runner-maximums.ts";

describe("runner-maximums", () => {
  describe("RUNNER_MAXIMUMS", () => {
    it("gives each name, whatever its case, one whole number of jobs", () => {
      const names = Object.keys(RUNNER_MAXIMUMS).map((name) => name.toLowerCase());

      expect(new Set(names).size).toBe(names.length);
      for (const maximum of Object.values(RUNNER_MAXIMUMS)) {
        expect(Number.isInteger(maximum)).toBe(true);
        expect(maximum).toBeGreaterThan(0);
      }
    });
  });
});
