import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import { DeviceKey, SigningKey, verifyCose } from "./mod.ts";

const statement = new TextEncoder().encode("cf-row/test\0statement");

describe("device-key", () => {
  describe("DeviceKey.generate()", () => {
    it("makes a key whose signatures verify under its identifier", async () => {
      const key = (await DeviceKey.generate())!;
      const signature = await key.signCose(statement);
      expect(verifyCose(key.publicKey, statement, signature)).toBe(key.did);
    });

    it("makes a private key that cannot be exported in any format", async () => {
      const { privateKey } = (await DeviceKey.generate())!.record;
      for (const format of ["raw-seed", "pkcs8", "jwk"]) {
        await expect(crypto.subtle.exportKey(format as "raw", privateKey))
          .rejects.toThrow();
      }
    });
  });

  describe("DeviceKey.fromSeed()", () => {
    for (const vector of vectors.seeds) {
      it(
        "keeps the identifier and public key of " + vector.mldsa65Did,
        async () => {
          const key = (await DeviceKey.fromSeed(
            Uint8Array.fromHex(vector.seed),
          ))!;
          expect(key.did).toBe(vector.mldsa65Did);
          expect(key.publicKey.toHex()).toBe(vector.publicKey);
          const signature = await key.signCose(statement);
          expect(verifyCose(key.publicKey, statement, signature)).toBe(key.did);
          expect(key.record.privateKey.extractable).toBe(false);
        },
      );
    }
  });

  describe("DeviceKey.restore()", () => {
    it("reads the structured clone of a record", async () => {
      const key = (await DeviceKey.generate())!;
      const restored = DeviceKey.restore(structuredClone(key.record));
      expect(restored.did).toBe(key.did);
      const signature = await restored.signCose(statement);
      expect(verifyCose(key.publicKey, statement, signature)).toBe(key.did);
    });

    it("throws for a key that scripts can export", async () => {
      const { privateKey } = await crypto.subtle.generateKey(
        "ML-DSA-65",
        true,
        ["sign", "verify"],
      ) as CryptoKeyPair;
      const { publicKey } = new SigningKey();
      expect(() => DeviceKey.restore({ privateKey, publicKey })).toThrow(
        "Invalid stored device key",
      );
    });

    it("throws for a record that holds a seed", () => {
      const { publicKey } = new SigningKey();
      expect(() =>
        DeviceKey.restore({ privateKey: new Uint8Array(32), publicKey })
      ).toThrow("Invalid stored device key");
    });
  });

  describe("signCose()", () => {
    it("throws for a statement in the reserved namespace", async () => {
      const key = (await DeviceKey.generate())!;
      await expect(
        key.signCose(new TextEncoder().encode("commonfabric/identity/x")),
      ).rejects.toThrow("Unsupported identity statement");
    });
  });
});
