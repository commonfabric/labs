//! The model gateway of the agent harness: the adapters that turn the
//! loop's request into a request to a model service and its response back
//! (AGENT-20 to AGENT-25).
//!
//! Two adapters are here. `openai-compatible` speaks the OpenAI Responses
//! format and the chat completions format to a gateway, with an API key or
//! no credential. `codex` speaks the Codex Responses stream with the tokens
//! of a sign-in, which it renews. Which adapter and which format a model
//! uses is what the configuration states, and is never read from the
//! model's name (AGENT-21).
//!
//! Each `send` makes one attempt and returns a response or a failure that
//! says whether the request may be sent again and after how long
//! (AGENT-17). The adapter keeps no conversation: the context of each
//! request is what the loop passes, and what a service needs back with the
//! next request rides in the response's continuation.
//!
//! A credential is sent only to the address its entry of the configuration
//! states, over a connection that follows no redirect, and reaches no
//! failure, no `Debug` output, and no record (RUN-21).
//!
//! The harness crates are for the machine a harness runs on. On
//! WebAssembly this crate is empty.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]
#![allow(
    clippy::result_large_err,
    reason = "the failure of an attempt is the loop's `GatewayFailure`, which the gateway trait \
              returns by value, so the functions that build one return it the same way"
)]

mod chat;
pub mod config;
mod credentials;
mod failure;
mod gateway;
mod gateways;
mod http;
pub mod recording;
mod render;
mod responses;
mod secret;
pub mod sign_in;
mod sse;
mod usage;

pub use config::{
    Adapter, Bounds, CacheCounters, Configuration, CredentialSource, GatewayEntry, LongContext,
    ModelEntry, NativeToolEntry, PriceTable, Prices, SignInEntry, WireFormat,
};
pub use credentials::CredentialFile;
pub use failure::OUTPUT_LIMIT;
pub use gateway::{Environment, ProcessEnvironment};
pub use gateways::{CredentialState, ModelGateways};
pub use recording::{Exchange, Tap};
pub use secret::Secret;
pub use sign_in::{Authorization, DeviceCode, DevicePoll, SignIn, SignInError, Tokens};
