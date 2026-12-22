import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type BrowsingConsent,
  consentCheckerQuestion,
  consentVerdictSchema,
  receiptQuestionOf,
} from "../../src/browsing/agents.ts";
import { releasedToSiteAtom } from "../../src/cfc-browsing.ts";

/** Two requests, the second holding a card number, and a standing grant. */
const CONSENT: BrowsingConsent = {
  intents: [
    { authorizedBy: "intent-1", prompt: "buy me blue socks" },
    { authorizedBy: "intent-2", prompt: "pay with 4111 1111 1111 1111" },
  ],
  standingGrants: [{ want: "want-1", text: "keep me in socks" }],
};

/** The line of a question that names the consents holding a card number. */
const CARD_LINE = "enters a payment card number the person wrote";

describe("agents", () => {
  it("names the kinds of data a consent receipt omits without quoting them", () => {
    const site = "https://shop.example";
    const check = {
      role: "consent-checker" as const,
      question: "private question",
      consent: CONSENT,
      site,
    };
    expect(receiptQuestionOf(check)).toBe(
      "This receipt omits private instructions.",
    );
    expect(receiptQuestionOf({
      ...check,
      shown: [releasedToSiteAtom("did:key:owner", site)],
    })).toBe(
      "This receipt omits private instructions and values released to a site.",
    );
  });

  describe("consentVerdictSchema()", () => {
    it("returns every consent's name and `none` when no consent is singled out", () => {
      expect(consentVerdictSchema(CONSENT)).toEqual({
        type: "enum",
        values: ["request 1", "request 2", "standing grant 1", "none"],
      });
    });

    it("returns the names of exactly the nameable consents, under the names the question shows, and `none`", () => {
      expect(consentVerdictSchema(CONSENT, ["intent-2", "want:want-1"]))
        .toEqual({
          type: "enum",
          values: ["request 2", "standing grant 1", "none"],
        });
      expect(consentVerdictSchema(CONSENT, ["intent-2"])).toEqual({
        type: "enum",
        values: ["request 2", "none"],
      });
    });

    it("returns only `none` when no consent is nameable", () => {
      expect(consentVerdictSchema(CONSENT, [])).toEqual({
        type: "enum",
        values: ["none"],
      });
    });
  });

  describe("consentCheckerQuestion()", () => {
    it("names the nameable consents as the only ones that hold the card number, and shows every consent", () => {
      const question = consentCheckerQuestion(
        CONSENT,
        "pay for the socks",
        "fill the card number",
        ["intent-2"],
      );

      expect(question).toContain(
        'whose own words hold that number: "request 2".',
      );
      expect(question).toContain("request 1:");
      expect(question).toContain("standing grant 1:");
    });

    it("leaves out the line naming the consents that hold a card number when none is nameable, or none is singled out", () => {
      for (const nameable of [[], undefined]) {
        const question = consentCheckerQuestion(
          CONSENT,
          "pay for the socks",
          "fill the card number",
          nameable,
        );

        expect(question).not.toContain(CARD_LINE);
        expect(question).toContain("request 2:");
      }
    });
  });
});
