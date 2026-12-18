import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import vectors from "../../../core/abi/vectors/open.json" with {
  type: "json",
};
import {
  decodeDetachedDelegation,
  SigningKey,
  verifyChain,
  verifySignature,
} from "../../src/identity/mod.ts";
import { decodeControl, encodeControl } from "../../src/protocol/mod.ts";

const utf8 = new TextEncoder();

/** The bytes the fixture's signer signs to answer its challenge (CONN-8). */
const challenge = Uint8Array.of(
  ...utf8.encode("cf-row/open\0"),
  ...Uint8Array.fromHex(vectors.nonce),
  ...utf8.encode(vectors.identity + vectors.authority),
);

function decodeOpen(hex: string) {
  const open = decodeControl(Uint8Array.fromHex(hex));
  if (open.kind !== "open") throw new Error("Expected open");
  return open;
}

describe("session", () => {
  describe("decodeControl()", () => {
    it("returns the signer's public key and its signature as the two fields of an `open`", () => {
      const open = decodeOpen(vectors.valid);
      const proof = new SigningKey(Uint8Array.fromHex(vectors.seed))
        .sign(challenge, true);

      expect(open.signingKey).toEqual(proof.subarray(0, 1952));
      expect(open.signature).toEqual(proof.subarray(1952));
      expect(verifySignature(open.signingKey, challenge, open.signature))
        .toBe(vectors.signer);
    });

    for (const { name, hex } of vectors.wrongLength) {
      it(`throws given an \`open\` with ${name}`, () => {
        expect(() => decodeOpen(hex)).toThrow(TypeError);
      });
    }

    it("returns an `open` whose signature a key other than its signing key made, and that signature does not verify", () => {
      const valid = decodeOpen(vectors.valid);
      const open = decodeOpen(vectors.otherKey);

      expect(open.signature).toEqual(valid.signature);
      expect(open.signingKey).not.toEqual(valid.signingKey);
      expect(verifySignature(open.signingKey, challenge, open.signature))
        .toBeUndefined();
    });

    it("returns a delegation without its issuer's key and that key in `keys`, which verify as a session of the issuer", () => {
      const open = decodeOpen(vectors.delegated);
      const person = new SigningKey(Uint8Array.fromHex(vectors.principalSeed));
      const chain = open.chain.map((link) =>
        decodeDetachedDelegation(
          link,
          (issuer) => issuer === person.did ? open.keys?.[0] : undefined,
        )
      );

      expect(open.keys).toEqual([person.publicKey]);
      expect(
        verifyChain(
          chain,
          vectors.signer,
          undefined,
          BigInt(vectors.time),
          () => false,
        ).principal,
      ).toBe(vectors.principal);
    });

    it("returns no `keys` for an `open` that leaves them out, whose delegation then names an issuer with no key", () => {
      const open = decodeOpen(vectors.missingKey);

      expect(open.keys).toBeUndefined();
      expect(() => decodeDetachedDelegation(open.chain[0], () => undefined))
        .toThrow(TypeError);
    });

    it("returns the identifier's text as the signing key of an `open` that names a key by its identifier", () => {
      expect(decodeOpen(vectors.unknownKey).signingKey)
        .toEqual(utf8.encode(vectors.signer));
    });
  });

  describe("encodeControl()", () => {
    it("returns the bytes an `open` was decoded from", () => {
      expect(encodeControl(decodeOpen(vectors.valid)).toHex())
        .toBe(vectors.valid);
    });
  });
});
