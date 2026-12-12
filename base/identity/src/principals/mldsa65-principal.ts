/**
 * ML-DSA-65 keys, their identifiers, and the derivation of their keys from a
 * seed.
 *
 * An ML-DSA-65 key is the ML-DSA-65 public key (`./mldsa65.ts`) a principal
 * signs with. Its identifier is the `did:peer:3` that names a hash of the key
 * rather than the key itself; whatever proves something as that identifier
 * carries the key beside the proof. `docs/specs/hybrid-identity.md` is the
 * format's specification, and this module implements its sections on
 * identifiers and key derivation.
 */

import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { concatBytes } from "@noble/hashes/utils.js";
import { varint } from "multiformats";
import { base58btc } from "multiformats/bases/base58";

import { encode } from "@commonfabric/text/utf8";
import { DID_PEER_3_PREFIX, type DIDPeer } from "../did.ts";
import { encodeBase58btc } from "./base58.ts";
import { MLDSA65_PUBLIC_KEY_LENGTH } from "./mldsa65.ts";

/**
 * The multicodec code `mldsa-65-pub`, which tags an ML-DSA-65 public key and,
 * as varsig names an algorithm by its key's code, the signatures it makes.
 */
export const MLDSA65_PUB_CODE = 0x1211;

/** The multihash code of SHA-256, and the length of its digest. */
const SHA2_256_CODE = 0x12;
const DIGEST_LENGTH = 32;

/** The length of a key seed: the root secret every key is derived from. */
export const SEED_LENGTH = 32;

/** The HKDF info string that derives the key-generation seed ξ. */
const MLDSA65_INFO = encode("commonfabric/identity/mldsa65");

/** The prefix of the HKDF info string that derives a child seed. */
const CHILD_INFO_PREFIX = "commonfabric/identity/derive/";

/** The prefix of the HKDF info string that derives a named secret. */
const SECRET_INFO_PREFIX = "commonfabric/identity/secret/";

/** The unsigned varint encoding of `code`, as multicodec writes it. */
export function varintBytes(code: number): Uint8Array {
  return varint.encodeTo(code, new Uint8Array(varint.encodingLength(code)));
}

const PUB_TAG = varintBytes(MLDSA65_PUB_CODE);
const MULTIHASH_TAG = Uint8Array.of(SHA2_256_CODE, DIGEST_LENGTH);

/**
 * The shape of an ML-DSA-65 identifier: `did:peer:3`, then the base58btc
 * multibase encoding of a SHA-256 multihash, which always starts `zQm` and
 * runs to 47 characters.
 */
const MLDSA65_DID_SHAPE = /^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$/;

/** Derives 32 bytes from `seed` with HKDF-SHA-256, an empty salt, and `info`. */
function expand(
  seed: Uint8Array,
  info: Uint8Array,
): Uint8Array<ArrayBuffer> {
  if (seed.length !== SEED_LENGTH) {
    throw new RangeError(
      `A seed is ${SEED_LENGTH} bytes; this one is ${seed.length}.`,
    );
  }
  return hkdf(sha256, seed, undefined, info, SEED_LENGTH);
}

/** The FIPS 204 key-generation seed ξ that an ML-DSA-65 seed derives. */
export function mldsa65XiFromSeed(seed: Uint8Array): Uint8Array {
  return expand(seed, MLDSA65_INFO);
}

/** The seed of the child that `seed` derives under `name`. */
export function childSeed(seed: Uint8Array, name: string): Uint8Array {
  return expand(seed, encode(CHILD_INFO_PREFIX + wellFormed(name, "name")));
}

/**
 * The 32-byte secret that `seed` derives under `label`, for a symmetric key
 * that only the holder of the seed can recompute.
 */
export function namedSecret(
  seed: Uint8Array,
  label: string,
): Uint8Array<ArrayBuffer> {
  return expand(seed, encode(SECRET_INFO_PREFIX + wellFormed(label, "label")));
}

/**
 * `text`, refused when it holds a lone surrogate: UTF-8 would encode that as
 * U+FFFD, so two different names or labels would derive the same value.
 */
function wellFormed(text: string, what: string): string {
  if (!text.isWellFormed()) {
    throw new RangeError(`A derivation ${what} must be well-formed Unicode.`);
  }
  return text;
}

/**
 * The identifier of `publicKey`, an ML-DSA-65 public key: the `did:peer:3` of
 * the `did:peer:2` whose one element is the key, for authentication. That is
 * `did:peer:3` followed by the base58btc multibase encoding of the SHA-256
 * multihash of `.V`, then the base58btc multibase encoding of `mldsa-65-pub`
 * and the key (the `did:peer:2` without its prefix), in UTF-8.
 *
 * Specification: https://identity.foundation/peer-did-method-spec/ (methods 2
 * and 3).
 *
 * @throws If `publicKey` is not an ML-DSA-65 public key's length.
 */
export function didOfMldsa65Key(publicKey: Uint8Array): DIDPeer {
  if (publicKey.length !== MLDSA65_PUBLIC_KEY_LENGTH) {
    throw new RangeError(
      `An ML-DSA-65 public key is ${MLDSA65_PUBLIC_KEY_LENGTH} bytes; this ` +
        `one is ${publicKey.length}.`,
    );
  }
  const peer2 = `.Vz${encodeBase58btc(concatBytes(PUB_TAG, publicKey))}`;
  const multihash = concatBytes(MULTIHASH_TAG, sha256(encode(peer2)));
  return `${DID_PEER_3_PREFIX}z${encodeBase58btc(multihash)}`;
}

/**
 * Whether `value` is the canonical spelling of an ML-DSA-65 identifier. Every
 * 32-byte digest is a possible one, so the shape decides it, and the base58btc
 * round trip that follows refuses the spellings with no canonical decoding.
 */
export function isMldsa65Did(value: unknown): value is DIDPeer {
  if (typeof value !== "string" || !MLDSA65_DID_SHAPE.test(value)) {
    return false;
  }
  try {
    const bytes = base58btc.decode(value.slice(DID_PEER_3_PREFIX.length));
    return bytes.length === MULTIHASH_TAG.length + DIGEST_LENGTH &&
      MULTIHASH_TAG.every((byte, i) => byte === bytes[i]) &&
      `${DID_PEER_3_PREFIX}${base58btc.encode(bytes)}` === value;
  } catch {
    return false;
  }
}
