import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { field } from "./json.ts";

describe("json", () => {
  describe("field()", () => {
    it("returns the property an object has of its own", () => {
      expect(field({ oven: { rack: 2 } }, "oven")).toEqual({ rack: 2 });
      expect(field({ constructor: "baker" }, "constructor")).toBe("baker");
    });

    it("returns `undefined` for a property an object only inherits", () => {
      expect(field({}, "constructor")).toBeUndefined();
      expect(field({}, "toString")).toBeUndefined();
    });

    it("returns `undefined` for a value that is no object", () => {
      for (const value of [undefined, null, "oven", 2, ["oven"]]) {
        expect(field(value, "length")).toBeUndefined();
      }
    });
  });
});
