import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";

import rfc9964 from "../../../core/identity/tests/vectors/rfc9964-jose.json" with {
  type: "json",
};
import { joseToBeSigned, jws, readJws } from "../../src/protocol/jose.ts";

const utf8 = new TextEncoder();
const text = new TextDecoder();
const protectedHeader = "eyJhbGciOiJNTC1EU0EtNjUifQ";
const signature = new Uint8Array(3309).fill(7);
const key = new Uint8Array(1952).fill(9);
const members = jws(signature, key);

/** Returns `bytes` in base64url without padding. */
function base64url(bytes: Uint8Array) {
  return bytes.toBase64({ alphabet: "base64url", omitPadding: true });
}

/** Returns `members` with the members of `jwk` in place of its key's. */
function withKey(jwk: Record<string, unknown>) {
  return { ...members, header: { jwk: { ...members.header.jwk, ...jwk } } };
}

describe("jose", () => {
  describe("joseToBeSigned()", () => {
    it("returns the protected header, a period and the payload in base64url", () => {
      const signed = text.decode(joseToBeSigned(utf8.encode("foo")));

      expect(signed).toBe(protectedHeader + ".Zm9v");
    });

    it("returns a protected header that holds the algorithm ML-DSA-65 alone", () => {
      const [header] = text.decode(joseToBeSigned(new Uint8Array())).split(".");
      const json = Uint8Array.fromBase64(header, { alphabet: "base64url" });

      expect(text.decode(json)).toBe('{"alg":"ML-DSA-65"}');
    });

    it("returns the payload without padding, in the alphabet of `-` and `_`", () => {
      const signed = text.decode(joseToBeSigned(Uint8Array.of(0xfb, 0xff)));

      expect(signed).toBe(protectedHeader + ".-_8");
    });
  });

  describe("jws()", () => {
    it("returns the protected header, the key as a JSON Web Key in `header`, and the signature", () => {
      expect(members).toEqual({
        protected: protectedHeader,
        header: {
          jwk: { kty: "AKP", alg: "ML-DSA-65", pub: base64url(key) },
        },
        signature: base64url(signature),
      });
    });

    it("returns the key's members in the order of their names", () => {
      expect(JSON.stringify(members.header)).toMatch(
        /^\{"jwk":\{"alg":"ML-DSA-65","kty":"AKP","pub":"/,
      );
    });

    it("returns a key of 2,603 characters and a signature of 4,412", () => {
      expect(members.header.jwk.pub.length).toBe(2603);
      expect(members.signature.length).toBe(4412);
    });

    it("returns the members of the key that RFC 9964 gives as its ML-DSA-65 example", () => {
      const example = Uint8Array.fromBase64(rfc9964.jwk.pub, {
        alphabet: "base64url",
      });
      const { kty, alg, pub } = jws(signature, example).header.jwk;

      expect({ kty, alg, pub }).toEqual({
        kty: rfc9964.jwk.kty,
        alg: rfc9964.jwk.alg,
        pub: rfc9964.jwk.pub,
      });
      // The example's `kid` is the thumbprint of those members in the order
      // of their names (RFC 7638).
      const required = JSON.stringify({ alg, kty, pub });
      expect(base64url(sha256(utf8.encode(required)))).toBe(rfc9964.jwk.kid);
    });

    it("throws given a signature of another length", () => {
      expect(() => jws(new Uint8Array(3308), key)).toThrow(RangeError);
    });

    it("throws given a key of another length", () => {
      expect(() => jws(signature, new Uint8Array(1953))).toThrow(RangeError);
    });
  });

  describe("readJws()", () => {
    it("returns the signature and the key that `jws()` wrote", () => {
      expect(readJws(members)).toEqual({ signature, key });
    });

    it("returns them from members that a JSON document carried", () => {
      const carried = JSON.parse(JSON.stringify(members));

      expect(readJws(carried)).toEqual({ signature, key });
    });

    it("throws given a protected header that names another algorithm", () => {
      const other = { ...members, protected: "eyJhbGciOiJNTC1EU0EtODcifQ" };

      expect(() => readJws(other)).toThrow(TypeError);
    });

    it("throws given the protected header of RFC 9964's example, which names a `kid`", () => {
      const [header] = rfc9964.jws.split(".");

      expect(() => readJws({ ...members, protected: header })).toThrow(
        TypeError,
      );
    });

    it("throws given a key that names another algorithm", () => {
      expect(() => readJws(withKey({ alg: "ML-DSA-87" }))).toThrow(TypeError);
    });

    it("throws given a key of another type", () => {
      expect(() => readJws(withKey({ kty: "OKP" }))).toThrow(TypeError);
    });

    it("throws given a key with a `kid`", () => {
      expect(() => readJws(withKey({ kid: "signer" }))).toThrow(TypeError);
    });

    it("throws given a header with a member beside the key", () => {
      const other = {
        ...members,
        header: { ...members.header, alg: "ML-DSA-65" },
      };

      expect(() => readJws(other)).toThrow(TypeError);
    });

    it("throws given a member beside the three", () => {
      expect(() => readJws({ ...members, payload: "Zm9v" })).toThrow(
        TypeError,
      );
    });

    it("throws given a key with padding", () => {
      const pub = members.header.jwk.pub + "=";

      expect(() => readJws(withKey({ pub }))).toThrow(TypeError);
    });

    it("throws given a key with bits past its last byte", () => {
      const pub = members.header.jwk.pub.slice(0, -1) + "l";

      expect(members.header.jwk.pub.endsWith("k")).toBe(true);
      expect(() => readJws(withKey({ pub }))).toThrow(TypeError);
    });

    it("throws given a key in hexadecimal", () => {
      expect(() => readJws(withKey({ pub: key.toHex() }))).toThrow(TypeError);
    });

    it("throws given a signature as long as a key", () => {
      const other = { ...members, signature: members.header.jwk.pub };

      expect(() => readJws(other)).toThrow(TypeError);
    });

    it("throws given a signature that is not text", () => {
      expect(() => readJws({ ...members, signature: 7 })).toThrow(TypeError);
    });

    it("throws given a value that is not an object", () => {
      for (const value of [undefined, null, "text", [members]]) {
        expect(() => readJws(value)).toThrow(TypeError);
      }
    });
  });
});
