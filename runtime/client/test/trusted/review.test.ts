import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import { encodeSignedGestureEvidence } from "../../src/trusted/review.ts";

describe("encodeSignedGestureEvidence()", () => {
  it("matches the kernel's UTF-8 gesture vector byte for byte", () => {
    const signature = Uint8Array.fromHex(vectors.signatures[0].signature);
    const evidence = encodeSignedGestureEvidence({
      payload: '{"é":1}',
      signature,
    });
    const expected = new Uint8Array(13 + 5261);
    expected.set([1, 0, 0, 0, 8, 123, 34, 195, 169, 34, 58, 49, 125]);
    expected.set(signature, 13);
    expect(evidence).toEqual(expected);
  });

  it("rejects an incomplete or extended principal signature", () => {
    for (const size of [5260, 5262]) {
      expect(() =>
        encodeSignedGestureEvidence({
          payload: "{}",
          signature: new Uint8Array(size),
        })
      ).toThrow(RangeError);
    }
  });
});
