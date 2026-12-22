import { expect } from "@std/expect";

import {
  FabricBytes,
  FabricKeyPair,
} from "@commonfabric/data-model/fabric-primitives";
import { describe, it } from "@commonfabric/test-support/test";
import {
  AuthorizationError,
  Identity,
  MLDSA65_ALG,
  VerifierIdentity,
} from "../src/identity.ts";
import type { AsBytes } from "../src/interface.ts";
import { toKeyFile } from "../src/key-file.ts";
import { deriveChildSeed, deriveSecret } from "../src/principal.ts";
import vectors from "./vectors/hybrid-identity.json" with { type: "json" };

const [first, second] = vectors.seeds;
const bytes = (text: string) =>
  new TextEncoder().encode(text) as AsBytes<string>;

describe("identity", () => {
  describe("Identity", () => {
    it("names the identity the vectors give for each seed", () => {
      for (const vector of vectors.seeds) {
        const identity = Identity.fromSeed(Uint8Array.fromHex(vector.seed));
        expect(identity.did()).toBe(vector.mldsa65Did);
        expect(identity.verifier.did()).toBe(vector.mldsa65Did);
      }
    });

    it("throws for a seed of the wrong length", () => {
      expect(() => Identity.fromSeed(new Uint8Array(31))).toThrow(RangeError);
      expect(() => new Identity(new FabricBytes(new Uint8Array(33)))).toThrow(
        RangeError,
      );
    });

    it("returns a signature its verifier accepts, and another identity's verifier refuses", async () => {
      const identity = Identity.fromSeed(Uint8Array.fromHex(first.seed));
      const other = Identity.fromSeed(Uint8Array.fromHex(second.seed));
      const payload = bytes("a payload");
      const { ok: signature } = await identity.sign(payload);
      expect(identity.verifier.verify({ payload, signature: signature! }))
        .toEqual({ ok: {} });
      expect(
        other.verifier.verify({ payload, signature: signature! }).error,
      ).toBeInstanceOf(AuthorizationError);
    });

    it("returns an error for a payload in the reserved namespace", async () => {
      const identity = Identity.generate();
      const { ok, error } = await identity.sign(
        bytes("commonfabric/identity/statement"),
      );
      expect(ok).toBeUndefined();
      expect(error?.message).toBe("Unsupported identity statement");
    });

    it("derives the child and the secret its seed derives", () => {
      const seed = Uint8Array.fromHex(first.seed);
      const identity = Identity.fromSeed(seed);
      expect(identity.deriveChild(first.child.name).toRaw().toHex()).toBe(
        first.child.seed,
      );
      expect(identity.deriveChild("other").did()).toBe(
        Identity.fromSeed(deriveChildSeed(seed, "other")).did(),
      );
      expect(identity.namedSecret(first.secret.label).toHex()).toBe(
        first.secret.value,
      );
      expect(identity.namedSecret("other")).toEqual(
        deriveSecret(seed, "other"),
      );
    });

    it("returns its seed from toRaw(), as a copy", () => {
      const seed = Uint8Array.fromHex(first.seed);
      const identity = Identity.fromSeed(seed);
      const raw = identity.toRaw();
      expect(raw).toEqual(seed);
      raw.fill(0);
      expect(identity.toRaw()).toEqual(seed);
    });

    it("generates a different identity each time", () => {
      expect(Identity.generate().did()).not.toBe(Identity.generate().did());
    });

    it("throws for a key file whose seed is not 32 bytes", () => {
      expect(() => Identity.fromKeyFile(toKeyFile(new Uint8Array(31)))).toThrow(
        "An ML-DSA-65 seed is 32 bytes; this one is 31.",
      );
    });

    it("reads back the identity its key file holds", () => {
      const identity = Identity.fromSeed(Uint8Array.fromHex(first.seed));
      expect(Identity.fromKeyFile(identity.toKeyFile()).did()).toBe(
        first.mldsa65Did,
      );
      const generated = Identity.generateKeyFile();
      expect(Identity.fromKeyFile(generated).toKeyFile()).toEqual(generated);
    });

    it("reconstitutes itself from its key pair", () => {
      const identity = Identity.fromSeed(Uint8Array.fromHex(first.seed));
      const { keyPair } = identity;
      expect(keyPair.algorithm).toBe(MLDSA65_ALG);
      expect(keyPair.publicKeyBytes.slice().toHex()).toBe(first.publicKey);
      expect(keyPair.privateKeyBytes.slice().toHex()).toBe(first.seed);
      expect(Identity.fromKeyPair(keyPair).did()).toBe(first.mldsa65Did);
    });

    it("throws for a key pair of another algorithm, or whose public key is not its seed's", () => {
      const seed = Uint8Array.fromHex(first.seed);
      const publicKey = Uint8Array.fromHex(first.publicKey);
      expect(() =>
        Identity.fromKeyPair(new FabricKeyPair("ECDSA", publicKey, seed))
      ).toThrow("Not an identity's key pair: it is for ECDSA.");
      expect(() =>
        Identity.fromKeyPair(
          new FabricKeyPair(
            MLDSA65_ALG,
            Uint8Array.fromHex(second.publicKey),
            seed,
          ),
        )
      ).toThrow("The key pair's public key is not its seed's.");
    });
  });

  describe("VerifierIdentity", () => {
    it("returns the verifier of an ML-DSA-65 identifier", () => {
      const verifier = VerifierIdentity.fromDid(
        first.mldsa65Did,
      );
      const [vector] = vectors.signatures;
      expect(verifier.did()).toBe(first.mldsa65Did);
      expect(
        verifier.verify({
          payload: Uint8Array.fromHex(vector.payload),
          signature: Uint8Array.fromHex(vector.signature),
        }),
      ).toEqual({ ok: {} });
    });

    it("throws for a DID that is not an ML-DSA-65 identifier", () => {
      expect(() => VerifierIdentity.fromDid(first.didPeer2)).toThrow(
        RangeError,
      );
    });
  });
});
