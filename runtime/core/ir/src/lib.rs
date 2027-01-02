//! Shared representation and identity primitives for compiled row plans.

#![forbid(unsafe_code)]

pub mod agent;

pub mod identity;

pub mod function;

pub mod http;

pub mod partition;

pub mod plan;

mod integer;

fn canonical_number_bits(value: f64) -> u64 {
    if value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        value.to_bits()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub mod bundle;

#[cfg(not(target_arch = "wasm32"))]
pub mod pattern_test;

pub mod collaborative;

pub mod source_encoding;
