import { expect } from "@std/expect";

import { formatAddress } from "@commonfabric/row-client/address";
import type {
  Disposition,
  ReasonClass,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { didFromDigest } from "../../../row-client/src/identity/mod.ts";
import { rowAddress, rowName } from "./address.ts";
import { exitCode, receipt, rowJson } from "./exit-codes.ts";

const base = rowAddress(formatAddress({
  authority: { host: "example.org", port: null },
  space: didFromDigest(new Uint8Array(32)),
  entity: null,
  tokens: [],
}));

describe("exit-codes", () => {
  it("assigns distinct statuses to every settled and uncertain disposition", () => {
    const committed: Disposition = {
      kind: "committed",
      positions: { space: 1n },
      minted: [],
      result: { kind: "value", value: { kind: "unit" } },
    };
    expect(exitCode(committed)).toBe(0);
    expect(exitCode({ kind: "undisclosed" })).toBe(10);
    expect(exitCode({ kind: "admitted" })).toBe(11);
    expect(exitCode({ kind: "unsettled" })).toBe(11);
    expect(exitCode({ kind: "busy", clientEventId: "01", retryAfterMs: 5 }))
      .toBe(11);
    expect(exitCode({ kind: "plan-changed" })).toBe(12);
    expect(exitCode({ kind: "fault" })).toBe(13);
  });

  const classes: ReasonClass[] = [
    "invalid",
    "not-found",
    "expired",
    "dependency",
    "handler",
    "policy",
    "guard",
    "evidence",
    "budget",
    "unavailable",
  ];
  for (const [i, code] of classes.entries()) {
    it(`returns ${20 + i} for a refusal or rejection of class \`${code}\``, () => {
      expect(exitCode({ kind: "refused", reason: { class: code } })).toBe(
        20 + i,
      );
      expect(
        exitCode({
          kind: "rejected",
          clientEventId: "01",
          reason: { class: code },
        }),
      ).toBe(20 + i);
    });
  }

  it("prints withheld results as committed and preserves visible minted addresses", () => {
    const id = "ff".repeat(32);
    const outcome: Disposition = {
      kind: "committed",
      positions: { space: 9007199254740993n },
      result: { kind: "withheld" },
      minted: [{ site: "00".repeat(32), ordinal: 1n, id }],
    };
    expect(exitCode(outcome)).toBe(0);
    const output = JSON.parse(rowJson(receipt(outcome, base), base));
    expect(output.message).toBe("[withheld]");
    expect(output.positions.space).toBe("9007199254740993");
    expect(output.minted[0].address).toBe(rowName(base, id));
  });

  it("prints a neutral undisclosed receipt and only the refusal details shown", () => {
    expect(receipt({ kind: "undisclosed" }, base)).toEqual({
      kind: "undisclosed",
      message: "Action received; result is not available to this principal.",
    });
    const refusal: Disposition = {
      kind: "refused",
      reason: { class: "handler", detail: "Sold out" },
    };
    expect(receipt(refusal, base)).toEqual(refusal);
    const hidden: Disposition = {
      kind: "refused",
      reason: { class: "policy" },
    };
    expect(receipt(hidden, base)).toEqual(hidden);
  });
});
