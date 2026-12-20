/**
 * The software logarithm used by the text search reference.
 *
 * Adapted from fdlibm e_log.c version 1.3 (https://netlib.org/fdlibm/e_log.c).
 * Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
 * Developed at SunSoft, a Sun Microsystems, Inc. business.
 * Permission to use, copy, modify, and distribute this software is freely
 * granted, provided that this notice is preserved.
 */

const log2High = 6.93147180369123816490e-1;
const log2Low = 1.90821492927058770002e-10;
const c1 = 6.666666666666735130e-1;
const c2 = 3.999999999940941908e-1;
const c3 = 2.857142874366239149e-1;
const c4 = 2.222219843214978396e-1;
const c5 = 1.818357216161805012e-1;
const c6 = 1.531383769920937332e-1;
const c7 = 1.479819860511658591e-1;

/** Compute log of the finite BM25 argument, which is always at least one. */
export function searchLog(value: number): number {
  const bits = new DataView(new ArrayBuffer(8));
  bits.setFloat64(0, value);
  const high = bits.getUint32(0);
  const mantissa = high & 0x000fffff;
  const upperHalf = (mantissa + 0x95f64) & 0x100000;
  bits.setUint32(0, mantissa | (upperHalf ^ 0x3ff00000));
  const exponent = (high >>> 20) - 1023 + (upperHalf >>> 20);
  const f = bits.getFloat64(0) - 1;
  if (((2 + mantissa) & 0x000fffff) < 3) {
    if (f === 0) return exponent * log2High + exponent * log2Low;
    const remainder = f * f * (0.5 - 0.33333333333333333 * f);
    return exponent === 0
      ? f - remainder
      : exponent * log2High - ((remainder - exponent * log2Low) - f);
  }

  const ratio = f / (2 + f);
  const square = ratio * ratio;
  const fourth = square * square;
  const odd = square * (c1 + fourth * (c3 + fourth * (c5 + fourth * c7)));
  const even = fourth * (c2 + fourth * (c4 + fourth * c6));
  const remainder = odd + even;
  if (((mantissa - 0x6147a) | (0x6b851 - mantissa)) <= 0) {
    return exponent === 0 ? f - ratio * (f - remainder) : exponent * log2High -
      ((ratio * (f - remainder) - exponent * log2Low) - f);
  }
  const halfSquare = 0.5 * f * f;
  return exponent === 0
    ? f - (halfSquare - ratio * (halfSquare + remainder))
    : exponent * log2High -
      ((halfSquare - (ratio * (halfSquare + remainder) + exponent * log2Low)) -
        f);
}
