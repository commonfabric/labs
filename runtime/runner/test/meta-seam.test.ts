import { expect } from "@std/expect";
import { CURRENCY_RECORD_ONLY_FIELDS } from "@commonfabric/memory/v2/currency-keys";
import { describe, it } from "@commonfabric/test-support/test";
import { META_FIELD_IS_RECORD_ONLY, META_FIELDS } from "../src/meta-seam.ts";

describe("meta-seam", () => {
  describe("META_FIELD_IS_RECORD_ONLY", () => {
    it("classifies every meta field, and marks record-only exactly the fields the currency index decides a write inside by path", () => {
      expect(Object.keys(META_FIELD_IS_RECORD_ONLY).sort()).toEqual(
        [...META_FIELDS].sort(),
      );
      expect(
        META_FIELDS.filter((field) => META_FIELD_IS_RECORD_ONLY[field]),
      ).toEqual([...CURRENCY_RECORD_ONLY_FIELDS]);
    });
  });
});
