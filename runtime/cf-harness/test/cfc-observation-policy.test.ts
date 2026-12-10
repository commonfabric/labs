import { expect } from "@std/expect";
import { CFC_CONCEPT_KIND, cfcAtom } from "@commonfabric/api/cfc";
import {
  CFC_LABEL_READ_FAILED_ATOM,
  type CfcConfClause,
  cfcObservationFitsCeiling,
  type CfcObservationMaxConfidentiality,
  type CfcSandboxResult,
  type IFCLabel,
} from "@commonfabric/runner/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import {
  cfcObservationFitsBound,
  clausesOutsideObservationBound,
  disposeCfcSandboxResult,
} from "../src/cfc-observation-policy.ts";
import {
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../src/cfc-browsing.ts";

const OWNER = "https://cfc.test/atom/owner";
const OTHER = "https://cfc.test/atom/other";
const UNSCREENED = CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened;
const source = { type: "https://cfc.test/atom/store", store: "notes" };
const unscreened = cfcAtom.caveat(UNSCREENED, source);
const influence = cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInfluence, source);
const PERSON = "did:key:z6MkPersonWhoseAccountDataTheRunReads";
const SOMEONE = "did:key:z6MkSomeoneElseWhoBrowsedSignedIn";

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

  it("leaves nothing outside for the person's account data labeled with their principal, under a ceiling of that principal and no policy", () => {
    const mine = webAccountDataConfidentiality(PERSON, "https://mail.example");
    expect(
      clausesOutsideObservationBound([mine], [cfcAtom.user(PERSON)]),
    ).toEqual([]);
  });

  it("leaves outside a bare account-data clause under a ceiling of its person, whatever the caveat kinds", () => {
    const bare = webAccountDataAtom(PERSON, "https://mail.example");
    const theirs = webAccountDataConfidentiality(
      SOMEONE,
      "https://mail.example",
    );
    expect(
      clausesOutsideObservationBound([bare, theirs], [cfcAtom.user(PERSON)], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toEqual([bare, theirs]);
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
});

describe("disposeCfcSandboxResult()", () => {
  const labeled = (clause: CfcConfClause): IFCLabel => ({
    confidentiality: [clause],
  });
  /** A result whose stdout, stderr and exit status carry the given labels. */
  const result = (
    stdout: IFCLabel,
    stderr: IFCLabel,
    exitCode: IFCLabel,
  ): CfcSandboxResult => ({
    version: 1,
    stdout: {
      channel: "stdout",
      policy: "observed",
      label: stdout,
      segments: [{ text: "out", label: stdout }],
      truncated: true,
    },
    stderr: {
      channel: "stderr",
      policy: "observed",
      label: stderr,
      segments: [{ text: "err", label: stderr }],
    },
    exitCode: { policy: "observed", label: exitCode, value: 7 },
    diagnostics: [{ level: "info", code: "c", message: "m" }],
  });

  it("returns a result whose labels all fit the ceiling unchanged", () => {
    const owner = labeled(OWNER);
    const fitting = result(owner, owner, owner);
    expect(disposeCfcSandboxResult(fitting, [OWNER])).toEqual(fitting);
  });

  it("makes each channel whose label does not fit opaque, keeping its label and nothing of its content", () => {
    const other = labeled(OTHER);
    const disposed = disposeCfcSandboxResult(
      result(other, labeled(OWNER), other),
      [OWNER],
    );
    expect(disposed.stdout).toEqual({
      channel: "stdout",
      policy: "opaque",
      label: other,
    });
    expect(disposed.stderr).toMatchObject({
      policy: "observed",
      segments: [{ text: "err" }],
    });
    expect(disposed.exitCode).toEqual({ policy: "opaque", label: other });
    expect(disposed.diagnostics).toEqual([
      { level: "info", code: "c", message: "m" },
    ]);
  });

  it("makes a stream opaque where a segment's label does not fit, though the stream's does", () => {
    const owner = labeled(OWNER);
    const input = result(owner, owner, owner);
    if (input.stdout.policy !== "observed") throw new Error("unreachable");
    input.stdout.segments.push({ text: "more", label: labeled(OTHER) });
    expect(disposeCfcSandboxResult(input, [OWNER]).stdout.policy).toBe(
      "opaque",
    );
  });

  it("observes a caveat the observation policy admits, and withholds it under no policy", () => {
    const caveated = labeled(unscreened);
    const input = result(caveated, caveated, caveated);
    expect(
      disposeCfcSandboxResult(input, [OWNER], {
        cfcReadCaveatKinds: [UNSCREENED],
      }),
    ).toEqual(input);
    expect(disposeCfcSandboxResult(input, [OWNER]).stdout.policy).toBe(
      "opaque",
    );
  });

  it("observes every label where there is no ceiling, and none but the empty one under the empty ceiling", () => {
    const other = labeled(OTHER);
    const input = result(other, {}, other);
    expect(disposeCfcSandboxResult(input, undefined)).toEqual(input);
    const publicOnly = disposeCfcSandboxResult(input, []);
    expect(publicOnly.stdout.policy).toBe("opaque");
    expect(publicOnly.stderr.policy).toBe("observed");
    expect(publicOnly.exitCode.policy).toBe("opaque");
  });

  it("leaves opaque and denied channels as they are", () => {
    const other = labeled(OTHER);
    const input: CfcSandboxResult = {
      version: 1,
      stdout: { channel: "stdout", policy: "opaque", label: {}, byteLength: 3 },
      stderr: { channel: "stderr", policy: "denied", label: {}, reason: "r" },
      exitCode: { policy: "denied", label: other },
    };
    expect(disposeCfcSandboxResult(input, [])).toEqual(input);
  });
});
