//! Versioned MessagePack tuples with UTF-8 sorted maps and SHA-256 identity.
//! Re-encoding rejects alternate widths, duplicate keys and trailing bytes.

use std::{collections::BTreeMap, io};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::{CompileRequest, CompileResponse, PlanLock, limits};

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

fn source(
    entry: &str,
    modules: &BTreeMap<String, String>,
    lock: Option<&PlanLock>,
) -> Result<Vec<u8>, WireError> {
    if !modules.contains_key(entry) || !modules.keys().all(|path| limits::valid_path(path)) {
        return Err(WireError::Invalid);
    }
    let mut lock = lock.cloned();
    if let Some(value) = &mut lock {
        value.normalize().map_err(|_| WireError::Invalid)?;
    }
    encode(b"CFSB\x01", &(entry, modules, lock))
}

impl SourceBundle {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        source(&self.entry, &self.modules, self.lock.as_ref())
    }

    pub fn hash(&self) -> Result<[u8; 32], WireError> {
        Ok(Sha256::digest(self.encode()?).into())
    }

    /// Rejects noncanonical bytes even if their supplied digest matches.
    pub fn decode(bytes: &[u8], expected: [u8; 32]) -> Result<Self, WireError> {
        if bytes.len() > MAX_FRAME {
            return Err(WireError::TooLarge);
        }
        if <[u8; 32]>::from(Sha256::digest(bytes)) != expected {
            return Err(WireError::HashMismatch);
        }
        let value: Self = decode(b"CFSB\x01", bytes)?;
        if value.encode()? != bytes {
            return Err(WireError::Invalid);
        }
        Ok(value)
    }
}

impl CompileRequest {
    pub fn bundle_hash(&self) -> Result<[u8; 32], WireError> {
        Ok(Sha256::digest(source(&self.entry, &self.modules, self.lock.as_ref())?).into())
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
