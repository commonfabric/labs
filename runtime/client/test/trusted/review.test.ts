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
    // A `COSE_Sign1` that carries the purpose and the payload, and then the
    // key.
    const expected = Uint8Array.of(
      ...Uint8Array.fromHex("d28444a1013830a053"),
      ...new TextEncoder().encode('cf-gesture\n{"é":1}'),
      ...Uint8Array.fromHex("590ced"),
      ...signature,
      ...Uint8Array.fromHex("5907a0"),
      ...key,
    );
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
