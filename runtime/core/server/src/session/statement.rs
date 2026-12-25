//! Reads what a session states with an event (CLIENT-138). The server decides
//! nothing with it.

use commonfabric_core_protocol::{
    Error,
    statement::{MAX_LIMITS, Statement},
};

use crate::protocol::{ReasonClass, call};

/// Reads the statement of an event, if it has one. The error is the reason to
/// refuse a message that the server cannot read.
pub(crate) fn read(statement: &[u8]) -> Result<Option<Statement>, call::Reason> {
    if statement.is_empty() {
        return Ok(None);
    }
    let read = Statement::decode(statement).map_err(|error| match error {
        Error::Limit => call::Reason::detailed(call::Detail::Limit {
            limit: call::Limit::EventBytes,
            value: MAX_LIMITS as u64,
        }),
        _ => call::Reason::new(ReasonClass::Invalid),
    })?;
    Ok(Some(read))
}
