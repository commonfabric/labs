import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import { encodeSignedGestureEvidence } from "../../src/trusted/review.ts";

describe("encodeSignedGestureEvidence()", () => {
  it("matches the kernel's UTF-8 gesture vector byte for byte", () => {
    // The vector holds a key and then a signature. Their bytes serve here
    // as the two fields, as they do in the kernel's test.
    const proof = Uint8Array.fromHex(vectors.signatures[0].signature);
    const key = proof.subarray(0, 1952);
    const signature = proof.subarray(1952);
    const evidence = encodeSignedGestureEvidence({
      payload: '{"é":1}',
      key,
      signature,
    });
    const expected = new Uint8Array(13 + 3309 + 1952);
    expected.set(
      [2, 0, 0, 0, 8, 123, 34, 195, 169, 34, 58, 49, 125],
    );
    expected.set(signature, 13);
    expected.set(key, 13 + 3309);
    expect(evidence).toEqual(expected);
  });

  it("throws for a signature or a key of another length", () => {
    for (const signature of [3308, 3310, 5261]) {
      expect(() =>
        encodeSignedGestureEvidence({
          payload: "{}",
          key: new Uint8Array(1952),
          signature: new Uint8Array(signature),
        })
      ).toThrow(RangeError);
    }
    for (const key of [0, 1951, 1953]) {
      expect(() =>
        encodeSignedGestureEvidence({
          payload: "{}",
          key: new Uint8Array(key),
          signature: new Uint8Array(3309),
        })
      ).toThrow(RangeError);
    }
  });
});
