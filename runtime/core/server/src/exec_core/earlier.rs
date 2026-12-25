//! Finds the rows that an event names before it can know their identifiers. An
//! event can use a row that an earlier event of its page creates. The page
//! sends it without waiting for the outcome of the earlier event, so it names
//! the row by that event and by its place in the handler (CLIENT-46).

use commonfabric_core_abi::{Core, NewRows};
use commonfabric_core_kernel::LabelDictionary;

use crate::{
    HostResult,
    protocol::{Disposition, EarlierEvent, EventMessage, ReasonClass, call},
};

/// The rows that the events in `message.dependencies` created, or `None` if one
/// of these events has no outcome that lets `message` run. `outcome` returns
/// what the sender may know of the outcome of one event.
///
/// Every event gets its rows here, whichever part of the server runs it, so a
/// check that compares them with what the page expected belongs here too.
pub(crate) fn created_rows(
    message: &EventMessage,
    mut outcome: impl FnMut(&EarlierEvent) -> HostResult<Option<call::Outcome>>,
) -> HostResult<Option<NewRows>> {
    let mut created = NewRows::default();
    for event in &message.dependencies {
        let Some(receipt) = outcome(event)? else {
            return Ok(None);
        };
        let Disposition::Committed { minted, .. } = receipt.disposition else {
            return Ok(None);
        };
        created.insert(&event.client_event_id, minted);
    }
    Ok(Some(created))
}

/// The identifier of the row that owns the binding of `message`, if it names
/// one. The error is the answer to a name that stands for no row.
pub(crate) fn owning_row(
    message: &EventMessage,
    created: &NewRows,
) -> Result<Option<[u8; 32]>, ReasonClass> {
    let Some(bytes) = &message.owning_row else {
        return Ok(None);
    };
    <[u8; 32]>::try_from(bytes.as_slice())
        .ok()
        .or_else(|| created.get(&Core::allocation_cause(bytes)?))
        .map(Some)
        .ok_or_else(|| unnamed(created, ReasonClass::NotFound))
}

/// The answer to an event that could not be read. `class` holds if every name
/// in it stood for a row. Otherwise the sender has to look again before it acts
/// on a row that the run of an earlier event did not create where the sender
/// expected it.
pub(crate) fn unnamed(created: &NewRows, class: ReasonClass) -> ReasonClass {
    if created.missed() {
        ReasonClass::Evidence
    } else {
        class
    }
}

/// Returns `message` with the identifier of each row in place of its name.
///
/// The result is no longer the message that the page sent. Whatever a signature
/// covers, and whatever finds a repeated event, has to use the original.
pub(crate) fn with_rows(
    message: &EventMessage,
    created: &NewRows,
) -> Result<EventMessage, ReasonClass> {
    let owner = owning_row(message, created)?;
    let label = LabelDictionary::new().public();
    let invalid = || unnamed(created, ReasonClass::Invalid);
    let mut message = message.clone();
    message.owning_row = owner.map(|id| id.to_vec());
    message.arguments = created
        .in_arguments(&message.arguments, &label)
        .ok_or_else(invalid)?;
    message.session_values = created
        .in_session_values(&message.session_values, &label)
        .ok_or_else(invalid)?;
    Ok(message)
}
