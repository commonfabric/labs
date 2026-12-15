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

pub mod gateway;
pub mod owed_to_records;
pub mod provider;
pub mod signal;

pub use gateway::{
    Attachments, ContextCall, ContextItem, Gateway, GatewayFailure, Gateways, ModelRequest,
    ModelResponse, ModelSupport, NativeTool, OfferedTool, Parts, Purpose, RequestedCall,
};
pub use provider::{
    Call, Fault, Files, Opening, Progress, Provider, Providers, Reference, Returned,
};
pub use signal::{BoxFuture, Canceled, Clock};
