/**
 * Base58btc encoding fast enough for an ML-DSA-65 key's 1,954 tagged bytes,
 * which a verifier encodes to recompute a `did:peer:3` on every signature it
 * checks.
 *
 * The usual encoder divides the whole number by 58 once per output digit, one
 * byte at a time, so its time grows with the square of the input and it takes
 * milliseconds for an ML-DSA-65 key. This one holds the number as a `BigInt`
 * and splits it in halves by powers of 58^9 until each part is below 58^9,
 * whose nine digits come from exact `Number` arithmetic. Each level of the
 * split costs one large division per part, so the large work is a handful of
 * divisions rather than one pass per digit.
 */

import { bytesToHex } from "@noble/hashes/utils.js";

const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/** Nine base58 digits per leaf: 58^9 is below 2^53, so each fits a Number. */
const LEAF_DIGITS = 9;
const LEAF = 58n ** BigInt(LEAF_DIGITS);

/** Successive squares of `LEAF` through the first power above `value`. */
function powersFor(value: bigint): readonly bigint[] {
  const powers = [LEAF];
  while (powers[powers.length - 1] <= value) {
    const last = powers[powers.length - 1];
    powers.push(last * last);
  }
  return powers;
}

// Share the divisors for inputs up to 4 KiB, including tagged public keys.
// A larger input needs its extra powers only for the duration of that call.
const POWERS = powersFor(1n << (4096n * 8n));

/**
 * The base58btc encoding of `bytes`, without a multibase prefix: a `1` for
 * each leading zero byte, then the digits of the rest read as a big-endian
 * number. It is the encoding `multiformats` gives, made faster.
 */
export function encodeBase58btc(bytes: Uint8Array): string {
  let zeros = 0;
  while (zeros < bytes.length && bytes[zeros] === 0) zeros++;
  if (zeros === bytes.length) return "1".repeat(zeros);
  const hex = bytesToHex(zeros === 0 ? bytes : bytes.subarray(zeros));
  const value = BigInt(`0x${hex}`);
  const powers = value < POWERS[POWERS.length - 1] ? POWERS : powersFor(value);
  const level = powers.findIndex((power) => value < power);
  const digits = paddedDigits(value, powers, level);
  return "1".repeat(zeros) + digits.replace(/^1+/, "");
}

/**
 * The base58 digits of `value`, which is below `powers[level]`, padded with
 * zero digits to exactly nine times 2^level of them.
 */
function paddedDigits(
  value: bigint,
  powers: readonly bigint[],
  level: number,
): string {
  if (level === 0) {
    let remainder = Number(value);
    let digits = "";
    for (let i = 0; i < LEAF_DIGITS; i++) {
      digits = ALPHABET[remainder % 58] + digits;
      remainder = Math.floor(remainder / 58);
    }
    return digits;
  }
  const divisor = powers[level - 1];
  const high = value / divisor;
  const low = value - high * divisor;
  return paddedDigits(high, powers, level - 1) +
    paddedDigits(low, powers, level - 1);
}
