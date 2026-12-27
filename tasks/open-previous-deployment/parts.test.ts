import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { edited, INDEXED_ORDERS, SECOND_COUNTER } from "./parts.ts";

describe("parts", () => {
  describe("edited()", () => {
    it("finds every text that the editions of the patterns replace", async () => {
      expect(await edited("counter", SECOND_COUNTER)).toContain(
        `edition: "second"`,
      );
      const orders = await edited("orders", INDEXED_ORDERS);
      for (const text of Object.values(INDEXED_ORDERS)) {
        expect(orders).toContain(text);
      }
    });

    it("throws for a text that the pattern does not have", async () => {
      await expect(edited("counter", { "a cake": "" })).rejects.toThrow(
        "counter has no a cake",
      );
    });
  });
});
