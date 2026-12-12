/**
 * Whether a string names a principal: an ML-DSA-65 identifier, which is a
 * `did:peer:3`, or an Ed25519 `did:key`, the two kinds
 * `docs/specs/hybrid-identity.md` defines. These are the predicates to ask
 * wherever a value must be a principal's DID, a space's included, since a space
 * is named by the principal that created it.
 */

import { hasEd25519DIDShape, isCanonicalEd25519DID } from "./ed25519/utils.ts";
import { isMldsa65Did } from "./principals/mldsa65-principal.ts";
import type { PrincipalDID } from "./did.ts";

/**
 * Whether `value` is the canonical DID of a principal: an ML-DSA-65 identifier,
 * or the canonical `did:key` of an Ed25519 public key outside the small-order
 * subgroup.
 */
export function isPrincipalDID(value: unknown): value is PrincipalDID {
  return isMldsa65Did(value) || isCanonicalEd25519DID(value);
}

/**
 * Whether `value` has the shape of a principal's DID, without decoding an
 * Ed25519 point. A string of this shape may still name no Ed25519 key, so it
 * suits a check run often, where {@link isPrincipalDID} runs before anything is
 * created for it.
 */
export function hasPrincipalDIDShape(value: unknown): value is PrincipalDID {
  return isMldsa65Did(value) || hasEd25519DIDShape(value);
}
