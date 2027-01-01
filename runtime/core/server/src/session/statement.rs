//! Reads the place and provenance a session states with an event (CLIENT-140).
//! The server checks the place against the mounted view.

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

/// Joins a call's source constraints to the verified session floor. The
/// statement covers the trigger, the arguments and the tab values.
pub(crate) fn write_floor(
    bound: Option<commonfabric_core_kernel::Label>,
    statement: Option<&Statement>,
) -> Option<commonfabric_core_kernel::Label> {
    let Some(statement) = statement else {
        return bound;
    };
    let p = &statement.provenance;
    let values = p.arguments.iter().map(|(_, v)| v).chain(&p.fields);
    commonfabric_core_kernel::Label::with_stated_caveats(
        bound,
        p.trigger.iter().chain(values.flat_map(|v| &v.limits)),
    )
}

#[test]
fn a_signed_result_keeps_observed_caveats_in_addition_to_the_delegation() {
    use commonfabric_core_kernel::{Atom, Label, PROMPT_RISK, Stated, can_write};
    let bound = Label {
        confidentiality: vec![vec![Atom::User("ada".into())]],
        integrity: vec![],
    };
    let risk = vec![Atom::caveat(PROMPT_RISK, [42; 32]).unwrap()];
    let mut statement = Statement::default();
    statement.provenance.trigger.push(risk.clone());
    statement.provenance.arguments.push((
        1,
        Stated {
            limits: vec![risk.clone()],
            ..Default::default()
        },
    ));
    let bytes = statement.encode().unwrap();
    let floor = write_floor(Some(bound.clone()), read(&bytes).unwrap().as_ref()).unwrap();
    assert!(!can_write(&floor, &bound));
    assert!(can_write(&bound, &floor));
    assert_eq!(floor.confidentiality.len(), 2);
    assert!(floor.confidentiality.contains(&risk));
    statement.provenance.trigger[0].push(Atom::User("ada".into()));
    assert!(read(&statement.encode().unwrap()).is_err());
}
