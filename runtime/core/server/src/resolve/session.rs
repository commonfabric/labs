//! A session's identifiers are scoped by the space that sent them. A hit
//! establishes identity only. Event execution still checks current clearance.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, Weak, atomic::AtomicUsize},
};

use commonfabric_core_abi::{
    Core,
    resolve::{Kind, Resolved},
};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value, World, client};
use commonfabric_core_identity::sha256;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::{
    binding::Store,
    events::{EventTarget, PrincipalId},
};

use super::{Identifier, Resolver, Target};
use crate::{
    interconnect::{ConnectedRouter, EXTENSION_DELEGATION, SessionBinding, StreamOpenHeader},
    protocol::{Dictionaries, EventMessage, ReasonClass},
};

/// The identifiers the server has sent to a session (CLIENT-18), as one of
/// the session's connections records and reads them.
///
/// A session on the socket has one connection and a table of its own, which
/// is what the default makes. The streams of one routed session share a table
/// ([`RoutedSessions`]). Each keeps its own subscriptions in it, so streams
/// that number them alike do not disturb each other.
pub struct SessionIds {
    connection: u64,
    /// Locked only within this module and never while taking another lock,
    /// so a caller may hold any lock of its own.
    table: Arc<Mutex<Delivered>>,
}

#[derive(Default)]
struct Delivered {
    /// What each subscription shows, by space, subscription and connection.
    live: BTreeMap<(Identifier, u32, u64), Visible>,
    known: BTreeSet<(Identifier, Identifier)>,
    order: VecDeque<(Identifier, Identifier)>,
    /// The retry targets of this session's presses. A repeated event ID for
    /// different targets cannot name a unique predecessor.
    presses: BTreeMap<(Identifier, Identifier), Option<EventTarget>>,
    pressed: VecDeque<(Identifier, Identifier)>,
    /// How many connections have joined.
    connections: u64,
    /// How many refused events the session has logged.
    refusals_logged: Arc<AtomicUsize>,
}

/// The client session a router opened a stream for: the router's certificate
/// and everything its header states about the session, which the router
/// repeats on each of the session's streams.
///
/// The session identifier alone would let two routers' sessions meet. The
/// principal, the signed session's binding and the delegation keep streams
/// with different authority apart, whatever identifier they carry.
#[derive(Clone, Eq, Hash, PartialEq)]
pub(crate) struct RoutedSession {
    router: [u8; 32],
    session_id: [u8; 16],
    principal: PrincipalId,
    binding: Option<SessionBinding>,
    delegation: Option<Vec<u8>>,
}

impl RoutedSession {
    /// The session `header` names, or `None` if the router left the session
    /// identifier zero. Such a stream shares with no other.
    pub(crate) fn new(router: &ConnectedRouter, header: &StreamOpenHeader) -> Option<Self> {
        (header.session_id != [0; 16]).then_some(Self {
            router: router.certificate,
            session_id: header.session_id,
            principal: header.principal,
            binding: header.binding.clone(),
            delegation: header.extensions.get(&EXTENSION_DELEGATION).cloned(),
        })
    }
}

type OpenSessions = HashMap<RoutedSession, Weak<OpenSession>>;

/// The routed sessions with a stream on this server.
#[derive(Default)]
pub(crate) struct RoutedSessions(Arc<Mutex<OpenSessions>>);

/// A routed session that has a stream open. Each of its streams holds one
/// reference until it leaves the session. Work that a stream started can keep
/// the table for longer, but no stream joins the table once the last of these
/// references drops.
pub(crate) struct OpenSession {
    session: RoutedSession,
    table: Arc<Mutex<Delivered>>,
    sessions: Weak<Mutex<OpenSessions>>,
}

impl RoutedSessions {
    /// Joins a new stream to the other streams of `session`. The stream holds
    /// the [`OpenSession`] until it leaves the session.
    pub(crate) fn join(&self, session: RoutedSession) -> (Arc<OpenSession>, SessionIds) {
        let mut sessions = self.0.lock().expect("routed sessions");
        let open = match sessions.get(&session).and_then(Weak::upgrade) {
            Some(open) => open,
            None => {
                let open = Arc::new(OpenSession {
                    session: session.clone(),
                    table: Default::default(),
                    sessions: Arc::downgrade(&self.0),
                });
                sessions.insert(session, Arc::downgrade(&open));
                open
            }
        };
        drop(sessions);
        let ids = SessionIds::connect(open.table.clone());
        (open, ids)
    }
}

impl Drop for OpenSession {
    fn drop(&mut self) {
        if let Some(sessions) = self.sessions.upgrade()
            && let Ok(mut sessions) = sessions.lock()
            // A stream may have opened the session again since the last one
            // left it.
            && sessions
                .get(&self.session)
                .is_some_and(|open| open.strong_count() == 0)
        {
            sessions.remove(&self.session);
        }
    }
}

impl Default for SessionIds {
    fn default() -> Self {
        Self::connect(Default::default())
    }
}

impl Drop for SessionIds {
    fn drop(&mut self) {
        if let Ok(mut table) = self.table.lock() {
            table
                .live
                .retain(|(_, _, connection), _| *connection != self.connection);
        }
    }
}

/// Identifier provenance for a checked subscription head. Only the writer
/// installs it, after the reply survives outbound queue pressure.
pub(crate) struct MountIdentity {
    pub sub_id: u32,
    target: Option<(Identifier, Identifier)>,
    view: Visible,
    delivered: Vec<Identifier>,
}

impl MountIdentity {
    pub(crate) fn new(m: &crate::protocol::FirstMessage) -> Self {
        use commonfabric_core_abi::resolve::{first_target, mount_delivery};
        let table = &m.dictionaries.identifiers;
        let mut delivered = Vec::new();
        let mounts = mount_delivery(table, false).unwrap_or_default();
        let mut view = Visible {
            mounts: mounts.ids.into_iter().collect(),
            policy: mounts.policy.map(|range| sha256(&table[range])),
            windows: mounts
                .windows
                .into_iter()
                .map(|range| Window::new(&table[range]))
                .collect(),
            ..Default::default()
        };

        if view.policy.is_some() {
            view.plans.update(&m.dictionaries.plans);
            view.labels.update(&m.dictionaries.labels);
        }
        delivered.extend(view.mounts.iter().copied());
        for rows in [&m.rows, &m.support_rows] {
            if view.apply(rows, false, &mut delivered).is_err() {
                for id in
                    commonfabric_core_abi::resolve::released_rows(rows, false).unwrap_or_default()
                {
                    view.mounts.insert(id);
                    delivered.push(id);
                }
            }
        }

        Self {
            sub_id: m.sub_id,
            target: first_target(table),
            view,
            delivered,
        }
    }

    pub(crate) fn queued_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.delivered.capacity() * size_of::<Identifier>()
            + self.view.windows.capacity() * size_of::<Window>()
            + (self.view.plans.0.len() + self.view.labels.0.len()) * size_of::<[u8; 32]>()
            + self.view.mounts.len() * size_of::<Identifier>()
            + self.view.counts.len() * size_of::<(Identifier, usize)>()
            + self.view.rows.len() * size_of::<((Source, Identifier), References)>()
            + self
                .view
                .rows
                .values()
                .flat_map(|fields| fields.values())
                .map(|ids| {
                    size_of::<(u32, BTreeSet<Identifier>)>() + ids.len() * size_of::<Identifier>()
                })
                .sum::<usize>()
    }
}

/// Bound the histories of released identifiers and press targets separately.
const MAX_IDENTIFIERS: usize = 65_536;

impl Delivered {
    fn sent(&mut self, space: Identifier, id: Identifier) {
        let key = (space, id);
        if self.known.insert(key) {
            self.order.push_back(key);
            if self.order.len() > MAX_IDENTIFIERS {
                self.known.remove(&self.order.pop_front().unwrap());
            }
        }
    }

    fn contains(&self, space: Identifier, id: Identifier) -> bool {
        self.known.contains(&(space, id))
            || self
                .live
                .range((space, 0, 0)..=(space, u32::MAX, u64::MAX))
                .any(|(_, view)| view.contains(id))
    }

    /// Whether every identifier `value` names was sent to the session, or
    /// belongs to one of the `own` rows of the tab that the event states.
    fn known(&self, space: Identifier, value: &Datum, own: &BTreeSet<RowKey>) -> bool {
        let check = |v| self.known(space, v, own);
        match &*value.value {
            Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
                own.contains(row) || self.contains(space, *row.id.as_bytes())
            }
            Value::Reference(Reference::ExternalInstance(target)) => {
                target.0 != space && self.contains(target.0, *target.1.as_bytes())
            }
            Value::Reference(Reference::Handle(id)) => self.contains(space, *id.as_bytes()),
            Value::Record(fields) => fields.values().all(check),
            Value::Array(items) | Value::Set(items) => items.iter().all(check),
            Value::Some(item) | Value::Union { payload: item, .. } => check(item),
            Value::Map(entries) => entries.iter().all(|(k, v)| check(k) && check(v)),
            _ => true,
        }
    }
}

impl SessionIds {
    fn connect(table: Arc<Mutex<Delivered>>) -> Self {
        let connection = {
            let mut table = table.lock().expect("session identifiers");
            table.connections += 1;
            table.connections
        };
        Self { connection, table }
    }

    /// The session's count of logged refusals, for a caller to read and raise
    /// without the table's lock.
    pub(crate) fn refusals_logged(&self) -> Arc<AtomicUsize> {
        self.table().refusals_logged.clone()
    }

    fn table(&self) -> MutexGuard<'_, Delivered> {
        self.table.lock().expect("session identifiers")
    }

    pub(crate) fn mount(&mut self, space: Identifier, mut head: MountIdentity) {
        let mut table = self.table();
        if let Some((actual, instance)) = head.target
            && actual == space
        {
            head.view.instance = Some(instance);
            table.sent(space, instance);
        }
        for id in head.delivered {
            table.sent(space, id);
        }
        table
            .live
            .insert((space, head.sub_id, self.connection), head.view);
    }

    /// Records identifier provenance on reconnect. Equal counters do not
    /// establish which child windows the browser retained on another socket.
    pub(crate) fn resume(&mut self, space: Identifier, mut head: MountIdentity) {
        head.view.policy = None;
        head.view.windows.clear();
        head.view.labels = Published::default();
        head.view.plans = Published::default();
        self.mount(space, head);
    }

    /// Keeps the target needed to look up a press in the space's receipt log.
    pub(crate) fn press(&self, space: Identifier, event: &EventMessage) {
        let Some(target) = crate::queue::event_target(event) else {
            return;
        };
        let key = (space, sha256(&event.client_event_id));
        let mut table = self.table();
        if let Some(previous) = table.presses.get_mut(&key) {
            if *previous != Some(target) {
                *previous = None;
            }
            return;
        }
        table.presses.insert(key, Some(target));
        table.pressed.push_back(key);
        if table.pressed.len() > MAX_IDENTIFIERS {
            let first = table.pressed.pop_front().unwrap();
            table.presses.remove(&first);
        }
    }

    pub(crate) fn predecessor(&self, space: Identifier, id: &[u8]) -> Option<EventTarget> {
        self.table()
            .presses
            .get(&(space, sha256(id)))
            .copied()
            .flatten()
    }

    /// Records a released identifier only on the session that received it.
    pub fn sent(&mut self, space: Identifier, id: Identifier) {
        self.table().sent(space, id);
    }

    pub fn resolved(&mut self, result: &Resolved) {
        if let Resolved::Found {
            space,
            entity,
            kind,
            ..
        } = result
        {
            let mut table = self.table();
            table.sent(*space, *entity);
            if let Kind::OwnedRow { instance } = kind {
                table.sent(*space, *instance);
            }
        }
    }

    pub fn contains(&self, space: Identifier, id: Identifier) -> bool {
        self.table().contains(space, id)
    }

    /// Provisional owners are validated against predecessor receipts by the
    /// executor. A literal identifier always needs a prior delivery.
    ///
    /// `partition` is that of the actor. The session fields of the event's own
    /// instance need a live view. Those of another instance, whose verb the
    /// handler can call, are checked where that verb runs.
    pub fn permits(&self, event: &EventMessage, partition: u32) -> bool {
        self.permits_arguments(event, partition, false)
    }

    fn permits_arguments(&self, event: &EventMessage, partition: u32, installed: bool) -> bool {
        let Ok(instance) = Identifier::try_from(event.instance.as_slice()) else {
            return false;
        };
        let Ok(space) = Identifier::try_from(event.space.as_slice()) else {
            return false;
        };
        let table = self.table();
        let known =
            |bytes: &[u8]| Identifier::try_from(bytes).is_ok_and(|id| table.contains(space, id));
        if (!installed && !known(&event.instance))
            || event
                .owning_row
                .as_deref()
                .is_some_and(|id| id.len() == 32 && !known(id))
        {
            return false;
        }
        let label = LabelDictionary::new().public();
        let Some(tab) = Core::tab_values(&event.session_values, &label, &Default::default()) else {
            return false;
        };
        // An event can bring fields of an instance that its handler calls.
        let called = |row: &RowKey| *row != client::session_key(instance, row.relation, partition);
        let lists = tab.called.values().flatten();
        let lists = lists.filter_map(|(id, rows)| Some((id, rows.as_ref()?)));
        let own = tab.lists.iter().chain(lists).flat_map(|(&relation, rows)| {
            rows.iter().map(move |row| RowKey {
                relation,
                id: row.id,
            })
        });
        let own: BTreeSet<_> = own.collect();
        let rows = tab.lists.values().flatten().chain(tab.called_rows());
        let mut listed = rows.flat_map(|row| row.fields.values());
        if !listed.all(|value| table.known(space, value, &own))
            || !tab.fields.iter().all(|((row, _), value)| {
                (called(row) || table.contains(space, *row.id.as_bytes()))
                    && table.known(space, value, &own)
            })
        {
            return false;
        }
        if event.arguments.is_empty() {
            return true;
        }
        Core::pending_arguments(&event.arguments, &label)
            .is_some_and(|args| table.known(space, &args, &own))
    }
}

/// Checks every principal tag in a decoded input, including map keys and roster members.
pub(crate) fn valid_principals(value: &Datum) -> bool {
    match &*value.value {
        Value::Principal(text) => std::str::from_utf8(text.index_key())
            .ok()
            .and_then(crate::auth::parse_did)
            .is_some(),
        _ => value.children().all(valid_principals),
    }
}

/// Takes out the fields and lists of other instances, which an event brings for
/// the verbs that its handler calls. The call checks them. Returns nothing if
/// the handler calls no other instance.
pub(crate) fn take_called(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    policy: &client::BrowserPolicy,
    values: &mut client::TabValues,
) -> Option<client::TabValues> {
    let declared = client::session_reads(plan, handler, policy);
    let (own, fields) =
        std::mem::take(&mut values.fields)
            .into_iter()
            .partition(|((row, field), _)| {
                let (relation, field) = (row.relation, *field);
                *row == client::session_key(policy.instance, relation, policy.partition)
                    && declared.contains(&FieldUse { relation, field })
            });
    values.fields = own;
    let mut sends = handler.effects.sends.iter();
    let calls = sends.any(|target| {
        matches!(
            target,
            commonfabric_core_ir::plan::EventTarget::Member { .. }
        )
    });
    let called = client::TabValues {
        fields,
        called: std::mem::take(&mut values.called),
        given: std::mem::take(&mut values.given),
        ..Default::default()
    };
    (calls || called == client::TabValues::default()).then_some(called)
}

/// Checks the tab's values that came with an event against the plan of its
/// handler (CLIENT-53).
pub(crate) fn valid_tab_values(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    policy: &client::BrowserPolicy,
    world: &World,
    values: &client::TabValues,
) -> bool {
    let declared = client::session_reads(plan, handler, policy);
    let listed = values.lists.values().flatten();
    listed
        .flat_map(|row| row.fields.values())
        .chain(values.fields.values())
        .all(valid_principals)
        && client::tab_lists::valid_lists(plan, handler, policy, &values.lists)
        && values.fields.iter().all(|((row, field), value)| {
            let slot = FieldUse {
                relation: row.relation,
                field: *field,
            };
            declared.contains(&slot)
                && world
                    .inputs
                    .values()
                    .any(|(key, of)| key == row && of == field)
                && client::valid_input(plan, &plan.relations[&row.relation].fields[field].ty, value)
        })
}

pub(crate) fn checked_event_arguments(bytes: &[u8]) -> Result<Datum, ReasonClass> {
    Core::pending_arguments(bytes, &LabelDictionary::new().public())
        .filter(valid_principals)
        .ok_or(ReasonClass::Invalid)
}

impl Resolver<'_> {
    /// Decodes a handler record using the installed declaration. A literal
    /// reference needs prior delivery. Text never updates session history.
    pub fn event_arguments(
        &self,
        store: &Store,
        ids: &SessionIds,
        event: &EventMessage,
    ) -> Result<Datum, ReasonClass> {
        self.checked_arguments(store, ids, event, false, None)
    }
    pub(crate) fn checked_arguments(
        &self,
        store: &Store,
        ids: &SessionIds,
        event: &EventMessage,
        installed: bool,
        verified: Option<(PlanHash, PlanHash, &ExecutablePlan)>,
    ) -> Result<Datum, ReasonClass> {
        use ReasonClass::{Invalid, NotFound, Unavailable};
        // Each reference among the arguments is resolved under `access`.
        if self.writes_as(store).is_none()
            || event.space != self.space
            || !ids.permits_arguments(event, crate::exec_core::partition(self.actor), installed)
        {
            return Err(NotFound);
        }
        let id = Id::from_bytes(event.instance.as_slice().try_into().map_err(|_| Invalid)?);
        let Some(Target::Instance(instance)) = self.target(store, id).map_err(|_| Unavailable)?
        else {
            return Err(NotFound);
        };
        // The directory verifies the path from the installed page to the
        // handler. An applied handler declares its own argument types.
        let declarations;
        let plan = match verified {
            Some((page, handler, plan))
                if page == instance.plan && event.plan == Some(handler.0) =>
            {
                plan
            }
            Some(_) => return Err(Invalid),
            None => {
                if event.plan.is_some_and(|hash| hash != instance.plan.0) {
                    return Err(Invalid);
                }
                declarations =
                    super::Declarations::load(store, instance.plan).map_err(|_| Unavailable)?;
                &declarations.plan
            }
        };
        let ty = plan
            .handlers
            .get(&HandlerId(event.handler))
            .ok_or(NotFound)?
            .argument_row_type;
        let value = checked_event_arguments(&event.arguments)?;
        self.argument(store, plan, ty, &value)
    }

    /// Resolves strings only where the verified handler declares a reference.
    /// The handler receives the permanent identifier even for a mutable name.
    fn argument(
        &self,
        store: &Store,
        plan: &ExecutablePlan,
        ty: TypeId,
        value: &Datum,
    ) -> Result<Datum, ReasonClass> {
        use ReasonClass::{Invalid, NotFound, Unavailable};
        let child = |ty, v: &Datum| self.argument(store, plan, ty, v);
        let converted = match (plan.types.get(ty.0 as usize).ok_or(Invalid)?, &*value.value) {
            (TypeDef::Row { fields }, Value::Record(record)) => {
                let mut out = record.clone();
                for (&id, v) in &mut out {
                    *v = child(fields.get(&FieldId(id)).ok_or(Invalid)?.ty, v)?;
                }
                Value::Record(out)
            }
            (TypeDef::Record { fields }, Value::Record(record)) => {
                let mut out = record.clone();
                for (id, v) in &mut out {
                    *v = child(fields.get(id).ok_or(Invalid)?.ty, v)?;
                }
                Value::Record(out)
            }
            (TypeDef::Array { element }, Value::Array(items)) => Value::Array(
                items
                    .iter()
                    .map(|v| child(*element, v))
                    .collect::<Result<_, _>>()?,
            ),
            (TypeDef::Set { element }, Value::Set(items)) => Value::Set(
                items
                    .iter()
                    .map(|v| child(*element, v))
                    .collect::<Result<_, _>>()?,
            ),
            (
                TypeDef::Optional { value: inner } | TypeDef::Available { value: inner },
                Value::Some(v),
            ) => Value::Some(child(*inner, v)?),
            (TypeDef::Union { cases }, Value::Union { tag, payload }) => Value::Union {
                tag: *tag,
                payload: child(*cases.get(tag).ok_or(Invalid)?, payload)?,
            },
            (TypeDef::Map { key, value }, Value::Map(items)) => Value::Map(
                items
                    .iter()
                    .map(|(k, v)| Ok((child(*key, k)?, child(*value, v)?)))
                    .collect::<Result<_, ReasonClass>>()?,
            ),
            (TypeDef::Reference { kind }, Value::Text(text)) => {
                let text = String::from_utf16(&text.to_utf16()).map_err(|_| NotFound)?;
                let (entity, target) = match self.resolve(store, &text) {
                    Resolved::Found { entity, kind, .. } => (entity, kind),
                    Resolved::NotFound => return Err(NotFound),
                    Resolved::Unavailable { .. } => return Err(Unavailable),
                };
                let id = Id::from_bytes(entity);
                let Some(Target::Row(key, _, _)) =
                    self.target(store, id).map_err(|_| Unavailable)?
                else {
                    return Err(NotFound);
                };
                if key.lineage != plan.header.lineage {
                    return Err(NotFound);
                }
                let row = RowKey {
                    relation: key.relation,
                    id,
                };
                let row_type = plan.relations.get(&key.relation).ok_or(NotFound)?.row_type;
                Value::Reference(match (kind, target) {
                    (RefKind::RowRef { row_type: t }, Kind::Row | Kind::OwnedRow { .. })
                        if *t == row_type =>
                    {
                        Reference::Row(row)
                    }
                    (
                        RefKind::FieldRef { row_type: t, field }
                        | RefKind::Writable { row_type: t, field },
                        Kind::Field { path },
                    ) if *t == row_type && path.last() == Some(field) => Reference::Field {
                        row,
                        field: *field,
                        writable: matches!(kind, RefKind::Writable { .. }),
                    },
                    _ => return Err(NotFound),
                })
            }
            _ => return Ok(value.clone()),
        };
        Ok(Datum::new(converted, value.label.clone()))
    }
}

#[derive(Ord, PartialOrd, Eq, PartialEq, Clone, Copy)]
enum Source {
    Relation(u32),
    View(ViewId, u32),
    Support(ViewId, u32, RelationId),
}

type References = BTreeMap<u32, BTreeSet<Identifier>>;

/// One child window as the browser has it.
struct Window {
    place: Place,
    /// The digest of the window without its parent's ordinal.
    content: [u8; 32],
}

/// The slot that a window fills. The parent counts from one, and zero is the page.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    parent: u32,
    /// The template, the row and the slot in the parent.
    slot: [u8; Self::SLOT],
}

impl Place {
    const SLOT: usize = 40;
}

impl Window {
    /// Reads the prefix of an encoded window.
    fn new(bytes: &[u8]) -> Self {
        let (parent, content) = bytes.split_first_chunk().expect("a parent");
        let slot = content.first_chunk().expect("a slot");
        Self {
            place: Place {
                parent: u32::from_le_bytes(*parent),
                slot: *slot,
            },
            content: sha256(content),
        }
    }
}

/// Keep only identifier provenance. A field replacement releases its old
/// references while the same identifier can remain visible in another row.
#[derive(Default)]
struct Visible {
    instance: Option<Identifier>,
    mounts: BTreeSet<Identifier>,
    windows: Vec<Window>,
    plans: Published<32>,
    labels: Published<4>,
    policy: Option<[u8; 32]>,
    inputs: BTreeSet<Identifier>,
    rows: BTreeMap<(Source, Identifier), References>,
    counts: BTreeMap<Identifier, usize>,
}

fn references(value: &commonfabric_core_store::schema::Value, ids: &mut BTreeSet<Identifier>) {
    use commonfabric_core_store::schema::Value;
    match value {
        Value::Ref(id) => {
            ids.insert(*id);
        }
        Value::Record(fields) => fields.values().for_each(|v| references(v, ids)),
        Value::Array(items) => items.iter().flatten().for_each(|v| references(v, ids)),
        Value::Union(_, Some(v)) => references(v, ids),
        _ => {}
    }
}

/// Keep one nonempty table per subscription. Match the complete exposed
/// entry, including its identifier, so a change of label cannot be hidden.
#[derive(Default)]
struct Published<const KEY: usize>(BTreeSet<[u8; 32]>);

impl<const KEY: usize> Published<KEY> {
    fn update(&mut self, table: &[u8]) -> Option<Vec<u8>> {
        use commonfabric_core_protocol::wire::Reader;
        if table.len() <= 4 {
            return None;
        }
        let mut input = Reader::payload(table);
        let count = input.count(65_536, KEY + 4).ok()?;
        let mut latest = BTreeSet::new();
        let mut unseen = Vec::new();
        for _ in 0..count {
            let start = table.len() - input.remaining().len();
            input.take(KEY).ok()?;
            let size = input.u32().ok()?;
            input.take(size as usize).ok()?;
            let entry = &table[start..table.len() - input.remaining().len()];
            let digest = sha256(entry);
            if !latest.insert(digest) {
                return None;
            }
            if !self.0.contains(&digest) {
                unseen.push(entry);
            }
        }
        input.finish().ok()?;
        self.0 = latest;
        if unseen.len() == count {
            return None;
        }
        let mut bytes = (unseen.len() as u32).to_le_bytes().to_vec();
        for entry in unseen {
            bytes.extend_from_slice(entry);
        }
        Some(bytes)
    }
}

impl Visible {
    fn dictionaries(
        &mut self,
        tables: &Dictionaries,
        windows: &[std::ops::Range<usize>],
        moves: bool,
    ) -> Option<Dictionaries> {
        let identifiers = self.compact(&tables.identifiers, windows, moves);
        let plans = self.plans.update(&tables.plans);
        let labels = self.labels.update(&tables.labels);
        (identifiers.is_some() || plans.is_some() || labels.is_some()).then(|| Dictionaries {
            identifiers: identifiers.unwrap_or_else(|| tables.identifiers.clone()),
            plans: plans.unwrap_or_else(|| tables.plans.clone()),
            labels: labels.unwrap_or_else(|| tables.labels.clone()),
        })
    }

    /// Compare complete, already redacted child windows on this connection.
    /// A reference consumes its prefix so the decoder never duplicates a window.
    ///
    /// A row that is added or removed gives the later windows other ordinals, which
    /// the windows inside them name. With `moves`, a reference can state the new one.
    fn compact(
        &mut self,
        table: &[u8],
        ranges: &[std::ops::Range<usize>],
        moves: bool,
    ) -> Option<Vec<u8>> {
        use commonfabric_core_abi::resolve::{MOVED_WINDOW, SAME_WINDOW};
        let policy = sha256(&table[8..]);
        if self.policy.replace(policy) == Some(policy) {
            return Some(Vec::new());
        }
        let previous: BTreeMap<_, _> = self
            .windows
            .drain(..)
            .enumerate()
            .map(|(i, window)| (window.place, (i, window.content)))
            .collect();
        // The ordinal that the browser has for each window's place, and zero for a
        // new place.
        let mut known: Vec<u32> = Vec::with_capacity(ranges.len());
        let mut encoded = Vec::new();
        let (mut cursor, mut next) = (0, 0);
        for range in ranges {
            let window = Window::new(&table[range.clone()]);
            let Place { parent, slot } = window.place;
            let content = window.content;
            self.windows.push(window);
            // The parent of a window comes before it.
            let before = match parent {
                0 => Some(0),
                n => known.get(n as usize - 1).copied().filter(|&n| n != 0),
            };
            let before = before.and_then(|parent| {
                let window = previous.get(&Place { parent, slot })?;
                Some((parent, window))
            });
            let Some((old, &(index, same))) = before else {
                known.push(0);
                continue;
            };
            known.push(index as u32 + 1);
            if same == content && index >= next && (old == parent || moves) {
                encoded.extend_from_slice(&table[cursor..range.start]);
                if old == parent {
                    encoded.extend_from_slice(&SAME_WINDOW.to_le_bytes());
                } else {
                    encoded.extend_from_slice(&MOVED_WINDOW.to_le_bytes());
                    encoded.extend_from_slice(&parent.to_le_bytes());
                }
                encoded.extend_from_slice(&(index as u32).to_le_bytes());
                cursor = range.end;
                next = index + 1;
            }
        }
        if cursor == 0 {
            return None;
        }
        encoded.extend_from_slice(&table[cursor..]);
        Some(encoded)
    }

    fn contains(&self, id: Identifier) -> bool {
        self.instance == Some(id)
            || self.inputs.contains(&id)
            || self.mounts.contains(&id)
            || self.counts.contains_key(&id)
    }

    fn remove(&mut self, key: (Source, Identifier)) -> Option<References> {
        let fields = self.rows.remove(&key)?;
        for id in std::iter::once(&key.1).chain(fields.values().flatten()) {
            let count = self.counts.get_mut(id).unwrap();
            *count -= 1;
            if *count == 0 {
                self.counts.remove(id);
            }
        }
        Some(fields)
    }

    fn insert(
        &mut self,
        key: (Source, Identifier),
        fields: References,
        delivered: &mut Vec<Identifier>,
    ) {
        for &id in std::iter::once(&key.1).chain(fields.values().flatten()) {
            *self.counts.entry(id).or_default() += 1;
            delivered.push(id);
        }
        self.rows.insert(key, fields);
    }

    fn edits(
        &mut self,
        input: &mut commonfabric_core_protocol::wire::Reader<'_>,
        delivered: &mut Vec<Identifier>,
    ) -> commonfabric_core_protocol::Result<()> {
        use commonfabric_core_protocol::payload::{Edit, Field, read_edits};
        for ((view, slot), edits) in read_edits::<Field>(input)? {
            let source = Source::View(view, slot);
            for edit in edits {
                match edit {
                    Edit::Existence(_) | Edit::Reason(_) => (),
                    Edit::Remove(id) => {
                        self.remove((source, *id.as_bytes()));
                    }
                    Edit::Place { id, .. } => {
                        let key = (source, *id.as_bytes());
                        if !self.rows.contains_key(&key) {
                            self.insert(key, Default::default(), delivered);
                        }
                    }
                    Edit::Update {
                        id,
                        fields,
                        support,
                        label,
                    } => {
                        let source = support.map_or(source, |rel| Source::Support(view, slot, rel));
                        let key = (source, *id.as_bytes());
                        let mut refs = self.remove(key).unwrap_or_default();
                        if support.is_some() {
                            if label.is_none() {
                                continue;
                            }
                            refs.clear();
                        }
                        for (column, field) in fields {
                            refs.remove(&column);
                            if let Some(field) = field {
                                let mut ids: BTreeSet<_> = field.references.into_keys().collect();
                                if let Some(value) = field.value {
                                    references(&value, &mut ids);
                                }
                                if !ids.is_empty() {
                                    refs.insert(column, ids);
                                }
                            }
                        }
                        self.insert(key, refs, delivered);
                    }
                }
            }
        }
        Ok(())
    }

    fn apply(
        &mut self,
        bytes: &[u8],
        delta: bool,
        delivered: &mut Vec<Identifier>,
    ) -> commonfabric_core_protocol::Result<()> {
        use commonfabric_core_protocol::{
            Error,
            payload::{MAX_ITEMS, optional, stored},
            wire::Reader,
        };
        if bytes.is_empty() {
            return Ok(());
        }
        let mut input = Reader::payload(bytes);
        for _ in 0..input.count(MAX_ITEMS, 1)? {
            let tag = if delta { input.byte()? } else { 0 };
            if tag == 3 {
                self.edits(&mut input, delivered)?;
                continue;
            }
            if matches!(tag, 4..=6) {
                let named = commonfabric_core_abi::resolve::session_rows(tag, &mut input)?;
                delivered.extend(named);
                continue;
            }
            let key = (Source::Relation(input.u32()?), input.fixed()?);
            self.remove(key);
            if tag == 1 {
                continue;
            }
            if !matches!(tag, 0 | 2) {
                return Err(Error::Encoding);
            }
            input.take(12)?;
            optional(&mut input, |r| r.u64())?;
            optional(&mut input, |r| r.u64())?;
            let mut fields = References::new();
            for _ in 0..input.count(MAX_ITEMS, 9)? {
                let column = input.u32()?;
                input.u32()?;
                if let Some(value) = optional(&mut input, |r| stored(r, 0))? {
                    let mut ids = BTreeSet::new();
                    references(&value, &mut ids);
                    if !ids.is_empty() {
                        fields.insert(column, ids);
                    }
                }
            }
            self.insert(key, fields, delivered);
        }
        if !delta && !input.remaining().is_empty() {
            self.edits(&mut input, delivered)?;
        }
        input.finish()
    }
}

impl SessionIds {
    pub(crate) fn target(&mut self, space: Identifier, sub: u32, instance: Identifier) {
        let mut table = self.table();
        table.sent(space, instance);
        if let Some(view) = table.live.get_mut(&(space, sub, self.connection)) {
            view.instance = Some(instance);
        }
    }

    pub(crate) fn session_inputs(
        &mut self,
        space: Identifier,
        sub: u32,
        inputs: BTreeSet<Identifier>,
    ) {
        if let Some(view) = self.table().live.get_mut(&(space, sub, self.connection)) {
            view.inputs = inputs;
        }
    }

    pub(crate) fn end(&mut self, space: Identifier, sub: u32) {
        self.table().live.remove(&(space, sub, self.connection));
    }

    pub(crate) fn once(&mut self, space: Identifier, first: &crate::protocol::FirstMessage) {
        use commonfabric_core_abi::resolve::{released_mounts, released_rows};
        let mut table = self.table();
        for ids in [
            released_mounts(&first.dictionaries.identifiers, false),
            released_rows(&first.rows, false),
            released_rows(&first.support_rows, false),
        ]
        .into_iter()
        .flatten()
        {
            for id in ids {
                table.sent(space, id);
            }
        }
    }

    /// The connection records only deliveries selected for transmission, after
    /// backpressure has discarded superseded frames.
    pub(crate) fn delivery(&mut self, space: Identifier, message: &crate::protocol::ServerMessage) {
        self.batch(space, message, &[], false);
    }

    pub(crate) fn batch(
        &mut self,
        space: Identifier,
        message: &crate::protocol::ServerMessage,
        policies: &[std::ops::Range<usize>],
        moves: bool,
    ) -> Option<Dictionaries> {
        let mut compact = None;
        use crate::protocol::{Disposition, Outcome, ServerMessage, Shown, call};
        use commonfabric_core_abi::resolve::released_mounts;
        match message {
            ServerMessage::First(m) => {
                self.mount(space, MountIdentity::new(m));
            }
            ServerMessage::Frame(m) => {
                let mut session = self.table();
                let table = &m.dictionaries.identifiers;
                // A directory delivery with one range covering the whole
                // policy table has the same window offsets as an unsliced
                // browser frame. Mixed deliveries still need their ranges.
                let policies = match (policies, m.deltas.as_slice()) {
                    ([range], [delta])
                        if *range == (0..table.len())
                            && table.get(4..8) == Some(delta.sub_id.to_le_bytes().as_slice()) =>
                    {
                        &[][..]
                    }
                    _ => policies,
                };
                let mounts = policies
                    .is_empty()
                    .then(|| commonfabric_core_abi::resolve::mount_delivery(table, true))
                    .flatten();
                let mut delivered = Vec::new();
                for (index, delta) in m.deltas.iter().enumerate() {
                    if let Some(view) =
                        session
                            .live
                            .get_mut(&(space, delta.sub_id, self.connection))
                    {
                        if m.deltas.len() == 1
                            && delta.request_id.is_none()
                            && let Some(mounts) = &mounts
                            && mounts.policy.is_some()
                            && table.get(4..8) == Some(delta.sub_id.to_le_bytes().as_slice())
                        {
                            compact = view.dictionaries(&m.dictionaries, &mounts.windows, moves);
                        } else if !table.is_empty() {
                            view.policy = None;
                            view.windows.clear();
                        }
                        if let Some(range) = policies.get(index) {
                            let start = range.start.max(4);
                            if let Some(policy) = table.get(start..range.end)
                                && policy.starts_with(&delta.sub_id.to_le_bytes())
                            {
                                let mut single = 1u32.to_le_bytes().to_vec();
                                single.extend(policy);
                                if let Some(ids) = released_mounts(&single, true) {
                                    delivered.extend(ids.iter().copied());
                                    view.mounts = ids.into_iter().collect();
                                }
                            }
                        } else if let Some(mounts) = &mounts {
                            let ids = &mounts.ids;
                            delivered.extend(ids.iter().copied());
                            view.mounts = ids.iter().copied().collect();
                        }
                        if view.apply(&delta.delta, true, &mut delivered).is_err() {
                            for id in
                                commonfabric_core_abi::resolve::released_rows(&delta.delta, true)
                                    .unwrap_or_default()
                            {
                                view.mounts.insert(id);
                                delivered.push(id);
                            }
                        }
                    }
                }
                for id in delivered {
                    session.sent(space, id);
                }
                for reply in &m.replies {
                    if let Outcome::Receipt(receipt) = &reply.kind
                        && let Disposition::Committed { minted, result, .. } = &receipt.disposition
                    {
                        for row in minted {
                            session.sent(space, row.id);
                        }
                        if let Shown::Value(call::Value::Ref(id)) = result {
                            session.sent(space, *id);
                        }
                    }
                }
            }
            _ => {}
        }
        compact
    }
}

#[cfg(test)]
mod visibility_tests {
    use super::*;
    use crate::protocol::{
        FirstMessage, FrameMessage, Positions, ServerMessage, SubscriptionDelta,
    };

    #[test]
    fn a_known_class_is_omitted_only_for_the_same_exposed_bytes() {
        fn table(entries: &[(u32, u8)]) -> Vec<u8> {
            let mut bytes = (entries.len() as u32).to_le_bytes().to_vec();
            for (id, value) in entries {
                bytes.extend(id.to_le_bytes());
                bytes.extend(1u32.to_le_bytes());
                bytes.push(*value);
            }
            bytes
        }
        let mut published = Published::<4>::default();
        let first = table(&[(1, 7), (2, 8)]);
        assert_eq!(published.update(&first), None);
        assert_eq!(published.update(&first), Some(table(&[])));
        assert_eq!(
            published.update(&table(&[(1, 7), (2, 9), (3, 8)])),
            Some(table(&[(2, 9), (3, 8)]))
        );
    }

    #[test]
    fn equal_position_reconnect_requires_a_full_policy_before_window_reuse() {
        let space = [7; 32];
        let mut ids = SessionIds::default();
        let mut table = vec![0; 106];
        let ranges = [10..56, 56..102];
        let mut view = Visible::default();
        view.compact(&table, &ranges, false);
        ids.table().live.insert((space, 1, 1), view);
        // The new checked head changes one child without advancing either cursor.
        table[60] = 1;
        let mut view = Visible::default();
        view.compact(&table, &ranges, false);
        ids.resume(
            space,
            MountIdentity {
                sub_id: 1,
                target: None,
                view,
                delivered: vec![],
            },
        );
        let mut table_guard = ids.table();
        let live = table_guard.live.get_mut(&(space, 1, 1)).unwrap();
        table[10] = 2;
        assert_eq!(live.compact(&table, &ranges, false), None);
        assert_eq!(live.compact(&table, &ranges, false), Some(vec![]));
    }

    #[test]
    fn only_identical_released_policies_are_omitted() {
        let mut visible = Visible::default();
        let mut table = vec![0; 106];
        let ranges = [10..56, 56..102];
        table[60] = 1;
        assert!(visible.compact(&table, &ranges, false).is_none());
        assert_eq!(visible.compact(&table, &ranges, false), Some(vec![]));
        // Change the role prefix and slot extension while keeping the windows.
        for offset in [9, 104] {
            table[offset] += 1;
            let patch = visible.compact(&table, &ranges, false).unwrap();
            assert_eq!(&patch[..10], &table[..10]);
            assert_eq!(&patch[26..], &table[102..]);
        }
        table[10] = 2;
        table[60] = 0;
        let patch = visible.compact(&table, &ranges, false).unwrap();
        assert_eq!(&patch[..56], &table[..56]);
        assert_eq!(&patch[56..60], &u32::MAX.to_le_bytes());
        assert_eq!(&patch[60..64], &0u32.to_le_bytes());
        assert!(Visible::default().compact(&table, &ranges, false).is_none());
    }

    /// A list shows a part in each row, and each part has the same part inside.
    #[test]
    fn a_window_with_a_new_parent_ordinal_is_referred_to_where_the_browser_takes_it() {
        const SIZE: usize = 50;
        // Each row has the ordinals `2n + 1` for its part and `2n + 2` for the inner one.
        let policy = |rows: &[u8]| {
            let mut table = vec![0; 8];
            for (n, &row) in rows.iter().enumerate() {
                for (parent, row) in [(0, row), (2 * n as u32 + 1, 0)] {
                    table.extend(parent.to_le_bytes());
                    table.extend([row; 40]);
                    table.extend([7; SIZE - 44]);
                }
            }
            table.extend([0; 4]);
            table
        };
        let ranges = |rows: &[u8]| -> Vec<_> {
            let starts = (0..2 * rows.len()).map(|n| 8 + n * SIZE);
            starts.map(|start| start..start + SIZE).collect()
        };
        let words = |words: &[u32]| words.iter().flat_map(|n| n.to_le_bytes()).collect();
        let (old, new) = ([1, 2], [3, 1, 2]);
        for moves in [false, true] {
            let mut visible = Visible::default();
            assert!(
                visible
                    .compact(&policy(&old), &ranges(&old), moves)
                    .is_none()
            );
            let part = |table: &[u8], n: usize| table[8 + n * SIZE..][..SIZE].to_vec();
            let same = |index| words(&[u32::MAX, index]);
            let moved = |table: &[u8], n: usize, parent, index| match moves {
                true => words(&[u32::MAX - 1, parent, index]),
                false => part(table, n),
            };
            let mut patch = |rows: &[u8]| {
                let table = policy(rows);
                let patch = visible.compact(&table, &ranges(rows), moves).unwrap();
                (table, patch)
            };
            // A row comes first, and then it goes again.
            let (table, added) = patch(&new);
            let expected: Vec<Vec<u8>> = vec![
                table[..8].to_vec(),
                part(&table, 0),
                part(&table, 1),
                same(0),
                moved(&table, 3, 3, 1),
                same(2),
                moved(&table, 5, 5, 3),
                vec![0; 4],
            ];
            assert_eq!(added, expected.concat(), "{moves}");
            let (table, removed) = patch(&old);
            let expected: Vec<Vec<u8>> = vec![
                table[..8].to_vec(),
                same(2),
                moved(&table, 1, 1, 3),
                same(4),
                moved(&table, 3, 3, 5),
                vec![0; 4],
            ];
            assert_eq!(removed, expected.concat(), "{moves}");
        }
    }

    /// A window that the browser does not have in this place is sent whole.
    #[test]
    fn a_window_that_changed_or_lost_its_parent_is_complete() {
        const SIZE: usize = 50;
        // The parent's ordinal, the row and the content of each window.
        let policy = |windows: &[(u32, u8, u8)]| {
            let mut table = vec![0; 8];
            for &(parent, row, content) in windows {
                table.extend(parent.to_le_bytes());
                table.extend([row; 40]);
                table.extend([content; SIZE - 44]);
            }
            table
        };
        let ranges = |count: usize| -> Vec<_> {
            let starts = (0..count).map(|n| 8 + n * SIZE);
            starts.map(|start| start..start + SIZE).collect()
        };
        let old = [(0, 1, 7), (1, 9, 7), (0, 2, 7), (3, 9, 7)];
        for (new, complete) in [
            // The part of row 1 has a new parent ordinal and new content.
            ([(0, 3, 7), (0, 1, 7), (2, 9, 8)], 2),
            // Row 1 is gone, and a new row shows a part like that of row 1.
            ([(0, 2, 7), (0, 4, 7), (2, 9, 7)], 2),
        ] {
            let mut visible = Visible::default();
            assert!(visible.compact(&policy(&old), &ranges(4), true).is_none());
            let table = policy(&new);
            let patch = visible.compact(&table, &ranges(3), true).unwrap();
            let part = &table[8 + complete * SIZE..];
            assert!(patch.ends_with(part), "{new:?}");
            assert!(!patch.windows(4).any(|w| w == (u32::MAX - 1).to_le_bytes()));
        }
    }

    #[test]
    fn a_returned_session_value_names_its_rows_and_hides_no_other_row() {
        let (chosen, stored) = ([5; 32], [6; 32]);
        for tag in [4, 6] {
            // One value without a label or a reference table, for one event.
            let mut result = 1u32.to_le_bytes().to_vec();
            result.push(8);
            result.extend([3; 32]);
            for word in [1u32, 2, 4] {
                result.extend(word.to_le_bytes());
            }
            result.extend([0, 1, 6]);
            result.extend(chosen);
            result.extend([0; 8]);
            if tag == 6 {
                // The result of a called instance names it, and the fields that
                // its verbs wrote.
                let mut called = vec![2; 32];
                called.push(4);
                called.extend((result.len() as u32).to_le_bytes());
                called.extend(result);
                for word in [1u32, 2, 4] {
                    called.extend(word.to_le_bytes());
                }
                result = called;
            }
            // A stored row without fields follows in the same delta.
            let mut delta = 2u32.to_le_bytes().to_vec();
            delta.push(tag);
            delta.extend((result.len() as u32).to_le_bytes());
            delta.extend(result);
            delta.push(0);
            delta.extend(7u32.to_le_bytes());
            delta.extend(stored);
            delta.extend([0; 18]);
            let mut view = Visible::default();
            let mut delivered = vec![];
            view.apply(&delta, true, &mut delivered).unwrap();
            assert_eq!(delivered, [chosen, stored]);
            assert!(view.contains(stored));
        }
    }

    #[test]
    fn directory_delivery_reuses_windows_only_for_one_complete_matching_policy() {
        // One policy with empty access, bindings and floors, one mounted
        // instance with no edits, and no inputs.
        let mut table = 1u32.to_le_bytes().to_vec();
        table.extend(7u32.to_le_bytes());
        table.extend([0; 28]);
        table.extend(12u32.to_le_bytes());
        table.extend([0; 20]);
        table.extend(u32::MAX.to_le_bytes());
        table.extend(1u32.to_le_bytes());
        let start = table.len();
        table.extend([0; 44]);
        let instance = [9; 32];
        table.extend(instance);
        table.extend([0; 40]);
        let end = table.len();
        table.extend(0u32.to_le_bytes());

        let space = [3; 32];
        let mut ids = SessionIds::default();
        ids.table().live.insert((space, 7, 1), Visible::default());
        let mut frame = FrameMessage {
            seq: 2,
            dictionaries: Dictionaries {
                identifiers: table,
                ..Default::default()
            },
            deltas: vec![SubscriptionDelta {
                sub_id: 7,
                request_id: None,
                positions: Default::default(),
                delta: vec![],
            }],
            ..Default::default()
        };
        let deliver = |ids: &mut SessionIds, frame: &FrameMessage| {
            let range = 0..frame.dictionaries.identifiers.len();
            ids.batch(
                space,
                &ServerMessage::Frame(frame.clone()),
                std::slice::from_ref(&range),
                false,
            )
        };
        assert!(deliver(&mut ids, &frame).is_none());
        assert!(ids.table().live[&(space, 7, 1)].mounts.contains(&instance));
        assert!(deliver(&mut ids, &frame).unwrap().identifiers.is_empty());

        // A new policy position retains the child but must send the new header.
        frame.dictionaries.identifiers[8] = 1;
        let patch = deliver(&mut ids, &frame).unwrap().identifiers;
        let full = &frame.dictionaries.identifiers;
        let mut expected = full[..start].to_vec();
        expected.extend(u32::MAX.to_le_bytes());
        expected.extend(0u32.to_le_bytes());
        expected.extend(&full[end..]);
        assert_eq!(patch, expected);
        frame.deltas[0].request_id = Some(3);
        assert!(deliver(&mut ids, &frame).is_none());
        frame.deltas[0].request_id = None;
        assert!(deliver(&mut ids, &frame).is_none());

        let mut other = frame.clone();
        other.dictionaries.identifiers[4..8].copy_from_slice(&8u32.to_le_bytes());
        other.dictionaries.identifiers[start + 44..start + 76].fill(5);
        assert!(deliver(&mut ids, &other).is_none());
        assert!(!ids.contains(space, [5; 32]));
        assert!(ids.table().live[&(space, 7, 1)].windows.is_empty());
        assert!(deliver(&mut ids, &frame).is_none());

        // A partial range cannot establish a baseline for window references.
        let range = 0..end;
        other.dictionaries.identifiers[4..8].copy_from_slice(&7u32.to_le_bytes());
        let message = ServerMessage::Frame(other);
        assert!(
            ids.batch(space, &message, std::slice::from_ref(&range), false)
                .is_none()
        );
        assert!(!ids.contains(space, [5; 32]));
        assert!(ids.table().live[&(space, 7, 1)].windows.is_empty());
        assert!(deliver(&mut ids, &frame).is_none());
    }

    #[test]
    fn session_draft_survives_history_pressure_only_while_its_binding_is_live() {
        use crate::protocol::ClientMessage;
        use commonfabric_core_exec::client::{Event, session_key};
        let space = [1; 32];
        let instance = [2; 32];
        let key = session_key(instance, RelationId(3), 4);
        let input = *key.id.as_bytes();
        let mut ids = SessionIds::default();
        let event = Event {
            subscription: 1,
            id: vec![5; 32],
            space: space.to_vec(),
            instance: instance.to_vec(),
            plan: PlanHash([6; 32]),
            handler: HandlerId(1),
            target: None,
            causes: Default::default(),
            session_values: client::TabValues {
                fields: [(
                    (key, FieldId(1)),
                    Datum::new(Value::Text("draft".into()), LabelDictionary::new().public()),
                )]
                .into(),
                ..Default::default()
            },
            spare_values: Default::default(),
            created_at: 0.,
            owning_row: None,
            provenance: Default::default(),
            arguments: Default::default(),
            dependencies: vec![],
        };
        let ClientMessage::Event(draft) =
            ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap()
        else {
            panic!()
        };
        for sub_id in [1, 2] {
            ids.delivery(
                space,
                &ServerMessage::First(FirstMessage {
                    seq: 1,
                    sub_id,
                    request_id: sub_id,
                    positions: Default::default(),
                    dictionaries: Default::default(),
                    rows: vec![],
                    support_rows: vec![],
                    changes: None,
                }),
            );
            ids.target(space, sub_id, instance);
            ids.session_inputs(space, sub_id, [input].into());
        }
        assert!(ids.permits(&draft, 4));
        for n in 0..=65_536u32 {
            let mut other = [4; 32];
            other[..4].copy_from_slice(&n.to_le_bytes());
            ids.sent(space, other);
        }
        assert!(ids.permits(&draft, 4));
        ids.session_inputs(space, 2, BTreeSet::new());
        assert!(ids.permits(&draft, 4));
        ids.end(space, 1);
        assert!(ids.contains(space, instance));
        assert!(!ids.contains(space, input));
        assert!(!ids.permits(&draft, 4));
    }

    #[test]
    fn visible_targets_survive_history_pressure_until_the_last_subscription_releases_them() {
        let space = [1; 32];
        let id = [2; 32];
        let instance = [3; 32];
        let mut ids = SessionIds::default();
        let positions = Positions {
            space: 1,
            user: None,
        };
        let mut rows = 1u32.to_le_bytes().to_vec();
        rows.extend(1u32.to_le_bytes());
        rows.extend(id);
        rows.extend([0; 18]);
        for sub_id in [1, 2] {
            ids.delivery(
                space,
                &ServerMessage::First(FirstMessage {
                    seq: 1,
                    sub_id,
                    request_id: sub_id,
                    positions,
                    dictionaries: Default::default(),
                    rows: rows.clone(),
                    support_rows: vec![],
                    changes: None,
                }),
            );
            ids.target(space, sub_id, instance);
        }
        for n in 0..=65_536u32 {
            let mut other = [4; 32];
            other[..4].copy_from_slice(&n.to_le_bytes());
            ids.sent(space, other);
        }
        let event = EventMessage {
            client_event_id: vec![5; 32],
            space: space.to_vec(),
            instance: instance.to_vec(),
            plan: None,
            handler: 1,
            created_at_ms: 0.,
            owning_row: Some(id.to_vec()),
            arguments: vec![],
            session_values: vec![0; 4],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        };
        assert!(ids.permits(&event, 4));
        let mut delta = 1u32.to_le_bytes().to_vec();
        delta.push(1);
        delta.extend(1u32.to_le_bytes());
        delta.extend(id);
        ids.delivery(
            space,
            &ServerMessage::Frame(FrameMessage {
                seq: 2,
                deltas: vec![SubscriptionDelta {
                    sub_id: 1,
                    request_id: None,
                    positions,
                    delta,
                }],
                ..Default::default()
            }),
        );
        assert!(ids.permits(&event, 4));
        ids.end(space, 2);
        assert!(!ids.contains(space, id));
        assert!(ids.contains(space, instance));
        ids.end(space, 1);
        assert!(!ids.contains(space, instance));
    }

    #[test]
    fn recently_delivered_targets_remain_permitted_after_unsubscribe() {
        let space = [1; 32];
        let instance = [3; 32];
        let mut ids = SessionIds::default();
        ids.delivery(
            space,
            &ServerMessage::First(FirstMessage {
                seq: 1,
                sub_id: 1,
                request_id: 1,
                positions: Positions {
                    space: 1,
                    user: None,
                },
                dictionaries: Default::default(),
                rows: vec![],
                support_rows: vec![],
                changes: None,
            }),
        );
        ids.target(space, 1, instance);
        ids.end(space, 1);
        assert!(ids.contains(space, instance));
    }

    /// The header of a stream a router opens for a client session.
    fn header() -> StreamOpenHeader {
        StreamOpenHeader {
            session_id: [1; 16],
            principal: PrincipalId([2; 32]),
            space: commonfabric_core_identity::MlDsa65Did::from_digest([3; 32]),
            target_epoch: 1,
            binding: None,
            extensions: Default::default(),
        }
    }

    fn router(certificate: u8) -> ConnectedRouter {
        ConnectedRouter {
            name: "router".into(),
            certificate: [certificate; 32],
        }
    }

    /// A stream of a routed session, with the identifiers its work uses.
    struct Stream {
        open: Arc<OpenSession>,
        ids: SessionIds,
    }

    impl std::ops::Deref for Stream {
        type Target = SessionIds;
        fn deref(&self) -> &SessionIds {
            &self.ids
        }
    }

    impl std::ops::DerefMut for Stream {
        fn deref_mut(&mut self) -> &mut SessionIds {
            &mut self.ids
        }
    }

    fn join(sessions: &RoutedSessions, header: &StreamOpenHeader) -> Stream {
        let (open, ids) = sessions.join(RoutedSession::new(&router(1), header).unwrap());
        Stream { open, ids }
    }

    #[test]
    fn streams_of_a_routed_session_share_identifiers_and_keep_their_own_subscriptions() {
        let (home, profile) = ([4; 32], [5; 32]);
        let (instance, input) = ([6; 32], [7; 32]);
        let sessions = RoutedSessions::default();
        let mut first = join(&sessions, &header());
        let mut second = join(
            &sessions,
            &StreamOpenHeader {
                space: commonfabric_core_identity::MlDsa65Did::from_digest([8; 32]),
                target_epoch: 9,
                ..header()
            },
        );
        first.sent(profile, instance);
        assert!(second.contains(profile, instance));
        assert!(Arc::ptr_eq(
            &first.refusals_logged(),
            &second.refusals_logged()
        ));
        assert!(!second.contains(home, instance));

        // Both streams number a subscription to the same space alike.
        let subscribed = |ids: &mut SessionIds, input| {
            ids.table()
                .live
                .insert((home, 1, ids.connection), Visible::default());
            ids.session_inputs(home, 1, [input].into());
        };
        subscribed(&mut first, input);
        subscribed(&mut second, [8; 32]);
        assert!(second.contains(home, input));
        second.end(home, 1);
        assert!(second.contains(home, input));
        assert!(!first.contains(home, [8; 32]));

        // A stream that closes takes its subscriptions with it and leaves the
        // session's history to the others.
        drop(first);
        assert!(!second.contains(home, input));
        assert!(second.contains(profile, instance));
    }

    #[test]
    fn a_routed_sessions_identifiers_end_with_its_last_stream() {
        let (space, id) = ([4; 32], [5; 32]);
        let sessions = RoutedSessions::default();
        let mut first = join(&sessions, &header());
        let second = join(&sessions, &header());
        first.sent(space, id);
        drop(first);
        assert!(join(&sessions, &header()).contains(space, id));
        drop(second);
        assert!(sessions.0.lock().unwrap().is_empty());
        let reopened = join(&sessions, &header());
        assert!(!reopened.contains(space, id));
        assert_eq!(sessions.0.lock().unwrap().len(), 1);
    }

    /// An event that a stream sent can run, and its effects can be delivered,
    /// after the stream has ended.
    #[test]
    fn work_that_outlives_the_last_stream_shares_no_identifiers_with_a_later_one() {
        let (space, before, after) = ([4; 32], [5; 32], [6; 32]);
        let sessions = RoutedSessions::default();
        let Stream {
            open,
            ids: mut work,
        } = join(&sessions, &header());
        work.sent(space, before);
        drop(open);
        assert!(sessions.0.lock().unwrap().is_empty());

        let mut reopened = join(&sessions, &header());
        assert!(!reopened.contains(space, before));
        assert!(work.contains(space, before));
        work.sent(space, after);
        assert!(!reopened.contains(space, after));

        reopened.sent(space, after);
        drop(work);
        assert!(join(&sessions, &header()).contains(space, after));
    }

    #[test]
    fn a_session_that_ends_late_leaves_a_reopened_one_registered() {
        let sessions = RoutedSessions::default();
        let Stream { open, ids: _ids } = join(&sessions, &header());
        let (session, ended) = (open.session.clone(), Arc::downgrade(&open));
        let reopened = Arc::new(OpenSession {
            session: session.clone(),
            table: Default::default(),
            sessions: Weak::new(),
        });
        std::thread::scope(|scope| {
            let mut registered = sessions.0.lock().unwrap();
            scope.spawn(move || drop(open));
            while ended.strong_count() > 0 {
                std::thread::yield_now();
            }
            registered.insert(session.clone(), Arc::downgrade(&reopened));
        });
        let registered = sessions.0.lock().unwrap();
        assert!(Weak::ptr_eq(
            &registered[&session],
            &Arc::downgrade(&reopened)
        ));
    }

    #[test]
    fn streams_with_different_authority_never_share_identifiers() {
        let (space, id) = ([4; 32], [5; 32]);
        let key = commonfabric_core_identity::SigningKey::from_seed(&[1; 32]);
        let binding = |anchor| {
            Some(SessionBinding {
                slot: 0,
                anchor,
                render_validity_ms: 1,
                public_key: Box::new(*key.public_key()),
            })
        };
        let base = StreamOpenHeader {
            binding: binding([1; 32]),
            ..header()
        };
        let sessions = RoutedSessions::default();
        let mut ids = join(&sessions, &base);
        ids.sent(space, id);
        assert!(join(&sessions, &base).contains(space, id));

        let mut delegated = base.clone();
        delegated.extensions.insert(EXTENSION_DELEGATION, vec![1]);
        for other in [
            StreamOpenHeader {
                session_id: [2; 16],
                ..base.clone()
            },
            StreamOpenHeader {
                principal: PrincipalId([3; 32]),
                ..base.clone()
            },
            StreamOpenHeader {
                binding: binding([2; 32]),
                ..base.clone()
            },
            StreamOpenHeader {
                binding: None,
                ..base.clone()
            },
            delegated,
        ] {
            assert!(!join(&sessions, &other).contains(space, id));
        }
        // The other router's certificate has the same name.
        let other_router = RoutedSession::new(&router(2), &base).unwrap();
        assert!(!sessions.join(other_router).1.contains(space, id));

        // A zero session identifier does not say which session it means.
        let unnamed = StreamOpenHeader {
            session_id: [0; 16],
            ..base
        };
        assert!(RoutedSession::new(&router(1), &unnamed).is_none());
    }
}
