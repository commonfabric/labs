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

const OWNER = "https://cfc.test/atom/owner";
const OTHER = "https://cfc.test/atom/other";
const UNSCREENED = CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened;
const source = { type: "https://cfc.test/atom/store", store: "notes" };
const unscreened = cfcAtom.caveat(UNSCREENED, source);
const influence = cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInfluence, source);

describe("clausesOutsideObservationBound()", () => {
  it("admits a caveat of an admitted kind from any source, beside the ceiling", () => {
    const elsewhere = cfcAtom.caveat(UNSCREENED, { ...source, store: "mail" });
    expect(
      clausesOutsideObservationBound(
        [OWNER, unscreened, elsewhere],
        [OWNER],
        [UNSCREENED],
      ),
    ).toEqual([]);
  });

  it("leaves outside a caveat of another kind and a clause the ceiling does not admit", () => {
    expect(
      clausesOutsideObservationBound(
        [OWNER, influence, OTHER, unscreened],
        [OWNER],
        [UNSCREENED],
      ),
    ).toEqual([influence, OTHER]);
  });

  it("leaves outside a clause that offers an admitted caveat beside another principal", () => {
    const eitherOf = { anyOf: [cfcAtom.user("did:key:zOther"), unscreened] };
    expect(
      clausesOutsideObservationBound([eitherOf], [OWNER], [UNSCREENED]),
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
        [UNSCREENED],
      ),
    ).toEqual([influenced]);
  });

  it("never admits a clause that bears the read-failed marker", () => {
    const marked = { anyOf: [CFC_LABEL_READ_FAILED_ATOM, unscreened] };
    expect(
      clausesOutsideObservationBound([marked], [OWNER], [UNSCREENED]),
    ).toEqual([marked]);
  });

  it("is the ceiling's own fit when the policy admits no kind", () => {
    expect(clausesOutsideObservationBound([OWNER, unscreened], [OWNER]))
      .toEqual([unscreened]);
    expect(clausesOutsideObservationBound([OWNER, unscreened], [OWNER], []))
      .toEqual([unscreened]);
  });

  it("leaves nothing outside where there is no ceiling", () => {
    expect(
      clausesOutsideObservationBound([OTHER, influence], undefined, []),
    ).toEqual([]);
  });
});

describe("cfcObservationFitsBound()", () => {
  it("agrees with cfcObservationFitsCeiling where the policy admits no kind", () => {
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
      cfcObservationFitsBound([OWNER, unscreened], [OWNER], [UNSCREENED]),
    ).toBe(true);
    expect(
      cfcObservationFitsBound([OWNER, influence], [OWNER], [UNSCREENED]),
    ).toBe(false);
    expect(
      cfcObservationFitsBound([OTHER, unscreened], [OWNER], [UNSCREENED]),
    ).toBe(false);
  });
});
