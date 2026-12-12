/**
 * ML-DSA-65 as FIPS 204 specifies it, in its pure form: the message itself is
 * signed, not a digest of it, under an application context of at most 255
 * bytes. A private key is the 32-byte seed ξ that ML-DSA key generation
 * expands.
 *
 * Everything here is synchronous, so a caller deciding inside a synchronous
 * transaction can verify without an `await`.
 *
 * Specification: https://doi.org/10.6028/NIST.FIPS.204 (algorithms 1 to 3).
 */

import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

/** The length of an ML-DSA-65 public key. */
export const MLDSA65_PUBLIC_KEY_LENGTH = 1952;

/** The length of an ML-DSA-65 signature. */
export const MLDSA65_SIGNATURE_LENGTH = 3309;

/** The length of the seed ξ an ML-DSA-65 key pair is generated from. */
const MLDSA65_SEED_LENGTH = 32;

/** The longest application context an ML-DSA signature takes. */
const MAX_CONTEXT_LENGTH = 255;

/**
 * An ML-DSA-65 private key expanded for signing. Expanding once and signing
 * many times saves rerunning key generation on every signature.
 */
export class Mldsa65SigningKey {
  #secretKey: Uint8Array;
  #publicKey: Uint8Array;

  /**
   * Constructs an instance from `seed`, the seed ξ of FIPS 204's key
   * generation.
   *
   * @throws If `seed` is not 32 bytes long.
   */
  constructor(seed: Uint8Array) {
    if (seed.length !== MLDSA65_SEED_LENGTH) {
      throw new RangeError(
        `An ML-DSA-65 seed is ${MLDSA65_SEED_LENGTH} bytes; this one is ` +
          `${seed.length}.`,
      );
    }
    const { secretKey, publicKey } = ml_dsa65.keygen(seed);
    this.#secretKey = secretKey;
    this.#publicKey = publicKey;
  }

  /** The public key, freshly copied. */
  get publicKey(): Uint8Array {
    return this.#publicKey.slice();
  }

  /**
   * Signs `message` under `context`. The signature is hedged: it mixes fresh
   * randomness into its nonce unless `deterministic` is set, for a protocol
   * that needs a signature made again to be the same bytes, or to generate
   * test vectors.
   *
   * @throws If `context` is longer than 255 bytes.
   */
  sign(
    message: Uint8Array,
    context: Uint8Array,
    { deterministic = false }: { deterministic?: boolean } = {},
  ): Uint8Array {
    if (context.length > MAX_CONTEXT_LENGTH) {
      throw new RangeError(
        `An ML-DSA context is at most ${MAX_CONTEXT_LENGTH} bytes; this one ` +
          `is ${context.length}.`,
      );
    }
    return ml_dsa65.sign(message, this.#secretKey, {
      context,
      ...(deterministic ? { extraEntropy: false as const } : {}),
    });
  }
}

/**
 * Whether `signature` is a valid ML-DSA-65 signature over `message` under
 * `context` by `publicKey`. Input of the wrong length and a context longer
 * than 255 bytes give `false`.
 */
export function verifyMldsa65(
  publicKey: Uint8Array,
  message: Uint8Array,
  signature: Uint8Array,
  context: Uint8Array,
): boolean {
  if (
    publicKey.length !== MLDSA65_PUBLIC_KEY_LENGTH ||
    signature.length !== MLDSA65_SIGNATURE_LENGTH ||
    context.length > MAX_CONTEXT_LENGTH
  ) return false;
  try {
    return ml_dsa65.verify(signature, message, publicKey, { context });
  } catch {
    return false;
  }
}
