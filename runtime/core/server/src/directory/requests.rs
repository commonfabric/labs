//! A person's own harness finds the requests of that person in the space that
//! asked, through the view `requests`, and carries them out with verbs of the
//! space (EFFECT-84, EFFECT-85). Both need a session of that person or one that
//! acts for them.

use commonfabric_core_exec::{
    outbox::OutboxCheck,
    space_instance::{
        Call,
        following::Event,
        requests::{Command, PersonRequest, Phase, VERBS, told},
    },
};
use commonfabric_core_ir::{bundle::content_hash, identity::Id, plan::Text};
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label, can_write, join_confidentiality};
use commonfabric_core_store::{
    LabelClassId,
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    outbox::Request,
    schema::{Value, outcome::Disposition},
};
use serde_json::json;
use std::collections::BTreeMap;

use super::{Peer, create::Live, views};
use crate::{
    HostResult,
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
pub(super) fn settle(
    live: &mut Live,
    peer: &Peer,
    message: &EventMessage,
    progress: &mut Option<[u8; 32]>,
) -> HostResult<Outcome> {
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
    // Those who may read the space have the view and its verbs. A session that
    // acts for the person needs this verb in its delegation.
    let member = peer.access(live).is_some_and(|role| role.can_read());
    if !member || !peer.verified.permits(views::LINEAGE.0, name) {
        return Ok(rejected(ReasonClass::NotFound));
    }
    let args = commonfabric_core_abi::space::read_arguments(&message.arguments);
    let Some((id, command)) = args.and_then(|args| Command::parse(verb, &args)) else {
        return Ok(invalid());
    };
    // A session whose bound hides the space may write there (IDENT-17). What
    // the request says then refuses it as a missing request does.
    let hidden = peer.direct_read(live).is_none();
    let refused = |class| rejected(if hidden { ReasonClass::NotFound } else { class });
    let actor = peer.session.principal;
    let target = EventTarget {
        instance: live.instance,
        handler: message.handler,
        owning_row: None,
    };
    let key = &message.client_event_id;
    if let Some(receipt) = live.core.store().space_receipt(actor, target, key)? {
        // Publication can fail after commit. Rebuild the wake from the
        // receipt, since another use of the key may carry different arguments.
        if matches!(command, Command::Claim(_) | Command::Report(_))
            && matches!(receipt.disposition, Disposition::Committed { .. })
            && let Some(asked) = told(&receipt.disposition)
            && let Some(entry) = live.core.person_request(actor, asked)?
            && entry.request.binding.owning_row.is_some()
        {
            *progress = Some(entry.request.binding.instance);
        }
        return Ok(Outcome::Receipt(Box::new(receipt)));
    }
    let entry = live.core.person_request(actor, id)?;
    let classes = LabelStore::open(live.core.store())?;
    let reader = Reader::new(peer, &classes);
    let entry = entry.filter(|entry| entry.lease.phase != Phase::Removed);
    let found = entry.and_then(|e| Some((reader.stored(e.request.request_label)?, e)));
    let Some((asked, entry)) = found else {
        return Ok(rejected(ReasonClass::NotFound));
    };
    let request = &entry.request;
    let time = now() as i64;
    // Once the time for an answer has passed or the pattern no longer wants
    // one, the state refuses the step.
    if command.works() && !request.canceled && time < request.expires_at_ms {
        let effects = live.application.effects.clone();
        let check = OutboxCheck {
            sinks: effects.specs(),
        };
        let Ok(sink) = check.verify(live.core.store(), request, time) else {
            return Ok(refused(ReasonClass::Policy));
        };
        if matches!(&command, Command::Settle(result) if result.len() > sink.max_response_bytes) {
            return Ok(refused(ReasonClass::Budget));
        }
    }
    let floor = match crate::lifecycle::statement::read(&message.statement) {
        Ok(statement) => crate::lifecycle::statement::write_floor(
            peer.verified.write_bound(),
            statement.as_ref(),
        ),
        Err(_) => return Ok(invalid()),
    };
    let label = if matches!(command, Command::Remove) {
        // Everybody who may read the request sees that it is gone, and knows
        // then that the pattern had its answer. So the step needs a session
        // that may read the state.
        let knows = reader.course(&entry).is_some();
        let hides = floor.is_some_and(|floor| !can_write(&floor, &asked));
        (knows && !hides).then_some(asked)
    } else {
        written(request, floor.as_ref(), command.writes())
    };
    let Some(mut label) = label else {
        return Ok(refused(ReasonClass::Policy));
    };
    let class = if command.writes() {
        // Whether this text is stored depends on what the runs did before.
        let before = reader.wrote(&entry).ok_or("Unknown label of a lease")?;
        label.confidentiality =
            join_confidentiality(&before.confidentiality, &label.confidentiality);
        live.core.intern_label(label)?
    } else {
        0
    };
    let marker = if matches!(command, Command::Claim(_) | Command::Report(_)) {
        live.request_marker(request)?
    } else {
        None
    };
    let reports = marker.is_some();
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
        permitted: true,
    };
    let step = command.step(PrincipalId(peer.session.session_signing_key), class);
    let receipt = live
        .core
        .step_request(event, verb, digest, id, step, marker);
    live.core.set_call(None);
    let receipt = receipt?;
    live.read_position()?;
    if reports && matches!(receipt.disposition, Disposition::Committed { .. }) {
        *progress = Some(request.binding.instance);
    }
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
    if !peer.access(live).is_some_and(|role| role.can_read()) {
        return Ok(None);
    }
    let Some(entry) = live.core.person_request(peer.session.principal, id)? else {
        return Ok(None);
    };
    let classes = LabelStore::open(live.core.store())?;
    let reader = Reader::new(peer, &classes);
    let asked = reader.stored(entry.request.request_label);
    Ok(reader.course(&entry).filter(|_| asked.is_some()))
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
        let person = peer.session.principal;
        let limit = peer.verified.limit_as(person);
        Self {
            peer,
            classes,
            clearance: crate::describe::clearance(person, classes, limit.as_ref())
                .for_labeled_delivery(),
        }
    }

    /// The label, if the session may read what bears it.
    fn readable(&self, shape: &FactoredLabel) -> Option<Label> {
        let label = plain(shape)?;
        self.clearance.allows(shape).then_some(label)
    }

    fn stored(&self, class: LabelClassId) -> Option<Label> {
        self.readable(self.classes.class_shape(class)?)
    }

    /// The label of all that runs have written for the request so far. A run
    /// without a declared ceiling says what it read when it writes something.
    fn wrote(&self, entry: &PersonRequest) -> Option<Label> {
        match entry.lease.label {
            Some(class) => plain(self.classes.class_shape(class)?),
            None => Some(entry.request.binding.response_label.clone()),
        }
    }

    /// The label of the state, the claims and the times, if the session may
    /// read them. The course of a run can depend on everything that the run
    /// read, as its answer does.
    fn course(&self, entry: &PersonRequest) -> Option<Label> {
        let course = Label {
            confidentiality: self.wrote(entry)?.confidentiality,
            ..Default::default()
        };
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
    // An instance can have a label of its own, which hides that it exists.
    let mut instances = BTreeMap::new();
    let rows = requests.iter().filter_map(|entry| {
        let existence = reader.stored(entry.request.request_label)?;
        let id = entry.request.binding.instance;
        let instance = instances.entry(id).or_insert_with(|| {
            let found = live.readable_instance(peer, Id::from_bytes(id), None);
            found.map(|(_, label)| label)
        });
        let fields = fields(entry, now_ms, &existence, instance.as_ref(), &reader)?.into_iter();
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
/// and `instance` the one of the instance that asked, if the session may know
/// that it exists.
///
/// [`VIEW`]: commonfabric_core_exec::space_instance::requests::VIEW
fn fields(
    entry: &PersonRequest,
    now_ms: i64,
    asked: &Label,
    instance: Option<&Label>,
    reader: &Reader<'_>,
) -> Option<Vec<(Option<Value>, Label)>> {
    let (request, lease) = (&entry.request, &entry.lease);
    // The connector lets no harness claim a request without a prompt.
    let mut task = AgentPayload::of(request, asked)?;
    for (_, label) in &mut task.parts {
        *label = reader.peer.verified.redact(std::mem::take(label));
    }
    let mut names_instance = false;
    for reference in task.inputs.values_mut() {
        if reference.get("collection").is_some() {
            names_instance = true;
            reference["instance"] = json!(crate::auth::hex(&request.binding.instance));
        }
    }
    // A page carries no longer text. The rest of the row stays without it.
    let text = |value: &str| {
        let text = Text::from(value);
        text.fits_value_limit().then(|| Value::text(&text))
    };
    let json = |value: serde_json::Value| text(&value.to_string());
    let bytes = |value: &[u8]| Some(Value::Bytes(value.to_vec()));
    let int = |value: i64| Some(Value::Int(value));
    let ceiling = Label {
        confidentiality: request.binding.response_label.confidentiality.clone(),
        ..Default::default()
    };
    let instance = instance.map(|existence| Label {
        confidentiality: join_confidentiality(&asked.confidentiality, &existence.confidentiality),
        integrity: asked.integrity.clone(),
    });
    let asked = |value| (value, asked.clone());
    let course = reader.course(entry);
    let course = |value: Option<Value>| match &course {
        Some(label) => (value, label.clone()),
        None => asked(None),
    };
    let wrote = lease.label.and_then(|class| reader.stored(class));
    let written = |value: Option<Value>| match &wrote {
        Some(label) => (value, label.clone()),
        None => asked(None),
    };
    let claimed = lease.claims > 0;
    let report = lease.report.as_ref();
    let result = lease.result.as_deref();
    let result = result.and_then(|bytes| {
        commonfabric_core_exec::space_instance::requests::failure(bytes)
            .map(|(_, message)| message)
            .or_else(|| std::str::from_utf8(bytes).ok())
    });
    let inputs = if names_instance {
        match &instance {
            Some(label) => (json(json!(task.inputs)), label.clone()),
            None => asked(None),
        }
    } else {
        asked(json(json!(task.inputs)))
    };
    Some(vec![
        asked(bytes(&request.request_id)),
        course(text(entry.state(now_ms))),
        match instance {
            Some(label) => (bytes(&request.binding.instance), label),
            None => asked(None),
        },
        asked(int(request.enqueued_at_ms)),
        asked(int(request.expires_at_ms)),
        asked(json(json!(task.parts))),
        inputs,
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
            json(json!(reader.peer.verified.redact(ceiling)))
        }),
        asked(Some(Value::Bool(task.progress))),
        course(int(lease.claims.into())),
        course(lease.holder.and_then(|key| bytes(&key.0))),
        course(claimed.then_some(Value::Int(lease.claimed_at_ms))),
        course(claimed.then_some(Value::Int(lease.until_ms))),
        written(report.and_then(|report| text(&report.message))),
        written(report.and_then(|_| int(lease.reports.into()))),
        written(report.and_then(|report| int(report.at_ms))),
        written(result.and_then(text)),
        asked(None),
        asked(int(task.hops.into())),
    ])
}

/// A server listing carries no prompt or result. A locator never grants
/// access. Read the source space's current membership, lease and labels at
/// the same position, without acquiring another space's writer.
pub(super) fn all(live: &Live, peer: &Peer, include_removed: bool) -> HostResult<Vec<Shown>> {
    use commonfabric_core_exec::roles::SpaceRoles;
    use commonfabric_core_store::{binding::ParkedRead, outbox::Outbox};
    let directory = live
        .application
        .directory
        .upgrade()
        .ok_or("Directory closed")?;
    directory.watch_requests(live.core.space_id());
    let person = peer.session.principal;
    let mut rows = Vec::new();
    let time = now() as i64;
    for space in directory.catalog.request_spaces(person)? {
        if !peer.verified.covers(&space) || directory.fenced(space) {
            continue;
        }
        let path = super::layout::locate(&directory.space_root(space).join("data"), space)?;
        let source = ParkedRead::open(path.join("space.sqlite"))?;
        let snapshot = source.snapshot();
        let members = snapshot.request_members()?;
        if !peer
            .own_role(&SpaceRoles::new(&members))
            .is_some_and(|role| role.can_read())
        {
            continue;
        }
        let classes = LabelStore::load(&snapshot)?;
        let reader = Reader::new(peer, &classes);
        for (id, lease) in snapshot.request_leases(person, include_removed)? {
            let Some(request) = Outbox::at(&snapshot, id)? else {
                continue;
            };
            let Some(label) = reader.stored(request.request_label) else {
                continue;
            };
            let entry = PersonRequest { request, lease };
            let existence = peer.verified.redact(label);
            let mut fields = vec![
                (None, existence.clone());
                commonfabric_core_exec::space_instance::requests::VIEW
                    .2
                    .len()
            ];
            fields[0].0 = Some(Value::Bytes(id.to_vec()));
            if entry.lease.phase == Phase::Removed {
                // EFFECT-85 lets everyone who could see the request see
                // its removal, even if the last report was more private.
                fields[1].0 = Some(Value::text(&"removed".into()));
            } else if let Some(label) = reader.course(&entry) {
                fields[1] = (
                    Some(Value::text(&entry.state(time).into())),
                    peer.verified.redact(label),
                );
            }
            fields[20].0 = Some(Value::text(&crate::auth::did(&space).as_str().into()));
            rows.push(Shown {
                id: content_hash(&[space, id].concat()),
                fields,
                existence,
            });
        }
    }
    Ok(rows)
}

impl Live {
    pub(in crate::directory) fn requests_changed(&mut self) -> HostResult<()> {
        if let Some(directory) = self.application.directory.upgrade() {
            let people = self.core.store().read(|snapshot| snapshot.requesters())?;
            let id = self.core.space_id();
            directory.catalog.replace_requests(id, &people)?;
            directory.refresh_requests(id);
        }
        self.publish_requests()
    }
}
