//! Reviewed-surface evidence for one reference at one destination.

use commonfabric_core_store::binding::{Error, Result, Writer};
use commonfabric_core_store::events::AdmittedEvent;

use crate::pattern_refs::Access;

/// The signed payload covers the admitted principal, event, destination,
/// reviewed action and the exact reference, including its bound values.
pub fn message(event: &AdmittedEvent, reference: [u8; 32]) -> Vec<u8> {
    let mut bytes = b"commonfabric/install-pattern/v2\0".to_vec();
    bytes.extend_from_slice(&event.principal().0);
    bytes.extend_from_slice(&event.ingress().to_be_bytes());
    bytes.extend_from_slice(&event.target().instance);
    bytes.extend_from_slice(&event.target().handler.to_be_bytes());
    if let Some(owner) = event.target().owning_row {
        bytes.extend_from_slice(&owner);
    }
    bytes.extend_from_slice(&reference);
    bytes
}

/// Checks the session signing key's signature over the acting principal's
/// installation. `evidence` is a `COSE_Sign1` over `message`, which it does
/// not carry, and then that key.
pub trait Authenticate {
    fn verify(&self, message: &[u8], evidence: &[u8]) -> bool;
}

pub struct Gesture<'a> {
    pub verifier: &'a dyn Authenticate,
    pub evidence: &'a [u8],
}

// RULING-PENDING(LABEL-94). Missing or mismatched evidence refuses the release.
/// Releases only the location. Every bound label must still fit the destination.
pub fn install(
    writer: &Writer<'_>,
    access: &mut Access<'_>,
    slot: i64,
    location: u32,
    event: &AdmittedEvent,
    evidence: Option<Gesture<'_>>,
) -> Result<()> {
    let reference = writer
        .pattern_reference(slot)?
        .ok_or(Error::Format("Unknown pattern reference"))?;
    let payload = message(event, reference.digest()?);
    if !evidence.is_some_and(|g| !g.evidence.is_empty() && g.verifier.verify(&payload, g.evidence))
    {
        return Err(Error::Format("Pattern installation refused"));
    }
    access.read(location)?;
    access.admit(&reference, access.destination)?;
    writer.place_pattern(event, slot, access.destination)
}
