//! Compiled row images and native persistence.

#![deny(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
pub mod binding;

#[cfg(not(target_arch = "wasm32"))]
pub mod labels;

#[cfg(not(target_arch = "wasm32"))]
pub mod partitions;

#[cfg(not(target_arch = "wasm32"))]
pub mod search;

#[cfg(not(target_arch = "wasm32"))]
pub mod effects;

#[cfg(not(target_arch = "wasm32"))]
pub mod vectors;

#[cfg(not(target_arch = "wasm32"))]
pub mod collections;

#[cfg(not(target_arch = "wasm32"))]
pub mod instance_collection;

#[cfg(not(target_arch = "wasm32"))]
pub mod public_feed;

#[cfg(not(target_arch = "wasm32"))]
pub mod reviews;

pub mod image;
