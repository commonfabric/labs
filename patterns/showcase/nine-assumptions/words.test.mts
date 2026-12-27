import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { euros, rewritten } from "./words.ts";

describe("words", () => {
  describe("euros()", () => {
    it("puts a comma before every three digits", () => {
      expect(euros(0)).toBe("€0");
      expect(euros(937)).toBe("€937");
      expect(euros(7210)).toBe("€7,210");
      expect(euros(1000000)).toBe("€1,000,000");
      expect(euros(12345678)).toBe("€12,345,678");
    });

    it("puts a minus before an amount that rounds to less than zero", () => {
      expect(euros(-0.5)).toBe("−€1");
      expect(euros(-937)).toBe("−€937");
      expect(euros(-7210)).toBe("−€7,210");
    });

    it("puts no minus before an amount that rounds to zero", () => {
      expect(euros(-0.4)).toBe("€0");
    });
  });

  describe("rewritten()", () => {
    it("returns another text for the same number", () => {
      for (const text of ["40", "3.1", "0.5", "-2", "-1.5"]) {
        expect(rewritten(text)).not.toBe(text);
        expect(Number(rewritten(text))).toBe(Number(text));
      }
    });
  });
});
