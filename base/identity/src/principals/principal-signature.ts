/**
 * Principal signatures: the bytes that prove a principal signed a payload,
 * for each kind of principal there is. `docs/specs/hybrid-identity.md` is the
 * specification.
 *
 * A principal is named by a DID of one of two kinds:
 *
 * - An ML-DSA-65 identifier, a `did:peer:3` (`./mldsa65-principal.ts`). Its
 *   signature is
 *   the ML-DSA-65 key followed by an ML-DSA-65 signature over the payload.
 * - An Ed25519 `did:key`, the kind every principal had before ML-DSA-65 keys.
 *   Its signature is either a bare Ed25519 signature, or, once the principal
 * has bound an ML-DSA-65 key, the ML-DSA-65 key, an ML-DSA-65 signature over
 * the payload,
 *   and the Ed25519 signature of the binding statement that names the ML-DSA-65
 *   key.
 *
 * Every ML-DSA-65 signature here is made with the principal's DID as its
 * context, so a signature made as one principal does not verify as another
 * that shares its ML-DSA-65 key.
 *
 * Verifying here decides only what the bytes prove. Whether a bare Ed25519
 * signature still counts, and whether a binding counts, is a matter of when
 * the verifier saw it, which {@link verifyPrincipalSignature}'s caller decides
 * from the result.
 */

import { concatBytes } from "@noble/hashes/utils.js";

import { encode } from "@commonfabric/text/utf8";
import type { DIDKey, PrincipalDID } from "../did.ts";
import type { SignatureKind } from "../interface.ts";
import { didToBytes, isCanonicalEd25519DID } from "../ed25519/utils.ts";
import { verifyEd25519Strict } from "./ed25519-strict.ts";
import { didOfMldsa65Key, isMldsa65Did } from "./mldsa65-principal.ts";
import {
  MLDSA65_PUBLIC_KEY_LENGTH,
  MLDSA65_SIGNATURE_LENGTH,
  type Mldsa65SigningKey,
  verifyMldsa65,
} from "./mldsa65.ts";

/** The length of a bare Ed25519 signature. */
export const ED25519_SIGNATURE_LENGTH = 64;

/** The length of an ML-DSA-65 principal's signature: ML-DSA-65 key, then signature. */
export const MLDSA65_PRINCIPAL_SIGNATURE_LENGTH = MLDSA65_PUBLIC_KEY_LENGTH +
  MLDSA65_SIGNATURE_LENGTH;

/**
 * The length of a bound Ed25519 principal's signature: ML-DSA-65 key, ML-DSA-65
 * signature, then the Ed25519 signature of the binding statement.
 */
export const BOUND_SIGNATURE_LENGTH = MLDSA65_PRINCIPAL_SIGNATURE_LENGTH +
  ED25519_SIGNATURE_LENGTH;

/** The first line of every binding statement. */
const BINDING_STATEMENT_HEADER = "commonfabric/identity/binding\n";

/** The prefix only an identity statement, binding or replacement, begins with. */
const IDENTITY_STATEMENT_PREFIX = encode("commonfabric/identity/");

/**
 * Whether `payload` begins as an identity statement does: a binding statement
 * or a binding replacement statement, which nothing but the principal's own
 * deliberate statement may.
 */
export function isIdentityStatement(payload: Uint8Array): boolean {
  return payload.length >= IDENTITY_STATEMENT_PREFIX.length &&
    IDENTITY_STATEMENT_PREFIX.every((byte, i) => byte === payload[i]);
}

/**
 * The binding statement that an Ed25519 principal `legacy` signs to hand its
 * authority to the ML-DSA-65 key `mldsa65Did` names: the header line, `legacy`,
 * a line feed, then `mldsa65Did`, in UTF-8.
 */
export function bindingStatement(
  legacy: DIDKey,
  mldsa65Did: PrincipalDID,
): Uint8Array {
  return encode(`${BINDING_STATEMENT_HEADER}${legacy}\n${mldsa65Did}`);
}

/**
 * The statement in which the Ed25519 principal `legacy` replaces its binding to
 * the ML-DSA-65 key `oldMldsa65Did` names with a binding to the one
 * `newMldsa65Did` names: the header line, `legacy`, `oldMldsa65Did` and
 * `newMldsa65Did`, each on a line of its own, in UTF-8. Only the deciding
 * record acts on one, and only while it holds `oldMldsa65Did` for `legacy`.
 */
export function replacementStatement(
  legacy: DIDKey,
  oldMldsa65Did: PrincipalDID,
  newMldsa65Did: PrincipalDID,
): Uint8Array {
  return encode(
    `commonfabric/identity/binding-replacement\n${legacy}\n${oldMldsa65Did}\n` +
      newMldsa65Did,
  );
}

/**
 * The signature `key` makes over `payload` as `principal`: the ML-DSA-65 key,
 * followed by the ML-DSA-65 signature with `principal` as its context. Append
 * the binding statement's signature to this for an Ed25519 principal.
 */
export function signAsPrincipal(
  key: Mldsa65SigningKey,
  principal: PrincipalDID,
  payload: Uint8Array,
  options: { deterministic?: boolean } = {},
): Uint8Array {
  return concatBytes(
    key.publicKey,
    key.sign(payload, encode(principal), options),
  );
}

/**
 * The kind of signature `signature` is by its length: a bare Ed25519
 * signature, or a principal signature made with an ML-DSA-65 key. A format that
 * names the kind beside a signature requires the two to agree.
 */
export function signatureKindOf(signature: Uint8Array): SignatureKind {
  return signature.length === ED25519_SIGNATURE_LENGTH ? "ed25519" : "mldsa65";
}

/** What a principal signature proves, when it proves anything. */
export type PrincipalSignatureProof =
  /** An ML-DSA-65 principal signed: the ML-DSA-65 key its identifier names did. */
  | { readonly kind: "mldsa65" }
  /**
   * An Ed25519 principal signed with its Ed25519 key alone. It counts only
   * where the verifier still accepts Ed25519 signatures.
   */
  | { readonly kind: "ed25519" }
  /**
   * The Ed25519 principal `legacy`, having bound `mldsa65Did`, signed with that
   * ML-DSA-65 key, and its Ed25519 key signed the binding. It counts only where
   * the verifier accepts that binding.
   */
  | {
    readonly kind: "bound";
    readonly legacy: DIDKey;
    readonly mldsa65Did: PrincipalDID;
  };

/**
 * What `signature` proves about `principal` signing `payload`, or `undefined`
 * when it proves nothing: the principal is neither kind of principal DID, the
 * signature has a length its kind does not use, or a part fails to verify.
 */
export function verifyPrincipalSignature(
  principal: string,
  payload: Uint8Array,
  signature: Uint8Array,
): PrincipalSignatureProof | undefined {
  if (isMldsa65Did(principal)) {
    return signature.length === MLDSA65_PRINCIPAL_SIGNATURE_LENGTH &&
        verifyMldsa65Part(principal, principal, payload, signature)
      ? { kind: "mldsa65" }
      : undefined;
  }
  if (!isCanonicalEd25519DID(principal)) return undefined;
  const legacyKey = didToBytes(principal);
  if (signature.length === ED25519_SIGNATURE_LENGTH) {
    return verifyEd25519Strict(signature, payload, legacyKey)
      ? { kind: "ed25519" }
      : undefined;
  }
  if (signature.length !== BOUND_SIGNATURE_LENGTH) return undefined;
  const mldsa65Did = didOfMldsa65Key(
    signature.subarray(0, MLDSA65_PUBLIC_KEY_LENGTH),
  );
  return verifyMldsa65Part(principal, mldsa65Did, payload, signature) &&
      verifyEd25519Strict(
        signature.subarray(MLDSA65_PRINCIPAL_SIGNATURE_LENGTH),
        bindingStatement(principal, mldsa65Did),
        legacyKey,
      )
    ? { kind: "bound", legacy: principal, mldsa65Did }
    : undefined;
}

/**
 * Whether the ML-DSA-65 key and ML-DSA-65 signature at the start of `signature`
 * are a signature over `payload` as `principal` by the ML-DSA-65 key
 * `mldsa65Did` names.
 */
function verifyMldsa65Part(
  principal: PrincipalDID,
  mldsa65Did: PrincipalDID,
  payload: Uint8Array,
  signature: Uint8Array,
): boolean {
  const publicKey = signature.subarray(0, MLDSA65_PUBLIC_KEY_LENGTH);
  return didOfMldsa65Key(publicKey) === mldsa65Did &&
    verifyMldsa65(
      publicKey,
      payload,
      signature.subarray(
        MLDSA65_PUBLIC_KEY_LENGTH,
        MLDSA65_PRINCIPAL_SIGNATURE_LENGTH,
      ),
      encode(principal),
    );
}
