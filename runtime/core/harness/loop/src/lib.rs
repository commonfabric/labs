//! The agent harness's loop: a session, a turn, a run, the gate and
//! mediation, handles, child runs, and replacing context, over the store's
//! event log (module 26 of the compiled row runtime's specification).
//!
//! The crate names no tool, no provider, and no product (AGENT-2). A tool
//! reaches it through [`Provider`], and a model through [`Gateway`]. Every
//! label operation is a call of the kernel, in the module `labels`
//! (AGENT-3).
//!
//! The crate is empty on WebAssembly, as the records crate is.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

// A build without debug assertions is a release, and no release has a defect.
#[cfg(all(feature = "faults", not(debug_assertions)))]
compile_error!("The feature `faults` is for tests, and no release has it.");

/// Boundaries used by the measurement process to count resident
/// contexts and time the encoding of a request at its gateway.
#[derive(Clone, Copy, Debug)]
pub enum Work {
    Load,
    Drop,
    Encode,
}

pub static OBSERVER: std::sync::OnceLock<fn(Work)> = std::sync::OnceLock::new();

pub fn observe(work: Work) {
    if let Some(observer) = OBSERVER.get() {
        observer(work);
    }
}

mod calls;
mod child;
pub mod config;
mod context;
mod failure;
pub mod gateway;
mod handles;
mod labels;
pub mod provider;
mod run;
mod schema_check;
mod session;
pub mod signal;
mod usage;

pub use child::workspace;
#[cfg(feature = "faults")]
pub use config::Defect;
pub use config::{Capture, Destinations, Notices, Options, Profiles, Setup, Surfaces};
pub use gateway::{
    Attachments, ContextCall, ContextItem, Gateway, GatewayFailure, Gateways, ModelRequest,
    ModelResponse, ModelSupport, NativeTool, OfferedTool, Parts, Purpose, RequestedCall,
};
pub use handles::without_addresses;
pub use labels::include_inputs;
pub use provider::{Call, Fault, Files, Opening, Progress, Provider, Providers, Reference};
pub use session::{Harness, Offer, OpenRequest, Opened, RunView, Started, TurnStart};
pub use signal::{BoxFuture, Canceled, Clock};
pub use usage::run as run_usage;
