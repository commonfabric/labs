//! The instances of the events that an event depends on (CLIENT-46). A list of
//! dependencies holds the identifiers alone. A dependency that is not in the
//! entries of this module belongs to the instance of the event that lists it.

use super::{MAX_ITEMS, count};
use crate::{
    Error, Result,
    wire::{Reader, Writer},
};

/// The field of an event message that holds the entries.
pub const FIELD: u8 = 18;

/// An entry has the place in the list and the instance.
const ENTRY_BYTES: usize = 4 + 32;

/// Writes one entry for each dependency at another instance than `own`, or
/// returns `None` if there is none. `instances` has one item per dependency.
pub fn write<'a>(own: &[u8], instances: impl Iterator<Item = &'a [u8]>) -> Result<Option<Vec<u8>>> {
    let mut elsewhere = Vec::new();
    for (place, instance) in instances.enumerate() {
        if instance != own {
            let instance: &[u8; 32] = instance.try_into().map_err(|_| Error::Encoding)?;
            elsewhere.push((place, instance));
        }
    }
    if elsewhere.is_empty() {
        return Ok(None);
    }
    let mut output = Writer::payload();
    count(&mut output, elsewhere.len())?;
    for (place, instance) in elsewhere {
        output.len(place)?;
        output.bytes(instance)?;
    }
    Ok(Some(output.finish()))
}

/// Calls `set` with each entry. The places have to increase, and `set` returns
/// whether the list has the place.
pub fn read(bytes: &[u8], mut set: impl FnMut(usize, [u8; 32]) -> bool) -> Result<()> {
    let mut read = Reader::payload(bytes);
    let entries = read.count(MAX_ITEMS, ENTRY_BYTES)?;
    let mut next = 0;
    for _ in 0..entries {
        let place = read.u32()? as usize;
        if place < next || !set(place, read.fixed()?) {
            return Err(Error::Encoding);
        }
        next = place + 1;
    }
    read.finish()
}
