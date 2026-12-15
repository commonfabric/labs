//! The conformance kit of the agent harness (HTEST-8 to HTEST-16).
//!
//! `README.md` says how a scenario is written and how the kit is run.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

pub mod endpoint;
pub mod gateway;
pub mod http;
pub mod names;
pub mod temp;
pub mod wire;
