//! Versioned MessagePack tuples with UTF-8 sorted maps and SHA-256 identity.
//! Re-encoding rejects alternate widths, duplicate keys and trailing bytes.

use std::{collections::BTreeMap, io};

use commonfabric_core_ir::bundle::{BundleError, SourceBundle as FrameBundle, SourceManifest};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{CompileRequest, CompileResponse, PlanLock};

pub(crate) const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum WireError {
    Invalid,
    TooLarge,
    HashMismatch,
}

/// The durable source value. The optional lock is normalized before hashing.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct SourceBundle {
    pub entry: String,
    pub modules: BTreeMap<String, String>,
    pub lock: Option<PlanLock>,
}

struct Frame(Vec<u8>);

impl io::Write for Frame {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_FRAME - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode(tag: &[u8], value: &impl Serialize) -> Result<Vec<u8>, WireError> {
    let mut frame = Frame(tag.to_vec());
    rmp_serde::encode::write(&mut frame, value).map_err(|_| WireError::TooLarge)?;
    Ok(frame.0)
}

fn decode<T: DeserializeOwned + Serialize>(tag: &[u8], bytes: &[u8]) -> Result<T, WireError> {
    if bytes.len() > MAX_FRAME {
        return Err(WireError::TooLarge);
    }
    let data = bytes.strip_prefix(tag).ok_or(WireError::Invalid)?;
    let value: T = rmp_serde::from_slice(data).map_err(|_| WireError::Invalid)?;
    if encode(tag, &value)? != bytes {
        return Err(WireError::Invalid);
    }
    Ok(value)
}

impl From<BundleError> for WireError {
    fn from(error: BundleError) -> Self {
        match error {
            BundleError::LimitExceeded => Self::TooLarge,
            BundleError::HashMismatch => Self::HashMismatch,
            _ => Self::Invalid,
        }
    }
}

fn lock_bytes(lock: Option<&PlanLock>) -> Result<Option<Vec<u8>>, WireError> {
    lock.map(|l| {
        l.to_json()
            .map(String::into_bytes)
            .map_err(|_| WireError::Invalid)
    })
    .transpose()
}

fn identity(
    entry: &str,
    modules: &BTreeMap<String, String>,
    lock: Option<&PlanLock>,
) -> Result<[u8; 32], WireError> {
    Ok(
        SourceManifest::from_sources(entry, modules, lock_bytes(lock)?.as_deref())?
            .hash()?
            .0,
    )
}

impl SourceBundle {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        Ok(FrameBundle {
            entry: self.entry.clone(),
            modules: self.modules.clone(),
            lock: lock_bytes(self.lock.as_ref())?,
            debug_hash: None,
        }
        .encode()?)
    }

    pub fn hash(&self) -> Result<[u8; 32], WireError> {
        identity(&self.entry, &self.modules, self.lock.as_ref())
    }

    /// Checks the manifest identity and requires the canonical lock text.
    pub fn decode(bytes: &[u8], expected: [u8; 32]) -> Result<Self, WireError> {
        let bundle = FrameBundle::decode(bytes)?;
        if bundle.hash()?.0 != expected {
            return Err(WireError::HashMismatch);
        }
        let lock = bundle
            .lock
            .as_deref()
            .map(|bytes| {
                let text = str::from_utf8(bytes).map_err(|_| WireError::Invalid)?;
                PlanLock::parse(text).map_err(|_| WireError::Invalid)
            })
            .transpose()?;
        if lock_bytes(lock.as_ref())? != bundle.lock {
            return Err(WireError::Invalid);
        }
        Ok(Self {
            entry: bundle.entry,
            modules: bundle.modules,
            lock,
        })
    }
}

impl CompileRequest {
    pub fn bundle_hash(&self) -> Result<[u8; 32], WireError> {
        identity(&self.entry, &self.modules, self.lock.as_ref())
    }

    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        encode(b"CFCR\x01", self)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        decode(b"CFCR\x01", bytes)
    }
}

impl CompileResponse {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        encode(b"CFCP\x01", self)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        decode(b"CFCP\x01", bytes)
    }
}
