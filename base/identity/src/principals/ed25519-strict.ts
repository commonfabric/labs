/**
 * Ed25519 verification by the one rule every Common Fabric verifier applies,
 * whatever library it uses, so that no two of them disagree about a signature
 * (`docs/specs/hybrid-identity.md`, "The Ed25519 rule"):
 *
 * - the public key A and the commitment R are canonical encodings of points,
 *   and neither is one of the eight points of small order;
 * - the scalar S is below the group order L;
 * - `[S]B = R + [k]A`, with `k = SHA-512(R || A || M) mod L`: the equation
 *   without the cofactor, which OpenSSL, BoringSSL, Go and ed25519-dalek's
 *   `verify_strict` check.
 *
 * `@noble/curves` checks the equation with the cofactor, which also admits an
 * R or A carrying a torsion component, so this checks the equation itself.
 */

import { ed25519 } from "@noble/curves/ed25519.js";
import { bytesToNumberLE } from "@noble/curves/utils.js";
import { sha512 } from "@noble/hashes/sha2.js";

const { Point } = ed25519;
const ORDER = Point.Fn.ORDER;

/** The length of an Ed25519 public key, and of each half of a signature. */
const ELEMENT_LENGTH = 32;

/**
 * The point `bytes` encodes canonically, or `undefined` when it encodes none,
 * encodes one non-canonically, or encodes one of small order.
 */
function acceptablePoint(
  bytes: Uint8Array,
): InstanceType<typeof Point> | undefined {
  try {
    const point = Point.fromBytes(bytes, false);
    return point.isSmallOrder() ? undefined : point;
  } catch {
    return undefined;
  }
}

/** Whether `publicKey` is an Ed25519 public key this rule accepts. */
export function isAcceptableEd25519PublicKey(publicKey: Uint8Array): boolean {
  return publicKey.length === ELEMENT_LENGTH &&
    acceptablePoint(publicKey) !== undefined;
}

/**
 * Whether `signature` is `publicKey`'s Ed25519 signature over `message` by
 * the rule this module describes. Input of the wrong length gives `false`.
 */
export function verifyEd25519Strict(
  signature: Uint8Array,
  message: Uint8Array,
  publicKey: Uint8Array,
): boolean {
  if (
    signature.length !== 2 * ELEMENT_LENGTH ||
    publicKey.length !== ELEMENT_LENGTH
  ) return false;
  const commitment = signature.subarray(0, ELEMENT_LENGTH);
  const a = acceptablePoint(publicKey);
  const r = acceptablePoint(commitment);
  const s = bytesToNumberLE(signature.subarray(ELEMENT_LENGTH));
  if (a === undefined || r === undefined || s >= ORDER) return false;
  const hash = sha512.create().update(commitment).update(publicKey).update(
    message,
  ).digest();
  const k = bytesToNumberLE(hash) % ORDER;
  return Point.BASE.multiplyUnsafe(s).equals(r.add(a.multiplyUnsafe(k)));
}
