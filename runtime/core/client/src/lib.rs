//! An authenticated, sequential row client. Only the server executes patterns.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod bundle;
mod calls;
mod journal;
mod read;
pub mod releases;
mod session;
mod source;
mod values;

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value as Json, json};

pub use bundle::bundle;
pub use calls::Confirmation;
pub use commonfabric_core_abi::source::SourceBundle;
pub use commonfabric_core_address::{Address, Entity, parse_lenient};
pub use journal::Journal;
pub use read::Read;
pub use session::{Client, Credentials};
pub use source::{Condition, Save};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub type Id = [u8; 32];

/// Status and detail for a request that ended before a normal reply.
#[derive(Debug)]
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

fn space(address: &Address) -> Result<Id> {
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
