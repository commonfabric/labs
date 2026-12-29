import { expect } from "@std/expect";
import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

import { describe, it } from "@commonfabric/test-support/test";
import { coseToBeSigned } from "../src/cose.ts";
import {
  deriveChildSeed,
  deriveSecret,
  deriveXi,
  didFromDigest,
  didFromPublicKey,
  didFromSeed,
  didPeer2,
  HYBRID_SIGNATURE_LENGTH,
  isPrincipalDID,
  keyThumbprint,
  parseDid,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  SigningKey,
  verifyCose,
  verifyEarlierSignature,
  verifyHybridSignature,
  verifySignature,
} from "../src/principal.ts";
import vectors from "./vectors/hybrid-identity.json" with { type: "json" };
import rfc9964 from "../../../runtime/core/identity/tests/vectors/rfc9964.json" with {
  type: "json",
};
import rfc9964Jose from "../../../runtime/core/identity/tests/vectors/rfc9964-jose.json" with {
  type: "json",
};

const first = vectors.seeds[0];
const firstSeed = Uint8Array.fromHex(first.seed);
const reserved = new TextEncoder().encode("commonfabric/identity/statement");
const reservedPrefix = new TextEncoder().encode("commonfabric/identity/");

describe("principal", () => {
  describe("the seeds the vectors give", () => {
    for (const vector of vectors.seeds) {
      it("derive the key, child and secret for " + vector.mldsa65Did, () => {
        const seed = Uint8Array.fromHex(vector.seed);
        const key = new SigningKey(seed);
        expect(deriveXi(seed).toHex()).toBe(vector.mldsa65Xi);
        expect(deriveChildSeed(seed, vector.child.name).toHex()).toBe(
          vector.child.seed,
        );
        expect(deriveSecret(seed, vector.secret.label).toHex()).toBe(
          vector.secret.value,
        );
        expect(key.publicKey.toHex()).toBe(vector.publicKey);
        expect(didPeer2(key.publicKey)).toBe(vector.didPeer2);
        expect(didFromPublicKey(key.publicKey)).toBe(vector.mldsa65Did);
        expect(key.did).toBe(vector.mldsa65Did);
        expect(didFromDigest(parseDid(key.did)!)).toBe(key.did);
      });
    }
  });

  describe("didFromSeed()", () => {
    it("returns the identifier of the seed's key and overwrites that key", () => {
      const seed = firstSeed.slice();
      const { secretKey } = ml_dsa65.keygen(deriveXi(seed));
      const cleared: Uint8Array[] = [];
      const fill = Uint8Array.prototype.fill;
      Uint8Array.prototype.fill = function (...args) {
        if (this.length === secretKey.length) {
          expect(this).toEqual(secretKey);
          cleared.push(this);
        }
        return Reflect.apply(fill, this, args);
      };
      let did: string;
      try {
        did = didFromSeed(seed);
      } finally {
        Uint8Array.prototype.fill = fill;
      }
      expect(did).toBe(first.mldsa65Did);
      expect(seed).toEqual(firstSeed);
      expect(cleared).toEqual([new Uint8Array(secretKey.length)]);
    });
  });

  describe("each vector signature", () => {
    // The vectors hold principal signatures in the specification's form, a
    // key and then a signature made in the context of the signer's
    // identifier. Of them, the row protocol's form, under the empty context,
    // accepts only the one made that way.
    for (const vector of vectors.signatures) {
      it(vector.comment, () => {
        const payload = Uint8Array.fromHex(vector.payload);
        const proof = Uint8Array.fromHex(vector.signature);
        const key = new SigningKey(firstSeed);
        const accepted = vector.proof === "mldsa65";
        expect(verifyHybridSignature(vector.principal, payload, proof)).toBe(
          accepted,
        );
        if (accepted) {
          expect(key.signHybrid(payload, true).toHex()).toBe(vector.signature);
        }
        // The signer refuses a payload in the reserved namespace.
        const emptyContext = proof.length === HYBRID_SIGNATURE_LENGTH &&
          !reservedPrefix.every((byte, index) => payload[index] === byte) &&
          key.publicKey.toHex() + key.sign(payload, true).toHex() ===
            vector.signature;
        expect(
          verifySignature(
            proof.subarray(0, PUBLIC_KEY_LENGTH),
            payload,
            proof.subarray(PUBLIC_KEY_LENGTH),
          ) === vector.principal,
        ).toBe(emptyContext);
      });
    }
  });

  describe("deriveXi()", () => {
    it("throws for a seed of the wrong length", () => {
      expect(() => deriveXi(new Uint8Array(31))).toThrow(RangeError);
      expect(() => new SigningKey(new Uint8Array(33))).toThrow(RangeError);
    });
  });

  describe("deriveChildSeed() and deriveSecret()", () => {
    it("throw for a name or label holding a lone surrogate, which UTF-8 cannot carry", () => {
      expect(() => deriveChildSeed(firstSeed, "a\uD800")).toThrow(RangeError);
      expect(() => deriveSecret(firstSeed, "\uDC00b")).toThrow(RangeError);
      // A surrogate pair is well formed, and derives as usual.
      expect(deriveChildSeed(firstSeed, "a\uD83D\uDE00").length).toBe(32);
    });

    it("return distinct values for distinct names and labels", () => {
      expect(deriveChildSeed(firstSeed, "a")).not.toEqual(
        deriveChildSeed(firstSeed, "b"),
      );
      expect(deriveSecret(firstSeed, "a")).not.toEqual(
        deriveSecret(firstSeed, "b"),
      );
      expect(deriveChildSeed(firstSeed, "a")).not.toEqual(
        deriveSecret(firstSeed, "a"),
      );
    });
  });

  describe("didFromDigest()", () => {
    it("throws for a digest that is not 32 bytes", () => {
      expect(() => didFromDigest(new Uint8Array(31))).toThrow(RangeError);
      expect(didFromDigest(parseDid(first.mldsa65Did)!)).toBe(
        first.mldsa65Did,
      );
    });
  });

  describe("didPeer2()", () => {
    it("throws for a public key of the wrong length", () => {
      expect(() => didPeer2(new Uint8Array(PUBLIC_KEY_LENGTH - 1))).toThrow(
        RangeError,
      );
    });
  });

  describe("isPrincipalDID()", () => {
    it("returns true for every identifier the vectors give", () => {
      for (const vector of vectors.seeds) {
        expect(isPrincipalDID(vector.mldsa65Did)).toBe(true);
      }
    });

    it("returns false for the long form, a misspelled identifier, and a value that is not a string", () => {
      const did = first.mldsa65Did;
      for (
        const value of [
          first.didPeer2,
          did.slice(0, -1),
          `${did}1`,
          did.replace("did:peer:3", "did:peer:4"),
          did.slice(0, -1) + "0",
          "did:web:example.com",
          // The identifier of an Ed25519 key names no principal.
          "did:key:z6MkgwKKVdGMXumSZmYtVmW65DwSoTNs8wRyMp87b9KaLskx",
          42,
        ]
      ) {
        expect({ value, accepted: isPrincipalDID(value) }).toEqual({
          value,
          accepted: false,
        });
      }
    });
  });

  describe("SigningKey", () => {
    it("returns the signature alone, which verifies against its key apart from it and not with the key ahead of it", () => {
      const key = new SigningKey(firstSeed);
      const payload = Uint8Array.of(42);
      const signature = key.sign(payload);
      expect(signature.length).toBe(SIGNATURE_LENGTH);
      expect(verifySignature(key.publicKey, payload, signature)).toBe(key.did);
      const packaged = new Uint8Array(HYBRID_SIGNATURE_LENGTH);
      packaged.set(key.publicKey);
      packaged.set(signature, PUBLIC_KEY_LENGTH);
      expect(verifySignature(key.publicKey, payload, packaged))
        .toBeUndefined();
    });

    it("returns the same bytes for a deterministic signature made again, and different bytes for a hedged one", () => {
      const key = new SigningKey(firstSeed);
      const payload = Uint8Array.of(1, 2, 3);
      expect(key.sign(payload, true)).toEqual(key.sign(payload, true));
      expect(key.sign(payload)).not.toEqual(key.sign(payload));
    });

    it("throws for a payload in the reserved `commonfabric/identity/` namespace, in every form, with or without a `Sig_structure` around it", () => {
      const key = new SigningKey(firstSeed);
      for (
        const sign of [
          () => key.sign(reserved),
          () => key.signCose(reserved),
          () => key.signCoseSign1(reserved),
          () => key.signHybrid(reserved),
        ]
      ) {
        expect(sign).toThrow("Unsupported identity statement");
      }
      expect(key.sign(reserved.subarray(1)).length).toBe(SIGNATURE_LENGTH);
    });

    it("generates a different key from each fresh seed", () => {
      expect(new SigningKey().did).not.toBe(new SigningKey().did);
    });
  });

  describe("verifyCose()", () => {
    it("returns the signer of a signature over a statement's `Sig_structure`, and no signer for the bare statement or a reserved one", () => {
      const key = new SigningKey(firstSeed);
      const statement = Uint8Array.of(7, 7);
      const signature = key.signCose(statement);
      expect(verifyCose(key.publicKey, statement, signature)).toBe(key.did);
      expect(verifyCose(key.publicKey, statement, key.sign(statement)))
        .toBeUndefined();
      const wrapped = key.sign(coseToBeSigned(reserved));
      expect(verifySignature(key.publicKey, coseToBeSigned(reserved), wrapped))
        .toBe(key.did);
      expect(verifyCose(key.publicKey, reserved, wrapped)).toBeUndefined();
    });
  });

  describe("verifySignature() on a reserved payload", () => {
    it("returns no signer for an otherwise valid signature over a payload in the reserved namespace", () => {
      const { secretKey, publicKey } = ml_dsa65.keygen(deriveXi(firstSeed));
      const signature = ml_dsa65.sign(reserved, secretKey);
      expect(ml_dsa65.verify(signature, reserved, publicKey)).toBe(true);
      expect(verifySignature(publicKey, reserved, signature)).toBeUndefined();
    });
  });

  describe("verifyHybridSignature()", () => {
    it("returns true only for the principal a fresh signature is made as", () => {
      const other = new SigningKey(Uint8Array.fromHex(vectors.seeds[1].seed));
      const payload = Uint8Array.of(9, 9, 9);
      const proof = other.signHybrid(payload);
      expect(proof.length).toBe(HYBRID_SIGNATURE_LENGTH);
      expect(verifyHybridSignature(other.did, payload, proof)).toBe(true);
      expect(verifyHybridSignature(first.mldsa65Did, payload, proof)).toBe(
        false,
      );
      expect(
        verifyEarlierSignature(
          other.did,
          other.publicKey,
          payload,
          proof.subarray(PUBLIC_KEY_LENGTH),
        ),
      ).toBe(true);
    });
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

    it("returns the thumbprint that RFC 9964 gives its ML-DSA-65 example key", () => {
      const publicKey = Uint8Array.fromHex(rfc9964.rawPublicKey);
      expect(keyThumbprint(publicKey).toHex()).toBe(rfc9964.thumbprint);
      // The example's `COSE_Key` holds the thumbprint as its `kid`, ahead of
      // the three members the thumbprint covers.
      expect(rfc9964.key.slice(0, 72)).toBe("a5025820" + rfc9964.thumbprint);
      expect(rfc9964.key.slice(72, 92)).toBe("0107033830205907a042");
    });

    it("throws given a key of another length", () => {
      expect(() => keyThumbprint(new Uint8Array(32))).toThrow(RangeError);
    });
  });

  describe("verifySignature()", () => {
    const publicKey = Uint8Array.fromHex(rfc9964.rawPublicKey);
    const toBeSigned = Uint8Array.fromHex(rfc9964.rawToBeSigned);
    const signature = Uint8Array.fromHex(rfc9964.rawSignature);

    it("returns the signer of the `COSE_Sign1` that RFC 9964 gives as its ML-DSA-65 example", () => {
      expect(verifySignature(publicKey, toBeSigned, signature))
        .toBe(didFromPublicKey(publicKey));
    });

    it("returns the signer of the JSON Web Signature that RFC 9964 gives as its ML-DSA-65 example", () => {
      const [header, payload, last] = rfc9964Jose.jws.split(".");
      const key = Uint8Array.fromBase64(rfc9964Jose.jwk.pub, {
        alphabet: "base64url",
      });
      const input = new TextEncoder().encode(header + "." + payload);
      const made = Uint8Array.fromBase64(last, { alphabet: "base64url" });
      expect(key).toEqual(publicKey);
      expect(verifySignature(key, input, made)).toBe(didFromPublicKey(key));
    });

    it("returns no signer for that signature over other bytes", () => {
      expect(verifySignature(publicKey, toBeSigned.subarray(1), signature))
        .toBeUndefined();
    });
  });
});
