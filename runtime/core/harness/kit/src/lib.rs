//! The conformance kit of the agent harness (HTEST-8 to HTEST-16).
//!
//! `README.md` says how a scenario is written and how the kit is run.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

pub mod binary;
pub mod browser;
pub mod cli;
pub mod clock;
pub mod coverage;
pub mod driver;
pub mod endpoint;
pub mod expect;
pub mod gateway;
pub mod http;
pub mod names;
pub mod pattern_index;
pub mod run;
pub mod scenario;
pub mod schema;
pub mod sign_in;
pub mod sweep;
pub mod temp;
pub mod today;
pub mod toy;
pub mod wire;
pub mod worlds;
