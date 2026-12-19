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
  keyThumbprint,
  parseDid,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  SigningKey,
  verifySignature,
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
      const signature = key.sign(payload);
      expect(signature.length).toBe(3309);
      expect(key.publicKey.toHex()).toBe(vector.publicKey);
      expect(didPeer2(key.publicKey)).toBe(vector.didPeer2);
      expect(key.did).toBe(vector.mldsa65Did);
      expect(didFromDigest(parseDid(key.did)!)).toBe(key.did);
      expect(parseDid(vector.ed25519Did)).toBeUndefined();
      expect(parseDid(vector.didPeer2)).toBeUndefined();
      expect(verifySignature(key.publicKey, payload, signature)).toBe(key.did);
      // A key ahead of the signature is not a signature.
      const packaged = new Uint8Array(PUBLIC_KEY_LENGTH + SIGNATURE_LENGTH);
      packaged.set(key.publicKey);
      packaged.set(signature, PUBLIC_KEY_LENGTH);
      expect(verifySignature(key.publicKey, payload, packaged))
        .toBeUndefined();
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
          verifySignature(
            key.publicKey,
            payload,
            Uint8Array.fromHex(vector.signature),
          ),
        ).toBeUndefined();
        expect(
          verifySignature(key.publicKey, payload, key.sign(new Uint8Array())),
        ).toBeUndefined();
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
      // A vector's proof is a key and then a signature.
      const accepted =
        key.publicKey.toHex() + key.sign(payload, true).toHex() ===
          vector.signature;
      const signer = (proof: Uint8Array) =>
        verifySignature(
          proof.subarray(0, PUBLIC_KEY_LENGTH),
          payload,
          proof.subarray(PUBLIC_KEY_LENGTH),
        );
      expect(signer(proof) !== undefined && signer(proof) === vector.principal)
        .toBe(accepted);
      if (!accepted && !parseDid(vector.principal)) {
        expect(signer(proof)).toBeUndefined();
        if (vector.proof === "bound") {
          expect(
            signer(proof.subarray(0, PUBLIC_KEY_LENGTH + SIGNATURE_LENGTH)),
          ).toBeUndefined();
        }
      }
    });
  }
});

describe("keyThumbprint()", () => {
  const key = new SigningKey(new Uint8Array(32).fill(1));

  it("returns the SHA-256 digest of the key's `COSE_Key`", async () => {
    const coseKey = Uint8Array.of(
      ...Uint8Array.fromHex("a30107033830205907a0"),
      ...key.publicKey,
    );
    const digest = await crypto.subtle.digest("SHA-256", coseKey);

    expect(keyThumbprint(key.publicKey)).toEqual(new Uint8Array(digest));
  });

  it("returns a digest other than the one in the key's identifier", () => {
    expect(keyThumbprint(key.publicKey)).not.toEqual(parseDid(key.did));
  });

  it("throws given a key of another length", () => {
    expect(() => keyThumbprint(new Uint8Array(32))).toThrow(RangeError);
  });
});
