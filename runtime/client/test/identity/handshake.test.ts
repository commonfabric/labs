import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  openStatement,
  proveOpen,
  SigningKey,
  verifySignature,
} from "../../src/identity/mod.ts";
import { coseToBeSigned, readCoseSign1 } from "../../src/protocol/mod.ts";

const utf8 = new TextEncoder();
const key = new SigningKey(new Uint8Array(32).fill(1));
const nonce = Uint8Array.from({ length: 16 }, (_, i) => i);
const identity = "did:example:server";
const authority = "example.org";
const statement = openStatement(nonce, identity, authority);

describe("handshake", () => {
  describe("openStatement()", () => {
    it("returns the purpose, the nonce, the identity and the authority in that order", () => {
      expect(statement).toEqual(
        Uint8Array.of(
          ...utf8.encode("cf-row/open-v2\0"),
          ...nonce,
          ...utf8.encode("did:example:serverexample.org"),
        ),
      );
    });
  });

  describe("proveOpen()", () => {
    it("returns a `COSE_Sign1` whose signature covers the `Sig_structure` of the statement", () => {
      const signature = readCoseSign1(
        proveOpen(key, { nonce, identity }, authority),
      );

      expect(
        verifySignature(key.publicKey, coseToBeSigned(statement), signature),
      )
        .toBe(key.did);
      expect(verifySignature(key.publicKey, statement, signature))
        .toBeUndefined();
    });

    it("returns a signature that does not verify over another authority", () => {
      const signature = readCoseSign1(
        proveOpen(key, { nonce, identity }, authority),
      );
      const other = openStatement(nonce, identity, "example.com");

      expect(verifySignature(key.publicKey, coseToBeSigned(other), signature))
        .toBeUndefined();
    });

    it("returns a signature that does not verify with another key", () => {
      const signature = readCoseSign1(
        proveOpen(key, { nonce, identity }, authority),
      );
      const other = new SigningKey(new Uint8Array(32).fill(2));

      expect(
        verifySignature(other.publicKey, coseToBeSigned(statement), signature),
      ).toBeUndefined();
    });
  });
});
