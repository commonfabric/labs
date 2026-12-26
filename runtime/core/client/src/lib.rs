//! An authenticated transport for row clients and native engines.
//!
//! A native host opens [`Client::connect_engine`], takes one
//! [`Client::engine_deliveries`] stream and holds an [`EngineMount`] per
//! [`Client::mount_view`]. Deliver each packet once to the reader's core.
//! The host submits the core's outbound event with [`Client::submit_gesture`].
//! Renderers only receive the resulting changes. The same lease supports
//! projected reads, exported verbs and their usual recovery APIs.
//!
//! Open a [`Client`] with [`Client::connect_with_config`] and share its
//! [`ClientHandle`] across concurrent tasks. Calls publish their event IDs
//! to the [`Journal`] before transmission. A timeout leaves the outcome
//! uncertain. Query the same event before deciding whether to replay it.
//!
//! [`Client::follow_handle`] returns a [`FollowHandle`] with a typed baseline
//! and ordered deltas. Consume it promptly. A full queue ends only that
//! subscription and requires opening a fresh baseline.
//!
//! A deployment answers `busy` while a space moves, wakes or is over its
//! quota. The client waits as it asks and retries, within the budget of
//! its [`BusyRetry`] policy (30 s by default; set with
//! [`Client::set_busy_retry`], and watch with [`Client::on_busy`]): a
//! write is resent with its journaled event ID, a read asked again, and a
//! subscription the deployment ends as busy opened again from a fresh
//! baseline. A `busy` returned after the budget is spent is
//! [`ClientError::Busy`], or a reply whose status is `busy`.
//!
//! The JSON and labeled APIs retain [`Failure`] details for command-line
//! consumers. Use [`ClientError::classify`] to convert those errors, or use
//! the service handle for [`ClientResult`] directly.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod blobs;
pub mod burst;
mod calls;
mod error;
#[cfg(feature = "engine")]
mod guest;
mod handle;
mod journal;
mod output;
#[cfg(feature = "engine")]
mod press;
mod read;
#[cfg(feature = "engine")]
mod render_review;
#[cfg(feature = "engine")]
pub use render_review::RenderReceipts;
pub mod releases;
#[cfg(feature = "replica")]
mod replica;
mod retry;
mod session;
mod source;
mod typed;
mod values;

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value as Json, json};

pub use blobs::UploadReceipt;
pub use calls::{Confirmation, matches_reviewed_ui};
pub use commonfabric_core_address::{Address, Entity, parse_lenient};
pub use commonfabric_core_kernel::Label;
pub use commonfabric_core_protocol::admin::Surface;
pub use commonfabric_core_protocol::administration::LockEdit;
pub use commonfabric_core_protocol::describe::Described;
pub use commonfabric_core_protocol::payload::{Edit, Field};
pub use commonfabric_core_protocol::protocol::Refusal;
pub use commonfabric_core_protocol::source::SourceBundle;
pub use error::{ClientError, ClientResult};
pub use handle::ClientHandle;
#[cfg(feature = "replica")]
pub use journal::QueueWatch;
pub use journal::{Journal, LabeledOutcome};
pub use output::OutputWindow;
pub use read::{Delivery, FollowHandle, Read};
#[cfg(feature = "replica")]
pub use replica::{Replica, StoredDescription, StoredLease, StoredOutput};
pub use retry::{BusyKind, BusyNotice, BusyRetry};
pub use session::{Client, ClientConfig, Credentials, EngineDelivery, EngineMount, EngineStream};
pub use source::{Condition, Save, invalid_bundle};
pub use typed::{TypedDelivery, TypedEdit, TypedField, TypedRow, TypedValue};
pub use values::reference_paths;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub type Id = [u8; 32];

/// Status and detail for a request that ended before a normal reply.
#[derive(Debug, Clone)]
pub struct Failure(pub Json);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Failure {}

pub fn usage(message: &str) -> Failure {
    Failure(json!({"status":"usage","message":message}))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| "Randomness unavailable")?;
    Ok(bytes)
}

pub fn fixed<const N: usize>(text: &str) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    hex::decode_to_slice(text, &mut bytes)
        .map_err(|_| usage(&format!("Expected {} hex digits", N * 2)))?;
    Ok(bytes)
}

pub fn space(address: &Address) -> Result<Id> {
    Ok(commonfabric_core_identity::parse_mldsa65_did(
        address
            .space()
            .ok_or_else(|| usage("Expected a space address"))?,
    )?)
}

pub fn at(address: &Address, entity: Entity, tokens: Vec<String>) -> Result<Address> {
    Ok(Address::new(
        address.authority().clone(),
        address.space().map(str::to_owned),
        Some(entity),
        tokens,
    )?)
}
