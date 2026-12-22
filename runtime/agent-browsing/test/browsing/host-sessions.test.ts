import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  declaresBrowsingScopes,
  declaresBrowsingSessions,
} from "../../src/browsing/host-sessions.ts";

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

  describe("declaresBrowsingScopes()", () => {
    it("returns true only for a declaration whose sessions and scopes are both true", () => {
      expect(declaresBrowsingScopes({ sessions: true, scopes: true })).toBe(
        true,
      );
      for (
        const declaration of [
          undefined,
          { sessions: true },
          { scopes: true },
          { sessions: false, scopes: true },
          { sessions: true, scopes: "yes" },
          [{ sessions: true, scopes: true }],
        ]
      ) {
        expect(declaresBrowsingScopes(declaration)).toBe(false);
      }
    });
  });
});
