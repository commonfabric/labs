import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import interactions from "../../../core/abi/vectors/interactions.json" with {
  type: "json",
};
import {
  descriptionStatement,
  openStatement,
  proveOpen,
  proveRenewal,
  renewStatement,
  SigningKey,
  verifyCose,
  verifyDescription,
  verifySignature,
  verifyWelcome,
  welcomeStatement,
} from "../../src/identity/mod.ts";
import {
  coseSign1,
  coseToBeSigned,
  decodeControl,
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

  describe("verifyWelcome()", () => {
    const server = new SigningKey(new Uint8Array(32).fill(3));
    const principal = key.did;
    const made = server.signCoseSign1(welcomeStatement(nonce, principal));

    it("returns true for a `COSE_Sign1` whose signature covers the `Sig_structure` of the statement", () => {
      expect(
        verifyWelcome(server.did, nonce, principal, server.publicKey, made),
      ).toBe(true);
    });

    it("returns false for the signature with no `COSE_Sign1` around it", () => {
      const alone = server.signCose(welcomeStatement(nonce, principal));

      expect(
        verifyWelcome(server.did, nonce, principal, server.publicKey, alone),
      ).toBe(false);
    });

    it("returns false for a signature over the statement alone", () => {
      const bare = coseSign1(server.sign(welcomeStatement(nonce, principal)));

      expect(
        verifyWelcome(server.did, nonce, principal, server.publicKey, bare),
      ).toBe(false);
    });

    it("returns false for another nonce or another principal", () => {
      const other = new Uint8Array(16).fill(9);

      expect(
        verifyWelcome(server.did, other, principal, server.publicKey, made),
      ).toBe(false);
      expect(
        verifyWelcome(server.did, nonce, server.did, server.publicKey, made),
      ).toBe(false);
    });

    it("returns false where the key is not the one the identity is derived from", () => {
      expect(verifyWelcome(key.did, nonce, principal, server.publicKey, made))
        .toBe(false);
    });

    it("returns false with no key", () => {
      expect(verifyWelcome(server.did, nonce, principal, undefined, made))
        .toBe(false);
    });

    it("returns true for the welcome of the shared interaction vectors", () => {
      const frame = interactions.accepted
        .map((entry) => Uint8Array.fromHex(entry.hex))
        .find((bytes) => bytes[5] === 15);
      const welcome = frame && decodeControl(frame);
      if (welcome?.kind !== "welcome") throw new Error("Expected a welcome");
      const clientNonce = Uint8Array.fromHex(interactions.clientNonce);

      expect(
        coseToBeSigned(welcomeStatement(clientNonce, welcome.principal))
          .toHex(),
      ).toBe(interactions.welcomeToBeSigned);
      expect(
        verifyWelcome(
          interactions.serverDid,
          clientNonce,
          welcome.principal,
          welcome.serverKey,
          welcome.serverSignature,
        ),
      ).toBe(true);
    });
  });

  describe("proveRenewal()", () => {
    it("returns a signature over the `Sig_structure` of the renewal statement", () => {
      const signature = proveRenewal(key, nonce);

      expect(verifyCose(key.publicKey, renewStatement(nonce), signature))
        .toBe(key.did);
      expect(verifySignature(key.publicKey, renewStatement(nonce), signature))
        .toBeUndefined();
    });

    it("returns a signature that does not verify over another nonce", () => {
      const signature = proveRenewal(key, nonce);
      const other = renewStatement(new Uint8Array(16).fill(9));

      expect(verifyCose(key.publicKey, other, signature)).toBeUndefined();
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
