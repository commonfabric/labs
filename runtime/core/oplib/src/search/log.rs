//! Software logarithm for BM25's finite argument, which is at least one.
//!
//! Adapted from fdlibm e_log.c version 1.3 (https://netlib.org/fdlibm/e_log.c).
//! Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//! Developed at SunSoft, a Sun Microsystems, Inc. business.
//! Permission to use, copy, modify, and distribute this software is freely
//! granted, provided that this notice is preserved.

const LOG2_HIGH: f64 = f64::from_bits(0x3fe62e42_fee00000);
const LOG2_LOW: f64 = f64::from_bits(0x3dea39ef_35793c76);
const C1: f64 = 6.666_666_666_666_735e-1;
const C2: f64 = 3.999_999_999_940_942e-1;
const C3: f64 = 2.857_142_874_366_239e-1;
const C4: f64 = 2.222_219_843_214_978_4e-1;
const C5: f64 = 1.818_357_216_161_805e-1;
const C6: f64 = 1.531_383_769_920_937_3e-1;
const C7: f64 = 1.479_819_860_511_658_6e-1;

pub(super) fn natural(value: f64) -> f64 {
    let bits = value.to_bits();
    let high = (bits >> 32) as u32;
    let mantissa = high & 0x000f_ffff;
    let upper_half = (mantissa + 0x95f64) & 0x100000;
    let reduced = mantissa | (upper_half ^ 0x3ff00000);
    let exponent = f64::from((high >> 20) as i32 - 1023 + (upper_half >> 20) as i32);
    let f = f64::from_bits((u64::from(reduced) << 32) | (bits & 0xffff_ffff)) - 1.0;
    if ((2 + mantissa) & 0x000f_ffff) < 3 {
        if f == 0.0 {
            return exponent * LOG2_HIGH + exponent * LOG2_LOW;
        }
        let remainder = f * f * (0.5 - (1.0 / 3.0) * f);
        if exponent == 0.0 {
            return f - remainder;
        }
        return exponent * LOG2_HIGH - ((remainder - exponent * LOG2_LOW) - f);
    }
    let ratio = f / (2.0 + f);
    let square = ratio * ratio;
    let fourth = square * square;
    let odd = square * (C1 + fourth * (C3 + fourth * (C5 + fourth * C7)));
    let even = fourth * (C2 + fourth * (C4 + fourth * C6));
    let remainder = odd + even;
    if ((mantissa as i32 - 0x6147a) | (0x6b851 - mantissa as i32)) <= 0 {
        if exponent == 0.0 {
            return f - ratio * (f - remainder);
        }
        return exponent * LOG2_HIGH - ((ratio * (f - remainder) - exponent * LOG2_LOW) - f);
    }
    let half_square = 0.5 * f * f;
    if exponent == 0.0 {
        f - (half_square - ratio * (half_square + remainder))
    } else {
        exponent * LOG2_HIGH
            - ((half_square - (ratio * (half_square + remainder) + exponent * LOG2_LOW)) - f)
    }
}
