import { expect } from "@std/expect";
import { decodeBase64 } from "@std/encoding/base64";
// deno-lint-ignore no-external-import
import {
  createPrivateKey,
  createPublicKey,
  X509Certificate,
} from "node:crypto";

import { describe, it } from "@commonfabric/test-support/test";
import { keyIdOf, makeMachineKey, pemOf } from "./test-records-certificate.ts";

/**
 * A certificate uploaded to Google, which named the key it certifies
 * 7705fc9b3971932f4a7cfd8d3bcd83c1e45dbe3a.
 */
const UPLOADED = decodeBase64(
  "MIICqjCCAZKgAwIBAgIQAWcC2kDQN7we7J37maWoczANBgkqhkiG9w0BAQsFADAQMQ4wDA" +
    "YDVQQDDAVoaXhpZTAgFw0yNjEyMTUxODE1NDJaGA85OTk5MTIzMTIzNTk1OVowEDEOMAwG" +
    "A1UEAwwFaGl4aWUwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQCuXK7IO85398" +
    "EWP2gAo6YUbJYVgooMZfMW4dj0VfbdFx/tH0dz960+mvNLyd0G8Cp5NgX2TWSTAgD4/A0R" +
    "IxBsHiBmrn3+kH+nLgDpnDLV6e1SE8i4gFcuP0D/fZnp5wyUBsIS7uzlD4SFtaNiryFUB6" +
    "M4taPH0VvIwzGIVgEUTlF9i9cuwibwvYAiiBcTHnCiRCnca5XrHm9GxkJ6TT+jFKw5PPK9" +
    "0dkj9ZN95L2xu5p8qPjXEFLT/kmPl00Fuca+HN9aRr4jRr4F6LrQHJtYbxN1md0mpYD5Pc" +
    "F/+TDN+OKVcanQ6hjqlVhIJi9au8iBbBeDp5Dh75BPl2qRpGwZAgMBAAEwDQYJKoZIhvcN" +
    "AQELBQADggEBAEe6MpriN9bTeiCRwcboU00cqM9++nEpqQr0DOcCb1PrMFWR7Ol70ao9fB" +
    "dJ4Pf3tarSzYTO2qBsAlAwdtrCRPggEtHqh3YhlBQ6TPPkxr8NS2fB/cMuIQvMrbZXClPv" +
    "85qtCy6B46i+dlTROBSZvibTtPS1aEFYRQT9jbfVK1GAk4vW1xDAvMuDhPvs3ASDR1c/oW" +
    "Nd/ujCWpHv0MA8c3vC+96B8uz/n2pl/1JAebbJh7BUJBFl2Qm69gqkAEsWW9YfS/AJAABv" +
    "iJoIBVNc1c9JGi5kL4Q/0KBshxOhVlRcuyJWB+Bh6Q1OXDnou6eGQVdiEvHbDpr9ggLIPv" +
    "L8oNw=",
);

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
    it("returns the id Google gave the key that certificate was uploaded as", () => {
      expect(keyIdOf(UPLOADED)).toBe(
        "7705fc9b3971932f4a7cfd8d3bcd83c1e45dbe3a",
      );
      expect(keyIdOf(makeMachineKey("octocat").certificate))
        .not.toBe("7705fc9b3971932f4a7cfd8d3bcd83c1e45dbe3a");
    });
  });

  describe("pemOf()", () => {
    it("writes the certificate as the X.509 parser does", () => {
      const pem = pemOf(UPLOADED);
      expect(pem).toBe(new X509Certificate(UPLOADED).toString());
      expect(pem.split("\n").every((line) => line.length <= 64)).toBe(true);
    });
  });
});
