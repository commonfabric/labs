/**
 * ML-DSA-65 principals and spaces share one identifier format.
 * RULING-PENDING(IDENT-1) RULING-PENDING(IDENT-2) RULING-PENDING(IDENT-23)
 */

import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 as hkdfHash } from "@noble/hashes/sha2.js";
import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";
import { base58btc } from "multiformats/bases/base58";

import { sha256 } from "@commonfabric/content-hash";

const utf8 = new TextEncoder();
const domain = "commonfabric/identity/";
const reserved = utf8.encode(domain);
const keyLength = 1952;
const peer2 = "did:peer:2";
const peer3 = "did:peer:3";

/** Byte length of a public key followed by a pure ML-DSA-65 signature. */
export const PRINCIPAL_SIGNATURE_LENGTH = keyLength + 3309;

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

/** Formats the compact principal digest as a canonical peer method 3 DID. */
export function didFromDigest(digest: Uint8Array) {
  if (digest.length !== 32) {
    throw new RangeError("Invalid principal digest length");
  }
  return peer3 + base58btc.encode(Uint8Array.of(0x12, 0x20, ...digest));
}

/** Returns the digest only for a canonical ML-DSA-65 principal or space. */
export function parseDid(did: string) {
  if (
    typeof did !== "string" || did.length !== 57 ||
    !/^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$/.test(did)
  ) return;
  const hash = base58btc.decode(did.slice(peer3.length));
  if (hash.length !== 34 || hash[0] !== 0x12 || hash[1] !== 0x20) return;
  const digest = hash.slice(2);
  if (didFromDigest(digest) === did) return digest;
}

/** Computes the identifier from the peer method 2 suffix beginning with .V. */
export function didFromPublicKey(publicKey: Uint8Array) {
  return didFromDigest(
    sha256(utf8.encode(didPeer2(publicKey).slice(peer2.length))),
  );
}

function isStatement(payload: Uint8Array) {
  return reserved.every((byte, index) => payload[index] === byte);
}

/** Holds a session signer with its DID fixed as the FIPS 204 context. */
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

  /** Canonical signing key identifier. */
  get did() {
    return this.#did;
  }

  /** Signs a payload with fresh randomness unless reproducible bytes are required. */
  sign(payload: Uint8Array, deterministic = false) {
    if (isStatement(payload)) throw new Error("Unsupported identity statement");
    const signature = ml_dsa65.sign(payload, this.#secret, {
      context: utf8.encode(this.#did),
      extraEntropy: deterministic ? false : undefined,
    });
    const proof = new Uint8Array(PRINCIPAL_SIGNATURE_LENGTH);
    proof.set(this.#public);
    proof.set(signature, keyLength);
    return proof;
  }
}

/** Checks the exact proof form, key identifier, payload and principal context. */
export function verifyPrincipalSignature(
  did: string,
  payload: Uint8Array,
  proof: Uint8Array,
) {
  if (
    proof.length !== PRINCIPAL_SIGNATURE_LENGTH || !parseDid(did) ||
    isStatement(payload)
  ) return false;
  const key = proof.subarray(0, keyLength);
  return didFromPublicKey(key) === did &&
    ml_dsa65.verify(proof.subarray(keyLength), payload, key, {
      context: utf8.encode(did),
    });
}
