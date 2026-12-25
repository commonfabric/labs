//! A person's own harness finds the requests of that person in the space that
//! asked, through the view `requests`, and carries them out with verbs of the
//! space (EFFECT-84, EFFECT-85). Both need a session of that person or one that
//! acts for them.

use commonfabric_core_exec::{
    outbox::OutboxCheck,
    space_instance::{
        Call,
        following::Event,
        requests::{Command, PersonRequest, VERBS, told},
    },
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label, can_write, join_confidentiality};
use commonfabric_core_store::{
    LabelClassId,
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    outbox::{Outbox, Request},
    schema::{Value, outcome::Disposition},
};
use serde_json::json;

use super::{Peer, create::Live, views};
use crate::{
    HostResult,
    auth::did,
    connectors::AgentPayload,
    lifecycle::now,
    protocol::{EventMessage, Outcome, ReasonClass},
    queue::rejected,
};

/// Whether this handler number is one of the verbs for requests.
pub(super) fn is_verb(handler: u32) -> bool {
    VERBS.iter().any(|&(_, verb, _)| verb as u32 == handler)
}

/// Carries out one verb. The caller hides what the session may not know, and
/// publishes the outcome.
pub(super) fn settle(live: &mut Live, peer: &Peer, message: &EventMessage) -> HostResult<Outcome> {
    let invalid = || rejected(ReasonClass::Invalid);
    let verb = VERBS.iter().find(|v| v.1 as u32 == message.handler);
    let Some(&(name, verb, _)) = verb else {
        return Ok(invalid());
    };
    if message.plan.is_some_and(|hash| hash != views::plan().0)
        || message.owning_row.is_some()
        || !message.dependencies.is_empty()
        || message.client_event_id.len() < 16
        || !matches!(message.session_values.as_slice(), [] | [0, 0, 0, 0])
        || message.evidence.is_some()
    {
        return Ok(invalid());
    }
    // A session that acts for the person needs this verb in its delegation.
    if !peer.verified.permits(views::LINEAGE.0, name) {
        return Ok(rejected(ReasonClass::NotFound));
    }
    let args = commonfabric_core_abi::space::read_arguments(&message.arguments);
    let Some((id, command)) = args.and_then(|args| Command::parse(verb, &args)) else {
        return Ok(invalid());
    };
    let actor = peer.session.principal;
    let target = EventTarget {
        instance: live.instance,
        handler: message.handler,
        owning_row: None,
    };
    let key = &message.client_event_id;
    if let Some(receipt) = live.core.store().space_receipt(actor, target, key)? {
        return Ok(Outcome::Receipt(Box::new(receipt)));
    }
    let entry = live.core.person_request(actor, id)?;
    let classes = LabelStore::open(live.core.store())?;
    let asked =
        |entry: &PersonRequest| Reader::new(peer, &classes).stored(entry.request.request_label);
    let found = entry.and_then(|entry| Some((asked(&entry)?, entry.request)));
    let Some((asked, request)) = found else {
        return Ok(rejected(ReasonClass::NotFound));
    };
    let time = now() as i64;
    let mut permitted = true;
    if command.works() {
        let effects = live.application.effects.clone();
        let check = OutboxCheck {
            sinks: effects.specs(),
            subject: did,
        };
        match (check.verify(live.core.store(), &request, time), &command) {
            (Ok(sink), Command::Settle(result)) if result.len() > sink.max_response_bytes => {
                return Ok(rejected(ReasonClass::Budget));
            }
            (verified, _) => permitted = verified.is_ok(),
        }
    }
    let floor = peer.verified.write_bound();
    let label = match (&command, &floor) {
        // Everybody who may read the request sees that it is gone.
        (Command::Remove, Some(floor)) => can_write(floor, &asked).then_some(asked),
        _ => written(&request, floor.as_ref(), command.writes()),
    };
    permitted &= label.is_some();
    let class = match label {
        Some(label) if permitted && command.writes() => live.core.intern_label(label)?,
        _ => 0,
    };
    let digest = content_hash(&message.arguments);
    live.core.set_authenticated_call(
        Call {
            instance: live.instance,
            key: key.clone(),
            digest,
            created: message.created_at_ms as i64,
            provenance: peer.provenance(),
        },
        peer.verified.invocation_proof(message),
    );
    let event = Event {
        session: peer.session,
        key,
        now_ms: time,
        permitted,
    };
    let step = command.step(PrincipalId(peer.session.session_signing_key), class);
    let receipt = live.core.step_request(event, verb, digest, id, step);
    live.core.set_call(None);
    let receipt = receipt?;
    live.read_position()?;
    Ok(Outcome::Receipt(Box::new(receipt)))
}

/// The label of what this outcome of a verb tells, or nothing if the session
/// may not know it. What it tells about the state of a request has the label
/// of the column `state`.
pub(super) fn observed(
    live: &Live,
    peer: &Peer,
    outcome: &Disposition,
) -> HostResult<Option<Label>> {
    let Some(id) = told(outcome) else {
        return Ok(Some(Label::default()));
    };
    let person = peer.session.principal;
    let request = Outbox::lookup(live.core.store(), id)?.filter(|r| r.principal == person);
    let Some(request) = request else {
        return Ok(None);
    };
    let classes = LabelStore::open(live.core.store())?;
    let reader = Reader::new(peer, &classes);
    // The labels of what a run wrote are deleted with the request. The person
    // may read all of them.
    let course = match live.core.person_request(person, id)? {
        Some(entry) => reader.course(&entry),
        None => peer
            .verified
            .owner_metadata()
            .then(|| request.binding.response_label.clone()),
    };
    let asked = reader.stored(request.request_label);
    Ok(course.filter(|_| asked.is_some()))
}

/// The label of what a session writes to the request, or nothing if the limits
/// of the session exceed those of the answer that the pattern declared. `text`
/// says whether that is a milestone or a result, which can have a label of its
/// own.
fn written(request: &Request, floor: Option<&Label>, text: bool) -> Option<Label> {
    let mut label = request.binding.response_label.clone();
    let Some(floor) = floor else {
        return Some(label);
    };
    // RULING-PENDING(IDENT-26) A run with no declared ceiling may raise its
    // result and milestones to the actual conversation.
    if text && AgentPayload::decode(&request.payload_bytes).is_some_and(|task| task.unbounded) {
        label.confidentiality =
            join_confidentiality(&label.confidentiality, &floor.confidentiality);
    }
    can_write(floor, &label).then_some(label)
}

/// What one session may read.
struct Reader<'a> {
    peer: &'a Peer,
    classes: &'a LabelStore,
    clearance: Clearance,
}

impl<'a> Reader<'a> {
    fn new(peer: &'a Peer, classes: &'a LabelStore) -> Self {
        Self {
            peer,
            classes,
            clearance: crate::describe::clearance(peer.session.principal, classes),
        }
    }

    /// The label, if the session may read what bears it.
    fn readable(&self, shape: &FactoredLabel) -> Option<Label> {
        let label = plain(shape)?;
        let admitted = self.clearance.allows(shape) && self.peer.verified.admits_label(&label);
        admitted.then_some(label)
    }

    fn stored(&self, class: LabelClassId) -> Option<Label> {
        self.readable(self.classes.class_shape(class)?)
    }

    /// The label of the state, the claims and the times. The course of a run
    /// can depend on everything that the run read, as its answer does. A run
    /// without a declared ceiling says what that was when it writes something.
    fn course(&self, entry: &PersonRequest) -> Option<Label> {
        let report = entry.lease.report.as_ref().map(|report| report.label);
        let result = entry.lease.result.as_ref().map(|(_, class)| *class);
        let mut course = Label {
            confidentiality: entry.request.binding.response_label.confidentiality.clone(),
            ..Default::default()
        };
        for class in [report, result].into_iter().flatten() {
            let label = plain(self.classes.class_shape(class)?)?;
            course.confidentiality =
                join_confidentiality(&course.confidentiality, &label.confidentiality);
        }
        self.readable(&FactoredLabel::new(course, vec![]).ok()?)
    }
}

/// A row of the view, whose columns are in the order of its declaration. A
/// column that the session may not read has no value.
pub(super) struct Shown {
    pub id: [u8; 32],
    pub existence: Label,
    pub fields: Vec<(Option<Value>, Label)>,
}

/// The requests of this session's person that the session may read. The ones
/// that wait for an answer come first, the oldest before the others. The rest
/// follow, the latest first.
pub(super) fn shown(live: &Live, peer: &Peer) -> HostResult<Vec<Shown>> {
    let mut requests = live.core.person_requests(peer.session.principal)?;
    if requests.is_empty() {
        return Ok(vec![]);
    }
    let now_ms = now() as i64;
    let classes = LabelStore::open(live.core.store())?;
    let reader = Reader::new(peer, &classes);
    requests.sort_by_cached_key(|entry| {
        // The place in the list must not tell a state that is not shown.
        let state = reader.course(entry).map(|_| entry.state(now_ms));
        let ended = match state {
            Some(state) => !matches!(state, "waiting" | "claimed"),
            None => entry.request.expires_at_ms <= now_ms,
        };
        let asked = entry.request.enqueued_at_ms;
        (ended, if ended { -asked } else { asked })
    });
    let rows = requests.iter().filter_map(|entry| {
        let existence = reader.stored(entry.request.request_label)?;
        let fields = fields(entry, now_ms, &existence, &reader)?.into_iter();
        let fields = fields.map(|(value, label)| (value, peer.verified.redact(label)));
        Some(Shown {
            id: entry.request.request_id,
            fields: fields.collect(),
            existence: peer.verified.redact(existence),
        })
    });
    Ok(rows.collect())
}

/// A label that needs no exchange unit to be read.
fn plain(shape: &FactoredLabel) -> Option<Label> {
    shape.exchange_units().is_empty().then(|| Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

/// A longer result is only in the pattern that asked. So a row fits in a frame.
const LONGEST_SHOWN_RESULT: usize = 1 << 20;

/// The columns in the order of [`VIEW`]. `asked` is the label of the request.
///
/// [`VIEW`]: commonfabric_core_exec::space_instance::requests::VIEW
fn fields(
    entry: &PersonRequest,
    now_ms: i64,
    asked: &Label,
    reader: &Reader<'_>,
) -> Option<Vec<(Option<Value>, Label)>> {
    let (request, lease) = (&entry.request, &entry.lease);
    // The connector lets no harness claim a request without a prompt.
    let task = AgentPayload::of(request, asked)?;
    let text = |value: &str| Some(Value::text(&value.into()));
    let json = |value: serde_json::Value| Some(Value::text(&value.to_string().as_str().into()));
    let bytes = |value: &[u8]| Some(Value::Bytes(value.to_vec()));
    let int = |value: i64| Some(Value::Int(value));
    let ceiling = Label {
        confidentiality: request.binding.response_label.confidentiality.clone(),
        ..Default::default()
    };
    let asked = |value| (value, asked.clone());
    let course = reader.course(entry);
    let course = |value: Option<Value>| match &course {
        Some(label) => (value, label.clone()),
        None => asked(None),
    };
    // A value whose label the session may not read is absent on its own.
    let written = |class: Option<LabelClassId>, value: Option<Value>| match class
        .and_then(|class| reader.stored(class))
    {
        Some(label) => (value, label),
        None => asked(None),
    };
    let claimed = lease.claims > 0;
    let report = lease.report.as_ref();
    let reported = report.map(|report| report.label);
    let result = lease.result.as_ref();
    let answer = result.filter(|(text, _)| text.len() <= LONGEST_SHOWN_RESULT);
    let answer = answer.map(|(text, _)| Value::Text(text.clone()));
    Some(vec![
        asked(bytes(&request.request_id)),
        course(text(entry.state(now_ms))),
        asked(bytes(&request.binding.instance)),
        asked(int(request.enqueued_at_ms)),
        asked(int(request.expires_at_ms)),
        asked(json(json!(task.parts))),
        asked(json(json!(task.inputs))),
        asked(json(json!(task.tools))),
        asked(if task.profile.is_empty() {
            None
        } else {
            text(&task.profile)
        }),
        asked(if task.schema.is_null() {
            None
        } else {
            json(task.schema)
        }),
        // A run without a declared ceiling reads what its session may read.
        asked(if task.unbounded {
            None
        } else {
            json(json!(ceiling))
        }),
        asked(Some(Value::Bool(task.progress))),
        course(int(lease.claims.into())),
        course(lease.holder.and_then(|key| bytes(&key.0))),
        course(claimed.then_some(Value::Int(lease.claimed_at_ms))),
        course(claimed.then_some(Value::Int(lease.until_ms))),
        written(reported, report.and_then(|report| text(&report.message))),
        written(reported, int(lease.reports.into())),
        written(reported, report.and_then(|report| int(report.at_ms))),
        written(result.map(|(_, class)| *class), answer),
    ])
}
