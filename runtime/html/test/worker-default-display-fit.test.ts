import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";
import {
  CFC_LABEL_READ_FAILED_ATOM,
  type IFCLabel,
} from "@commonfabric/runner/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import { defaultDisplayFit } from "../src/worker/display-fit.ts";

describe("display-fit", () => {
  const owner = "did:key:z6Mkowner";
  const someoneElse = "did:key:z6Mkothers";
  const site = "https://shop.test";
  const accountData = cfcAtom.resource("web-account-data", owner, { site });

  describe("defaultDisplayFit()", () => {
    it("returns a fit that admits a label naming no one, or only the owner", () => {
      const fits = defaultDisplayFit(owner);

      expect(fits({})).toBe(true);
      expect(fits({
        confidentiality: [cfcAtom.user(owner), cfcAtom.personalSpace(owner)],
      })).toBe(true);
    });

    it("returns a fit that refuses a label naming anyone but the owner", () => {
      const fits = defaultDisplayFit(owner);

      expect(fits({ confidentiality: [cfcAtom.user(someoneElse)] }))
        .toBe(false);
      expect(fits({ confidentiality: [cfcAtom.space(owner)] })).toBe(false);
    });

    it("returns, with no owner, a fit that admits only a label naming no one", () => {
      const fits = defaultDisplayFit();

      expect(fits({})).toBe(true);
      expect(fits({ confidentiality: [cfcAtom.user(owner)] })).toBe(false);
      expect(
        fits({
          confidentiality: [{ anyOf: [cfcAtom.user(owner), accountData] }],
        }),
      )
        .toBe(false);
    });

    it("returns a fit that admits a clause of alternatives one of which names the owner", () => {
      const fits = defaultDisplayFit(owner);

      for (
        const released of [
          accountData,
          cfcAtom.resource("released-to-site", owner, { site }),
          cfcAtom.resource("browser-task", owner, { browsingScope: "scope-1" }),
        ]
      ) {
        expect(fits({
          confidentiality: [{ anyOf: [cfcAtom.user(owner), released] }],
        })).toBe(true);
      }
    });

    it("returns a fit that refuses a clause of alternatives none of which is under the ceiling", () => {
      const fits = defaultDisplayFit(owner);

      expect(fits({
        confidentiality: [{ anyOf: [cfcAtom.user(someoneElse), accountData] }],
      })).toBe(false);
      expect(fits({
        confidentiality: [{
          anyOf: [cfcAtom.space(owner), cfcAtom.user(someoneElse)],
        }],
      })).toBe(false);
    });

    it("returns a fit that refuses a clause with a read-failed alternative beside the owner", () => {
      const fits = defaultDisplayFit(owner);

      expect(fits({
        confidentiality: [{
          anyOf: [cfcAtom.user(owner), CFC_LABEL_READ_FAILED_ATOM],
        }],
      })).toBe(false);
    });

    it("returns a fit that refuses a label unread or too malformed to fit", () => {
      const fits = defaultDisplayFit(owner);
      const malformed: IFCLabel = JSON.parse('{"confidentiality": 7}');

      expect(fits({ confidentiality: [CFC_LABEL_READ_FAILED_ATOM] }))
        .toBe(false);
      expect(fits(malformed)).toBe(false);
    });
  });
});
