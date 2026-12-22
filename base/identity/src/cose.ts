/**
 * The `COSE_Sign1` (RFC 9052) forms the runtime writes, and the byte string
 * that carries a signer's key after one. Only the length of a payload varies,
 * so these functions write and read the bytes directly and no general CBOR
 * codec is involved.
 *
 * The protected header holds the algorithm alone, ML-DSA-65 (RFC 9964), and
 * the unprotected header is empty. The signature covers `Sig_structure`,
 * under the empty ML-DSA context that RFC 9964 requires. The signer's key is
 * never inside the `COSE_Sign1`: where a record carries it, it follows as a
 * byte string of its own.
 *
 * RFC 9052 requires the shortest form of a length in `Sig_structure` and
 * leaves the message free to spell one another way. A reader here accepts
 * only the shortest form, so a signed statement has one sequence of bytes and
 * one digest.
 */

/** Bytes in a buffer of their own. */
type Bytes = Uint8Array<ArrayBuffer>;

/** Size of an ML-DSA-65 signature in FIPS 204 `sigEncode` form. */
export const SIGNATURE_LENGTH = 3309;

/** Size of an ML-DSA-65 public key in FIPS 204 `pkEncode` form. */
export const PUBLIC_KEY_LENGTH = 1952;
const utf8 = new TextEncoder();

/** `{1: -49}`, the algorithm ML-DSA-65, as a byte string. */
const protectedHeader = [0x44, 0xa1, 0x01, 0x38, 0x30];

/**
 * Tag 18 and an array of four items, the protected header, and an empty
 * unprotected header.
 */
const sign1Head = [0xd2, 0x84, ...protectedHeader, 0xa0];

/** The `nil` that stands for a detached payload. */
const nil = 0xf6;

/** The head of a byte string as long as a signature. */
const signatureHead = [0x59, 0x0c, 0xed];

/** The head of a byte string as long as a key. */
const keyHead = [0x59, 0x07, 0xa0];

/**
 * The head of a `COSE_Key` of three members, then the key type `AKP`, the
 * algorithm ML-DSA-65, and the label of the public key.
 */
const coseKeyHead = [0xa3, 0x01, 0x07, 0x03, 0x38, 0x30, 0x20];

/** Size of a `COSE_Sign1` with a detached payload. */
const sign1Bytes = sign1Head.length + 1 + signatureHead.length +
  SIGNATURE_LENGTH;

/** Size of the byte string that carries a key. */
const keyItemBytes = keyHead.length + PUBLIC_KEY_LENGTH;

/** Size of the byte string that carries a key after a `COSE_Sign1`. */
export const COSE_KEY_ITEM_LENGTH = keyItemBytes;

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

function concat(parts: readonly ArrayLike<number>[]): Bytes {
  const out = new Uint8Array(parts.reduce((n, part) => n + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/**
 * Returns `bytes`, which has to be `length` bytes long.
 *
 * @throws {RangeError} For bytes of another length, naming `what` they are.
 */
export function fixed(bytes: Uint8Array, length: number, what: string) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== length) {
    throw new RangeError(`Invalid ${what} length`);
  }
  return bytes;
}

/** Returns where `prefix` ends in `bytes`, which has to hold it at `at`. */
function expect(bytes: Bytes, at: number, prefix: readonly number[]) {
  if (prefix.some((byte, i) => bytes[at + i] !== byte)) {
    throw new TypeError("Invalid COSE_Sign1");
  }
  return at + prefix.length;
}

/**
 * Returns the `Sig_structure` of a `COSE_Sign1` with no external data, which
 * is what the signature covers.
 */
export function coseToBeSigned(payload: Uint8Array): Bytes {
  return concat([
    [0x84, 0x6a],
    utf8.encode("Signature1"),
    protectedHeader,
    [0x40],
    head(payload.length),
    payload,
  ]);
}

/**
 * Writes the tagged `COSE_Sign1` with a detached payload.
 *
 * @throws {RangeError} If `signature` is not as long as an ML-DSA-65
 *   signature.
 */
export function coseSign1(signature: Uint8Array): Bytes {
  return concat([
    sign1Head,
    [nil],
    signatureHead,
    fixed(signature, SIGNATURE_LENGTH, "signature"),
  ]);
}

/**
 * Returns the signature of exactly what `coseSign1()` writes.
 *
 * @throws {TypeError} For any other bytes.
 */
export function readCoseSign1(bytes: Bytes): Bytes {
  if (bytes.length !== sign1Bytes) throw new TypeError("Invalid COSE_Sign1");
  return bytes.subarray(
    expect(bytes, expect(bytes, 0, [...sign1Head, nil]), signatureHead),
  );
}

/** Returns the size of what `coseSign1With()` writes for a payload. */
export function coseSign1WithLength(payloadLength: number) {
  return sign1Bytes - 1 + head(payloadLength).length + payloadLength;
}

/**
 * Writes the tagged `COSE_Sign1` that carries `payload`.
 *
 * @throws {RangeError} If `signature` is not as long as an ML-DSA-65
 *   signature.
 */
export function coseSign1With(
  payload: Uint8Array,
  signature: Uint8Array,
): Bytes {
  return concat([
    sign1Head,
    head(payload.length),
    payload,
    signatureHead,
    fixed(signature, SIGNATURE_LENGTH, "signature"),
  ]);
}

/**
 * Returns the payload and the signature of what `coseSign1With()` writes,
 * and the bytes after it.
 *
 * @throws {TypeError} For bytes that open any other way, including a payload
 *   whose length is not in its shortest form.
 */
export function readCoseSign1With(bytes: Bytes) {
  let at = expect(bytes, 0, sign1Head);
  const first = bytes[at++];
  let length: number;
  if (first >= 0x40 && first <= 0x57) length = first & 0x1f;
  else if (first === 0x58) length = bytes[at++];
  else if (first === 0x59) {
    length = bytes[at] << 8 | bytes[at + 1];
    at += 2;
  } else if (first === 0x5a) {
    length = (bytes[at] << 24 | bytes[at + 1] << 16 | bytes[at + 2] << 8 |
      bytes[at + 3]) >>> 0;
    at += 4;
  } else throw new TypeError("Invalid COSE_Sign1");
  // An undefined byte makes the length `NaN` or a number no head stands for.
  if (
    !Number.isInteger(length) ||
    head(length).length !== at - sign1Head.length ||
    at + length + signatureHead.length + SIGNATURE_LENGTH > bytes.length
  ) throw new TypeError("Invalid COSE_Sign1");
  const payload = bytes.subarray(at, at + length);
  at = expect(bytes, at + length, signatureHead);
  return {
    payload,
    signature: bytes.subarray(at, at + SIGNATURE_LENGTH),
    rest: bytes.subarray(at + SIGNATURE_LENGTH),
  };
}

/**
 * Returns the byte string that carries `key`.
 *
 * @throws {RangeError} If `key` is not as long as an ML-DSA-65 public key.
 */
function keyItem(key: Uint8Array) {
  return [keyHead, fixed(key, PUBLIC_KEY_LENGTH, "key")];
}

/**
 * Returns the key of exactly the byte string that carries one.
 *
 * @throws {TypeError} For any other bytes.
 */
export function readCoseKeyItem(bytes: Bytes): Bytes {
  if (bytes.length !== keyItemBytes) throw new TypeError("Invalid key");
  return bytes.subarray(expect(bytes, 0, keyHead));
}

/** Returns the size of what `coseRecord()` writes for a payload. */
export function coseRecordLength(payloadLength: number) {
  return coseSign1WithLength(payloadLength) + keyItemBytes;
}

/**
 * Writes a `COSE_Sign1` that carries `payload`, and then the signer's key.
 *
 * @throws {RangeError} If `signature` or `key` has the wrong length.
 */
export function coseRecord(
  payload: Uint8Array,
  signature: Uint8Array,
  key: Uint8Array,
): Bytes {
  return concat([coseSign1With(payload, signature), ...keyItem(key)]);
}

/**
 * Returns the parts of exactly what `coseRecord()` writes.
 *
 * @throws {TypeError} For any other bytes.
 */
export function readCoseRecord(bytes: Bytes) {
  const { payload, signature, rest } = readCoseSign1With(bytes);
  return { payload, signature, key: readCoseKeyItem(rest) };
}

/**
 * Writes a `COSE_Sign1` with a detached payload, and then the signer's key.
 *
 * @throws {RangeError} If `signature` or `key` has the wrong length.
 */
export function coseEvidence(signature: Uint8Array, key: Uint8Array): Bytes {
  return concat([coseSign1(signature), ...keyItem(key)]);
}

/**
 * Returns the signature and the key of exactly what `coseEvidence()` writes.
 *
 * @throws {TypeError} For any other bytes.
 */
export function readCoseEvidence(bytes: Bytes) {
  return {
    signature: readCoseSign1(bytes.subarray(0, sign1Bytes)),
    key: readCoseKeyItem(bytes.subarray(sign1Bytes)),
  };
}

/**
 * Returns the `COSE_Key` of an ML-DSA-65 public key with its required members
 * alone (RFC 9964), in the deterministic encoding. Its SHA-256 digest is the
 * key's thumbprint (RFC 9679).
 *
 * @throws {RangeError} If `key` is not as long as an ML-DSA-65 public key.
 */
export function coseKey(key: Uint8Array): Bytes {
  return concat([coseKeyHead, ...keyItem(key)]);
}
