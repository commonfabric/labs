import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { viewRefusalMessage } from "../../src/protocol/limits.ts";

describe("limits", () => {
  describe("viewRefusalMessage()", () => {
    it("names the limit that the server gave", () => {
      expect(viewRefusalMessage({ limit: "rows", value: 65_536n })).toBe(
        "The server could not load this view, because it reached the limit “rows” (65536).",
      );
    });

    it("names no limit without one from the server", () => {
      expect(viewRefusalMessage()).toBe(
        "This page does not exist, or you cannot open it.",
      );
    });
  });
});
