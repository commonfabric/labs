//! Durable directory and installation records. MessagePack bin fields keep
//! hashes and executable plans contiguous, including nested byte vectors.

use crate::HostResult;
use serde::{Serialize, de::DeserializeOwned};

pub(crate) fn encode(value: &impl Serialize) -> HostResult<Vec<u8>> {
    let mut bytes = Vec::new();
    value.serialize(
        &mut rmp_serde::Serializer::new(&mut bytes)
            .with_struct_map()
            .with_bytes(rmp_serde::config::BytesMode::ForceAll),
    )?;
    Ok(bytes)
}

/// Existing stores can contain JSON objects and arrays. Their opening bytes
/// are positive integers in MessagePack, impossible at these record roots.
pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> HostResult<T> {
    if matches!(bytes.first(), Some(b'{' | b'[')) {
        return Ok(serde_json::from_slice(bytes)?);
    }
    let mut reader = rmp_serde::Deserializer::new(std::io::Cursor::new(bytes));
    let value = T::deserialize(&mut reader)?;
    if reader.position() != bytes.len() as u64 {
        return Err("Trailing data in persisted record".into());
    }
    Ok(value)
}
