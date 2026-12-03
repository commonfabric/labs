import { expect } from "@std/expect";
import { CFC_CONCEPT_KIND, cfcAtom } from "@commonfabric/api/cfc";
import {
  CFC_LABEL_READ_FAILED_ATOM,
  type CfcConfClause,
  cfcObservationFitsCeiling,
  type CfcObservationMaxConfidentiality,
} from "@commonfabric/runner/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import {
  cfcObservationFitsBound,
  clausesOutsideObservationBound,
} from "../src/cfc-observation-policy.ts";
import { WEB_ACCOUNT_DATA_CLASS } from "../src/cfc-browsing.ts";

const OWNER = "https://cfc.test/atom/owner";
const OTHER = "https://cfc.test/atom/other";
const UNSCREENED = CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened;
const source = { type: "https://cfc.test/atom/store", store: "notes" };
const unscreened = cfcAtom.caveat(UNSCREENED, source);
const influence = cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInfluence, source);
const PERSON = "did:key:z6MkPersonWhoseAccountDataTheRunReads";
const SOMEONE = "did:key:z6MkSomeoneElseWhoBrowsedSignedIn";
const accountData = (person: string, site: string) =>
  cfcAtom.resource(WEB_ACCOUNT_DATA_CLASS, person, { site });
const own = { cfcReadAccountDataOf: PERSON };

describe("clausesOutsideObservationBound()", () => {
  it("admits a caveat of an admitted kind from any source, beside the ceiling", () => {
    const elsewhere = cfcAtom.caveat(UNSCREENED, { ...source, store: "mail" });
    expect(
      clausesOutsideObservationBound(
        [OWNER, unscreened, elsewhere],
        [OWNER],
        { cfcReadCaveatKinds: [UNSCREENED] },
      ),
    ).toEqual([]);
  });

  it("leaves outside a caveat of another kind and a clause the ceiling does not admit", () => {
    expect(
      clausesOutsideObservationBound(
        [OWNER, influence, OTHER, unscreened],
        [OWNER],
        { cfcReadCaveatKinds: [UNSCREENED] },
      ),
    ).toEqual([influence, OTHER]);
  });

  it("leaves outside a clause that offers an admitted caveat beside another principal", () => {
    const eitherOf = { anyOf: [cfcAtom.user("did:key:zOther"), unscreened] };
    expect(
      clausesOutsideObservationBound([eitherOf], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toEqual([eitherOf]);
  });

  it("admits a clause of caveats alone when one of them is of an admitted kind", () => {
    const screened = cfcAtom.caveat(
      CFC_CONCEPT_KIND.PromptInjectionRiskIngressScreened,
      source,
    );
    const tiered = { anyOf: [unscreened, screened] };
    const influenced = { anyOf: [influence, screened] };
    expect(
      clausesOutsideObservationBound(
        [tiered, influenced],
        [OWNER],
        { cfcReadCaveatKinds: [UNSCREENED] },
      ),
    ).toEqual([influenced]);
  });

  it("never admits a clause that bears the read-failed marker", () => {
    const marked = { anyOf: [CFC_LABEL_READ_FAILED_ATOM, unscreened] };
    expect(
      clausesOutsideObservationBound([marked], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toEqual([marked]);
  });

  it("is the ceiling's own fit when the policy admits nothing", () => {
    expect(clausesOutsideObservationBound([OWNER, unscreened], [OWNER]))
      .toEqual([unscreened]);
    expect(clausesOutsideObservationBound([OWNER, unscreened], [OWNER], {}))
      .toEqual([unscreened]);
  });

  it("admits the person's own account data from any site, beside the ceiling", () => {
    const mail = accountData(PERSON, "mail.example");
    const either = {
      anyOf: [mail, accountData(PERSON, "shop.example")],
    };
    expect(
      clausesOutsideObservationBound([OWNER, mail, either], [OWNER], own),
    ).toEqual([]);
  });

  it("leaves outside another person's account data, and the person's with no grant", () => {
    const theirs = accountData(SOMEONE, "mail.example");
    const mine = accountData(PERSON, "mail.example");
    expect(
      clausesOutsideObservationBound([OWNER, theirs, mine], [OWNER], own),
    ).toEqual([theirs]);
    expect(clausesOutsideObservationBound([mine], [OWNER])).toEqual([mine]);
    expect(
      clausesOutsideObservationBound([mine], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toEqual([mine]);
  });

  it("leaves outside a clause that offers the person's account data beside another principal or another person's", () => {
    const mine = accountData(PERSON, "mail.example");
    const withUser = { anyOf: [mine, cfcAtom.user(SOMEONE)] };
    const withTheirs = { anyOf: [mine, accountData(SOMEONE, "mail.example")] };
    const withCaveat = { anyOf: [mine, unscreened] };
    expect(
      clausesOutsideObservationBound(
        [withUser, withTheirs, withCaveat],
        [OWNER],
        { ...own, cfcReadCaveatKinds: [UNSCREENED] },
      ),
    ).toEqual([withUser, withTheirs, withCaveat]);
  });

  it("never admits account data in a clause that bears the read-failed marker", () => {
    const marked = {
      anyOf: [CFC_LABEL_READ_FAILED_ATOM, accountData(PERSON, "mail.example")],
    };
    expect(clausesOutsideObservationBound([marked], [OWNER], own)).toEqual([
      marked,
    ]);
  });

  it("leaves nothing outside where there is no ceiling", () => {
    expect(
      clausesOutsideObservationBound([OTHER, influence], undefined, {}),
    ).toEqual([]);
  });
});

describe("cfcObservationFitsBound()", () => {
  it("agrees with cfcObservationFitsCeiling where the policy admits nothing", () => {
    const marked = { anyOf: [CFC_LABEL_READ_FAILED_ATOM, unscreened] };
    const cases: [CfcConfClause[], CfcObservationMaxConfidentiality][] = [
      [[OWNER], [OWNER]],
      [[OWNER, unscreened], [OWNER]],
      [[OTHER], [OWNER]],
      [[marked], [OWNER]],
      [[OTHER, marked], undefined],
      [[], []],
      [[OWNER], []],
    ];
    for (const [confidentiality, ceiling] of cases) {
      expect(cfcObservationFitsBound(confidentiality, ceiling)).toBe(
        cfcObservationFitsCeiling(confidentiality, ceiling),
      );
    }
  });

  it("fits a label whose clauses outside the ceiling the policy admits, and no other", () => {
    expect(
      cfcObservationFitsBound([OWNER, unscreened], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toBe(true);
    expect(
      cfcObservationFitsBound([OWNER, influence], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toBe(false);
    expect(
      cfcObservationFitsBound([OTHER, unscreened], [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toBe(false);
  });

  it("fits the person's own account data under a grant of it, and another's under none", () => {
    const mine = accountData(PERSON, "mail.example");
    const theirs = accountData(SOMEONE, "mail.example");
    expect(cfcObservationFitsBound([OWNER, mine], [OWNER], own)).toBe(true);
    expect(cfcObservationFitsBound([OWNER, theirs], [OWNER], own)).toBe(false);
    expect(cfcObservationFitsBound([OWNER, mine], [OWNER])).toBe(false);
  });
});
