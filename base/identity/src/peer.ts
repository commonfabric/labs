/** Canonical compact ML-DSA-65 identifiers for principals and spaces. */

import { base58btc } from "multiformats/bases/base58";

const peer3 = "did:peer:3";

/** Formats the compact principal digest as a canonical peer method 3 DID. */
export function didFromDigest(digest: Uint8Array) {
  if (digest.length !== 32) {
    throw new RangeError("Invalid principal digest length");
  }
  return peer3 + base58btc.encode(new Uint8Array([0x12, 0x20, ...digest]));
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
