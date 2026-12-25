//! Gives the log a class for each label that a session stated with an event.
//! The event does not run with these labels.

use commonfabric_core_exec::client::supplied_label;
use commonfabric_core_kernel::{Atom, Confidentiality, FactoredLabel, Label, Stated};
use commonfabric_core_protocol::{
    Error,
    statement::{MAX_LIMITS, Statement},
};
use commonfabric_core_store::{
    events::PrincipalId,
    labels::{self, LabelStore, LabelWriteTx},
    log::{LoggedOrigin, LoggedProvenance},
};

use super::chain::Verified;
use crate::{
    auth::did,
    protocol::{ReasonClass, call},
};

/// The most classes that one event adds to its space, which keeps every class
/// in memory. The log has no labels for an event that needs more.
const MAX_NEW_CLASSES: usize = 256;

/// What a session stated with an event, as the log identifies it.
pub(crate) struct Origins {
    plan: Option<[u8; 32]>,
    trigger: Origin,
    arguments: Vec<(u32, Origin)>,
    fields: Vec<Origin>,
    /// The bytes of the limits, each counted once for every value that has it.
    pub(crate) limits_len: usize,
}

struct Origin {
    class: FactoredLabel,
    expires: Option<u64>,
    from: Option<u32>,
}

impl Origins {
    /// Reads what the session of `actor` stated with an event. The error is the
    /// reason to refuse a message that the server cannot read.
    pub(crate) fn read(
        session: &Verified,
        actor: PrincipalId,
        statement: &[u8],
    ) -> Result<Option<Self>, call::Reason> {
        if statement.is_empty() {
            return Ok(None);
        }
        let measured = Statement::decode_measured(statement).map_err(|error| match error {
            Error::Limit => call::Reason::detailed(call::Detail::Limit {
                limit: call::Limit::EventBytes,
                value: MAX_LIMITS as u64,
            }),
            _ => call::Reason::new(ReasonClass::Invalid),
        })?;
        Self::restored(session, actor, measured).map(Some)
    }

    fn restored(
        session: &Verified,
        actor: PrincipalId,
        (statement, limits_len): (Statement, usize),
    ) -> Result<Self, call::Reason> {
        // A model chose the values of a session that acts for somebody.
        let typing = !session.acts_for();
        let limited = |mut limits: Confidentiality, typed| -> Result<Origin, call::Reason> {
            session.restore(&mut limits);
            let expires = limits.iter().flatten().filter_map(|atom| match atom {
                Atom::Expires(time) => Some(*time),
                _ => None,
            });
            let expires = expires.min();
            let label = Label {
                confidentiality: limits,
                ..if typed && typing {
                    supplied_label(did(&actor.0))
                } else {
                    Label::default()
                }
            };
            let label = FactoredLabel::try_from(label)
                .map_err(|_| call::Reason::new(ReasonClass::Invalid))?;
            Ok(Origin {
                class: label.class_shape(),
                expires,
                from: None,
            })
        };
        let origin = |stated: Stated| -> Result<Origin, call::Reason> {
            Ok(Origin {
                from: stated.from,
                ..limited(stated.limits, stated.typed)?
            })
        };
        let provenance = statement.provenance;
        let arguments = provenance.arguments.into_iter();
        let copied = arguments.as_slice().iter().any(|(_, s)| s.from.is_some())
            || provenance.fields.iter().any(|s| s.from.is_some());
        Ok(Self {
            plan: statement
                .control
                .filter(|_| copied)
                .map(|control| control.at.plan),
            trigger: limited(provenance.trigger, false)?,
            arguments: arguments
                .map(|(id, stated)| origin(stated).map(|origin| (id, origin)))
                .collect::<Result<_, _>>()?,
            fields: provenance
                .fields
                .into_iter()
                .map(origin)
                .collect::<Result<_, _>>()?,
            limits_len,
        })
    }

    fn origins(&self) -> impl Iterator<Item = &Origin> {
        std::iter::once(&self.trigger)
            .chain(self.arguments.iter().map(|(_, origin)| origin))
            .chain(&self.fields)
    }

    /// The classes that the space does not have yet, or none if they are too
    /// many to add.
    pub(crate) fn unknown(&self, labels: &LabelStore) -> Vec<FactoredLabel> {
        let mut unknown = Vec::new();
        for Origin { class, .. } in self.origins() {
            if labels.find_class(class).is_none() && !unknown.contains(class) {
                if unknown.len() == MAX_NEW_CLASSES {
                    return Vec::new();
                }
                unknown.push(class.clone());
            }
        }
        unknown
    }

    /// The record for the log, if the space has every class.
    pub(crate) fn logged(&self, labels: &LabelStore) -> Option<Box<LoggedProvenance>> {
        let logged = |origin: &Origin| {
            Some(LoggedOrigin {
                label: labels.find_class(&origin.class)?,
                expires: origin.expires,
                from: origin.from,
            })
        };
        let arguments = self.arguments.iter();
        Some(Box::new(LoggedProvenance {
            trigger: logged(&self.trigger)?,
            plan: self.plan,
            arguments: arguments
                .map(|(id, origin)| Some((*id, logged(origin)?)))
                .collect::<Option<_>>()?,
            fields: self.fields.iter().map(logged).collect::<Option<_>>()?,
        }))
    }

    /// The bytes that the record adds to its entry in the log.
    pub(crate) fn logged_len(&self) -> usize {
        LoggedProvenance::byte_len_of(self.arguments.len(), self.fields.len())
    }
}

/// Adds the classes that [`Origins::unknown`] found to the space.
pub(crate) fn add_classes(
    unknown: &[FactoredLabel],
    labels: &mut LabelWriteTx<'_, '_>,
) -> labels::Result<()> {
    let mut classes = unknown.iter();
    classes.try_for_each(|class| labels.intern_class_shape(class).map(drop))
}

#[cfg(test)]
#[test]
fn an_event_adds_a_bounded_number_of_classes() -> crate::HostResult<()> {
    let mut store = commonfabric_core_store::binding::Store::open_in_memory()?;
    store.install_plan(&crate::exec_core::fixture::fixture())?;
    let mut labels = LabelStore::open(&store)?;
    let origin = |reader: usize| Origin {
        class: FactoredLabel::try_from(Label {
            confidentiality: vec![vec![Atom::User(reader.to_string())]],
            ..Default::default()
        })
        .unwrap(),
        expires: None,
        from: None,
    };
    // Two values with the same limits need one class.
    let origins = |count| Origins {
        plan: None,
        trigger: origin(0),
        arguments: vec![(0, origin(0))],
        fields: (1..count).map(origin).collect(),
        limits_len: 0,
    };
    let most = origins(MAX_NEW_CLASSES);
    let unknown = most.unknown(&labels);
    assert_eq!(unknown.len(), MAX_NEW_CLASSES);
    assert_eq!(most.logged(&labels), None);
    let too_many = origins(MAX_NEW_CLASSES + 1);
    assert!(too_many.unknown(&labels).is_empty());

    labels.write(&mut store, |tx| add_classes(&unknown, tx))?;
    assert!(most.unknown(&labels).is_empty());
    let logged = most.logged(&labels).unwrap();
    assert_eq!(logged.fields.len(), MAX_NEW_CLASSES - 1);
    assert_eq!(logged.byte_len(), most.logged_len());
    // One more class is not too many when the space has the others.
    assert_eq!(too_many.unknown(&labels).len(), 1);
    Ok(())
}
