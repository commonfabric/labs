//! Gives the log a class for each label that a session stated with an event.
//! The event does not run with these labels.

use commonfabric_core_kernel::{
    Atom, Confidentiality, FactoredLabel, Label, LabelDictionary, Stated,
};
use commonfabric_core_protocol::{
    Error,
    statement::{MAX_LIMITS, Statement},
};
use commonfabric_core_store::log::{LoggedOrigin, LoggedProvenance};

use super::*;

/// The most classes that one event adds to its space, which keeps every class
/// in memory. The log has no labels for an event that needs more.
const MAX_NEW_CLASSES: usize = 256;

/// What a session stated with an event, as the log identifies it.
pub(super) struct Origins {
    plan: Option<[u8; 32]>,
    trigger: Origin,
    arguments: Vec<(u32, Origin)>,
    fields: Vec<Origin>,
}

struct Origin {
    class: FactoredLabel,
    expires: Option<u64>,
    from: Option<u32>,
}

impl Origins {
    /// Reads the statement of an event. The error is the reason to refuse a
    /// message that the server cannot read.
    pub fn read(peer: &Peer, message: &EventMessage) -> Result<Option<Self>, call::Reason> {
        if message.statement.is_empty() {
            return Ok(None);
        }
        let statement = Statement::decode(&message.statement).map_err(|error| match error {
            Error::Limit => call::Reason::detailed(call::Detail::Limit {
                limit: call::Limit::EventBytes,
                value: MAX_LIMITS as u64,
            }),
            _ => call::Reason::new(ReasonClass::Invalid),
        })?;
        Self::restored(peer, statement).map(Some)
    }

    fn restored(peer: &Peer, statement: Statement) -> Result<Self, call::Reason> {
        let actor = peer.session.principal;
        // A model chose the values of a session that acts for somebody.
        let typing = !peer.session.acts_for;
        let limited = |mut limits: Confidentiality, typed| -> Result<Origin, call::Reason> {
            peer.verified.restore(&mut limits);
            let expires = limits.iter().flatten().filter_map(|atom| match atom {
                Atom::Expires(time) => Some(*time),
                _ => None,
            });
            let expires = expires.min();
            let label = Label {
                confidentiality: limits,
                ..if typed && typing {
                    authored(actor)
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
        })
    }

    fn origins(&self) -> impl Iterator<Item = &Origin> {
        std::iter::once(&self.trigger)
            .chain(self.arguments.iter().map(|(_, origin)| origin))
            .chain(&self.fields)
    }

    /// The classes that the space does not have yet, or none if they are too
    /// many to add.
    pub fn unknown(&self, labels: &LabelStore) -> Vec<FactoredLabel> {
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
    pub fn logged(&self, labels: &LabelStore) -> Option<Box<LoggedProvenance>> {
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
}

/// Checks in a debug build that the page of a reviewed press stated the limits
/// of the columns that the server now reads for it. The caller has checked that
/// the space did not change since the delivery that the signed review names. A
/// page that shows another delivery can state other limits.
pub(super) fn check_captures(
    peer: &Peer,
    message: &EventMessage,
    captures: &BTreeMap<u32, Datum>,
    labels: &LabelDictionary,
) {
    fn limits(value: &Datum, labels: &LabelDictionary, stated: &mut Stated) {
        let label = labels.resolve(&value.label).expect("a label of the event");
        stated.limit(label.confidentiality());
        for child in value.children() {
            limits(child, labels, stated);
        }
    }
    let comparable = |limits| {
        FactoredLabel::try_from(Label {
            confidentiality: limits,
            ..Default::default()
        })
        .expect("limits of a value")
    };
    let Ok(statement) = Statement::decode(&message.statement) else {
        return;
    };
    let reviewed = crate::directory::gesture::reviewed_delivery(message);
    if reviewed.is_none() || statement.delivery != reviewed {
        return;
    }
    for (id, value) in captures {
        let mut read = Stated::default();
        limits(value, labels, &mut read);
        let mut arguments = statement.provenance.arguments.iter();
        let argument = arguments.find(|(argument, _)| argument == id);
        let mut stated = argument.map_or_else(Vec::new, |(_, stated)| stated.limits.clone());
        peer.verified.restore(&mut stated);
        debug_assert!(
            comparable(stated).confidentiality_equivalent(&comparable(read.limits)),
            "the page stated other limits for argument {id} of a reviewed press"
        );
    }
}

#[cfg(test)]
#[test]
fn an_event_adds_a_bounded_number_of_classes() -> HostResult<()> {
    let mut store = Store::open_in_memory()?;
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
    };
    let most = origins(MAX_NEW_CLASSES);
    let unknown = most.unknown(&labels);
    assert_eq!(unknown.len(), MAX_NEW_CLASSES);
    assert_eq!(most.logged(&labels), None);
    let too_many = origins(MAX_NEW_CLASSES + 1);
    assert!(too_many.unknown(&labels).is_empty());

    labels.write(&mut store, |tx| {
        let mut classes = unknown.iter();
        classes.try_for_each(|class| tx.intern_class_shape(class).map(drop))
    })?;
    assert!(most.unknown(&labels).is_empty());
    assert_eq!(
        most.logged(&labels).unwrap().fields.len(),
        MAX_NEW_CLASSES - 1
    );
    // One more class is not too many when the space has the others.
    assert_eq!(too_many.unknown(&labels).len(), 1);
    Ok(())
}
