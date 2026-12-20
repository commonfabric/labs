import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  descriptionStatement,
  openStatement,
  proveOpen,
  SigningKey,
  verifyDescription,
  verifySignature,
} from "../../src/identity/mod.ts";
import {
  coseToBeSigned,
  joseToBeSigned,
  jws,
  readCoseSign1,
} from "../../src/protocol/mod.ts";

const utf8 = new TextEncoder();
const key = new SigningKey(new Uint8Array(32).fill(1));
const nonce = Uint8Array.from({ length: 16 }, (_, i) => i);
const identity = "did:example:server";
const authority = "example.org";
const statement = openStatement(nonce, identity, authority);
const description = { identity: key.did, socket: "/ws" };

/** Returns `description` with the signature `signer` makes for `host`. */
function signed(signer = key, host = authority) {
  const signature = signer.sign(
    joseToBeSigned(descriptionStatement(host, description)),
  );
  return { ...description, ...jws(signature, signer.publicKey) };
}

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

  describe("descriptionStatement()", () => {
    it("returns the purpose, the authority and the description as JSON, with a zero byte after each of the first two", () => {
      expect(descriptionStatement("example.org", { socket: "/ws" })).toEqual(
        utf8.encode('cf-row/description-v2\0example.org\0{"socket":"/ws"}'),
      );
    });
  });

  describe("verifyDescription()", () => {
    it("returns the members of a description other than those of its signature", () => {
      expect(verifyDescription(authority, signed())).toEqual(description);
    });

    it("returns undefined for another authority", () => {
      expect(verifyDescription("example.com", signed())).toBeUndefined();
    });

    it("returns undefined where the key is not the one the identity is derived from", () => {
      const other = new SigningKey(new Uint8Array(32).fill(2));

      expect(verifyDescription(authority, signed(other))).toBeUndefined();
    });

    it("returns undefined for a member changed after signing", () => {
      const changed = { ...signed(), socket: "/other" };

      expect(verifyDescription(authority, changed)).toBeUndefined();
    });

    it("returns undefined for a signature over the statement alone", () => {
      const signature = key.sign(descriptionStatement(authority, description));
      const bare = { ...description, ...jws(signature, key.publicKey) };

      expect(verifyDescription(authority, bare)).toBeUndefined();
    });

    it("returns undefined for a key and a signature in hexadecimal members", () => {
      const signature = key.sign(descriptionStatement(authority, description));
      const earlier = {
        ...description,
        key: key.publicKey.toHex(),
        signature: signature.toHex(),
      };

      expect(verifyDescription(authority, earlier)).toBeUndefined();
    });

    it("returns undefined for a key that names another algorithm", () => {
      const { header, ...rest } = signed();
      const other = {
        ...rest,
        header: { jwk: { ...header.jwk, alg: "ML-DSA-87" } },
      };

      expect(verifyDescription(authority, other)).toBeUndefined();
    });

    it("returns undefined for a value that is not an object", () => {
      expect(verifyDescription(authority, null)).toBeUndefined();
      expect(verifyDescription(authority, "description")).toBeUndefined();
    });
  });
});
