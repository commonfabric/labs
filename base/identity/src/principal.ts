/**
 * ML-DSA-65 principals: the keys a seed derives, the identifier that names a
 * key, and the signatures made and checked with that key.
 * `docs/specs/hybrid-identity.md` specifies all three.
 * RULING-PENDING(IDENT-1) RULING-PENDING(IDENT-2) RULING-PENDING(IDENT-23)
 */

import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 as hkdfHash } from "@noble/hashes/sha2.js";
import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

import { sha256 } from "@commonfabric/content-hash";

import { encodeBase58btc } from "./base58.ts";
import {
  coseKey,
  coseSign1,
  coseToBeSigned,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
} from "./cose.ts";
import type { DIDPeer } from "./did.ts";
import { didFromDigest } from "./peer.ts";

export { didFromDigest, isPrincipalDID, parseDid } from "./peer.ts";
export { PUBLIC_KEY_LENGTH, SIGNATURE_LENGTH };

const utf8 = new TextEncoder();
const domain = "commonfabric/identity/";
const reserved = utf8.encode(domain);
const peer2 = "did:peer:2";

/** The length of a seed, the secret every key and identity derives from. */
export const SEED_LENGTH = 32;

/**
 * The length of a principal signature in the form of the hybrid identity
 * specification: the public key, then a signature made in the context of the
 * key's identifier.
 */
export const HYBRID_SIGNATURE_LENGTH = PUBLIC_KEY_LENGTH + SIGNATURE_LENGTH;

/** The varint of the multicodec code `mldsa-65-pub`, 0x1211. */
const MLDSA65_PUB_TAG = Uint8Array.of(0x91, 0x24);

/**
 * Returns the varint of the multicodec code `mldsa-65-pub`, 0x1211, freshly
 * copied: the tag a `did:peer:2` puts before an ML-DSA-65 key, and the code by
 * which varsig names ML-DSA-65.
 */
export function mldsa65PubTag(): Uint8Array<ArrayBuffer> {
  return MLDSA65_PUB_TAG.slice();
}

/**
 * Derives 32 bytes from `seed` for `purpose`, with HKDF-SHA-256 and an empty
 * salt. A purpose holding a lone surrogate is refused, since UTF-8 encodes
 * every lone surrogate as U+FFFD and two purposes would derive one value.
 */
function derive(seed: Uint8Array, purpose: string): Uint8Array<ArrayBuffer> {
  if (seed.length !== SEED_LENGTH) {
    throw new RangeError(`Expected a ${SEED_LENGTH}-byte identity seed`);
  }
  if (!purpose.isWellFormed()) {
    throw new RangeError("A derivation name must be well-formed Unicode");
  }
  return hkdf(hkdfHash, seed, undefined, utf8.encode(domain + purpose), 32);
}

/** Derives the FIPS 204 key generation seed. */
export function deriveXi(seed: Uint8Array): Uint8Array<ArrayBuffer> {
  return derive(seed, "mldsa65");
}

/** Derives a child identity seed for a UTF-8 name. */
export function deriveChildSeed(
  seed: Uint8Array,
  name: string,
): Uint8Array<ArrayBuffer> {
  return derive(seed, "derive/" + name);
}

/** Derives a secret for a UTF-8 label. */
export function deriveSecret(
  seed: Uint8Array,
  label: string,
): Uint8Array<ArrayBuffer> {
  return derive(seed, "secret/" + label);
}

/** Returns the peer method 2 identifier with a single authentication key. */
export function didPeer2(publicKey: Uint8Array): string {
  if (publicKey.length !== PUBLIC_KEY_LENGTH) {
    throw new RangeError("Invalid ML-DSA-65 public key length");
  }
  const tagged = new Uint8Array(MLDSA65_PUB_TAG.length + PUBLIC_KEY_LENGTH);
  tagged.set(MLDSA65_PUB_TAG);
  tagged.set(publicKey, MLDSA65_PUB_TAG.length);
  return peer2 + ".Vz" + encodeBase58btc(tagged);
}

/** Computes the identifier from the peer method 2 suffix beginning with .V. */
export function didFromPublicKey(publicKey: Uint8Array): DIDPeer {
  return didFromDigest(
    sha256(utf8.encode(didPeer2(publicKey).slice(peer2.length))),
  );
}

/**
 * Computes the identifier of the signing key that `seed` expands to. The
 * signing key is overwritten before this returns, and `seed` is unchanged.
 */
export function didFromSeed(seed: Uint8Array): DIDPeer {
  const xi = deriveXi(seed);
  const { secretKey, publicKey } = ml_dsa65.keygen(xi);
  xi.fill(0);
  secretKey.fill(0);
  return didFromPublicKey(publicKey);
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
export function keyThumbprint(publicKey: Uint8Array): Uint8Array<ArrayBuffer> {
  return new Uint8Array(sha256(coseKey(publicKey)));
}

/** Whether `payload` begins with the reserved `commonfabric/identity/`. */
function isStatement(payload: Uint8Array) {
  return reserved.every((byte, index) => payload[index] === byte);
}

/**
 * Returns the bytes a `COSE_Sign1` signature over `statement` covers.
 *
 * @throws {Error} For a statement in the reserved namespace. The
 *   `Sig_structure` around the statement would otherwise hide its first bytes
 *   from the check a signer makes.
 */
export function coseSigningInput(
  statement: Uint8Array,
): Uint8Array<ArrayBuffer> {
  if (isStatement(statement)) {
    throw new Error("Unsupported identity statement");
  }
  return coseToBeSigned(statement);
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
  readonly #did: DIDPeer;

  /** Expands a local identity seed or generates a fresh one. */
  constructor(seed = crypto.getRandomValues(new Uint8Array(SEED_LENGTH))) {
    const { secretKey, publicKey } = ml_dsa65.keygen(deriveXi(seed));
    this.#secret = secretKey;
    this.#public = publicKey;
    this.#did = didFromPublicKey(publicKey);
  }

  /** A caller may retain the public key without retaining the signing capability. */
  get publicKey(): Uint8Array<ArrayBuffer> {
    return this.#public.slice();
  }

  /** Canonical signing key identifier. */
  get did(): DIDPeer {
    return this.#did;
  }

  /**
   * Signs a payload with fresh randomness unless reproducible bytes are
   * required. Returns the signature alone: a message carries the key apart
   * from it.
   *
   * @throws {Error} For a payload in the reserved `commonfabric/identity/`
   *   namespace.
   */
  sign(payload: Uint8Array, deterministic = false): Uint8Array<ArrayBuffer> {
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
   *   does.
   */
  signCose(
    statement: Uint8Array,
    deterministic = false,
  ): Uint8Array<ArrayBuffer> {
    return this.sign(coseSigningInput(statement), deterministic);
  }

  /**
   * Signs `statement` and returns the tagged `COSE_Sign1` with a detached
   * payload.
   */
  signCoseSign1(statement: Uint8Array): Uint8Array<ArrayBuffer> {
    return coseSign1(this.signCose(statement));
  }

  /**
   * Signs `payload` in the form of the hybrid identity specification's
   * principal signature: the public key, then a signature made in the FIPS
   * 204 context of this key's identifier. No statement of the row protocol is
   * signed this way; `verifyHybridSignature()` checks it.
   *
   * @throws {Error} For a payload in the reserved namespace, as `sign()` does.
   */
  signHybrid(
    payload: Uint8Array,
    deterministic = false,
  ): Uint8Array<ArrayBuffer> {
    if (isStatement(payload)) throw new Error("Unsupported identity statement");
    const proof = new Uint8Array(HYBRID_SIGNATURE_LENGTH);
    proof.set(this.#public);
    proof.set(
      ml_dsa65.sign(payload, this.#secret, {
        context: utf8.encode(this.#did),
        extraEntropy: deterministic ? false : undefined,
      }),
      PUBLIC_KEY_LENGTH,
    );
    return proof;
  }
}

/**
 * Checks a signature made in the FIPS 204 context of the signer's identifier,
 * with the signer's key apart from it. A record of the earlier version of a
 * format was signed that way, and a reader uses this for one that a server
 * serves from its store.
 *
 * @returns Whether `key` is the key `did` is derived from and the signature
 *   verifies in that context.
 */
export function verifyEarlierSignature(
  did: string,
  key: Uint8Array,
  payload: Uint8Array,
  signature: Uint8Array,
): boolean {
  return key.length === PUBLIC_KEY_LENGTH &&
    signature.length === SIGNATURE_LENGTH && !isStatement(payload) &&
    didFromPublicKey(key) === did &&
    ml_dsa65.verify(signature, payload, key, { context: utf8.encode(did) });
}

/**
 * Checks a principal signature in the form of the hybrid identity
 * specification, as `SigningKey.signHybrid()` makes it, as `did`'s.
 */
export function verifyHybridSignature(
  did: string,
  payload: Uint8Array,
  proof: Uint8Array,
): boolean {
  return proof.length === HYBRID_SIGNATURE_LENGTH &&
    verifyEarlierSignature(
      did,
      proof.subarray(0, PUBLIC_KEY_LENGTH),
      payload,
      proof.subarray(PUBLIC_KEY_LENGTH),
    );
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
): DIDPeer | undefined {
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
): DIDPeer | undefined {
  if (
    key.length !== PUBLIC_KEY_LENGTH || signature.length !== SIGNATURE_LENGTH ||
    isStatement(payload)
  ) return;
  if (ml_dsa65.verify(signature, payload, key)) return didFromPublicKey(key);
}
