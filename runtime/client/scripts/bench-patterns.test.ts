import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { PatternError, ProgramError, withPattern } from "./bench-patterns.ts";

describe("bench-patterns", () => {
  describe("withPattern()", () => {
    it("returns what the step returns", async () => {
      expect(await withPattern(() => Promise.resolve(1))).toBe(1);
    });

    it("throws what a failed program printed as the pattern's error", async () => {
      const failed = new ProgramError("cf", ["check"], "main.tsx:1 wrong");
      const step = withPattern(() => Promise.reject(failed));
      await expect(step).rejects.toThrow(PatternError);
      await expect(step).rejects.toThrow(/^main\.tsx:1 wrong$/);
    });

    it("throws any other error unchanged", async () => {
      const step = withPattern(() => Promise.reject(new TypeError("other")));
      await expect(step).rejects.toThrow(TypeError);
    });
  });
});
