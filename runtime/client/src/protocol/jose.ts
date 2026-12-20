/**
 * The JSON Web Signature (RFC 7515) that a JSON document of the runtime
 * carries, and the JSON Web Key (RFC 7517) of its signer.
 *
 * A document holds the members of the flattened JSON serialization beside its
 * own: `protected`, `header` and `signature`. The payload is detached
 * (RFC 7515, Appendix F): each document says which bytes its signature
 * covers, and a reader rebuilds them. The protected header holds the
 * algorithm alone, ML-DSA-65 (RFC 9964), so the signed bytes name it. The
 * signer's key is the `jwk` member of `header`, which the signature does not
 * cover, with its required members alone.
 *
 * A reader here accepts base64url only without padding and with no bits past
 * the last byte, and a protected header only as this module spells it, so a
 * signature has one sequence of characters.
 */

import type { Bytes } from "./binary.ts";

const signatureBytes = 3309;
const keyBytes = 1952;
const utf8 = new TextEncoder();

/** `{"alg":"ML-DSA-65"}` in base64url. */
const protectedHeader = "eyJhbGciOiJNTC1EU0EtNjUifQ";

/** The `kty` of an ML-DSA key (RFC 9964). */
const keyType = "AKP";

/** The `alg` of ML-DSA-65 (RFC 9964). */
const algorithm = "ML-DSA-65";

/** The members of a document's signature. */
export type Jws = {
  /** The header the signature covers, which names the algorithm. */
  readonly protected: string;

  /** The header the signature does not cover, which holds the signer's key. */
  readonly header: {
    readonly jwk: {
      readonly alg: string;
      readonly kty: string;
      readonly pub: string;
    };
  };

  /** The signature alone, in base64url. */
  readonly signature: string;
};

function base64url(bytes: Uint8Array) {
  return bytes.toBase64({ alphabet: "base64url", omitPadding: true });
}

function fixed(bytes: Uint8Array, length: number, what: string) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== length) {
    throw new RangeError(`Invalid ${what} length`);
  }
  return bytes;
}

/** Returns the `length` bytes that `text` spells as `base64url()` does. */
function read(text: unknown, length: number): Bytes {
  if (typeof text === "string") {
    try {
      const bytes = Uint8Array.fromBase64(text, { alphabet: "base64url" });
      if (bytes.length === length && base64url(bytes) === text) return bytes;
    } catch {
      // Refused below, as text that spells the bytes another way is.
    }
  }
  throw new TypeError("Invalid JSON Web Signature");
}

/** Returns the members of `value`, which has to hold exactly `names`. */
function members(value: unknown, names: readonly string[]) {
  if (
    typeof value !== "object" || value === null || Array.isArray(value) ||
    Object.keys(value).length !== names.length ||
    names.some((name) => !Object.hasOwn(value, name))
  ) throw new TypeError("Invalid JSON Web Signature");
  return value as Record<string, unknown>;
}

/**
 * Returns the JWS Signing Input of `payload` under the protected header,
 * which is what the signature covers.
 */
export function joseToBeSigned(payload: Uint8Array): Bytes {
  return utf8.encode(protectedHeader + "." + base64url(payload));
}

/**
 * Writes the members a document carries for `signature`, which `key` made,
 * with the key's members in the order of their names.
 *
 * @throws {RangeError} If `signature` is not as long as an ML-DSA-65
 *   signature, or `key` as an ML-DSA-65 public key.
 */
export function jws(signature: Uint8Array, key: Uint8Array): Jws {
  return {
    protected: protectedHeader,
    header: {
      jwk: {
        alg: algorithm,
        kty: keyType,
        pub: base64url(fixed(key, keyBytes, "key")),
      },
    },
    signature: base64url(fixed(signature, signatureBytes, "signature")),
  };
}

/**
 * Returns the signature and the key of exactly what `jws()` writes.
 *
 * @throws {TypeError} For any other value, which includes a header or a key
 *   that names another algorithm and a key with a member of its own.
 */
export function readJws(
  value: unknown,
): { readonly signature: Bytes; readonly key: Bytes } {
  const { protected: covered, header, signature } = members(value, [
    "protected",
    "header",
    "signature",
  ]);
  const { kty, alg, pub } = members(members(header, ["jwk"]).jwk, [
    "kty",
    "alg",
    "pub",
  ]);
  if (covered !== protectedHeader || kty !== keyType || alg !== algorithm) {
    throw new TypeError("Invalid JSON Web Signature");
  }
  return {
    signature: read(signature, signatureBytes),
    key: read(pub, keyBytes),
  };
}
