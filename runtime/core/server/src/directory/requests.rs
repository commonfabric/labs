//! A person's own harness finds the requests of that person in the space that
//! asked, through the view `requests`, and carries them out with verbs of the
//! space (EFFECT-55). Both need a session of that person or one that acts for
//! them.

use commonfabric_core_exec::{
    outbox::OutboxCheck,
    space_instance::{
        Call,
        following::Event,
        requests::{Command, PersonRequest, VERBS},
    },
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{FactoredLabel, Label, can_write, join_confidentiality};
use commonfabric_core_store::{
    LabelClassId,
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    outbox::{self, Outbox, Request},
    schema::Value,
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

/// Carries out one verb. The caller publishes the outcome.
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
    let args = commonfabric_core_abi::space::read_arguments(&message.arguments);
    let Some((id, command)) = args.and_then(|args| Command::parse(verb, &args)) else {
        return Ok(invalid());
    };
    if matches!(&command, Command::Settle(result) if result.len() > outbox::largest_response()) {
        return Ok(rejected(ReasonClass::Budget));
    }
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
    let time = now() as i64;
    let effects = live.application.effects.clone();
    let check = OutboxCheck {
        sinks: effects.specs(),
        subject: did,
    };
    let request = Outbox::lookup(live.core.store(), id)?.filter(|r| r.principal == actor);
    // A session that acts for the person needs this verb in its delegation. What
    // a run writes has at least the limits of what the run could read.
    let label = request
        .as_ref()
        .filter(|request| {
            peer.verified.permits(views::LINEAGE.0, name)
                && (!command.works() || check.verify(live.core.store(), request, time).is_ok())
        })
        .and_then(|request| written(request, peer.verified.write_bound().as_ref()));
    let permitted = label.is_some();
    let class = live.core.intern_label(label.unwrap_or_default())?;
    live.core.set_authenticated_call(
        Call {
            instance: live.instance,
            key: key.clone(),
            digest: content_hash(&message.arguments),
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
    let digest = content_hash(&message.arguments);
    let receipt = live.core.step_request(event, verb, digest, id, step)?;
    Ok(Outcome::Receipt(Box::new(receipt)))
}

/// The label of what a run writes to the request, or nothing if the limits of
/// its session exceed those of the answer that the pattern declared.
fn written(request: &Request, floor: Option<&Label>) -> Option<Label> {
    let mut label = request.binding.response_label.clone();
    let Some(floor) = floor else {
        return Some(label);
    };
    // RULING-PENDING(IDENT-26) A run with no declared ceiling may raise its
    // result and milestones to the actual conversation.
    if AgentPayload::decode(&request.payload_bytes).is_some_and(|task| task.unbounded) {
        label.confidentiality =
            join_confidentiality(&label.confidentiality, &floor.confidentiality);
    }
    can_write(floor, &label).then_some(label)
}

/// A row of the view, whose columns are in the order of its declaration. A
/// column that the session may not read has no value.
pub(super) struct Shown {
    pub id: [u8; 32],
    pub existence: Label,
    pub fields: Vec<(Option<Value>, Label)>,
}

/// The requests of this session's person that the session may read.
pub(super) fn shown(live: &Live, peer: &Peer) -> HostResult<Vec<Shown>> {
    let requests = live.core.person_requests(peer.session.principal)?;
    if requests.is_empty() {
        return Ok(vec![]);
    }
    let classes = LabelStore::open(live.core.store())?;
    let clearance = crate::describe::clearance(peer.session.principal, &classes);
    let readable = |shape: &FactoredLabel| -> Option<Label> {
        let label = plain(shape)?;
        (clearance.allows(shape) && peer.verified.admits_label(&label)).then_some(label)
    };
    let stored = |class: LabelClassId| {
        let shape = classes.dictionary().resolve(classes.label(class)?);
        readable(shape.ok()?)
    };
    let now_ms = now() as i64;
    let rows = requests.iter().filter_map(|entry| {
        let existence = stored(entry.request.request_label)?;
        // The course of a run can depend on everything that the run read, as
        // its answer does.
        let course = Label {
            confidentiality: entry.request.binding.response_label.confidentiality.clone(),
            ..Default::default()
        };
        let course = FactoredLabel::new(course, vec![]).ok();
        let course = course.and_then(|shape| readable(&shape));
        let fields = fields(entry, now_ms, &existence, course.as_ref(), &stored)?;
        let fields = fields.into_iter();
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

/// The columns in the order of [`VIEW`]. `asked` is the label of the request,
/// and `course` that of what became of it, if the session may read that.
///
/// [`VIEW`]: commonfabric_core_exec::space_instance::requests::VIEW
fn fields(
    entry: &PersonRequest,
    now_ms: i64,
    asked: &Label,
    course: Option<&Label>,
    stored: &dyn Fn(LabelClassId) -> Option<Label>,
) -> Option<Vec<(Option<Value>, Label)>> {
    let (request, lease) = (&entry.request, &entry.lease);
    let task = AgentPayload::decode(&request.payload_bytes)?;
    let text = |value: &str| Some(Value::text(&value.into()));
    let json = |value: serde_json::Value| Some(Value::text(&value.to_string().as_str().into()));
    let bytes = |value: &[u8]| Some(Value::Bytes(value.to_vec()));
    let int = |value: i64| Some(Value::Int(value));
    let ceiling = Label {
        confidentiality: request.binding.response_label.confidentiality.clone(),
        ..Default::default()
    };
    let asked = |value| (value, asked.clone());
    let course = |value: Option<Value>| match course {
        Some(label) => (value, label.clone()),
        None => asked(None),
    };
    // A value whose label the session may not read is absent on its own.
    let written = |class: Option<LabelClassId>, value: Option<Value>| match class.and_then(stored) {
        Some(label) => (value, label),
        None => asked(None),
    };
    let claimed = lease.claims > 0;
    let report = lease.report.as_ref();
    let reported = report.map(|report| report.label);
    let result = lease.result.as_ref();
    let answer = match result {
        Some((result, _)) => text(std::str::from_utf8(result).ok()?),
        None => None,
    };
    Some(vec![
        asked(bytes(&request.request_id)),
        course(text(entry.state(now_ms))),
        asked(bytes(&request.binding.instance)),
        asked(int(request.enqueued_at_ms)),
        asked(int(request.expires_at_ms)),
        asked(json(json!(task.parts))),
        asked(json(json!(task.inputs))),
        asked(json(json!(task.tools))),
        asked(text(&task.profile)),
        asked(json(task.schema)),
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
