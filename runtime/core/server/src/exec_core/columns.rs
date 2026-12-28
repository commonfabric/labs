//! Resolves occurrence fields under the authenticated reader's partition.

use super::*;
use crate::directory::application::Controls;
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
}

/// The space, the instance and the plan that declares the fields.
pub(crate) type Mount = ([u8; 32], [u8; 32], PlanHash);

impl SessionValues {
    fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.fields.is_empty()
    }

    /// Later values replace earlier ones, field by field.
    fn extend(&mut self, later: Self) {
        self.columns.extend(later.columns);
        for (mount, fields) in later.fields {
            self.fields.entry(mount).or_default().extend(fields);
        }
    }

    fn spaces(&self) -> BTreeSet<[u8; 32]> {
        let columns = self.columns.keys().map(|key| key.0);
        columns
            .chain(self.fields.keys().map(|mount| mount.0))
            .collect()
    }

    fn bytes(&self) -> usize {
        let columns = self
            .columns
            .values()
            .map(|v| size_of::<Key>() + size_of::<u32>() + v.value.decoded_bytes());
        let fields = self.fields.values().map(|fields| {
            fields.values().fold(size_of::<Mount>(), |bytes, field| {
                bytes
                    .saturating_add(size_of::<FieldUse>() + size_of::<views::Field>())
                    .saturating_add(field.value.as_ref().map_or(0, Stored::decoded_bytes))
                    .saturating_add(field.labels.iter().map(label_bytes).sum())
                    .saturating_add(field.references.len() * size_of::<[u8; 36]>())
            })
        });
        columns.chain(fields).fold(0, usize::saturating_add)
    }
}

/// A charge for the clauses and atoms of a label, whatever they hold.
fn label_bytes(label: &commonfabric_core_kernel::Label) -> usize {
    let atoms = label.confidentiality.iter().map(|c| 1 + c.len());
    (1 + atoms.sum::<usize>() + label.integrity.len()) * size_of::<commonfabric_core_kernel::Atom>()
}

/// Charge keys, class IDs and decoded values across all spaces on a socket.
const SESSION_BYTES: usize = 1024 * 1024;

pub(crate) fn fits<'a>(
    connection: &Connection,
    writes: impl IntoIterator<Item = &'a SessionValues>,
) -> bool {
    let mut writes = writes.into_iter().filter(|w| !w.is_empty()).peekable();
    if writes.peek().is_none() {
        return true;
    }
    let mut values = connection.lock().expect("session values").clone();
    for write in writes {
        values.extend(write.clone());
    }
    values.bytes() <= SESSION_BYTES
}

type Connections = Vec<std::sync::Weak<Mutex<SessionValues>>>;

/// An exported call can retain values without a subscription. Keep a weak
/// index per space so owner deletion reaches those sessions after parking.
#[derive(Default)]
pub(crate) struct Sessions(Mutex<BTreeMap<[u8; 32], Connections>>);

impl Sessions {
    pub(crate) fn install(&self, connection: &Connection, values: SessionValues) {
        let mut sessions = self.0.lock().expect("column sessions");
        let handle = Arc::downgrade(connection);
        for space in values.spaces() {
            let entries = sessions.entry(space).or_default();
            if !entries.iter().any(|entry| entry.ptr_eq(&handle)) {
                entries.push(handle.clone());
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
                entries.retain(|entry| entry.strong_count() > 0);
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
        entries.retain(|entry| {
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
            values.spaces().contains(&space)
        });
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

pub(crate) fn flag_key(plan: &ExecutablePlan, column: &FieldUse) -> SiteId {
    let mut bytes = b"CF/directory/user-column/1".to_vec();
    bytes.extend(column.relation.0.to_le_bytes());
    bytes.extend(column.field.0.to_le_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(
        &[&plan.header.lineage.0[..], &bytes].concat(),
    ))
}

/// Gives each scoped field of a shared row its declared default, and removes a
/// field that declares none. A value in the row itself has no owner, so no reader
/// can receive it.
pub(crate) fn defaults(
    plan: &ExecutablePlan,
    rows: &mut [ConfirmedRow],
) -> std::result::Result<(), commonfabric_core_exec::Refusal> {
    if plan.interface.field_scopes.is_empty() {
        return Ok(());
    }
    let public = LabelDictionary::new().public();
    for column in plan.interface.field_scopes.keys() {
        let relation = &plan.relations[&column.relation];
        if relation.scope != Scope::PerSpace {
            continue;
        }
        let def = &relation.fields[&column.field];
        let default = match def.default.map(|id| &plan.constants[id.0 as usize]) {
            Some(Constant::Value { value, .. }) => {
                let value = commonfabric_core_exec::eval::constant_datum(value, &public);
                Some(client::encode_field(plan, def.ty.ty, &value)?)
            }
            _ => None,
        };
        for row in rows.iter_mut().filter(|r| r.relation == column.relation) {
            let (row, field) = (&mut row.row, column.field.0);
            // The header of a row has neither. An absent field can have a label.
            if row.fields.remove(&field).is_some() || row.field_labels.contains_key(&field) {
                row.field_labels.insert(field, row.labels.existence);
                row.reference_labels.remove(&field);
                if let Some(default) = &default {
                    row.fields.insert(field, default.clone());
                }
            }
        }
    }
    Ok(())
}

/// Replaces a scoped field of a shared row by the reader's own durable value,
/// or by its declared default. Only the full principal selects a value.
/// A session override must never turn into an ordinary field of a shared
/// occurrence.
pub(crate) fn flags(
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
                if let Some(v) = values.get(&Id::from_bytes(row.row.id)) {
                    row.row.fields.insert(column.field.0, v.value.clone());
                    row.row.field_labels.insert(column.field.0, v.label);
                }
            }
        }
    }
    Ok(())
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

/// Session fields of other instances, which an event brings for the verbs that
/// its handler calls.
pub(crate) type Carried = client::SessionFields;

/// What an event says about the session fields of one instance.
#[derive(Default)]
pub(crate) struct Supplied {
    /// The fields whose values the event brings.
    pub fields: BTreeSet<(commonfabric_core_exec::RowKey, FieldId)>,
    /// The fields whose values the browser holds and may not send.
    pub withheld: BTreeSet<(commonfabric_core_exec::RowKey, FieldId)>,
}

impl Supplied {
    pub fn extend(&mut self, other: Self) {
        self.fields.extend(other.fields);
        self.withheld.extend(other.withheld);
    }

    /// Whether `run` read something of the tab that only the browser knows. `held`
    /// says that the browser holds the session fields and lists of the instance.
    /// An event brings none of its lists. It names the fields that the tab has
    /// changed if the session is `named`.
    pub fn lacks(
        &self,
        plan: &ExecutablePlan,
        run: &commonfabric_core_exec::runtime::Run,
        held: bool,
        named: bool,
    ) -> bool {
        let reads = &run.observations;
        let ranges = reads.ranges.iter().map(|range| &range.relation);
        let mut lists = reads.scans.iter().chain(ranges);
        reads.fields.keys().any(|key| {
            plan.relations[&key.0.relation].scope == Scope::PerSession
                && !self.fields.contains(key)
                && (held && !named || self.withheld.contains(key))
        }) || held
            && lists.any(|id| {
                let relation = &plan.relations[id];
                relation.scope == Scope::PerSession && !relation.presence()
            })
    }
}

/// Puts those of one instance into its world and names them. `source` is the
/// dictionary of their labels, if it is not `labels`. Returns nothing if the
/// plan does not admit one of them.
pub(crate) fn carry(
    carried: &Carried,
    source: Option<&commonfabric_core_kernel::LabelDictionary>,
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    world: &mut commonfabric_core_exec::World,
    labels: &mut commonfabric_core_kernel::LabelDictionary,
) -> Option<Supplied> {
    let mut supplied = Supplied::default();
    for ((key, field), value) in carried {
        if *key != client::session_key(policy.instance, key.relation, policy.partition) {
            continue;
        }
        let relation = plan.relations.get(&key.relation)?;
        let ty = &relation.fields.get(field)?.ty;
        if relation.scope != Scope::PerSession || relation.presence() {
            return None;
        }
        if matches!(*value.value, Value::Reason(_)) {
            supplied.withheld.insert((key.clone(), *field));
            continue;
        }
        if !crate::resolve::valid_principals(value) || !client::valid_input(plan, ty, value) {
            return None;
        }
        if let Some(row) = world.rows.get_mut(key) {
            let value = match source {
                Some(source) => {
                    commonfabric_core_exec::across::transfer(value, source, labels).ok()?
                }
                None => value.clone(),
            };
            row.fields.insert(*field, value);
        }
        supplied.fields.insert((key.clone(), *field));
    }
    Some(supplied)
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
        if let Some(view) = overlay {
            let staged = self.columns.0.lock().expect("pending columns");
            for (&(session, ingress), values) in staged.iter() {
                if session == id
                    && view.applied(ingress)
                    && let Some(later) = values.fields.get(&mount)
                {
                    fields.get_or_insert_default().extend(later.clone());
                }
            }
        }
        fields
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
                if let Some(v) = value {
                    r.row.fields.insert(field.field.0, v.value.clone());
                    r.row.field_labels.insert(field.field.0, v.label);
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

    /// Stages the session fields of an instance that no browser writes.
    pub fn stage_fields(&self, actor: SessionId, ingress: u64, mount: Mount, fields: Controls) {
        let values = SessionValues {
            fields: [(mount, fields)].into(),
            ..Default::default()
        };
        let mut pending = self.0.lock().expect("pending columns");
        pending.entry((actor, ingress)).or_default().extend(values);
    }

    pub fn fits(
        &self,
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
        fits(
            &columns,
            staged.iter().filter_map(|(&(id, ingress), writes)| {
                (id == actor && (ingress == view.ingress() || view.applied(ingress)))
                    .then_some(writes)
            }),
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
