//! Authenticated transport and fair scheduling for a compiled-row core.

#![forbid(unsafe_code)]

pub mod plans;
#[cfg(not(target_arch = "wasm32"))]
pub use commonfabric_core_protocol::protocol;
#[cfg(not(target_arch = "wasm32"))]
const _: () =
    assert!(protocol::MAX_IDENTIFIER_BYTES == commonfabric_core_exec::client::MAX_IDENTIFIER_BYTES);

#[cfg(not(target_arch = "wasm32"))]
pub mod auth;
#[cfg(not(target_arch = "wasm32"))]
pub mod browser;
#[cfg(not(target_arch = "wasm32"))]
pub mod compile;
#[cfg(not(target_arch = "wasm32"))]
pub mod connectors;
#[cfg(not(target_arch = "wasm32"))]
pub mod describe;
pub mod directory;
#[cfg(not(target_arch = "wasm32"))]
pub mod exec_core;
#[cfg(not(target_arch = "wasm32"))]
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod interconnect;
#[cfg(not(target_arch = "wasm32"))]
pub mod launch;
#[cfg(not(target_arch = "wasm32"))]
#[path = "session/lifecycle.rs"]
pub mod lifecycle;
#[cfg(not(target_arch = "wasm32"))]
mod page_policy;
#[cfg(not(target_arch = "wasm32"))]
pub mod peer_protocol;
#[cfg(not(target_arch = "wasm32"))]
pub mod peers;
#[cfg(not(target_arch = "wasm32"))]
mod persistence;
#[cfg(not(target_arch = "wasm32"))]
pub mod presence;
#[cfg(not(target_arch = "wasm32"))]
pub mod queue;
#[cfg(not(target_arch = "wasm32"))]
pub mod resolve;
pub mod runtime;
#[cfg(not(target_arch = "wasm32"))]
pub mod session;
#[cfg(not(target_arch = "wasm32"))]
pub mod source;

/// A failure reported to the host operator.
#[cfg(not(target_arch = "wasm32"))]
pub type HostResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[cfg(test)]
extern crate self as commonfabric_core_server;
