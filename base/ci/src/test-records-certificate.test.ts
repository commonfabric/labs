import { expect } from "@std/expect";
// deno-lint-ignore no-external-import
import {
  createPrivateKey,
  createPublicKey,
  X509Certificate,
} from "node:crypto";

import { describe, it } from "@commonfabric/test-support/test";
import { keyIdOf, makeMachineKey } from "./test-records-certificate.ts";

describe("test-records-certificate", () => {
  describe("makeMachineKey()", () => {
    it("returns a certificate naming the holder that does not expire", () => {
      const now = new Date("2026-12-13T09:08:07Z");
      const { certificate } = makeMachineKey("octocat", now);
      const parsed = new X509Certificate(certificate);

      expect(parsed.subject).toBe("CN=octocat");
      expect(parsed.issuer).toBe("CN=octocat");
      expect(new Date(parsed.validFrom)).toEqual(now);
      expect(new Date(parsed.validTo)).toEqual(
        new Date("9999-12-31T23:59:59Z"),
      );
    });

    it("writes a start from 2050 on with a four-digit year", () => {
      for (
        const [now, written] of [
          ["2049-12-31T23:59:59Z", "\x17\x0d491231235959Z"],
          ["2050-01-01T00:00:00Z", "\x18\x0f20500101000000Z"],
        ] as const
      ) {
        const { certificate } = makeMachineKey("x", new Date(now));
        // The tag and the length ahead of the text say which form it is.
        expect(new TextDecoder("latin1").decode(certificate))
          .toContain(written);
        expect(new Date(new X509Certificate(certificate).validFrom))
          .toEqual(new Date(now));
      }
    });

    it("returns a private key that matches the certificate", () => {
      const key = makeMachineKey("octocat");
      const other = makeMachineKey("octocat");
      const spki = (from: Parameters<typeof createPublicKey>[0]) =>
        createPublicKey(from).export({ type: "spki", format: "pem" });
      const certified = new X509Certificate(key.certificate).publicKey
        .export({ type: "spki", format: "pem" });

      expect(createPrivateKey(key.privateKeyPem).asymmetricKeyType).toBe("rsa");
      expect(spki(key.privateKeyPem)).toBe(certified);
      expect(spki(other.privateKeyPem)).not.toBe(certified);
    });

    it("signs the certificate with the key it certifies", () => {
      const key = makeMachineKey("octocat");
      const other = makeMachineKey("octocat");
      const parsed = new X509Certificate(key.certificate);

      expect(parsed.verify(parsed.publicKey)).toBe(true);
      expect(
        parsed.verify(new X509Certificate(other.certificate).publicKey),
      ).toBe(false);
    });
  });

  describe("keyIdOf()", () => {
    it("returns the SHA-1 of the certificate in lowercase hex", () => {
      const { certificate } = makeMachineKey("octocat");
      const fingerprint = new X509Certificate(certificate).fingerprint
        .replaceAll(":", "").toLowerCase();

      expect(fingerprint).toMatch(/^[0-9a-f]{40}$/);
      expect(keyIdOf(certificate)).toBe(fingerprint);
      expect(keyIdOf((makeMachineKey("octocat")).certificate))
        .not.toBe(fingerprint);
    });
  });
});
