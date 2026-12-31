//! Handler helpers for a messages relation. The binding holds plan and policy
//! inputs only. Pending requests, calls and proposals survive in the space.

use serde_json::Value as Json;
use std::collections::BTreeMap;

use commonfabric_core_ir::{bundle::content_hash, identity::SiteId};
use commonfabric_core_kernel::{
    Atom, Confidentiality, FactoredLabel, IntegrityAtom, Label, Principal, can_access, can_write,
    join_labels, make_principal,
    ref_writes::{Commit, ReferenceWrite},
};
use commonfabric_core_oplib::{
    Fuel,
    collections::{self, Data, Family, parse_json},
    value::ScalarValue,
};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error, Result, Row, RowLabels, Store},
    events::{EventTarget, PrincipalId, pending_internal},
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument},
    outbox::Outbox,
    schema::{Index, RelationKey, Value},
    sequencer::{BatchLimits, BatchOptions, BatchReport, EventOverlay, QueuedEvent, Sequencer},
};

use super::{
    OutboxCheck, OutboxRequest, OutboxResponse, RequestId, Role, SinkId, SpaceRoles,
    current_labels, idempotency_key, role,
};

type Id = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleKind {
    Person,
    Model,
    ToolCall,
    ToolResult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Settled,
    Error,
    Stopped,
}

/// A proposal is a call row that only the approval verb may settle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Direct,
    Proposal,
}

/// A call's target comes exclusively from the issuing request's handle table.
#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub target: Option<Id>,
    pub response: u64,
    pub ordinal: u32,
    pub kind: CallKind,
}

impl Call {
    /// The retry identity is independent of the admission queue's numeric
    /// ingress allocation and of the number of delivery attempts.
    pub fn retry_key(&self) -> Id {
        content_hash(
            &[
                b"dialog/tool/v1".as_slice(),
                &self.response.to_be_bytes(),
                &self.ordinal.to_be_bytes(),
            ]
            .concat(),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    pub id: Id,
    pub role: RoleKind,
    pub status: Status,
    pub text: String,
    pub label: LabelClassId,
    pub request: Option<RequestId>,
    pub call: Option<Call>,
    handles: Vec<Id>,
    charge: i64,
    position: i64,
}

fn invalid() -> Error {
    Error::Format("Invalid dialog event or row")
}

impl Message {
    // Permanent fields 0..3 hold order, role, state and UTF-8 data. The
    // remaining fields are private to the rule and response handlers.
    fn row(&self, owner: Id, indexes: &[Index]) -> Row {
        let mut fields = BTreeMap::from([
            (0, Value::Int(self.position)),
            (1, Value::Int(self.role as i64)),
            (2, Value::Int(self.status as i64)),
            (3, Value::Bytes(self.text.as_bytes().to_vec())),
            (4, Value::Int(self.charge)),
        ]);
        if let Some(request) = self.request {
            fields.insert(5, Value::Bytes(request.to_vec()));
            fields.insert(6, Value::Bytes(self.handles.concat()));
        }
        if let Some(call) = &self.call {
            fields.insert(7, Value::Bytes(call.name.as_bytes().to_vec()));
            fields.insert(8, Value::Bytes(call.response.to_be_bytes().to_vec()));
            fields.insert(9, Value::Int(call.ordinal.into()));
            fields.insert(10, Value::Int(call.kind as i64));
            if let Some(target) = call.target {
                fields.insert(11, Value::Bytes(target.to_vec()));
            }
        }
        Row {
            id: self.id,
            owner,
            fields,
            partition: 0,
            issuer: None,
            expiry: None,
            version: 0,
            occurrence: None,
            field_labels: Default::default(),
            reference_labels: Default::default(),
            labels: RowLabels {
                derived: self.label,
                integrity: self.label,
                existence: self.label,
                ..Default::default()
            },
            visibility: indexes.iter().map(|&index| (index, self.label)).collect(),
        }
    }

    fn decode(row: Row) -> Result<Self> {
        let int = |key| match row.fields.get(&key) {
            Some(Value::Int(n)) => Ok(*n),
            _ => Err(invalid()),
        };
        let bytes = |key| match row.fields.get(&key) {
            Some(Value::Bytes(b)) => Ok(b.as_slice()),
            _ => Err(invalid()),
        };
        let string = |key| String::from_utf8(bytes(key)?.to_vec()).map_err(|_| invalid());
        let id = |key| {
            row.fields
                .contains_key(&key)
                .then(|| bytes(key)?.try_into().map_err(|_| invalid()))
                .transpose()
        };
        let request = id(5)?;
        let handles = if request.is_some() {
            bytes(6)?
                .chunks(32)
                .map(|s| s.try_into().map_err(|_| invalid()))
                .collect::<Result<_>>()?
        } else {
            vec![]
        };
        let role = match int(1)? {
            0 => RoleKind::Person,
            1 => RoleKind::Model,
            2 => RoleKind::ToolCall,
            3 => RoleKind::ToolResult,
            _ => return Err(invalid()),
        };
        Ok(Self {
            id: row.id,
            position: int(0)?,
            role,
            status: match int(2)? {
                0 => Status::Pending,
                1 => Status::Settled,
                2 => Status::Error,
                3 => Status::Stopped,
                _ => return Err(invalid()),
            },
            text: string(3)?,
            charge: int(4)?,
            label: row.labels.derived,
            request,
            handles,
            call: if role == RoleKind::ToolCall {
                Some(Call {
                    name: string(7)?,
                    target: id(11)?,
                    response: u64::from_be_bytes(bytes(8)?.try_into().map_err(|_| invalid())?),
                    ordinal: int(9)?.try_into().map_err(|_| invalid())?,
                    kind: match int(10)? {
                        0 => CallKind::Direct,
                        1 => CallKind::Proposal,
                        _ => return Err(invalid()),
                    },
                })
            } else {
                None
            },
        })
    }
}

/// A fixed price is reserved on issue, including for a fenced attempt.
#[derive(Clone, Copy)]
pub struct Budget {
    pub turns: usize,
    pub steps_per_turn: usize,
    /// Maximum tool events in the chain, including sibling calls.
    pub hops: usize,
    pub charge_per_request: u32,
    pub charge_limit: u64,
}

/// An installed handler effect and its response site.
#[derive(Clone, Copy)]
pub struct Destination {
    pub sink: SinkId,
    pub site: SiteId,
    pub receiver: u32,
    pub expires_at_ms: i64,
}

/// A verified view evaluator receives the session facts and declared ceiling.
/// Its output class covers the value and the choice of rows.
pub struct ReadContext<'a> {
    pub store: &'a Store,
    pub principal: PrincipalId,
    pub viewer: Principal<'a>,
    pub ceiling: &'a Confidentiality,
}

/// Returns the view result and its complete disclosure class.
pub type View = fn(ReadContext<'_>, Option<Id>, &str) -> Result<(String, LabelClassId)>;

/// The exported tool's binding, resolved from current policy at each event.
/// A field verb stores the exact byte string supplied as its argument.
pub enum Operation<'a> {
    View(View),
    /// The host stages a verified export under the dialog principal.
    Export {
        view: Option<u32>,
        input: Json,
        result: Json,
    },
    Write {
        relation: RelationKey,
        field: u32,
        policy: Box<ReferenceWrite<'a>>,
        ceiling: &'a Label,
        require_author: bool,
    },
    Effect(Destination),
}

pub struct Tool<'a> {
    pub handler: u32,
    pub confirmation: bool,
    pub operation: Operation<'a>,
}

/// Checks authenticated evidence against the exact stored proposal, including
/// the target and argument. Only the trusted gesture verifier supplies a label.
pub type Gesture = fn(&QueuedEvent, &Message) -> Option<LabelClassId>;

pub struct Dialog<'a> {
    pub instance: Id,
    pub plan: Id,
    pub relation: RelationKey,
    pub principal: PrincipalId,
    pub facts: &'a [Atom],
    pub ceiling: Confidentiality,
    pub system: String,
    pub model: Destination,
    pub budget: Budget,
    pub tools: BTreeMap<String, Tool<'a>>,
    pub add: u32,
    pub rule: u32,
    pub stop: u32,
    pub approve: u32,
    /// Names a principal as the labels do.
    pub subject: fn(&[u8; 32]) -> String,
    pub verify_gesture: Gesture,
}

/// The caller supplies admitted events. A rule's class covers its system
/// prompt, handle selection, and trigger. Responses come from the outbox.
pub enum Action {
    AddMessage(String, LabelClassId),
    Fire(Vec<Id>, LabelClassId),
    Receive,
    Dispatch(Id),
    ApproveProposal(Id),
    Stop,
}

fn record<const N: usize>(fields: [(&str, Data); N]) -> Data {
    Data::Record(
        fields
            .into_iter()
            .map(|(key, value)| (key.encode_utf16().collect(), value))
            .collect(),
    )
}

fn string(data: &Data) -> Option<String> {
    let Data::Scalar(ScalarValue::String(units)) = data else {
        return None;
    };
    String::from_utf16(units).ok()
}

fn json(data: Data) -> Result<String> {
    let output = collections::run(
        Family::Json,
        "stringify",
        vec![data],
        &mut Fuel::new(128 << 20),
    )
    .map_err(|_| invalid())?;
    string(&output).ok_or_else(invalid)
}

fn handle(request: &RequestId, index: usize) -> String {
    format!(
        "h{:024x}-{index}",
        u128::from_be_bytes(request[..16].try_into().unwrap()) >> 32
    )
}

/// Builds the connector's messages without exposing permanent row identities.
pub fn prompt(
    system: &str,
    messages: &[Message],
    request: RequestId,
    count: usize,
    tools: &BTreeMap<String, Tool<'_>>,
) -> Result<Vec<u8>> {
    if count > collections::MAX_ELEMENTS || messages.len() > collections::MAX_ELEMENTS {
        return Err(invalid());
    }
    let handles = Data::Array(
        (0..count)
            .map(|i| Data::text(&handle(&request, i)))
            .collect(),
    );
    let argument = if tools
        .values()
        .any(|t| matches!(t.operation, Operation::Export { .. }))
    {
        "object matching the declared input schema"
    } else {
        "string"
    };
    let tools = Data::Array(
        tools
            .iter()
            .map(|(name, tool)| {
                if let Operation::Export { input, result, .. } = &tool.operation {
                    return record([
                        ("name", Data::text(name)),
                        ("input", Data::text(&input.to_string())),
                        ("result", Data::text(&result.to_string())),
                    ]);
                }
                record([
                    ("name", Data::text(name)),
                    (
                        "input",
                        Data::text(if matches!(tool.operation, Operation::Write { .. }) {
                            "string + handle"
                        } else {
                            "string"
                        }),
                    ),
                    ("result", Data::text("string")),
                ])
            })
            .collect(),
    );
    let context = json(record([("handles", handles), ("tools", tools)]))?;
    let messages = messages
        .iter()
        .map(|m| {
            let role = match m.role {
                RoleKind::Person => "user",
                RoleKind::Model | RoleKind::ToolCall => "assistant",
                RoleKind::ToolResult => "tool",
            };
            let content = if let Some(call) = &m.call {
                json(record([
                    ("name", Data::text(&call.name)),
                    ("input", Data::text(&m.text)),
                ]))?
            } else {
                m.text.clone()
            };
            Ok(record([
                ("role", Data::text(role)),
                ("content", Data::text(&content)),
            ]))
        })
        .collect::<Result<_>>()?;
    let system = format!(
        "{system}\n{context}\nReturn JSON {{text:string,calls?:{{name:string,input:{argument},handle?:string}}[]}}"
    );
    Ok(json(record([
        ("system", Data::text(&system)),
        ("prompt", Data::text(&json(Data::Array(messages))?)),
    ]))?
    .into_bytes())
}

fn field<'a>(fields: &'a [(Vec<u16>, Data)], name: &str) -> Option<&'a Data> {
    fields
        .iter()
        .find(|(key, _)| key.iter().copied().eq(name.encode_utf16()))
        .map(|(_, v)| v)
}

struct Reply {
    text: String,
    calls: Vec<(Call, String)>,
}

fn object(text: &str) -> Option<Vec<(Vec<u16>, Data)>> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    match parse_json(&units, &mut Fuel::new(128 << 20), |_, _| Ok(true)).ok()? {
        Data::Record(fields) => Some(fields),
        _ => None,
    }
}

fn decode(
    bytes: &[u8],
    pending: &Message,
    ingress: u64,
    tools: &BTreeMap<String, Tool<'_>>,
) -> Option<Reply> {
    let mut fields = object(std::str::from_utf8(bytes).ok()?)?;
    let mut text = string(field(&fields, "text")?)?;
    // A service passes on everything that the model wrote as one text. The
    // prompt asks the model to write such an object.
    if fields.len() == 1
        && let Some(written) = object(&text)
        && let Some(inner) = field(&written, "text")
        && (written.len() == 1 || written.len() == 2 && field(&written, "calls").is_some())
    {
        text = string(inner)?;
        fields = written;
    }
    let calls = match field(&fields, "calls") {
        None if fields.len() == 1 => vec![],
        Some(Data::Array(items)) if fields.len() == 2 => {
            let request = pending.request?;
            let handles: BTreeMap<_, _> = pending
                .handles
                .iter()
                .enumerate()
                .map(|(i, &id)| (handle(&request, i), id))
                .collect();
            items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let Data::Record(args) = item else {
                        return None;
                    };
                    let name = string(field(args, "name")?)?;
                    let tool = tools.get(&name)?;
                    let data = field(args, "input")?;
                    let input = if let Operation::Export { input, .. } = &tool.operation {
                        // A single string input also has a compact wire form.
                        match data {
                            Data::Record(_) => json(data.clone()).ok()?,
                            _ if input["properties"].as_object()?.len() == 1
                                && input["properties"]["input"]["type"] == "string" =>
                            {
                                serde_json::json!({"input":string(data)?}).to_string()
                            }
                            _ => return None,
                        }
                    } else {
                        string(data)?
                    };
                    let target = match field(args, "handle") {
                        Some(h) if args.len() == 3 => Some(*handles.get(&string(h)?)?),
                        None if args.len() == 2
                            && !matches!(tool.operation, Operation::Write { .. }) =>
                        {
                            None
                        }
                        _ => return None,
                    };
                    Some((
                        Call {
                            name,
                            target,
                            response: ingress,
                            ordinal: i.try_into().ok()?,
                            kind: if tool.confirmation {
                                CallKind::Proposal
                            } else {
                                CallKind::Direct
                            },
                        },
                        input,
                    ))
                })
                .collect::<Option<_>>()?
        }
        _ => return None,
    };
    Some(Reply { text, calls })
}

/// A dialog compares plain labels. It refuses unbound deadlines and exchange
/// clauses instead of dropping a condition from the comparison.
fn source_label(labels: &LabelStore, class: LabelClassId) -> Option<Label> {
    let label = labels.dictionary().resolve(labels.label(class)?).ok()?;
    if !label.exchange_units().is_empty() {
        return None;
    }
    Some(Label {
        confidentiality: label.confidentiality().to_vec(),
        integrity: label.integrity().to_vec(),
    })
}

/// The exclusive writer is held from snapshot through submission. Only label
/// dictionary entries may be interned before the event's atomic commit.
struct Turn<'a, 'b> {
    dialog: &'a Dialog<'b>,
    outbox: &'a mut Outbox,
    check: &'a OutboxCheck<'b>,
    event: QueuedEvent,
    rows: Vec<Message>,
    changes: Vec<Message>,
    overlay: EventOverlay,
    requests: Vec<OutboxRequest>,
    labels: LabelStore,
    cancel: Option<RequestId>,
    consume_response: bool,
    next_position: i64,
}

/// A successful export and its writes are committed with the tool result.
pub struct ToolResult {
    pub writes: Vec<(RelationKey, Row)>,
    pub text: String,
    pub label: Label,
}

/// Evidence of the verified press on one pending tool call.
pub struct Approval {
    pub call: Id,
    pub proof: LabelClassId,
}

/// Stages an export with the argument's label and any approval of this call.
pub type StageTool<'a> = dyn FnMut(
        &mut Store,
        &QueuedEvent,
        &Tool<'_>,
        &str,
        &Label,
        Option<Approval>,
    ) -> Result<Option<ToolResult>>
    + 'a;

/// A compiled binding supplies the model selection and clear verb separately
/// from the standard dialog actions.
pub enum Command<'a> {
    Action(Action),
    Generate(&'a str, LabelClassId),
    Clear(u32),
}

impl Dialog<'_> {
    /// Reads trusted relation state for the rule, including pending work.
    pub fn messages(&self, store: &Store) -> Result<Vec<Message>> {
        let mut rows = store
            .reader()?
            .read(|s| s.scan_relation(self.relation))?
            .into_iter()
            .filter(|r| r.owner == self.instance)
            .map(Message::decode)
            .collect::<Result<Vec<_>>>()?;
        rows.sort_by_key(|m| m.position);
        Ok(rows)
    }

    /// Processes one admitted event. A duplicate or disabled trigger issues
    /// no commit. Another event may run between any two steps.
    pub fn run(
        &self,
        outbox: &mut Outbox,
        check: &OutboxCheck<'_>,
        event: QueuedEvent,
        action: Action,
    ) -> Result<Option<BatchReport>> {
        self.run_compiled(
            outbox,
            check,
            event,
            Command::Action(action),
            &mut |_, _, _, _, _, _| Ok(None),
        )
    }

    pub fn run_compiled(
        &self,
        outbox: &mut Outbox,
        check: &OutboxCheck<'_>,
        event: QueuedEvent,
        command: Command<'_>,
        stage: &mut StageTool<'_>,
    ) -> Result<Option<BatchReport>> {
        let store = outbox.store();
        if self.plan != event.plan_hash
            || event.principal != self.principal.0
            || !role(self.principal, &SpaceRoles::new(store.members())).is_some_and(Role::can_write)
            || event.admitted_at_ms < 0
        {
            return Err(invalid());
        }
        let rows = self.messages(store)?;
        let labels = current_labels(store)?;
        let mut turn = Turn {
            dialog: self,
            outbox,
            check,
            event,
            next_position: rows
                .last()
                .map_or(Ok(0), |m| m.position.checked_add(1).ok_or_else(invalid))?,
            consume_response: false,
            rows,
            changes: vec![],
            labels,
            overlay: EventOverlay::new(EventOutcome::Accepted(vec![])),
            requests: vec![],
            cancel: None,
        };
        let action = match command {
            Command::Clear(handler) => {
                turn.target(handler, None)?;
                for row in &turn.rows {
                    if row.role == RoleKind::Model && row.status == Status::Pending {
                        turn.cancel = row.request;
                    }
                    turn.overlay.deletes.push((self.relation, row.id));
                }
                return turn.commit();
            }
            Command::Generate(model, class) => {
                turn.fire(vec![], class, model)?;
                return turn.commit_if_changed();
            }
            Command::Action(action) => action,
        };
        match action {
            Action::AddMessage(text, class) => {
                turn.target(self.add, None)?;
                if turn.pending() || turn.triggered() {
                    return Ok(None);
                }
                turn.label(class)?;
                turn.event.arguments = vec![LoggedArgument {
                    value: text.as_bytes().to_vec(),
                    label: class,
                }];
                turn.append(RoleKind::Person, Status::Settled, text, class)?;
            }
            Action::Fire(handles, class) => turn.fire(handles, class, "")?,
            Action::Receive => turn.receive()?,
            Action::Dispatch(id) => turn.dispatch(id, false, stage)?,
            Action::ApproveProposal(id) => turn.dispatch(id, true, stage)?,
            Action::Stop => {
                turn.target(self.stop, None)?;
                if !turn.pending() && !turn.triggered() {
                    return Ok(None);
                }
                for row in &turn.rows {
                    if row.status == Status::Pending {
                        if row.role == RoleKind::Model {
                            turn.cancel = row.request;
                        }
                        turn.changes.push(Message {
                            status: Status::Stopped,
                            handles: Vec::new(),
                            ..row.clone()
                        });
                    }
                }
                if turn.changes.is_empty() {
                    let class = turn.conversation(0)?;
                    turn.append(RoleKind::Model, Status::Stopped, "Stopped".into(), class)?;
                }
            }
        }
        turn.commit_if_changed()
    }
}

impl Turn<'_, '_> {
    fn target(&self, handler: u32, owning_row: Option<Id>) -> Result<()> {
        let target = EventTarget {
            instance: self.dialog.instance,
            handler,
            owning_row,
        };
        if self.event.target != target.encode() {
            return Err(invalid());
        }
        Ok(())
    }

    fn label(&self, class: LabelClassId) -> Result<Label> {
        source_label(&self.labels, class).ok_or_else(invalid)
    }

    fn intern(&mut self, label: Label) -> Result<LabelClassId> {
        let shape = FactoredLabel::try_from(label.clone()).map_err(|_| invalid())?;
        if let Some(id) = self.labels.find_class(&shape) {
            return Ok(id);
        }
        self.labels
            .write(self.outbox.store_mut(), |tx| tx.intern_class(label))
            .map_err(|_| invalid())
    }

    fn conversation(&mut self, class: LabelClassId) -> Result<LabelClassId> {
        let mut label = self.label(class)?;
        for row in &self.rows {
            label = join_labels(&label, &self.label(row.label)?);
            label.confidentiality.sort();
            label.confidentiality.dedup();
        }
        self.intern(label)
    }

    fn pending(&self) -> bool {
        self.rows.iter().any(|m| m.status == Status::Pending)
    }

    fn triggered(&self) -> bool {
        !self.pending()
            && self.rows.last().is_some_and(|m| {
                m.status == Status::Settled
                    && matches!(m.role, RoleKind::Person | RoleKind::ToolResult)
            })
    }

    fn append(
        &mut self,
        role: RoleKind,
        status: Status,
        text: String,
        label: LabelClassId,
    ) -> Result<&mut Message> {
        let position = self.next_position;
        self.next_position = position.checked_add(1).ok_or_else(invalid)?;
        let space = self.outbox.store().space_identity()?;
        let id = idempotency_key(
            &space,
            self.event.ingress,
            self.dialog.model.site,
            position as u64 + 1,
        );
        self.changes.push(Message {
            id,
            position,
            role,
            status,
            text,
            label,
            charge: 0,
            request: None,
            call: None,
            handles: vec![],
        });
        Ok(self.changes.last_mut().unwrap())
    }

    fn allowed(&self, dest: Destination, class: LabelClassId, external: bool) -> Result<bool> {
        let mut senders = super::Senders::new(self.check.sinks, self.outbox.store())?;
        let value = senders.labels.label(class).ok_or_else(invalid)?.clone();
        let Some(sink) = senders.sink(&dest.sink) else {
            return Ok(false);
        };
        let now = self.event.admitted_at_ms;
        Ok(dest.expires_at_ms > now
            && (!external || !sink.repeatable)
            && !sink.integrity.iter().any(IntegrityAtom::is_of_one_value)
            && senders.admits(self.dialog.principal, Role::Writer)
            && senders.may_send(sink, self.dialog.principal, &value, now)?
                == commonfabric_core_kernel::Access::Allowed)
    }

    fn enqueue(&mut self, dest: Destination, row: Id, payload: Vec<u8>, class: LabelClassId) {
        self.requests.push(OutboxRequest {
            sink_id: dest.sink,
            person: self.dialog.principal,
            site: dest.site,
            ordinal: 0,
            payload_bytes: payload,
            replay_key: Vec::new(),
            request_label: class,
            expires_at_ms: dest.expires_at_ms,
            response_role: None,
            response_plan: None,
            response_target: EventTarget {
                instance: self.dialog.instance,
                handler: dest.receiver,
                owning_row: Some(row),
            },
        });
    }

    fn hops(&self) -> usize {
        self.rows
            .iter()
            .rev()
            .take_while(|m| m.role != RoleKind::Person)
            .filter(|m| m.role == RoleKind::ToolCall)
            .count()
    }

    fn fire(&mut self, handles: Vec<Id>, class: LabelClassId, model: &str) -> Result<()> {
        let d = self.dialog;
        self.target(d.rule, None)?;
        if !self.triggered() {
            return Ok(());
        }
        if handles.len() > collections::MAX_ELEMENTS {
            return Err(invalid());
        }
        self.event.arguments = vec![LoggedArgument {
            value: handles.concat(),
            label: class,
        }];
        let class = self.conversation(class)?;
        let b = &d.budget;
        let turns = self
            .rows
            .iter()
            .filter(|r| r.role == RoleKind::Person)
            .count();
        let steps = self
            .rows
            .iter()
            .rev()
            .take_while(|r| r.role != RoleKind::Person)
            .filter(|m| m.role == RoleKind::Model)
            .count();
        let cost = self
            .rows
            .iter()
            .try_fold(u64::from(b.charge_per_request), |sum, m| {
                sum.checked_add(m.charge as u64)
            });
        if turns > b.turns
            || steps >= b.steps_per_turn
            || self.hops() >= b.hops
            || cost.is_none_or(|n| n > b.charge_limit)
        {
            self.append(
                RoleKind::Model,
                Status::Stopped,
                "Budget exhausted".into(),
                class,
            )?;
        } else if !self.allowed(d.model, class, false)? {
            self.append(
                RoleKind::Model,
                Status::Error,
                "Model request refused".into(),
                class,
            )?;
        } else {
            let request = idempotency_key(
                &self.outbox.store().space_identity()?,
                self.event.ingress,
                d.model.site,
                0,
            );
            let Ok(payload) = prompt(&d.system, &self.rows, request, handles.len(), &d.tools)
            else {
                self.append(
                    RoleKind::Model,
                    Status::Error,
                    "Prompt limit exceeded".into(),
                    class,
                )?;
                return Ok(());
            };
            let payload = if model.is_empty() {
                payload
            } else {
                let mut request: Json = serde_json::from_slice(&payload).map_err(|_| invalid())?;
                request["model"] = Json::String(model.to_owned());
                request.to_string().into_bytes()
            };
            let pending = self.append(RoleKind::Model, Status::Pending, String::new(), class)?;
            pending.request = Some(request);
            pending.handles = handles;
            pending.charge = b.charge_per_request.into();
            let id = pending.id;
            self.enqueue(d.model, id, payload, class);
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<()> {
        let response = self
            .outbox
            .response_for_ingress(self.event.ingress)?
            .ok_or_else(invalid)?;
        let request = self
            .outbox
            .request(response.request_id)?
            .ok_or_else(invalid)?;
        let d = self.dialog;
        let id = request.binding.owning_row.ok_or_else(invalid)?;
        self.target(d.model.receiver, Some(id))?;
        if request.binding.instance != d.instance
            || request.binding.handler != d.model.receiver
            || request.sink_id != d.model.sink
            || request.principal != d.principal
        {
            return Err(invalid());
        }
        // A canceled turn can have a response in the durable internal queue.
        // Acknowledge it without changing the stopped row or running a tool.
        if !self
            .outbox
            .store()
            .reader()?
            .read(pending_internal)?
            .iter()
            .any(|p| p.event.ingress() == response.ingress)
        {
            return Ok(());
        }
        self.consume_response = true;
        self.event.arguments = vec![response.argument()?];
        let Some(mut row) = self
            .rows
            .iter()
            .find(|m| {
                m.id == id
                    && m.role == RoleKind::Model
                    && m.status == Status::Pending
                    && m.request == Some(response.request_id)
            })
            .cloned()
        else {
            return Ok(());
        };
        row.label = response.label;
        let reply = match response.response {
            OutboxResponse::Ok(bytes) => decode(&bytes, &row, response.ingress, &d.tools),
            _ => None,
        };
        row.handles.clear();
        if let Some(reply) = reply {
            if reply.calls.len() > d.budget.hops.saturating_sub(self.hops()) {
                row.status = Status::Stopped;
                row.text = "Budget exhausted".into();
                self.changes.push(row);
                return Ok(());
            }
            row.status = Status::Settled;
            row.text = reply.text;
            self.changes.push(row);
            for (call, input) in reply.calls {
                self.append(RoleKind::ToolCall, Status::Pending, input, response.label)?
                    .call = Some(call);
            }
        } else {
            row.status = Status::Error;
            row.text = "Model response refused".into();
            self.changes.push(row);
        }
        Ok(())
    }

    fn dispatch(&mut self, id: Id, approve: bool, stage: &mut StageTool<'_>) -> Result<()> {
        let Some(mut row) = self
            .rows
            .iter()
            .find(|m| m.status == Status::Pending)
            .cloned()
            .filter(|m| m.role == RoleKind::ToolCall && m.id == id)
        else {
            return Ok(());
        };
        let call = row.call.as_ref().ok_or_else(invalid)?;
        let d = self.dialog;
        let tool = d.tools.get(&call.name).ok_or_else(invalid)?;
        if approve != (call.kind == CallKind::Proposal || tool.confirmation) {
            return Ok(());
        }
        self.target(if approve { d.approve } else { tool.handler }, Some(id))?;
        let mut value = self.label(row.label)?;
        // A later sibling runs only if earlier calls succeeded. Their
        // observations therefore also control writes and sends.
        for previous in self
            .rows
            .iter()
            .rev()
            .take_while(|m| m.role == RoleKind::ToolResult)
        {
            value
                .confidentiality
                .extend(self.label(previous.label)?.confidentiality);
        }
        let user = (d.subject)(&d.principal.0);
        let approval = if approve {
            if !d.facts.contains(&Atom::User(user.clone())) {
                return Err(invalid());
            }
            let proof = (d.verify_gesture)(&self.event, &row).ok_or_else(invalid)?;
            let person = self.label(proof)?;
            if !person
                .integrity
                .iter()
                .any(|a| matches!(a, IntegrityAtom::AuthoredBy{sender,..} if sender == &user))
            {
                return Err(invalid());
            }
            value.confidentiality.extend(person.confidentiality);
            Some(Approval {
                call: row.id,
                proof,
            })
        } else {
            self.event.retry_key = Some(call.retry_key().to_vec());
            None
        };
        value.confidentiality.sort();
        value.confidentiality.dedup();
        let class = self.intern(value.clone())?;
        self.event.arguments = vec![LoggedArgument {
            value: row.text.as_bytes().to_vec(),
            label: class,
        }];
        let now = self.event.admitted_at_seconds();
        let viewer = make_principal(now, d.facts);
        let result = match &tool.operation {
            Operation::Export { view, .. } => {
                let ceiling = Label {
                    confidentiality: d.ceiling.clone(),
                    ..Default::default()
                };
                match stage(
                    self.outbox.store_mut(),
                    &self.event,
                    tool,
                    &row.text,
                    &value,
                    approval,
                )? {
                    Some(output)
                        if (view.is_none() || output.writes.is_empty())
                            && output
                                .writes
                                .iter()
                                .all(|(relation, _)| *relation != d.relation)
                            && can_access(&viewer, &output.label)
                            // A message row has no place for a deadline, and
                            // its stored class cannot be resolved without one.
                            && !output
                                .label
                                .confidentiality
                                .iter()
                                .flatten()
                                .any(|atom| matches!(atom, Atom::Expires(_)))
                            && can_write(&output.label, &ceiling) =>
                    {
                        self.overlay.upserts.extend(output.writes);
                        // The host may have interned labels for staged fields.
                        self.labels = current_labels(self.outbox.store())?;
                        Some((
                            output.text,
                            self.intern(join_labels(&value, &output.label))?,
                        ))
                    }
                    _ => None,
                }
            }
            Operation::View(read) => {
                let context = ReadContext {
                    store: self.outbox.store(),
                    principal: d.principal,
                    viewer,
                    ceiling: &d.ceiling,
                };
                match read(context, call.target, &row.text) {
                    Ok((text, label)) => {
                        let output = self.label(label)?;
                        let ceiling = Label {
                            confidentiality: d.ceiling.clone(),
                            ..Default::default()
                        };
                        let viewer = make_principal(now, d.facts);
                        if can_access(&viewer, &output) && can_write(&output, &ceiling) {
                            Some((text, self.intern(join_labels(&value, &output))?))
                        } else {
                            None
                        }
                    }
                    Err(_) => None,
                }
            }
            Operation::Effect(dest) => {
                if self.allowed(*dest, class, true)? {
                    self.enqueue(*dest, id, row.text.as_bytes().to_vec(), class);
                    Some(("Enqueued".into(), class))
                } else {
                    None
                }
            }
            Operation::Write {
                relation,
                field,
                policy,
                ceiling,
                require_author,
            } => {
                let target = call.target.ok_or_else(invalid)?;
                let existing = self
                    .outbox
                    .store()
                    .reader()?
                    .read(|s| s.get(*relation, &target))?;
                let write = ReferenceWrite {
                    supplier: &value,
                    ..**policy
                };
                if let Some(mut stored) = existing
                    && *relation != d.relation
                    && stored.issuer.is_none()
                    && stored.expiry.is_none()
                    && stored.partition == 0
                    && !stored.reference_labels.contains_key(field)
                    && can_access(&viewer, &self.label(stored.labels.existence)?)
                    && write.writer.artifact == d.plan
                    && write.writer.symbol == tool.handler
                    && write
                        .admit(
                            &viewer,
                            &Commit {
                                value: &value,
                                ceiling,
                                authored_by_current_user: *require_author,
                                issuer: None,
                            },
                        )
                        .is_ok()
                {
                    stored
                        .fields
                        .insert(*field, Value::Bytes(row.text.as_bytes().to_vec()));
                    // Preserve the field's storage restriction even if the
                    // new value is public. Authorship is bound to these bytes.
                    let mut stamped = value.clone();
                    for source in [policy.actor, policy.plan, ceiling] {
                        stamped
                            .confidentiality
                            .extend_from_slice(&source.confidentiality);
                    }
                    stamped.confidentiality.sort();
                    stamped.confidentiality.dedup();
                    stored.field_labels.insert(*field, self.intern(stamped)?);
                    self.overlay.upserts.push((*relation, stored));
                    Some(("Committed".into(), class))
                } else {
                    None
                }
            }
        };
        row.status = if result.is_some() {
            Status::Settled
        } else {
            Status::Error
        };
        let status = row.status;
        self.changes.push(row);
        if status == Status::Error {
            for pending in &self.rows {
                if pending.status == Status::Pending && pending.id != id {
                    self.changes.push(Message {
                        status: Status::Stopped,
                        ..pending.clone()
                    });
                }
            }
        }
        let (text, class) = result.unwrap_or_else(|| ("Tool refused".into(), class));
        self.append(RoleKind::ToolResult, status, text, class)?;
        Ok(())
    }

    fn commit_if_changed(self) -> Result<Option<BatchReport>> {
        if self.changes.is_empty() && !self.consume_response {
            return Ok(None);
        }
        self.commit()
    }

    fn commit(mut self) -> Result<Option<BatchReport>> {
        let relation = self.dialog.relation;
        let indexes = self.outbox.store().indexes(relation)?;
        for m in self.changes {
            self.overlay
                .upserts
                .push((relation, m.row(self.dialog.instance, &indexes)));
        }
        let mut seq = Sequencer::open(self.outbox.store_mut(), BatchLimits::default())?;
        let coarse_time_ms = self.event.admitted_at_ms;
        let mut changes = Some((self.overlay, self.requests));
        let report = self.check.submit(
            &mut seq,
            vec![self.event],
            BatchOptions {
                coarse_time_ms,
                ..Default::default()
            },
            |_, _| changes.take().ok_or_else(invalid),
        )?;
        if report.accepted == 1
            && let Some(id) = self.cancel
        {
            self.outbox.cancel(id)?;
        }
        Ok(Some(report))
    }
}
