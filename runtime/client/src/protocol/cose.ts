/**
 * The `COSE_Sign1` (RFC 9052) that proves an `open`. Its shape never varies,
 * so these functions write and read its bytes directly and no general CBOR
 * codec is involved.
 *
 * The protected header holds the algorithm alone, ML-DSA-65 (RFC 9964). The
 * payload is detached: both sides build it from the challenge. The signature
 * covers `Sig_structure`, under the empty ML-DSA context that RFC 9964
 * requires.
 */

import type { Bytes } from "./binary.ts";

const signatureBytes = 3309;
const utf8 = new TextEncoder();

/** `{1: -49}`, the algorithm ML-DSA-65, as a byte string. */
const protectedHeader = [0x44, 0xa1, 0x01, 0x38, 0x30];

/**
 * Tag 18 and an array of four items, the protected header, an empty
 * unprotected header, a `nil` payload, and the head of a byte string as long
 * as a signature.
 */
const sign1Head = [
  0xd2,
  0x84,
  ...protectedHeader,
  0xa0,
  0xf6,
  0x59,
  0x0c,
  0xed,
];

/** Returns the head of a byte string in its shortest form. */
function head(length: number) {
  if (length < 24) return [0x40 | length];
  if (length < 0x100) return [0x58, length];
  if (length < 0x10000) return [0x59, length >> 8, length & 0xff];
  return [
    0x5a,
    length >>> 24,
    length >> 16 & 0xff,
    length >> 8 & 0xff,
    length & 0xff,
  ];
}

/**
 * Returns the `Sig_structure` of a `COSE_Sign1` with no external data, which
 * is what the signature covers.
 */
export function coseToBeSigned(payload: Bytes): Bytes {
  return Uint8Array.of(
    0x84,
    0x6a,
    ...utf8.encode("Signature1"),
    ...protectedHeader,
    0x40,
    ...head(payload.length),
    ...payload,
  );
}

/**
 * Writes the tagged `COSE_Sign1` with a detached payload.
 *
 * @throws {RangeError} If `signature` is not as long as an ML-DSA-65
 *   signature.
 */
export function coseSign1(signature: Bytes): Bytes {
  if (signature.length !== signatureBytes) {
    throw new RangeError("Invalid signature length");
  }
  return Uint8Array.of(...sign1Head, ...signature);
}

/**
 * Returns the signature of exactly what `coseSign1()` writes.
 *
 * @throws {TypeError} For any other bytes.
 */
export function readCoseSign1(bytes: Bytes): Bytes {
  if (
    bytes.length !== sign1Head.length + signatureBytes ||
    sign1Head.some((byte, i) => bytes[i] !== byte)
  ) throw new TypeError("Invalid COSE_Sign1");
  return bytes.subarray(sign1Head.length);
}
