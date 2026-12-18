import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import {
  deriveChildSeed,
  deriveSecret,
  deriveXi,
  didFromDigest,
  didPeer2,
  parseDid,
  PRINCIPAL_SIGNATURE_LENGTH,
  SigningKey,
  verifyPrincipalSignature,
} from "./mod.ts";

describe("T-IDENT-13 compiled row identity", () => {
  for (const vector of vectors.seeds) {
    it("derives the key, child and secret for " + vector.mldsa65Did, () => {
      const seed = Uint8Array.fromHex(vector.seed);
      const key = new SigningKey(seed);
      expect(deriveXi(seed).toHex()).toBe(vector.mldsa65Xi);
      expect(deriveChildSeed(seed, vector.child.name).toHex()).toBe(
        vector.child.seed,
      );
      expect(deriveSecret(seed, vector.secret.label).toHex()).toBe(
        vector.secret.value,
      );
      const payload = Uint8Array.of(42);
      const proof = key.sign(payload);
      expect(proof.length).toBe(5261);
      expect(proof.subarray(0, 1952).toHex()).toBe(vector.publicKey);
      expect(didPeer2(proof.subarray(0, 1952))).toBe(vector.didPeer2);
      expect(key.did).toBe(vector.mldsa65Did);
      expect(didFromDigest(parseDid(key.did)!)).toBe(key.did);
      expect(parseDid(vector.ed25519Did)).toBeUndefined();
      expect(parseDid(vector.didPeer2)).toBeUndefined();
      expect(verifyPrincipalSignature(key.did, payload, proof)).toBe(true);
    });
  }

  for (
    const vector of [
      ...vectors.bindingStatements,
      ...vectors.replacementStatements,
    ]
  ) {
    it(
      "refuses the " + ("oldMldsa65Did" in vector ? "replacement" : "binding") +
        " statement",
      () => {
        const key = new SigningKey(Uint8Array.fromHex(vectors.seeds[0].seed));
        const payload = Uint8Array.fromHex(vector.bytes);
        expect(() => key.sign(payload)).toThrow(
          "Unsupported identity statement",
        );
        expect(
          verifyPrincipalSignature(
            key.did,
            payload,
            Uint8Array.fromHex(vector.signature),
          ),
        ).toBe(false);
        expect(
          verifyPrincipalSignature(
            key.did,
            payload,
            key.sign(new Uint8Array()),
          ),
        ).toBe(false);
      },
    );
  }

  for (const vector of vectors.signatures) {
    it(vector.comment, () => {
      const payload = Uint8Array.fromHex(vector.payload);
      const proof = Uint8Array.fromHex(vector.signature);
      const first = vectors.seeds[0];
      const key = new SigningKey(Uint8Array.fromHex(first.seed));
      // The specification signs in the context of the signer's identifier.
      // The row protocol signs under the empty context, so of the
      // specification's proofs it accepts the one made that way and no other.
      const accepted = key.sign(payload, true).toHex() === vector.signature;
      expect(verifyPrincipalSignature(vector.principal, payload, proof)).toBe(
        accepted,
      );
      if (!accepted && !parseDid(vector.principal)) {
        expect(verifyPrincipalSignature(first.mldsa65Did, payload, proof)).toBe(
          false,
        );
        if (vector.proof === "bound") {
          expect(
            verifyPrincipalSignature(
              first.mldsa65Did,
              payload,
              proof.subarray(0, PRINCIPAL_SIGNATURE_LENGTH),
            ),
          ).toBe(false);
        }
      }
    });
  }
});
