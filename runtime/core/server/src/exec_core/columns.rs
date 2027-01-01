//! Resolves occurrence fields under the authenticated reader's partition.

use super::*;
use commonfabric_core_exec::Datum;
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::{Labeled, StateKey};
use std::sync::Mutex;

type Key = ([u8; 32], [u8; 32], PlanHash, [u8; 32], FieldUse);
pub(crate) type SessionColumns = BTreeMap<Key, Labeled>;
type Connection = Arc<Mutex<SessionColumns>>;

/// Charge keys, class IDs and decoded values across all spaces on a socket.
const SESSION_BYTES: usize = 1024 * 1024;

type WeakColumns = std::sync::Weak<Mutex<SessionColumns>>;

#[derive(Default)]
struct Connections {
    live: Vec<WeakColumns>,
    /// Pending values belong to the connection until the last answer.
    waiting: Vec<(WeakColumns, u64, WeakColumns)>,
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
        writes: impl IntoIterator<Item = &'a SessionColumns>,
        delayed: bool,
    ) -> bool {
        let writes = writes.into_iter().flatten().collect::<BTreeMap<_, _>>();
        if writes.is_empty() {
            return true;
        }
        let sessions = self.0.lock().expect("column sessions");
        let handle = Arc::downgrade(connection);
        let mut sizes = BTreeMap::new();
        let mut include = |columns: &Connection| {
            let columns = columns.lock().expect("session columns");
            for (key, value) in columns.iter() {
                let size = sizes.entry(key.clone()).or_insert(0usize);
                *size = (*size).max(value.value.decoded_bytes());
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
        for (key, value) in writes {
            let bytes = value.value.decoded_bytes();
            let size = sizes.entry(key.clone()).or_default();
            *size = if delayed { (*size).max(bytes) } else { bytes };
        }
        sizes.values().fold(0usize, |bytes, size| {
            bytes.saturating_add(size_of::<Key>() + size_of::<u32>() + size)
        }) <= SESSION_BYTES
    }

    pub(crate) fn wait(&self, connection: &Connection, first: u64, values: &Connection) {
        let Some(space) = values
            .lock()
            .expect("waiting columns")
            .keys()
            .next()
            .map(|k| k.0)
        else {
            return;
        };
        let mut sessions = self.0.lock().expect("column sessions");
        let entries = sessions.entry(space).or_default();
        entries
            .waiting
            .retain(|(_, _, values)| values.strong_count() > 0);
        entries
            .waiting
            .push((Arc::downgrade(connection), first, Arc::downgrade(values)));
    }

    pub(crate) fn install(&self, connection: &Connection, values: SessionColumns) {
        self.apply(connection, values, None);
    }

    /// A later edit takes precedence, even if the earlier call answers last.
    pub(crate) fn apply(
        &self,
        connection: &Connection,
        values: SessionColumns,
        call: Option<u64>,
    ) -> bool {
        let Some((key, _)) = values.first_key_value() else {
            return false;
        };
        let space = key.0;
        let mut sessions = self.0.lock().expect("column sessions");
        let entries = sessions.entry(space).or_default();
        let handle = Arc::downgrade(connection);
        for (owner, sequence, pending) in &entries.waiting {
            if owner.ptr_eq(&handle)
                && call.is_none_or(|at| *sequence < at)
                && let Some(pending) = pending.upgrade()
            {
                pending
                    .lock()
                    .expect("waiting columns")
                    .retain(|key, _| !values.contains_key(key));
            }
        }
        if !entries.live.iter().any(|entry| entry.ptr_eq(&handle)) {
            entries.live.push(handle);
        }
        connection.lock().expect("session columns").extend(values);
        true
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

    fn prune(&self, space: [u8; 32], remove: impl Fn(&Key) -> bool) {
        let mut sessions = self.0.lock().expect("column sessions");
        let Some(entries) = sessions.get_mut(&space) else {
            return;
        };
        let keep = |entry: &WeakColumns| {
            let Some(connection) = entry.upgrade() else {
                return false;
            };
            let mut columns = connection.lock().expect("session columns");
            columns.retain(|key, _| key.0 != space || !remove(key));
            columns.keys().any(|key| key.0 == space)
        };
        entries.live.retain(keep);
        entries.waiting.retain(|(_, _, values)| keep(values));
        if entries.is_empty() {
            sessions.remove(&space);
        }
    }

    pub(crate) fn remove_space(&self, space: [u8; 32]) {
        self.prune(space, |_| true);
    }

    pub(crate) fn remove_instance(&self, space: [u8; 32], instance: [u8; 32]) {
        self.prune(space, |key| key.1 == instance);
    }

    pub(crate) fn removed(&self, space: [u8; 32], report: &BatchReport) {
        if !report.removed.is_empty() {
            self.prune(space, |key| report.removed.contains(&key.3));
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
const ABSENT: Stored = Stored::Union(u32::MAX, None);

/// Encodes a value that a person or a session gives to a scoped field.
pub fn encode(plan: &ExecutablePlan, field: &FieldDef, value: &Datum) -> Encoded<Stored> {
    // No room shows the presence field of a row to other sessions, so without a
    // default nobody can give it a value.
    let presence = field.storage == StorageClass::Presence;
    if presence && field.default.is_none() {
        return Err(commonfabric_core_exec::Refusal::Refused);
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

impl BrowserBindings {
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
        let session = columns.as_ref().map(|c| c.lock().expect("session columns"));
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
                                        changes.get(&key)
                                    } else {
                                        None
                                    }
                                })
                        })
                        .or_else(|| session.as_ref()?.get(&key)),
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
pub(super) struct Pending(Mutex<BTreeMap<(SessionId, u64), SessionColumns>>);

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
            .insert(key, value);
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
