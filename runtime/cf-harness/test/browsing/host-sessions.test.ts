import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { declaresBrowsingSessions } from "../../src/browsing/host-sessions.ts";

describe("host-sessions", () => {
  describe("declaresBrowsingSessions()", () => {
    it("returns true only for a declaration whose sessions is true", () => {
      expect(declaresBrowsingSessions({ sessions: true })).toBe(true);
      for (
        const declaration of [
          undefined,
          true,
          {},
          { sessions: false },
          { sessions: "yes" },
          [{ sessions: true }],
        ]
      ) {
        expect(declaresBrowsingSessions(declaration)).toBe(false);
      }
    });
  });
});
