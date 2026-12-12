//! Matches verified rule subscriptions against accepted sequencer writes.
//! The durable queue and execution turns belong to the server.

#[cfg(not(target_arch = "wasm32"))]
mod scheduler;
#[cfg(not(target_arch = "wasm32"))]
pub use scheduler::*;

#[cfg(not(target_arch = "wasm32"))]
mod trigger;
