import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  BROWSING_CHECKER_PASSING_VERDICT,
  browsingActionTier,
  browsingCheckerFamilies,
  browsingCheckerModels,
  browsingCheckersFor,
} from "../../src/browsing/checkers.ts";
import { releasedToSiteAtom } from "../../src/cfc-browsing.ts";
import { PLAIN_LINK } from "./fake-browser-host.ts";

describe("checkers", () => {
  describe("browsingActionTier()", () => {
    const FIELD = {
      ...PLAIN_LINK,
      role: "textbox",
      tag: "input",
      inputType: "email",
    };

    it("returns ordinary for a typed fill or type into a plain field whose form asks for no secret", () => {
      for (const action of ["fill", "type"] as const) {
        expect(
          browsingActionTier({
            action,
            element: FIELD,
            composed: false,
            sent: [],
          }),
        )
          .toBe("ordinary");
      }
      expect(
        browsingActionTier({
          action: "fill",
          element: { ...FIELD, tag: "textarea", inputType: undefined },
          composed: false,
          sent: [],
        }),
      ).toBe("ordinary");
    });

    it("returns elevated for text the main agent composed", () => {
      expect(
        browsingActionTier({
          action: "fill",
          element: FIELD,
          composed: true,
          sent: [],
        }),
      ).toBe("elevated");
    });

    it("returns elevated for every other action, a sign-in, and one that sends what was released to a site", () => {
      for (const action of ["click", "check", "select", "press"] as const) {
        expect(
          browsingActionTier({
            action,
            element: FIELD,
            composed: false,
            sent: [],
          }),
        ).toBe(
          "elevated",
        );
      }
      expect(browsingActionTier({ composed: false, sent: [] })).toBe(
        "elevated",
      );
      expect(
        browsingActionTier({
          action: "fill",
          element: FIELD,
          composed: false,
          sent: [{
            anyOf: [
              "did:key:zPerson",
              releasedToSiteAtom("did:key:zPerson", "https://shop.example"),
            ],
          }],
        }),
      ).toBe("elevated");
    });

    it("returns elevated for a field that is not plain, or whose form asks for a password, a code, or a card", () => {
      const elevated = [
        { ...FIELD, inputType: "password" },
        { ...FIELD, inputType: "checkbox" },
        { ...FIELD, autocomplete: "one-time-code" },
        { ...FIELD, autocomplete: "billing cc-number" },
        {
          ...FIELD,
          formHas: { password: true, oneTimeCode: false, card: false },
        },
        {
          ...FIELD,
          formHas: { password: false, oneTimeCode: true, card: false },
        },
        {
          ...FIELD,
          formHas: { password: false, oneTimeCode: false, card: true },
        },
      ];

      for (const element of elevated) {
        expect(
          browsingActionTier({
            action: "fill",
            element,
            composed: false,
            sent: [],
          }),
        )
          .toBe("elevated");
      }
    });
  });

  describe("browsingCheckersFor()", () => {
    it("returns the goal checker alone for an ordinary action, and all three for an elevated one", () => {
      expect(browsingCheckersFor("ordinary")).toEqual(["goal"]);
      expect(browsingCheckersFor("elevated")).toEqual([
        "goal",
        "scam",
        "side-effect",
      ]);
    });
  });

  describe("BROWSING_CHECKER_PASSING_VERDICT", () => {
    it("passes an action on the goal checker's yes and the others' no", () => {
      expect(BROWSING_CHECKER_PASSING_VERDICT).toEqual({
        goal: true,
        scam: false,
        "side-effect": false,
      });
    });
  });

  describe("browsingCheckerFamilies()", () => {
    it("returns a second family on the gateway, and the run's own alone on a Codex sign-in", () => {
      expect(
        browsingCheckerFamilies("gpt-6.1-sol", "openai-compatible-gateway"),
      )
        .toEqual(["gpt-6.1-sol", "gemini-3.5-flash"]);
      expect(browsingCheckerFamilies("gemini-3.5-flash", undefined)).toEqual([
        "gemini-3.5-flash",
        "gpt-6.1-sol",
      ]);
      expect(browsingCheckerFamilies("gpt-6-luna", "openai-codex")).toEqual([
        "gpt-6-luna",
      ]);
    });
  });

  describe("browsingCheckerModels()", () => {
    it("puts the checkers of an elevated action on different families in turn, and none on a model where no family is known", () => {
      expect([
        ...browsingCheckerModels(["goal", "scam", "side-effect"], ["a", "b"]),
      ]).toEqual([["goal", "a"], ["scam", "b"], ["side-effect", "a"]]);
      expect(browsingCheckerModels(["goal"], []).size).toBe(0);
    });
  });
});
