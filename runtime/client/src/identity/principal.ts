/**
 * ML-DSA-65 principals and spaces share one identifier format.
 * RULING-PENDING(IDENT-1) RULING-PENDING(IDENT-2) RULING-PENDING(IDENT-23)
 */

import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 as hkdfHash } from "@noble/hashes/sha2.js";
import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

import { sha256 } from "@commonfabric/content-hash";

import { didFromDigest, parseDid } from "@commonfabric/identity/peer";

import {
  coseKey,
  coseSign1,
  coseToBeSigned,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
} from "../protocol/cose.ts";

export { didFromDigest, parseDid };

const utf8 = new TextEncoder();
const domain = "commonfabric/identity/";
const reserved = utf8.encode(domain);
const peer2 = "did:peer:2";

export { PUBLIC_KEY_LENGTH, SIGNATURE_LENGTH };

const keyLength = PUBLIC_KEY_LENGTH;

function derive(seed: Uint8Array, purpose: string) {
  if (seed.length !== 32) {
    throw new RangeError("Expected a 32-byte identity seed");
  }
  return hkdf(
    hkdfHash,
    seed,
    new Uint8Array(),
    utf8.encode(domain + purpose),
    32,
  );
}

/** Derives the FIPS 204 key generation seed. */
export function deriveXi(seed: Uint8Array) {
  return derive(seed, "mldsa65");
}

/** Derives a child identity seed for a UTF-8 name. */
export function deriveChildSeed(seed: Uint8Array, name: string) {
  return derive(seed, "derive/" + name);
}

/** Derives a secret for a UTF-8 label. */
export function deriveSecret(seed: Uint8Array, label: string) {
  return derive(seed, "secret/" + label);
}

const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

// Split the 1,954-byte integer by powers of 58^9. Each leaf fits exactly
// in a JavaScript number, and only the leading block can omit padding.
const powers = [58n ** 9n];
while (powers[powers.length - 1] < 1n << BigInt(8 * (keyLength + 2))) {
  powers.push(powers[powers.length - 1] ** 2n);
}

function digits(value: bigint, level: number): string {
  if (level === 0) {
    let n = Number(value);
    let result = "";
    for (let i = 0; i < 9; i++) {
      result = alphabet[n % 58] + result;
      n = Math.floor(n / 58);
    }
    return result;
  }
  const divisor = powers[level - 1];
  return digits(value / divisor, level - 1) +
    digits(value % divisor, level - 1);
}

/** Returns the peer method 2 identifier with a single authentication key. */
export function didPeer2(publicKey: Uint8Array) {
  if (publicKey.length !== keyLength) {
    throw new RangeError("Invalid ML-DSA-65 public key length");
  }
  const tagged = BigInt("0x9124" + publicKey.toHex());
  return peer2 + ".Vz" + digits(tagged, powers.length - 1).replace(/^1+/, "");
}

/** Computes the identifier from the peer method 2 suffix beginning with .V. */
export function didFromPublicKey(publicKey: Uint8Array) {
  return didFromDigest(
    sha256(utf8.encode(didPeer2(publicKey).slice(peer2.length))),
  );
}

/**
 * Returns the thumbprint of `publicKey` (RFC 9679): the SHA-256 digest of its
 * `COSE_Key` with the required members alone. It names a key where a message
 * refers to one without carrying it. A principal's identifier is a different
 * digest of the same key, which `didFromPublicKey()` returns.
 *
 * @throws {RangeError} If `publicKey` is not as long as an ML-DSA-65 public
 *   key.
 */
export function keyThumbprint(publicKey: Uint8Array) {
  return new Uint8Array(sha256(coseKey(publicKey)));
}

function isStatement(payload: Uint8Array) {
  return reserved.every((byte, index) => payload[index] === byte);
}

/**
 * Holds a signing key and the identifier derived from its public key. Every
 * statement of the row protocol is signed under the empty FIPS 204 context:
 * the algorithm binds a signature to the key that made it, and a verifier
 * derives the signer's identifier from that key.
 */
export class SigningKey {
  readonly #secret: Uint8Array;
  readonly #public: Uint8Array;
  readonly #did: string;

  /** Expands a local identity seed or generates a fresh one. */
  constructor(seed = crypto.getRandomValues(new Uint8Array(32))) {
    const { secretKey, publicKey } = ml_dsa65.keygen(deriveXi(seed));
    this.#secret = secretKey;
    this.#public = publicKey;
    this.#did = didFromPublicKey(publicKey);
  }

  /** A caller may retain the public key without retaining the signing capability. */
  get publicKey() {
    return this.#public.slice();
  }

  /** Canonical signing key identifier. */
  get did() {
    return this.#did;
  }

  /**
   * Signs a payload with fresh randomness unless reproducible bytes are
   * required. Returns the signature alone: a message carries the key apart
   * from it.
   */
  sign(payload: Uint8Array, deterministic = false) {
    if (isStatement(payload)) throw new Error("Unsupported identity statement");
    return ml_dsa65.sign(payload, this.#secret, {
      extraEntropy: deterministic ? false : undefined,
    });
  }
  /**
   * Signs `statement` as a `COSE_Sign1` does: the signature covers the
   * `Sig_structure` of a `COSE_Sign1` whose payload is `statement`, so what is
   * signed names the algorithm. Returns the signature alone, which
   * `verifyCose()` checks. Every statement of the row protocol that is not a
   * JSON document is signed this way, whether the `COSE_Sign1` travels with
   * it or not.
   *
   * @throws {Error} For a statement in the reserved namespace, as `sign()`
   *   does. The `Sig_structure` around the statement would otherwise hide
   *   its first bytes from that check.
   */
  signCose(statement: Uint8Array, deterministic = false) {
    if (isStatement(statement)) {
      throw new Error("Unsupported identity statement");
    }
    return this.sign(coseToBeSigned(statement), deterministic);
  }

  /**
   * Signs `statement` and returns the tagged `COSE_Sign1` with a detached
   * payload.
   */
  signCoseSign1(statement: Uint8Array) {
    return coseSign1(this.signCose(statement));
  }
}

/**
 * Checks a signature of the earlier version of a record's format, which was
 * made in the FIPS 204 context of the signer's identifier. No statement this
 * client makes is signed that way. A reader uses this for a record that a
 * server serves from its store.
 *
 * @returns Whether `key` is the key `did` is derived from and the signature
 *   verifies in that context.
 */
export function verifyEarlierSignature(
  did: string,
  key: Uint8Array,
  payload: Uint8Array,
  signature: Uint8Array,
) {
  return key.length === keyLength && signature.length === SIGNATURE_LENGTH &&
    !isStatement(payload) && didFromPublicKey(key) === did &&
    ml_dsa65.verify(signature, payload, key, { context: utf8.encode(did) });
}

/**
 * Checks what `SigningKey.signCose()` made: a signature over the
 * `Sig_structure` of a `COSE_Sign1` whose payload is `statement`.
 *
 * @returns The key's identifier, or `undefined` when the check fails or the
 *   statement is in the reserved namespace.
 */
export function verifyCose(
  key: Uint8Array,
  statement: Uint8Array,
  signature: Uint8Array,
) {
  if (isStatement(statement)) return undefined;
  return verifySignature(key, coseToBeSigned(statement), signature);
}

/**
 * Checks a raw signature against a public key that travels apart from it.
 *
 * @returns The key's identifier, or `undefined` when the check fails.
 */
export function verifySignature(
  key: Uint8Array,
  payload: Uint8Array,
  signature: Uint8Array,
) {
  if (
    key.length !== keyLength || signature.length !== SIGNATURE_LENGTH ||
    isStatement(payload)
  ) return;
  if (ml_dsa65.verify(signature, payload, key)) return didFromPublicKey(key);
}
