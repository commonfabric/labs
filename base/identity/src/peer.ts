/**
 * The identifier of an ML-DSA-65 principal or space: a `did:peer:3` naming the
 * SHA-256 digest of the key (`docs/specs/hybrid-identity.md`, "Identifiers").
 * This module loads no key material.
 */

import { base58btc } from "multiformats/bases/base58";

import type { DIDPeer } from "./did.ts";

const peer3 = "did:peer:3";

/** Formats the compact principal digest as a canonical peer method 3 DID. */
export function didFromDigest(digest: Uint8Array): DIDPeer {
  if (digest.length !== 32) {
    throw new RangeError("Invalid principal digest length");
  }
  return `${peer3}${base58btc.encode(Uint8Array.of(0x12, 0x20, ...digest))}`;
}

/** Returns the digest only for a canonical ML-DSA-65 principal or space. */
export function parseDid(did: string): Uint8Array<ArrayBuffer> | undefined {
  if (
    typeof did !== "string" || did.length !== 57 ||
    !/^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$/.test(did)
  ) return;
  const hash = base58btc.decode(did.slice(peer3.length));
  if (hash.length !== 34 || hash[0] !== 0x12 || hash[1] !== 0x20) return;
  const digest = hash.slice(2);
  if (didFromDigest(digest) === did) return digest;
}

/**
 * Whether `value` is the canonical DID of a principal, which is the only kind
 * of DID a principal or a space has. Ask this wherever a value must be a
 * principal's DID.
 */
export function isPrincipalDID(value: unknown): value is DIDPeer {
  return typeof value === "string" && parseDid(value) !== undefined;
}
