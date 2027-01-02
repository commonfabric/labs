//! Resolves occurrence fields under the authenticated reader's partition.

use super::*;
use crate::directory::application::Controls;
use commonfabric_core_exec::Datum;
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::{Labeled, StateKey};
use std::sync::Mutex;

type Key = ([u8; 32], [u8; 32], PlanHash, [u8; 32], FieldUse);
pub(crate) type SessionColumns = BTreeMap<Key, Labeled>;
type Connection = Arc<Mutex<SessionValues>>;

/// What the server holds for one session of the values that no store holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SessionValues {
    /// Fields that a row of the space has once for each session.
    pub columns: SessionColumns,
    /// Session fields that the browser does not write itself: those of an
    /// instance that the server draws inside a page, or that a page calls.
    pub fields: BTreeMap<Mount, Controls>,
    /// Session lists that a called verb changed. Only the browser has their rows,
    /// and it can still be waiting for them.
    pub lists: BTreeSet<(Mount, RelationId)>,
    /// Session fields that a called verb wrote. They can hold data of the space
    /// ([`commonfabric_core_exec::across::page::Inputs`]), and so can what the
    /// tab makes of them later. So they stay here as long as the session.
    pub given: BTreeSet<(Mount, FieldUse)>,
}

/// The space, the instance and the plan that declares the fields.
pub(crate) type Mount = ([u8; 32], [u8; 32], PlanHash);

impl SessionValues {
    pub(crate) fn is_empty(&self) -> bool {
        self.columns.is_empty()
            && self.fields.is_empty()
            && self.lists.is_empty()
            && self.given.is_empty()
    }

    /// Later values replace earlier ones, field by field.
    fn extend(&mut self, later: Self) {
        self.columns.extend(later.columns);
        for (mount, fields) in later.fields {
            self.fields.entry(mount).or_default().extend(fields);
        }
        self.lists.extend(later.lists);
        self.given.extend(later.given);
    }

    /// The lists of one instance that a called verb changed.
    pub(crate) fn lists_of(&self, mount: &Mount) -> BTreeSet<RelationId> {
        let lists = self.lists.iter().filter(|(at, _)| at == mount);
        lists.map(|&(_, id)| id).collect()
    }

    fn spaces(&self) -> BTreeSet<[u8; 32]> {
        let columns = self.columns.keys().map(|key| key.0);
        columns
            .chain(self.fields.keys().map(|mount| mount.0))
            .chain(self.lists.iter().map(|(mount, _)| mount.0))
            .chain(self.given.iter().map(|(mount, _)| mount.0))
            .collect()
    }

    /// Drops the values that `later` replaces.
    fn supersede(&mut self, later: &Self) {
        self.columns
            .retain(|key, _| !later.columns.contains_key(key));
        self.fields.retain(|mount, fields| {
            if let Some(later) = later.fields.get(mount) {
                fields.retain(|field, _| !later.contains_key(field));
            }
            !fields.is_empty()
        });
    }

    /// The bytes that each value is charged.
    fn sizes(&self) -> impl Iterator<Item = (Place, usize)> + '_ {
        let columns = self.columns.iter().map(|(key, v)| {
            let bytes = size_of::<Key>() + size_of::<u32>() + v.value.decoded_bytes();
            (Place::Column(key.clone()), bytes)
        });
        let mounts = self.fields.keys();
        let mounts = mounts.map(|&mount| (Place::Mount(mount), size_of::<Mount>()));
        let fields = self.fields.iter().flat_map(|(&mount, fields)| {
            fields.iter().map(move |(used, field)| {
                let bytes = (size_of::<FieldUse>() + size_of::<views::Field>())
                    .saturating_add(field.value.as_ref().map_or(0, Stored::decoded_bytes))
                    .saturating_add(field.labels.iter().map(label_bytes).sum())
                    .saturating_add(field.references.len() * size_of::<[u8; 36]>());
                (Place::Field(mount, used.clone()), bytes)
            })
        });
        let lists = self.lists.iter().map(|&(mount, id)| {
            let bytes = size_of::<(Mount, RelationId)>();
            (Place::List(mount, id), bytes)
        });
        let given = self.given.iter().map(|(mount, field)| {
            let bytes = size_of::<(Mount, FieldUse)>();
            (Place::Given(*mount, field.clone()), bytes)
        });
        columns
            .chain(mounts)
            .chain(fields)
            .chain(lists)
            .chain(given)
    }
}

/// What a value is held for. A session has one value for each.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Place {
    Column(Key),
    Mount(Mount),
    Field(Mount, FieldUse),
    List(Mount, RelationId),
    Given(Mount, FieldUse),
}

/// A charge for the clauses and atoms of a label, whatever they hold.
fn label_bytes(label: &commonfabric_core_kernel::Label) -> usize {
    let atoms = label.confidentiality.iter().map(|c| 1 + c.len());
    (1 + atoms.sum::<usize>() + label.integrity.len()) * size_of::<commonfabric_core_kernel::Atom>()
}

/// Charge keys, class IDs and decoded values across all spaces on a socket.
const SESSION_BYTES: usize = 1024 * 1024;

type Held = std::sync::Weak<Mutex<SessionValues>>;

#[derive(Default)]
struct Connections {
    live: Vec<Held>,
    /// Pending values belong to the connection until the last answer.
    waiting: Vec<(Held, u64, Held)>,
}

impl Connections {
    fn is_empty(&self) -> bool {
        self.live.is_empty() && self.waiting.is_empty()
    }
}

/// An exported call can retain values without a subscription. Keep a weak
/// index per space so owner deletion reaches those sessions after parking.
#[derive(Default)]
pub(crate) struct Sessions(Mutex<BTreeMap<[u8; 32], Connections>>);

impl Sessions {
    /// A call may fail, or answer before another call on the same connection.
    /// Reserve the largest possible value of each field across all spaces.
    /// An immediate write supersedes every earlier value of its fields.
    pub(crate) fn fits<'a>(
        &self,
        connection: &Connection,
        writes: impl IntoIterator<Item = &'a SessionValues>,
        delayed: bool,
    ) -> bool {
        // The last write to a place counts.
        let writes: BTreeMap<_, _> = (writes.into_iter().flat_map(SessionValues::sizes)).collect();
        if writes.is_empty() {
            return true;
        }
        let sessions = self.0.lock().expect("column sessions");
        let handle = Arc::downgrade(connection);
        let mut sizes = BTreeMap::new();
        let mut include = |values: &Connection| {
            for (place, bytes) in values.lock().expect("session values").sizes() {
                let size = sizes.entry(place).or_insert(0usize);
                *size = (*size).max(bytes);
            }
        };
        include(connection);
        for (owner, _, pending) in sessions.values().flat_map(|entries| &entries.waiting) {
            if owner.ptr_eq(&handle)
                && let Some(values) = pending.upgrade()
            {
                include(&values);
            }
        }
        for (place, bytes) in writes {
            let size = sizes.entry(place).or_default();
            *size = if delayed { (*size).max(bytes) } else { bytes };
        }
        sizes.into_values().fold(0, usize::saturating_add) <= SESSION_BYTES
    }

    pub(crate) fn wait(&self, connection: &Connection, first: u64, values: &Connection) {
        let spaces = values.lock().expect("waiting values").spaces();
        let mut sessions = self.0.lock().expect("column sessions");
        for space in spaces {
            let entries = sessions.entry(space).or_default();
            entries
                .waiting
                .retain(|(_, _, values)| values.strong_count() > 0);
            entries
                .waiting
                .push((Arc::downgrade(connection), first, Arc::downgrade(values)));
        }
    }

    pub(crate) fn install(&self, connection: &Connection, values: SessionValues) {
        self.apply(connection, values, None);
    }

    /// A later edit takes precedence, even if the earlier call answers last.
    pub(crate) fn apply(&self, connection: &Connection, values: SessionValues, call: Option<u64>) {
        let mut sessions = self.0.lock().expect("column sessions");
        let handle = Arc::downgrade(connection);
        for space in values.spaces() {
            let entries = sessions.entry(space).or_default();
            for (owner, sequence, pending) in &entries.waiting {
                if owner.ptr_eq(&handle)
                    && call.is_none_or(|at| *sequence < at)
                    && let Some(pending) = pending.upgrade()
                {
                    pending.lock().expect("waiting values").supersede(&values);
                }
            }
            if !entries.live.iter().any(|entry| entry.ptr_eq(&handle)) {
                entries.live.push(handle.clone());
            }
        }
        connection.lock().expect("session values").extend(values);
    }

    pub(crate) fn tracks(&self, space: [u8; 32]) -> bool {
        self.0.lock().expect("column sessions").contains_key(&space)
    }

    pub(crate) fn sweep(&self) {
        self.0
            .lock()
            .expect("column sessions")
            .retain(|_, entries| {
                entries.live.retain(|entry| entry.strong_count() > 0);
                entries
                    .waiting
                    .retain(|(_, _, values)| values.strong_count() > 0);
                !entries.is_empty()
            });
    }

    /// Forgets the values of `space` for the instances and the rows that
    /// `remove` selects. A session field has no row.
    fn prune(&self, space: [u8; 32], remove: impl Fn(&[u8; 32], Option<&[u8; 32]>) -> bool) {
        let mut sessions = self.0.lock().expect("column sessions");
        let Some(entries) = sessions.get_mut(&space) else {
            return;
        };
        let keep = |entry: &Held| {
            let Some(connection) = entry.upgrade() else {
                return false;
            };
            let mut values = connection.lock().expect("session values");
            values
                .columns
                .retain(|key, _| key.0 != space || !remove(&key.1, Some(&key.3)));
            values
                .fields
                .retain(|mount, _| mount.0 != space || !remove(&mount.1, None));
            values
                .lists
                .retain(|(mount, _)| mount.0 != space || !remove(&mount.1, None));
            values
                .given
                .retain(|(mount, _)| mount.0 != space || !remove(&mount.1, None));
            values.spaces().contains(&space)
        };
        entries.live.retain(keep);
        entries.waiting.retain(|(_, _, values)| keep(values));
        if entries.is_empty() {
            sessions.remove(&space);
        }
    }

    pub(crate) fn remove_space(&self, space: [u8; 32]) {
        self.prune(space, |_, _| true);
    }

    pub(crate) fn remove_instance(&self, space: [u8; 32], instance: [u8; 32]) {
        self.prune(space, |owner, _| *owner == instance);
    }

    pub(crate) fn removed(&self, space: [u8; 32], report: &BatchReport) {
        if !report.removed.is_empty() {
            self.prune(space, |_, row| {
                row.is_some_and(|row| report.removed.contains(row))
            });
        }
    }
}

/// Identifies a personal field independently of its row and owner.
pub fn flag_key(plan: &ExecutablePlan, column: &FieldUse) -> SiteId {
    let mut bytes = b"CF/directory/user-column/1".to_vec();
    bytes.extend(column.relation.0.to_le_bytes());
    bytes.extend(column.field.0.to_le_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(
        &[&plan.header.lineage.0[..], &bytes].concat(),
    ))
}

type Encoded<T> = std::result::Result<T, commonfabric_core_exec::Refusal>;

/// The stored form of `undefined` as the own value of a person or a session. The
/// compiler numbers the members of a union from zero, so none has this number.
/// The entry keeps the label that says who may learn that the value was removed.
pub(crate) const ABSENT: Stored = Stored::Union(u32::MAX, None);

/// Encodes a value that a person or a session gives to a scoped field.
pub fn encode(plan: &ExecutablePlan, field: &FieldDef, value: &Datum) -> Encoded<Stored> {
    // No room shows the presence field of a row to other sessions, so without a
    // default nobody can give it a value.
    let presence = field.storage == StorageClass::Presence;
    if presence && field.default.is_none() {
        return Err(commonfabric_core_exec::Refusal::Unsupported);
    }
    if !presence && field.ty.optional && matches!(*value.value, Value::Undefined) {
        return Ok(ABSENT);
    }
    client::encode_field(plan, field.ty.ty, value)
}

/// Encodes what a person or a session without a value of its own reads in a
/// scoped field: the declared default, or no value if none is declared.
pub fn default(plan: &ExecutablePlan, field: &FieldDef) -> Encoded<Stored> {
    let Some(id) = field.default else {
        return Ok(ABSENT);
    };
    let Constant::Value { value, .. } = &plan.constants[id.0 as usize] else {
        return Err(commonfabric_core_exec::Refusal::InvalidInput);
    };
    let public = LabelDictionary::new().public();
    let value = commonfabric_core_exec::eval::constant_datum(value, &public);
    client::encode_field(plan, field.ty.ty, &value)
}

/// Writes an encoded value and its label into the columns of a row.
pub(crate) fn put(
    fields: &mut BTreeMap<u32, Stored>,
    labels: &mut BTreeMap<u32, u32>,
    field: FieldId,
    value: Stored,
    label: u32,
) {
    if value == ABSENT {
        fields.remove(&field.0);
    } else {
        fields.insert(field.0, value);
    }
    labels.insert(field.0, label);
}

/// Writes the default of a scoped field into the shared row. If the field requires
/// a value and declares no default, a row keeps the value that it got before the
/// field had this scope. No reader receives that value.
pub fn share(
    (field, def): (FieldId, &FieldDef),
    (fields, labels): (&mut BTreeMap<u32, Stored>, &mut BTreeMap<u32, u32>),
    references: &mut BTreeMap<u32, binding::ReferenceLabels>,
    default: Stored,
    existence: u32,
) {
    let kept = default == ABSENT && !def.ty.optional && fields.contains_key(&field.0);
    if !kept {
        references.remove(&field.0);
        put(fields, labels, field, default, existence);
    }
}

/// Gives a scoped field of a row the reader's own value.
pub fn place(column: &FieldUse, row: &mut image::Row, own: &Labeled) {
    let (fields, labels) = (&mut row.fields, &mut row.field_labels);
    put(fields, labels, column.field, own.value.clone(), own.label);
}

/// Gives each scoped field of a shared row its declared default, and removes a
/// field that declares none. A value in the row itself has no owner, so no reader
/// can receive it.
pub(crate) fn defaults(plan: &ExecutablePlan, rows: &mut [ConfirmedRow]) -> Encoded<()> {
    for column in plan.interface.field_scopes.keys() {
        let relation = &plan.relations[&column.relation];
        if relation.scope != Scope::PerSpace {
            continue;
        }
        let value = default(plan, &relation.fields[&column.field])?;
        for row in rows.iter_mut().filter(|r| r.relation == column.relation) {
            let (row, field) = (&mut row.row, column.field.0);
            // The header of a row has neither. An absent field can have a label.
            if row.fields.contains_key(&field) || row.field_labels.contains_key(&field) {
                row.reference_labels.remove(&field);
                let (fields, labels) = (&mut row.fields, &mut row.field_labels);
                put(
                    fields,
                    labels,
                    column.field,
                    value.clone(),
                    row.labels.existence,
                );
            }
        }
    }
    Ok(())
}

/// Replaces a scoped field of a shared row by the reader's own durable value,
/// or by its declared default. Only the full principal selects a value.
/// A session override must never turn into an ordinary field of a shared
/// occurrence.
pub fn flags(
    snapshot: &binding::Snapshot,
    plan: &ExecutablePlan,
    principal: &[u8; 32],
    rows: &mut [ConfirmedRow],
) -> binding::Result<()> {
    defaults(plan, rows).map_err(|_| binding::Error::Format("Invalid occurrence default"))?;
    for (column, scope) in &plan.interface.field_scopes {
        if *scope != Scope::PerUser || plan.relations[&column.relation].scope != Scope::PerSpace {
            continue;
        }
        let ids = rows
            .iter()
            .filter(|r| r.relation == column.relation)
            .map(|r| Id::from_bytes(r.row.id))
            .collect::<Vec<_>>();
        let key = StateKey {
            site: flag_key(plan, column),
            lineage: plan.header.lineage,
            partition: principal,
        };
        for chunk in ids.chunks(256) {
            let values = snapshot.owned_state(key, chunk)?;
            for row in rows.iter_mut().filter(|r| r.relation == column.relation) {
                if let Some(own) = values.get(&Id::from_bytes(row.row.id)) {
                    place(column, &mut row.row, own);
                }
            }
        }
    }
    Ok(())
}

/// Accounts for all the person's rows, including rule results and fields
/// held apart from shared occurrences. The test driver uses the same cut.
pub fn fits_personal(
    snapshot: &binding::Snapshot,
    plan: &ExecutablePlan,
    (instance, configured, actor): ([u8; 32], bool, PrincipalId),
    upserts: &[(commonfabric_core_store::schema::RelationKey, binding::Row)],
    deletes: &[(commonfabric_core_store::schema::RelationKey, [u8; 32])],
    flags: &[(commonfabric_core_ir::plan::LineageId, SiteId, Id, Labeled)],
) -> binding::Result<bool> {
    use commonfabric_core_ir::plan::{RuleId, RulePrincipal};
    let key = |relation| commonfabric_core_store::schema::RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let installed = snapshot.relations();
    let relations = plan.relations.iter().filter_map(|(&id, def)| {
        let relation = key(id);
        let marker = plan
            .rules
            .get(&RuleId(id.0))
            .is_some_and(|r| matches!(r.principal, RulePrincipal::Writer { .. }));
        (def.scope == Scope::PerUser && installed.contains(&relation)).then_some((relation, marker))
    });
    let owner = if configured {
        actor.0
    } else {
        crate::directory::application::owner(instance, actor.0, Scope::PerUser)
    };
    let mut bytes = snapshot.personal_bytes(
        relations,
        (instance, actor, super::partition(actor)),
        &owner,
        upserts,
        deletes,
    )?;
    for (column, scope) in &plan.interface.field_scopes {
        if *scope == Scope::PerUser && plan.relations[&column.relation].scope == Scope::PerSpace {
            bytes += snapshot.personal_column_bytes(
                key(column.relation),
                flag_key(plan, column),
                (instance, configured),
                actor,
                flags,
                deletes,
            )?;
        }
    }
    if !plan.sub_plans.is_empty() {
        let ordinary: BTreeSet<_> = plan
            .interface
            .field_scopes
            .keys()
            .map(|c| flag_key(plan, c))
            .collect();
        let parts = flags.iter().filter_map(|(lineage, site, owner, value)| {
            (*lineage == plan.header.lineage && !ordinary.contains(site))
                .then_some((*site, *owner, value))
        });
        bytes +=
            snapshot.personal_part_bytes(plan.header.lineage, instance, actor, parts, deletes)?;
    }
    Ok(bytes <= binding::PERSONAL_BYTES)
}

/// User singletons with private floors need checked projections. Session
/// singletons stay local so a committed edit can finalize its own draft.
pub(super) fn private(plan: &ExecutablePlan) -> bool {
    !plan.interface.field_scopes.is_empty()
        || plan.relations.values().any(|r| limits_a_person(plan, r))
}

/// Whether `relation` holds a value for each person and declares its readers.
pub(super) fn limits_a_person(plan: &ExecutablePlan, relation: &RelationDef) -> bool {
    relation.scope == Scope::PerUser
        && relation
            .policies
            .existence
            .into_iter()
            .chain(relation.policies.declared_floor)
            .chain(relation.fields.values().filter_map(|f| f.floor))
            .any(|id| !plan.policies[&id].confidentiality.clauses.is_empty())
}

/// A stored singleton may start with a default that lacks the evidence its
/// field requires. Only a personal selection gets evidence for its empty default.
/// Session state stays in the browser.
pub(super) fn requires_evidence(plan: &ExecutablePlan, relation: &RelationDef) -> bool {
    relation.scope != Scope::PerSession
        && relation.fields.values().any(|field| {
            field.ty.requires_integrity.is_some()
                && (relation.scope != Scope::PerUser || !super::seed::empty_selection(plan, field))
        })
}

/// Cached provider arguments can carry session state from any depth.
pub(super) fn session_local(plan: &ExecutablePlan) -> bool {
    !plan.interface.field_scopes.is_empty()
        || plan.relations.values().any(|r| r.scope != Scope::PerSpace)
        || plan
            .policies
            .values()
            .any(|policy| !policy.confidentiality.clauses.is_empty())
        || plan.inputs.values().any(|input| {
            matches!(
                &plan.types[input.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. } | RefKind::Members { .. }
                }
            )
        })
}

#[derive(Clone, Copy)]
pub(super) enum Source<'a, 'store> {
    Store(&'a Store),
    Overlay(&'a OverlayView<'store>),
}

impl<'a, 'store> Source<'a, 'store> {
    pub fn overlay(self) -> Option<&'a OverlayView<'store>> {
        match self {
            Self::Overlay(view) => Some(view),
            Self::Store(_) => None,
        }
    }
}

pub(super) struct Viewer<'a, 'store> {
    pub reader: Reader,
    access: Option<(&'a BrowserBindings, SessionId, Source<'a, 'store>)>,
}

impl From<PrincipalId> for Viewer<'_, '_> {
    fn from(principal: PrincipalId) -> Self {
        Self {
            reader: principal.into(),
            access: None,
        }
    }
}

/// The tab's values that an event brings for the verbs that its handlers call:
/// the fields and `called` lists of other instances.
pub(crate) type Carried = client::TabValues;

type Slot = (commonfabric_core_exec::RowKey, FieldId);

/// An instance and the partition of the person whose tab it is.
type Owner = ([u8; 32], u32);

/// The values that a tab keeps for one instance of an event: which of them the
/// event brings, and how the handlers changed them (CLIENT-53, CLIENT-54).
#[derive(Default)]
pub(crate) struct Tab {
    fields: BTreeSet<Slot>,
    lists: BTreeSet<RelationId>,
    /// The browser has these values and may not send them.
    withheld: BTreeSet<Slot>,
    withheld_lists: BTreeSet<RelationId>,
    /// Brought rows whose references nobody has checked yet.
    unchecked: client::tab_lists::TabLists,
    /// The number of changes that the event's own handler made. The browser runs
    /// that handler too, and no called one.
    own: usize,
    /// Whether the event is sent to this instance.
    pub of_event: bool,
    handlers: Vec<HandlerId>,
    changes: Vec<commonfabric_core_exec::runtime::Staged>,
    allocations: commonfabric_core_ir::plan::PlanTable<Id, client::Creation>,
}

impl Tab {
    /// Of the instance that the event is sent to. `values` has what its handler
    /// can read.
    pub fn of_event(values: &client::TabValues) -> Self {
        Self {
            fields: values.fields.keys().cloned().collect(),
            lists: values.lists.keys().copied().collect(),
            of_event: true,
            ..Default::default()
        }
    }

    /// Puts the values that the event brings for one instance into its world.
    /// `source` is the dictionary of their labels, if it is not `labels`, and
    /// `supplied` the label of what the person states. The browser can have the
    /// values of an earlier version of the plan. A verb cannot read one that has no
    /// place in this version. Returns nothing if a value names no person.
    #[allow(clippy::too_many_arguments)]
    pub fn carry(
        &mut self,
        carried: &Carried,
        source: Option<&commonfabric_core_kernel::LabelDictionary>,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        supplied: &commonfabric_core_kernel::TimedLabel,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Option<()> {
        let mut admit = |value: &commonfabric_core_exec::Datum| {
            if !crate::resolve::valid_principals(value) {
                return None;
            }
            match source {
                Some(source) => {
                    commonfabric_core_exec::across::transfer(value, source, labels).ok()
                }
                None => Some(value.clone()),
            }
        };
        for ((key, field), value) in &carried.fields {
            if *key != client::session_key(policy.instance, key.relation, policy.partition) {
                continue;
            }
            let relation = plan.relations.get(&key.relation);
            let relation = relation.filter(|r| r.scope == Scope::PerSession && !r.presence());
            let Some(def) = relation.and_then(|relation| relation.fields.get(field)) else {
                continue;
            };
            let slot = (key.clone(), *field);
            if matches!(*value.value, Value::Reason(_))
                || !client::valid_input(plan, &def.ty, value)
            {
                self.withheld.insert(slot);
                continue;
            }
            let value = admit(value)?;
            if let Some(row) = world.rows.get_mut(key) {
                row.fields.insert(*field, value);
            }
            self.fields.insert(slot);
        }
        let Some(lists) = carried.called.get(&policy.instance) else {
            return Some(());
        };
        let mut stated = client::tab_lists::TabLists::new();
        for (&id, rows) in lists {
            // The event's own handler can read this list too.
            if self.lists.contains(&id) {
                continue;
            }
            let fits = client::tab_lists::fits_called(plan, policy, id, rows.as_deref());
            let Some(rows) = rows.as_ref().filter(|_| fits) else {
                self.withheld_lists.insert(id);
                continue;
            };
            let mut rows = rows.clone();
            for value in rows.iter_mut().flat_map(|row| row.fields.values_mut()) {
                *value = admit(value)?;
            }
            stated.insert(id, rows);
        }
        client::tab_lists::state_lists(world, &stated, session, supplied);
        self.lists.extend(stated.keys());
        self.unchecked = stated;
        Some(())
    }

    /// Notes the lists that an earlier event of the session left with rows which
    /// this one can lack.
    pub fn expect(&mut self, lists: BTreeSet<RelationId>) {
        self.withheld_lists.extend(lists);
    }

    /// Whether the person may name every row that the brought rows refer to. They
    /// have to be in the evaluator's world.
    pub fn may_name(
        &mut self,
        evaluator: &commonfabric_core_exec::eval::Evaluator,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> bool {
        client::tab_lists::may_name(evaluator, &std::mem::take(&mut self.unchecked), labels)
    }

    /// Whether `run` read something of the tab that only the browser knows. `held`
    /// says that the browser holds the values of the instance. The event names
    /// those that the tab has changed if the session is `named`.
    pub fn lacks(
        &self,
        plan: &ExecutablePlan,
        (instance, partition): Owner,
        run: &commonfabric_core_exec::runtime::Run,
        held: bool,
        named: bool,
    ) -> bool {
        let of_tab = |id: &RelationId| plan.relations[id].scope == Scope::PerSession;
        let unsaid = held && !named;
        let lacks_list = |id: &RelationId| {
            !plan.relations[id].presence()
                && !self.lists.contains(id)
                && (unsaid || self.withheld_lists.contains(id))
        };
        let reads = &run.observations;
        let ranges = reads.ranges.iter().map(|range| &range.relation);
        let mut lists = reads.scans.iter().chain(ranges);
        reads.fields.keys().any(|slot| {
            let id = slot.0.relation;
            if !of_tab(&id) {
                false
            } else if slot.0 == client::session_key(instance, id, partition) {
                !self.fields.contains(slot) && (unsaid || self.withheld.contains(slot))
            } else {
                let created = |table: &commonfabric_core_ir::plan::PlanTable<_, _>| {
                    table.contains_key(&slot.0.id)
                };
                !created(&self.allocations) && !created(&reads.allocations) && lacks_list(&id)
            }
        }) || lists.any(|id| of_tab(id) && lacks_list(id))
    }

    /// Takes the changes to the tab out of `run`, because no store keeps them, and
    /// returns them. A handler that runs after this one has to see them. `stored`
    /// names the rows of session scope that the server keeps itself.
    pub fn record(
        &mut self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        run: &mut commonfabric_core_exec::runtime::Run,
        stored: impl Fn(&commonfabric_core_exec::RowKey) -> bool,
    ) -> &[commonfabric_core_exec::runtime::Staged] {
        let first = self.changes.len();
        for entry in std::mem::take(&mut run.changes) {
            let of_tab = match &entry.change {
                Change::Create(key, _)
                | Change::Remove(key)
                | Change::Set(key, ..)
                | Change::MoveAfter(key, _) => {
                    plan.relations[&key.relation].scope == Scope::PerSession && !stored(key)
                }
                _ => false,
            };
            if !of_tab {
                run.changes.push(entry);
                continue;
            }
            if let Change::Set(key, field, _) = &entry.change {
                self.fields.insert((key.clone(), *field));
            }
            self.changes.push(entry);
        }
        for (&id, &made) in &run.observations.allocations {
            self.allocations.insert(id, made);
        }
        if self.of_event && self.handlers.is_empty() {
            self.own = self.changes.len();
        }
        self.handlers.push(handler);
        &self.changes[first..]
    }

    /// Whether a called handler ran here.
    pub fn called(&self) -> bool {
        self.handlers.len() > usize::from(self.of_event)
    }

    /// The last value of each field that a handler set.
    pub fn edits(
        &self,
        plan: &ExecutablePlan,
        (instance, partition): Owner,
        labels: &commonfabric_core_kernel::LabelDictionary,
    ) -> std::result::Result<Controls, commonfabric_core_exec::Refusal> {
        let mut edits = Controls::new();
        for entry in &self.changes {
            if let Change::Set(key, field, value) = &entry.change
                && *key == client::session_key(instance, key.relation, partition)
            {
                let ty = &plan.relations[&key.relation].fields[field].ty;
                let slot = FieldUse {
                    relation: key.relation,
                    field: *field,
                };
                edits.insert(slot, client::views::Field::pack(plan, ty, value, labels)?);
            }
        }
        Ok(edits)
    }

    /// The fields that the server keeps for the session.
    pub fn kept(
        &self,
        plan: &ExecutablePlan,
        (instance, partition): Owner,
        labels: &commonfabric_core_kernel::LabelDictionary,
    ) -> std::result::Result<Controls, commonfabric_core_exec::Refusal> {
        client::called_writes(plan, &self.changes, instance, partition, labels)
    }

    /// The fields that called handlers set.
    pub fn given(&self, (instance, partition): Owner) -> BTreeSet<FieldUse> {
        let changes = self.changes[self.own..].iter();
        let fields = changes.filter_map(|entry| match &entry.change {
            Change::Set(key, field, _)
                if *key == client::session_key(instance, key.relation, partition) =>
            {
                Some(FieldUse {
                    relation: key.relation,
                    field: *field,
                })
            }
            _ => None,
        });
        fields.collect()
    }

    /// The fields that called handlers set, and those of each list that one changed.
    pub fn given_now(&self, plan: &ExecutablePlan, owner: Owner) -> BTreeSet<FieldUse> {
        let mut given = self.given(owner);
        for relation in self.changed_lists(owner) {
            given.extend(client::tab_lists::given_list(plan, relation));
        }
        given
    }

    /// The lists that called handlers changed.
    pub fn changed_lists(&self, (instance, partition): Owner) -> BTreeSet<RelationId> {
        let changes = self.changes[self.own..].iter();
        let keys = changes.filter_map(|entry| match &entry.change {
            Change::Create(key, _)
            | Change::Remove(key)
            | Change::Set(key, ..)
            | Change::MoveAfter(key, _) => Some(key),
            _ => None,
        });
        keys.filter(|key| **key != client::session_key(instance, key.relation, partition))
            .map(|key| key.relation)
            .collect()
    }

    /// What the browser learns of the changes. Refused if it would not learn what
    /// a called handler changed, and would go on with other values. A browser of an
    /// earlier build learns nothing of another instance and keeps its values.
    pub fn left(
        &self,
        plan: &ExecutablePlan,
        world: &commonfabric_core_exec::World,
        owner: Owner,
        (told, named): (client::Told, bool),
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> std::result::Result<Option<client::TabChanges>, ReasonClass> {
        let ran = client::Ran {
            handlers: &self.handlers,
            changes: &self.changes,
            allocations: &self.allocations,
        };
        let delivery = client::ListDelivery {
            told,
            bytes: commonfabric_core_abi::list_change_bytes,
        };
        let mut left = client::tab_changes(plan, &ran, world, owner, labels, delivery);
        let called = &self.changes[self.own..];
        if !self.of_event && told == client::Told::Nothing {
            return Ok(None);
        }
        if client::hides_list(plan, called, owner, left.as_ref())
            || self.of_event && client::hides_field(plan, called, owner, left.as_ref())
        {
            return Err(ReasonClass::Unavailable);
        }
        let mut given = self.given_now(plan, owner);
        // A page that does not learn which of its fields can hold stored data
        // could later send that data to another space without its label.
        if self.of_event && !named && !given.is_empty() {
            return Err(ReasonClass::Unavailable);
        }
        if let Some(left) = &mut left {
            // A name tells that the field was written. The labels of the values and
            // lists beside it say who may know that.
            let single = left.fields.iter().flatten().map(|(slot, _)| slot);
            let single = single.chain(left.kept.iter().map(|(slot, _)| slot));
            let lists = left.lists.iter().flatten().map(|(id, _)| *id);
            let (single, lists): (BTreeSet<_>, BTreeSet<_>) = (single.collect(), lists.collect());
            given.retain(|slot| single.contains(slot) || lists.contains(&slot.relation));
            left.given = given.into_iter().collect();
        }
        Ok(left)
    }
}

impl BrowserBindings {
    /// Whether the browser of this session holds the session fields of the
    /// instance: it has a page of it, or draws it as a member of a page. It
    /// holds none of a member that the server draws.
    pub(crate) fn browser_holds(&self, id: SessionId, instance: [u8; 32], plan: PlanHash) -> bool {
        self.peers.get(&id).is_some_and(|peer| {
            peer.demand.values().any(|d| {
                d.subscription.instance == instance && d.subscription.plan == plan
                    || !d.project_children
                        && d.applied.get(&Id::from_bytes(instance)) == Some(&plan)
            })
        })
    }

    /// The session fields that the server holds for an instance which this
    /// session shows inside a page or calls, after the earlier events of the
    /// batch that `overlay` is part of.
    pub(super) fn session_fields(
        &self,
        id: SessionId,
        (instance, plan): ([u8; 32], PlanHash),
        overlay: Option<&OverlayView>,
    ) -> Option<Controls> {
        let mount = (self.roots.space, instance, plan);
        let connection = self.directory_links.get(&id)?.columns()?;
        let mut fields = connection
            .lock()
            .expect("session values")
            .fields
            .get(&mount)
            .cloned();
        self.staged_values(id, overlay, |values| {
            if let Some(later) = values.fields.get(&mount) {
                fields.get_or_insert_default().extend(later.clone());
            }
        });
        fields
    }

    /// Visits what the earlier events of a batch left for the session.
    fn staged_values(
        &self,
        id: SessionId,
        overlay: Option<&OverlayView>,
        mut visit: impl FnMut(&SessionValues),
    ) {
        let Some(view) = overlay else { return };
        let staged = self.columns.0.lock().expect("pending columns");
        for (&(session, ingress), values) in staged.iter() {
            if session == id && view.applied(ingress) {
                visit(values);
            }
        }
    }

    /// The lists of an instance that called verbs changed for this session, after
    /// the same events as in [`Self::session_fields`].
    pub(super) fn session_lists(
        &self,
        id: SessionId,
        (instance, plan): ([u8; 32], PlanHash),
        overlay: Option<&OverlayView>,
    ) -> BTreeSet<RelationId> {
        let mount = (self.roots.space, instance, plan);
        let mut lists = BTreeSet::new();
        let connection = self
            .directory_links
            .get(&id)
            .and_then(|link| link.columns());
        if let Some(connection) = connection {
            lists = connection.lock().expect("session values").lists_of(&mount);
        }
        self.staged_values(id, overlay, |values| lists.extend(values.lists_of(&mount)));
        lists
    }

    /// Puts the fields that the server holds into the world of the instance.
    pub(super) fn show_fields(
        &self,
        id: SessionId,
        plan: &commonfabric_core_exec::VerifiedPlan,
        policy: &BrowserPolicy,
        overlay: Option<&OverlayView>,
        world: &mut commonfabric_core_exec::World,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> HostResult<()> {
        let mount = (policy.instance, plan.hash());
        let fields = self.session_fields(id, mount, overlay);
        for (slot, field) in fields.unwrap_or_default() {
            let key = client::session_key(policy.instance, slot.relation, policy.partition);
            if let Some(row) = world.rows.get_mut(&key) {
                let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
                let value = checked(field.restore(plan, ty, labels))?;
                row.fields.insert(slot.field, value);
            }
        }
        Ok(())
    }

    pub(super) fn viewer<'a, 'store>(
        &'a self,
        actor: ActingSession,
        instance: [u8; 32],
        source: Source<'a, 'store>,
    ) -> Viewer<'a, 'store> {
        Viewer {
            reader: self.reader(actor.principal, instance),
            access: Some((self, actor.id, source)),
        }
    }
}

impl Viewer<'_, '_> {
    pub fn session(&self) -> Option<SessionId> {
        self.access.map(|(_, id, _)| id)
    }

    /// Reads rows of relations that the shared image does not hold. The result
    /// has no entry for a row that does not exist.
    pub fn stored(
        &self,
        rows: &[(RelationKey, [u8; 32])],
    ) -> HostResult<BTreeMap<(RelationKey, [u8; 32]), image::Row>> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        let read = |snapshot: &binding::Snapshot<'_>| {
            let mut found = BTreeMap::new();
            for &(relation, id) in rows {
                if let Some(row) = snapshot.get(relation, &id)? {
                    found.insert((relation, id), image::Row::from(row));
                }
            }
            Ok::<_, binding::Error>(found)
        };
        let (_, _, source) = self.access.ok_or("Missing row reader")?;
        Ok(match source {
            Source::Store(store) => store.read_accounted(read)?,
            Source::Overlay(view) => read(view.durable_snapshot())?,
        })
    }

    /// A viewer without a host reads only stored rows.
    pub fn user_defaults(
        &self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        held: impl Fn(RelationId) -> bool,
    ) -> HostResult<Vec<ConfirmedRow>> {
        let Some((host, _, _)) = self.access else {
            return Ok(vec![]);
        };
        host.user_defaults(plan, policy, &self.reader, labels, held)
    }

    /// Restore labels and values together before the normal row decoder
    /// resolves references and admits classes into the projection.
    pub fn restore(
        &self,
        plan: &ExecutablePlan,
        hash: Option<PlanHash>,
        instance: [u8; 32],
        rows: &mut [ConfirmedRow],
    ) -> HostResult<()> {
        if plan.interface.field_scopes.is_empty() || rows.is_empty() {
            return Ok(());
        }
        let hash = hash.ok_or("Missing occurrence plan")?;
        let (host, id, source) = self.access.ok_or("Missing occurrence reader")?;
        let principal = &self.reader.principal.0;
        match source {
            Source::Store(store) => store.read_accounted(|s| flags(s, plan, principal, rows))?,
            Source::Overlay(view) => flags(view.durable_snapshot(), plan, principal, rows)?,
        }
        let columns = host
            .directory_links
            .get(&id)
            .and_then(|peer| peer.columns());
        let session = columns.as_ref().map(|c| c.lock().expect("session values"));
        let staged = host.columns.0.lock().expect("pending columns");
        for (field, scope) in &plan.interface.field_scopes {
            let site = flag_key(plan, field);
            for r in rows.iter_mut().filter(|r| r.relation == field.relation) {
                let key = (host.roots.space, instance, hash, r.row.id, field.clone());
                let value = match scope {
                    Scope::PerUser => source.overlay().and_then(|view| {
                        view.owned_writes()
                            .filter(|w| {
                                w.lineage == plan.header.lineage
                                    && w.site == site
                                    && w.owner.as_bytes() == &r.row.id
                            })
                            .last()
                            .map(|w| &w.value)
                    }),
                    Scope::PerSession => source
                        .overlay()
                        .and_then(|view| {
                            staged
                                .iter()
                                .rev()
                                .find_map(|(&(session, ingress), changes)| {
                                    if session == id && view.applied(ingress) {
                                        changes.columns.get(&key)
                                    } else {
                                        None
                                    }
                                })
                        })
                        .or_else(|| session.as_ref()?.columns.get(&key)),
                    Scope::PerSpace => None,
                };
                if let Some(own) = value {
                    place(field, &mut r.row, own);
                }
            }
        }
        Ok(())
    }
}

/// A declined gesture or discarded WAL suffix leaves session fields untouched.
#[derive(Default)]
pub(super) struct Pending(Mutex<BTreeMap<(SessionId, u64), SessionValues>>);

impl Pending {
    pub fn clear(&mut self) {
        self.0.get_mut().expect("pending columns").clear();
    }

    pub fn stage(&self, actor: SessionId, ingress: u64, key: Key, value: Labeled) {
        self.0
            .lock()
            .expect("pending columns")
            .entry((actor, ingress))
            .or_default()
            .columns
            .insert(key, value);
    }

    /// Stages what an event left in the session for an instance.
    pub fn stage_values(&self, actor: SessionId, ingress: u64, values: SessionValues) {
        let mut pending = self.0.lock().expect("pending columns");
        pending.entry((actor, ingress)).or_default().extend(values);
    }

    pub fn fits(
        &self,
        sessions: &Sessions,
        actor: SessionId,
        view: &OverlayView<'_>,
        peers: &BTreeMap<SessionId, Arc<dyn DirectoryLinks>>,
    ) -> bool {
        let staged = self.0.lock().expect("pending columns");
        if !staged.contains_key(&(actor, view.ingress())) {
            return true;
        }
        let Some(columns) = peers.get(&actor).and_then(|peer| peer.columns()) else {
            return false;
        };
        sessions.fits(
            &columns,
            staged.iter().filter_map(|(&(id, ingress), writes)| {
                (id == actor && (ingress == view.ingress() || view.applied(ingress)))
                    .then_some(writes)
            }),
            false,
        )
    }

    pub fn release(
        &mut self,
        sessions: &Sessions,
        peers: &BTreeMap<SessionId, Arc<dyn DirectoryLinks>>,
        report: &BatchReport,
    ) {
        for ((id, ingress), values) in std::mem::take(self.0.get_mut().expect("pending columns")) {
            if report
                .outcomes
                .iter()
                .any(|(i, decision)| *i == ingress && decision.applied())
                && let Some(columns) = peers.get(&id).and_then(|peer| peer.columns())
            {
                sessions.install(&columns, values);
            }
        }
    }
}
