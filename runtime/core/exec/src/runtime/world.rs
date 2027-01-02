//! Deterministic inputs and transactional effects of one full-plan run.

use std::rc::Rc;

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary, Recipient, TimedLabel};
use commonfabric_core_oplib::Fuel;

use super::{Datum, RowKey, RowTable, RunFault};

#[cfg(target_arch = "wasm32")]
pub(crate) type SnapshotTable<V> = RowTable<V>;

#[cfg(not(target_arch = "wasm32"))]
pub use tracked::{SnapshotTable, Versioned};

#[cfg(target_arch = "wasm32")]
pub(crate) type Versioned<T> = T;

#[cfg(not(target_arch = "wasm32"))]
mod tracked {
    use super::*;
    use crate::eval::LookupCache;
    use std::{
        cell::RefCell,
        collections::btree_map,
        ops::{Deref, DerefMut},
    };

    /// An index holds the version it observed. A mutable borrow separates
    /// that version from the live table even across clones and replacements.
    #[derive(Clone, Default)]
    pub struct Versioned<T> {
        data: T,
        version: Rc<()>,
    }

    impl<T> Versioned<T> {
        pub(crate) fn version(&self) -> Rc<()> {
            self.version.clone()
        }
    }

    impl Versioned<PlanTable<PolicyId, Clearance>> {
        /// Lookup indexes retain keys and read traces. They check access at
        /// probe time, so a clock tick alone can keep the index version.
        /// Always replace the clearance, including its clock.
        pub(crate) fn refresh_floor(&mut self, id: PolicyId, floor: Clearance) {
            if !self
                .data
                .get(&id)
                .is_some_and(|old| old.same_except_time(&floor))
            {
                Rc::make_mut(&mut self.version);
            }
            self.data.insert(id, floor);
        }
    }

    impl<T> Deref for Versioned<T> {
        type Target = T;
        fn deref(&self) -> &T {
            &self.data
        }
    }

    impl<T> DerefMut for Versioned<T> {
        fn deref_mut(&mut self) -> &mut T {
            Rc::make_mut(&mut self.version);
            &mut self.data
        }
    }

    impl<T, U, const N: usize> From<[U; N]> for Versioned<T>
    where
        T: From<[U; N]>,
    {
        fn from(items: [U; N]) -> Self {
            Self {
                data: items.into(),
                version: Rc::default(),
            }
        }
    }

    impl<T, U> FromIterator<U> for Versioned<T>
    where
        T: FromIterator<U>,
    {
        fn from_iter<I: IntoIterator<Item = U>>(items: I) -> Self {
            Self {
                data: items.into_iter().collect(),
                version: Rc::default(),
            }
        }
    }

    impl<'a, T> IntoIterator for &'a Versioned<T>
    where
        &'a T: IntoIterator,
    {
        type Item = <&'a T as IntoIterator>::Item;
        type IntoIter = <&'a T as IntoIterator>::IntoIter;
        fn into_iter(self) -> Self::IntoIter {
            self.data.into_iter()
        }
    }

    #[derive(Default)]
    struct PositionChanges {
        consumer: Option<Rc<()>>,
        table: Rc<()>,
        rows: std::collections::BTreeSet<RowKey>,
    }

    struct Usage<V> {
        bytes: usize,
        measure: fn(&V) -> usize,
        dirty: std::collections::BTreeSet<RowKey>,
    }

    /// Keeps derived indexes local to the exact table they describe. A new
    /// snapshot starts cold. Untracked bulk edits discard all derived state.
    pub struct SnapshotTable<V> {
        data: Rc<RowTable<V>>,
        usage: Option<Usage<V>>,
        pub(crate) keyed: RefCell<crate::runtime::keyed::Indexes>,
        pub(crate) slices: RefCell<crate::eval::Slices>,
        slice_positions: RefCell<PlanTable<RelationId, PositionChanges>>,
        pub(crate) cache: RefCell<LookupCache>,
        positions: RefCell<PlanTable<RelationId, PositionChanges>>,
        orders: RefCell<PlanTable<RelationId, Rc<()>>>,
    }

    impl<V> From<RowTable<V>> for SnapshotTable<V> {
        fn from(data: RowTable<V>) -> Self {
            Self {
                data: Rc::new(data),
                usage: None,
                keyed: Default::default(),
                slices: Default::default(),
                slice_positions: Default::default(),
                cache: Default::default(),
                positions: Default::default(),
                orders: Default::default(),
            }
        }
    }

    impl<V> Default for SnapshotTable<V> {
        fn default() -> Self {
            RowTable::default().into()
        }
    }

    impl<V: Clone> Clone for SnapshotTable<V> {
        fn clone(&self) -> Self {
            Self {
                data: self.data.clone(),
                ..Default::default()
            }
        }
    }

    impl<V, const N: usize> From<[(RowKey, V); N]> for SnapshotTable<V> {
        fn from(rows: [(RowKey, V); N]) -> Self {
            RowTable::from(rows).into()
        }
    }

    impl<V> FromIterator<(RowKey, V)> for SnapshotTable<V> {
        fn from_iter<I: IntoIterator<Item = (RowKey, V)>>(rows: I) -> Self {
            RowTable::from_iter(rows).into()
        }
    }

    impl<V> Deref for SnapshotTable<V> {
        type Target = RowTable<V>;
        fn deref(&self) -> &Self::Target {
            &self.data
        }
    }

    impl<V: Clone> DerefMut for SnapshotTable<V> {
        fn deref_mut(&mut self) -> &mut Self::Target {
            self.usage = None;
            self.cache.take();
            self.slices.take();
            self.slice_positions.take();
            self.positions.take();
            self.orders.take();
            self.keyed.take();
            Rc::make_mut(&mut self.data)
        }
    }

    impl<'a, V> IntoIterator for &'a SnapshotTable<V> {
        type Item = (&'a RowKey, &'a V);
        type IntoIter = btree_map::Iter<'a, RowKey, V>;
        fn into_iter(self) -> Self::IntoIter {
            self.data.iter()
        }
    }

    impl<V: Clone> Extend<(RowKey, V)> for SnapshotTable<V> {
        fn extend<I: IntoIterator<Item = (RowKey, V)>>(&mut self, rows: I) {
            for (key, value) in rows {
                self.insert(key, value);
            }
        }
    }

    impl SnapshotTable<super::Row> {
        /// Measure each row once, then only rows touched since the last read.
        pub(super) fn decoded_bytes(&mut self) -> usize {
            let usage = self.usage.get_or_insert_with(|| Usage {
                bytes: self.data.values().map(super::Row::estimated_bytes).sum(),
                measure: super::Row::estimated_bytes,
                dirty: Default::default(),
            });
            for key in std::mem::take(&mut usage.dirty) {
                if let Some(row) = self.data.get(&key) {
                    usage.bytes += row.estimated_bytes();
                }
            }
            usage.bytes
        }
    }

    impl<V: Clone> SnapshotTable<V> {
        /// Identifies the ordering for a relation even across table replacement.
        pub(crate) fn order_version(&self, relation: RelationId) -> Rc<()> {
            self.orders
                .borrow_mut()
                .entry(relation)
                .or_default()
                .clone()
        }

        /// One set of pending moves feeds all equality indexes on a relation.
        /// The table token changes on replacement or an untracked bulk edit.
        pub(crate) fn take_positions(
            &self,
            relation: RelationId,
        ) -> (Rc<()>, std::collections::BTreeSet<RowKey>) {
            let mut changes = self.positions.borrow_mut();
            let change = changes.entry(relation).or_default();
            (change.table.clone(), std::mem::take(&mut change.rows))
        }

        pub(crate) fn slice_moves(
            &self,
            relation: RelationId,
            owner: &Rc<()>,
        ) -> (Rc<()>, std::collections::BTreeSet<RowKey>) {
            let mut changes = self.slice_positions.borrow_mut();
            let change = changes.entry(relation).or_default();
            // A consumer that missed a move must rebuild even when the
            // same order table is paired again with its original rows.
            if !change
                .consumer
                .as_ref()
                .is_some_and(|c| Rc::ptr_eq(c, owner))
            {
                *change = PositionChanges {
                    consumer: Some(owner.clone()),
                    ..Default::default()
                };
            }
            (change.table.clone(), std::mem::take(&mut change.rows))
        }

        fn changed(&mut self, key: &RowKey) {
            self.slices.get_mut().changed(key);
            if let Some(change) = self.slice_positions.get_mut().get_mut(&key.relation) {
                change.rows.insert(key.clone());
            }
            if let Some(usage) = &mut self.usage
                && usage.dirty.insert(key.clone())
                && let Some(old) = self.data.get(key)
            {
                usage.bytes -= (usage.measure)(old);
            }
            if let Some(change) = self.positions.get_mut().get_mut(&key.relation) {
                change.rows.insert(key.clone());
            }
            self.orders.get_mut().remove(&key.relation);
            self.keyed.get_mut().changed(key);
            self.cache.get_mut().changed(key);
        }

        pub fn insert(&mut self, key: RowKey, value: V) -> Option<V> {
            self.changed(&key);
            Rc::make_mut(&mut self.data).insert(key, value)
        }

        pub fn remove(&mut self, key: &RowKey) -> Option<V> {
            if !self.data.contains_key(key) {
                return None;
            }
            self.changed(key);
            Rc::make_mut(&mut self.data).remove(key)
        }

        pub fn get_mut(&mut self, key: &RowKey) -> Option<&mut V> {
            self.changed(key);
            Rc::make_mut(&mut self.data).get_mut(key)
        }
    }
}

/// A materialized row with a separate existence label and labeled absent slots.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub existence: TimedLabel,
    pub fields: PlanTable<FieldId, Datum>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Row {
    /// Estimates decoded field storage and the identity and order entries
    /// of a cached row. Shared payloads are charged to each occurrence.
    fn estimated_bytes(&self) -> usize {
        256 + self.fields.values().map(datum_bytes).sum::<usize>()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn datum_bytes(value: &Datum) -> usize {
    let extra = match &*value.value {
        super::Value::Text(t) | super::Value::Principal(t) | super::Value::Trusted(_, t) => {
            t.index_key().len()
        }
        super::Value::Bytes(b) | super::Value::Opaque(b) => b.0.len(),
        super::Value::Blob(b) => 104 + b.media_type.len(),
        super::Value::Vector { components, .. } => components.len() * 4,
        _ => 0,
    };
    std::mem::size_of::<Datum>()
        + std::mem::size_of::<super::Value>()
        + extra
        + value.children().map(datum_bytes).sum::<usize>()
}

impl World {
    /// Finds a row that a reference names. It can be one that another instance
    /// gave this reader.
    pub(crate) fn referenced(&self, session: &crate::cfc::Session, key: &RowKey) -> Option<&Row> {
        self.lookup_reference(session, key).ok().flatten()
    }

    /// Only the reader of a pending reference may learn that it is syncing.
    /// A refused reference looks like an absent row.
    pub(crate) fn lookup_reference(
        &self,
        session: &crate::cfc::Session,
        key: &RowKey,
    ) -> Result<Option<&Row>, &TimedLabel> {
        let Some(read) = self.references.get(key) else {
            return Ok(self.rows.get(key));
        };
        read.lookup(session)
    }

    /// Returns whether a display may show the existence and all contents of each row.
    pub fn visible(&self, display: &Clearance, labels: &mut LabelDictionary) -> bool {
        self.rows.values().all(|row| {
            labels.can_access_id(display, &row.existence) == Ok(true)
                && row
                    .fields
                    .values()
                    .all(|field| crate::cfc::readable(field, display, labels) == Ok(true))
        })
    }

    /// Whether the reader does not get some member of another instance.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn lacks_member(&self) -> bool {
        let mut members = self.member_unavailable.values();
        let mut queries = self.member_queries.values().flat_map(PlanTable::values);
        members.any(|status| !matches!(*status.value, crate::Value::Bool(false)))
            || queries.any(Result::is_err)
    }
}

impl World {
    /// Adds the rows that own the instances which a query of `plan` creates.
    /// A part has no stored row of its own, so `owner` is the place that shows
    /// the part. A relation without a declared label gets `public`.
    pub fn own_created_instances(&mut self, plan: &ExecutablePlan, owner: Id, public: &TimedLabel) {
        if plan.sub_plans.is_empty() {
            return;
        }
        for query in plan.queries.values() {
            for node in &query.nodes {
                let Operator::PerRow { from, .. } = &node.operator else {
                    continue;
                };
                let source = query.nodes.get(from.node.0 as usize);
                let Some(&Operator::Scan { relation }) = source.map(|node| &node.operator) else {
                    continue;
                };
                let label = self.existence.get(&relation).unwrap_or(public).clone();
                self.existence.insert(relation, label.clone());
                let key = RowKey {
                    relation,
                    id: owner,
                };
                // A change of the table clears what it has indexed.
                let known = self.rows.contains_key(&key);
                if !known {
                    let row = Row {
                        existence: label,
                        fields: Default::default(),
                    };
                    self.rows.insert(key, row);
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl World {
    /// Estimated size of the decoded rows, text history, indexes after evaluation,
    /// and values of other instances.
    pub fn projection_bytes(&mut self) -> usize {
        use super::collaborative::{Address, TextState};

        self.rows.decoded_bytes()
            + self.member_values.values().map(datum_bytes).sum::<usize>()
            + self.text.len() * size_of::<(Address, TextState)>()
            + self.text.values().map(TextState::heap_bytes).sum::<usize>()
            + self.positions.len() * size_of::<(Address, Address)>()
            + self.rows.cache.borrow().estimated_bytes()
            + self.rows.slices.borrow().bytes()
            + self.rows.keyed.borrow().estimated_bytes()
    }

    /// Drops the indexes of filters, which a later read builds again, and
    /// returns their size. A host calls this before it gives up an image that
    /// is too large with them.
    pub fn forget_filters(&mut self) -> usize {
        self.rows.cache.take().estimated_bytes()
    }
}

/// Installed repeatable sink and the labels governing each derived request.
#[derive(Clone)]
pub struct EmbeddingBinding {
    pub model: [u8; 32],
    pub dimension: usize,
    pub recipient: Recipient,

    /// What an answer of the service carries as evidence.
    pub response: TimedLabel,
}

impl EmbeddingBinding {
    /// Checks the response against the binding that identified the request.
    pub(super) fn accepts(&self, origin: &VectorOrigin, components: &[Component]) -> bool {
        matches!(origin, VectorOrigin::Model { digest } if *digest == self.model)
            && components.len() == self.dimension
    }
}

/// Only the host can supply a verified provider and its audited omission.
/// The host checks the current policy epoch and binds the exact projection.
#[derive(Clone)]
pub struct ListingOmission {
    provider: PlanHash,
    view: ViewId,
}

impl ListingOmission {
    pub fn authorized(
        provider: &commonfabric_core_verify::VerifiedPlan<'_>,
        view: ViewId,
    ) -> Option<Self> {
        provider
            .interface
            .listing_exports
            .contains(&view)
            .then_some(Self {
                provider: provider.hash(),
                view,
            })
    }

    /// Identifies the provider for the private omission log.
    pub fn source(&self) -> (PlanHash, ViewId) {
        (self.provider, self.view)
    }
}

/// A read-only projection scoped to one reader and one invocation snapshot.
#[derive(Clone)]
pub struct ReferenceRead {
    /// The handle that supplied a projected row. Its membership snapshot
    /// can arrive after the fields of the row.
    pub(crate) provider: Option<Id>,
    pub(crate) members: Option<super::MemberSnapshot>,
    pub(crate) role: Option<commonfabric_core_store::schema::Role>,
    reader: Text,
    outcome: crate::availability::Outcome<Row>,
}

impl ReferenceRead {
    pub fn new(reader: Text, outcome: crate::availability::Outcome<Row>) -> Self {
        Self {
            reader,
            outcome,
            provider: None,
            role: None,
            members: None,
        }
    }

    /// The me row is independent of whether the referenced row is readable.
    pub fn viewer_role(
        &self,
        session: &crate::cfc::Session,
    ) -> Result<commonfabric_core_store::schema::Role, UnavailableReason> {
        self.role
            .filter(|_| session.is_reader(&self.reader))
            .ok_or(UnavailableReason::Refused)
    }

    /// A result cannot be reused by a different reader.
    pub fn get(&self, session: &crate::cfc::Session) -> Result<&Row, UnavailableReason> {
        self.lookup(session)
            .map_err(|_| UnavailableReason::Syncing)?
            .ok_or(UnavailableReason::Refused)
    }

    fn lookup(&self, session: &crate::cfc::Session) -> Result<Option<&Row>, &TimedLabel> {
        if !session.is_reader(&self.reader) {
            return Ok(None);
        }
        match &self.outcome {
            Ok(row) => Ok(Some(row)),
            Err(fault) if fault.reason == crate::availability::Reason::Syncing => Err(&fault.label),
            Err(_) => Ok(None),
        }
    }
}

/// An independent list reads either a checked member or an explicit
/// application capture in the child's input namespace.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub enum ArraySource {
    /// A member of an instance that an input names, and the label of the input.
    Member(Id, InterfaceId, ExportFieldId, TimedLabel),
    /// A member of an instance that a parent passed. The value also has the
    /// label of the choice of that instance.
    Passed(Id, Datum),
    Capture(Id, Datum),
}

/// Authenticated inputs shared by function calls in one event.
#[derive(Clone, Default)]
pub struct World {
    /// On a page, the stored lists delivered in full for handler predictions.
    /// The server reads its own snapshot.
    pub prediction_lists: Option<Rc<PlanKeys<RelationId>>>,
    pub issue_instance: Option<Id>,
    /// The states of calls that the reader's session may not read. For `true` it
    /// may know that there is a state, and only the result is out of its reach.
    #[cfg(not(target_arch = "wasm32"))]
    pub unread_states: Rc<std::collections::BTreeMap<RowKey, bool>>,
    /// Set only on a writer's trigger evaluation. A normal read cannot schedule work.
    pub issues: Option<crate::issues::Candidates>,
    /// Without a host, evaluating a request in a derived value is refused.
    #[cfg(not(target_arch = "wasm32"))]
    pub requests: Option<Rc<dyn crate::requests::Host>>,
    /// Other tabs' values in the client image, keyed by the host's entry number.
    pub presence: PlanTable<FieldUse, PlanTable<u64, (Text, Datum)>>,
    /// Foreign instance projections authenticated for a single reader.
    pub instance_members: PlanTable<Id, (Text, super::MemberSnapshot)>,
    /// Authenticated viewer, their own role if they have one, and source space audience
    /// for each handle. A viewer can read for a person without a role (IDENT-24).
    pub instance_roles: PlanTable<
        Id,
        (
            Text,
            Option<commonfabric_core_store::schema::Role>,
            TimedLabel,
        ),
    >,
    pub references: RowTable<ReferenceRead>,
    /// Exact deferred leaves in a strict, query-local member projection.
    /// Projecting such a leaf refuses the read. Nothing is stored at this address.
    #[cfg(not(target_arch = "wasm32"))]
    pub deferred: Vec<(TypeId, Datum)>,
    /// Imported configured values admitted by the host for this exact invocation.
    #[cfg(not(target_arch = "wasm32"))]
    pub configured: PlanTable<(InterfaceId, SubPlanUseId), Datum>,
    /// The source and the plan of each pattern reference that this world has from
    /// the store or from another instance. A comparison needs them, since a world
    /// knows a pattern of its own by another number than a stored reference to it.
    #[cfg(not(target_arch = "wasm32"))]
    pub patterns: PlanTable<SubPlanUseId, (LineageId, PlanHash)>,
    /// Audited provider omissions. Missing evidence leaves the read strict.
    pub listing_omissions: PlanTable<(QueryId, RowKey), ListingOmission>,
    /// Field partitions materialized by the host for this authenticated snapshot.
    pub scoped_fields: Versioned<PlanKeys<FieldUse>>,
    /// Provider-authorized setter capabilities for exported writable fields.
    pub member_writers: PlanTable<(Id, InterfaceId, ExportFieldId), Datum>,
    /// Exact events admitted by trusted gesture review for this transaction.
    pub reviewed_events: PlanTable<(HandlerId, PolicyId), Datum>,
    /// Labeled absence or refusal decisions, independent of the withheld
    /// payload. A member is readable at `false` and refused at `true`. The
    /// reason `Syncing` marks one whose source is still loading or cannot be
    /// reached, and `Error` one that the source failed to supply.
    pub member_unavailable: PlanTable<(Id, InterfaceId, Option<ExportFieldId>), Datum>,
    /// Reader-scoped targets for parameterized queries. The client receives
    /// the projected result, never a provider's private execution frame. A query
    /// that the provider does not have gives the reason instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub member_queries: PlanTable<(Id, InterfaceId), crate::eval::member::QuerySources>,
    /// Bind a list input to the same projected value as a direct field read.
    #[cfg(not(target_arch = "wasm32"))]
    pub member_arrays: PlanTable<InputId, ArraySource>,
    /// Referenced members that a handler cannot read.
    pub withheld: super::Withheld,
    /// Authenticated member projections, including absence and UI presence.
    pub member_values: PlanTable<(Id, InterfaceId, Option<ExportFieldId>), Datum>,
    /// The members of instances in other spaces whose label is only that of
    /// their space. A member that is not here can have more.
    pub plain_members: PlanKeys<(Id, InterfaceId, Option<ExportFieldId>)>,
    /// The read-only source behind a projected collaborative string.
    pub member_text: PlanTable<(Id, InterfaceId, ExportFieldId), Datum>,
    /// Read-only text from a separately installed provider. Its fields are
    /// never addressable as local rows or editor destinations.
    #[cfg(not(target_arch = "wasm32"))]
    pub borrowed_text:
        PlanTable<super::collaborative::Address, (Datum, super::collaborative::TextState)>,
    pub positions:
        Versioned<PlanTable<super::collaborative::Address, super::collaborative::Address>>,
    pub text: PlanTable<super::collaborative::Address, super::collaborative::TextState>,
    #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
    pub wishes: crate::wish::Sources,
    pub inputs: PlanTable<InputId, (RowKey, FieldId)>,
    /// Inputs the page leaves out. They read as their default or as absent.
    /// The elements of a default list get their identity from the ID.
    pub left_out: PlanTable<InputId, Id>,
    #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
    pub embeddings: PlanTable<String, EmbeddingBinding>,
    /// Only the authenticated session for this partition can see non-space rows.
    pub partitions: RowTable<Vec<u8>>,
    pub policies: Versioned<PlanTable<PolicyId, TimedLabel>>,
    pub rows: SnapshotTable<Row>,
    pub tombstones: Versioned<RowTable<TimedLabel>>,
    /// The fields of a tab in which a reference to a missing row reads as absent
    /// (DATA-15), each with the value in `rows` and the one that the tab holds.
    pub held: PlanTable<(RowKey, FieldId), (Datum, Datum)>,
    /// The image has only the rows that a host sent. A view then shows what it
    /// reads from any other row as unavailable.
    pub partial: bool,
    /// The rows that the host left out because the reader of this snapshot may
    /// not see them. A listing omits such a row. A read of the row through a
    /// reference and a lookup of the row find nothing, as if the row were gone. A
    /// read of the whole collection is refused.
    pub omitted: Versioned<RowTable<()>>,
    /// Declared existence labels of the relations.
    pub existence: Versioned<PlanTable<RelationId, TimedLabel>>,
    /// Authenticated bounds on row and tombstone existence, including rows that
    /// could be present in a different snapshot. A mixed-label relation must
    /// supply a bound here or through its membership write ceiling.
    pub existence_ceilings: PlanTable<RelationId, TimedLabel>,
    /// The declared labels of rows and fields without the clauses that name the
    /// acting person, where different people can write. They apply where the store
    /// says whose the row or the value is (LABEL-72).
    pub common_labels: PlanTable<(RelationId, Option<FieldId>), TimedLabel>,
    /// Stored occurrence order where it differs from row-identifier order.
    pub row_order: SnapshotTable<(u64, TimedLabel)>,
    /// The first free position of a relation whose stored rows are not in
    /// `rows`. An event can append to such a relation and read nothing of it.
    pub append_positions: PlanTable<RelationId, u64>,
    /// Order positions named by authenticated query cursors.
    /// The cursor value's label covers the saved order, including upstream keys.
    pub cursors: PlanTable<Bytes, QueryCursor>,
    /// Authenticated non-caller parameters for queries in this snapshot.
    pub query_parameters: PlanTable<(QueryId, ParameterId), Datum>,
    pub field_labels: Versioned<PlanTable<(RelationId, FieldId), TimedLabel>>,
    pub context: PlanTable<ContextValue, Datum>,
    pub reasons: PlanTable<ParameterId, Datum>,
    pub destinations: PlanTable<Destination, WritePolicy>,
    /// The lists that another instance lends. `destinations` holds what the plan of
    /// this instance says about them, which decides nothing.
    #[cfg(not(target_arch = "wasm32"))]
    pub lent: PlanTable<RelationId, super::Lent>,

    /// Who learns what the service of an effect receives.
    pub services: PlanTable<EffectId, Recipient>,
    pub integrity: Versioned<PlanTable<PolicyId, Clearance>>,
}

/// The explicit fields and complete upstream order saved at a window cursor.
#[derive(Clone, PartialEq)]
pub struct QueryCursor {
    pub fields: PlanTable<FieldId, Datum>,
    pub input_order: Rc<QueryOrder>,
    pub id: Id,
}

/// The stable order position produced by an upstream query operator.
#[derive(Clone, PartialEq)]
pub enum QueryOrder {
    Scan {
        occurrence: Option<u64>,
        id: Id,
    },
    Ordinal(u64),
    Identity(Id),
    Field {
        value: Datum,
        direction: Direction,
    },
    Tuple {
        keys: Vec<Rc<QueryOrder>>,
        direction: Direction,
    },
}

/// The policy checked at a commit boundary for one destination.
#[derive(Clone)]
pub struct WritePolicy {
    pub ceiling: TimedLabel,
    pub integrity: Option<Clearance>,
}

/// A destination selected by the operation and the resolved reference.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Destination {
    Field(RelationId, FieldId),
    Membership(RelationId),
    Handler(HandlerId),
    Effect(EffectId),
    Space,
    Member(InterfaceId, VerbId),
    Verb(commonfabric_core_ir::identity::Id),
    Collection(commonfabric_core_ir::identity::Id),
    Instance(SubPlanUseId),
}

/// A staged handler operation. The host receives these only as an atomic batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Set(RowKey, FieldId, Datum),
    Create(RowKey, Row),
    Remove(RowKey),
    MoveAfter(RowKey, RowKey),
    Send(HandlerId, Datum),
    Enqueue(EffectId, Datum),
    Space(SpaceAction, Option<Datum>),
    SendMember(Datum, InterfaceId, VerbId, Datum),
    SendVerb(Datum, Datum),
    Collection(CollectionEdit),
    CreateInstance { target: Datum, instance: Datum },
}

impl Change {
    /// Replays in event order, retaining removed anchors until all moves have resolved.
    /// A tab can have removed a row since a handler moved it, and then the
    /// others stay where they are.
    pub(super) fn reorder(&self, keys: &mut Vec<RowKey>) {
        match self {
            Self::Create(key, _) => keys.push(key.clone()),
            Self::MoveAfter(key, anchor) => {
                let place = |keys: &[RowKey], row| keys.iter().position(|k| k == row);
                let Some(index) = place(keys, key) else {
                    return;
                };
                let row = keys.remove(index);
                let at = place(keys, anchor).map_or(index, |at| at + 1);
                keys.insert(at, row);
            }
            _ => {}
        }
    }

    /// Returns the boundary values whose publication depends on admission.
    pub(crate) fn payloads(&mut self) -> impl Iterator<Item = &mut Datum> {
        let values = match self {
            Self::Set(_, _, value) | Self::Send(_, value) | Self::Enqueue(_, value) => {
                [Some(value), None, None, None]
            }
            Self::Space(_, subject) => [subject.as_mut(), None, None, None],
            Self::SendMember(target, _, _, value)
            | Self::SendVerb(target, value)
            | Self::CreateInstance {
                target,
                instance: value,
            } => [Some(target), Some(value), None, None],
            Self::Collection(edit) => match edit {
                CollectionEdit::Append {
                    collection,
                    value,
                    occurrence,
                } => [Some(collection), Some(value), Some(occurrence), None],
                CollectionEdit::Insert {
                    collection,
                    value,
                    before,
                    occurrence,
                } => [
                    Some(collection),
                    Some(value),
                    Some(before),
                    Some(occurrence),
                ],
                CollectionEdit::Move {
                    collection,
                    occurrence,
                    before,
                } => [Some(collection), Some(occurrence), before.as_mut(), None],
                CollectionEdit::Remove {
                    collection,
                    occurrence,
                } => [Some(collection), Some(occurrence), None, None],
            },
            Self::MoveAfter(..) | Self::Create(..) | Self::Remove(..) => [None, None, None, None],
        };
        values.into_iter().flatten()
    }
}

/// A collection edit supplied to subsequent reads as part of the overlay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionEdit {
    Append {
        collection: Datum,
        value: Datum,
        occurrence: Datum,
    },
    Insert {
        collection: Datum,
        value: Datum,
        before: Datum,
        occurrence: Datum,
    },
    Move {
        collection: Datum,
        occurrence: Datum,
        before: Option<Datum>,
    },
    Remove {
        collection: Datum,
        occurrence: Datum,
    },
}

/// A read of a host-owned binding, index, output, or collection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Read {
    /// Returns Undefined while pending, Text on failure or a model vector on success.
    Embedding {
        sink: String,
        model: [u8; 32],
        dimension: usize,
        text: Datum,
    },
    QueryRef(Datum, Vec<Datum>, Cardinality),
    TextSearch(QueryId, Vec<Datum>),
    Nearest(QueryId, Vec<Datum>),
    Collection(Datum),
    CollectionPoint(Datum, Datum),
    Output(Datum, Cardinality),
}

/// Host-owned reads include shape labels and the labels of all contributors.
///
/// A refusal carries a labeled observation, including when no matching row
/// exists. Work is charged against the current run's budget before it occurs.
pub trait SnapshotReader {
    fn read(
        &self,
        request: Read,
        world: &World,
        staged: &[Staged],
        fuel: &mut Fuel,
    ) -> Result<ReadValue, ReadFault>;
}

/// The result shape and the separate label of the work needed to produce it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadValue {
    pub value: Datum,
    pub work_label: TimedLabel,
}

/// The label on a relational refusal or failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadFault {
    pub fault: RunFault,
    pub label: TimedLabel,
}

/// A staged operation, its destination, and its instruction site.
#[derive(Clone, Eq, PartialEq)]
pub struct Staged {
    /// New verb handles and occurrence captures installed atomically with the instance.
    pub bound_verbs: PlanTable<Id, (VerbCapture, Datum)>,
    pub text: Option<super::collaborative::TextWrite>,
    pub change: Change,
    pub destination: Destination,
    pub site: InstructionSite,

    /// Operation label joined with the admission observation at commit. For
    /// [`Change::Set`], the value label carries the integrity checked against
    /// the write-side floor.
    pub label: TimedLabel,
}

// Keep ordinary writes comparable with the independent executor's traces.
impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("Staged");
        out.field("change", &self.change)
            .field("destination", &self.destination)
            .field("site", &self.site)
            .field("label", &self.label);
        if let Some(text) = &self.text {
            out.field("text", text);
        }
        out.finish()
    }
}

impl Staged {
    pub(crate) fn is_session(&self, plan: &ExecutablePlan) -> bool {
        let key = match &self.change {
            Change::Set(key, ..)
            | Change::Create(key, ..)
            | Change::Remove(key)
            | Change::MoveAfter(key, _) => key,
            _ => return false,
        };
        plan.relations[&key.relation].scope == Scope::PerSession
    }
}

impl RowKey {
    /// Lower bound for all keys of a relation in snapshot and overlay maps.
    pub(crate) fn start(relation: RelationId) -> Self {
        Self {
            relation,
            id: Id::from_bytes([0; 32]),
        }
    }
}

impl World {
    /// The label of what a read of a stored field observes, or `None` if the
    /// snapshot does not hold the field.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stored_label(
        &self,
        key: &RowKey,
        field: FieldId,
        labels: &mut LabelDictionary,
    ) -> Result<Option<TimedLabel>, crate::Refusal> {
        let Some(value) = self.rows.get(key).and_then(|row| row.fields.get(&field)) else {
            return Ok(None);
        };
        let Some(place) = self.place_label(key, field, labels)? else {
            return Ok(None);
        };
        let label = labels.join_ids(&place, &value.label);
        label.map(Some).map_err(|_| crate::Refusal::Refused)
    }

    /// The label of a field of a row, also where the field has no value. `None`
    /// if there is no such row or field.
    pub fn place_label(
        &self,
        key: &RowKey,
        field: FieldId,
        labels: &mut LabelDictionary,
    ) -> Result<Option<TimedLabel>, crate::Refusal> {
        let (Some(row), Some(declared)) = (
            self.rows.get(key),
            self.field_labels.get(&(key.relation, field)),
        ) else {
            return Ok(None);
        };
        let mut label = crate::cfc::row_membership(self, key, labels)?;
        for part in [&row.existence, declared] {
            label = labels
                .join_ids(&label, part)
                .map_err(|_| crate::Refusal::Refused)?;
        }
        Ok(Some(label))
    }

    /// Adds readers to what the plan declares for a relation, or for one of its
    /// fields. Returns nothing if the plan declares no such place.
    pub fn restrict(
        &mut self,
        relation: RelationId,
        field: Option<FieldId>,
        readers: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        let declared = match field {
            Some(field) => self.field_labels.get(&(relation, field))?,
            None => self.existence.get(&relation)?,
        };
        let joined = labels.join_ids(declared, readers).ok()?;
        match field {
            Some(field) => self.field_labels.insert((relation, field), joined),
            None => self.existence.insert(relation, joined),
        };
        if let Some(common) = self.common_labels.get(&(relation, field)) {
            let joined = labels.join_ids(common, readers).ok()?;
            self.common_labels.insert((relation, field), joined);
        }
        Some(())
    }

    /// The row that a reference leads to. A row that this reader may not know of
    /// reads as one that is gone, also if the world has it (DATA-15).
    #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn target(&self, key: &RowKey) -> Option<&Row> {
        let row = self.rows.get(key)?;
        (!self.tombstones.contains_key(key)).then_some(row)
    }

    /// Whether the host left out a row of this collection.
    pub(crate) fn withholds_any(&self, relation: RelationId) -> bool {
        self.omitted
            .range(RowKey::start(relation)..)
            .next()
            .is_some_and(|(key, _)| key.relation == relation)
    }

    /// Puts back the reference that the tab holds in a field where `value` reads
    /// as absent. An event carries the reference, so the server goes on telling
    /// the tab that the row is missing.
    pub(crate) fn restore_reference(&self, row: &RowKey, field: FieldId, value: &mut Datum) {
        if let Some((shown, held)) = self.held.get(&(row.clone(), field))
            // The tab can have written the field since.
            && self.rows.get(row).and_then(|row| row.fields.get(&field)) == Some(shown)
        {
            *value = held.clone();
        }
    }

    pub(crate) fn own_presence(&self, field: &FieldUse) -> Option<&Datum> {
        self.rows
            .range(RowKey::start(field.relation)..)
            .next()
            .filter(|(key, _)| key.relation == field.relation)
            .and_then(|(_, row)| row.fields.get(&field.field))
            .filter(|value| !matches!(*value.value, super::Value::Undefined))
    }

    // Browser snapshots carry confirmed results. Only a host with a
    // snapshot reader can install a binding for a new embedding request.
    pub(super) fn embedding(&self, sink: &str) -> Option<&EmbeddingBinding> {
        #[cfg(any(feature = "server", not(target_arch = "wasm32")))]
        {
            self.embeddings.get(sink)
        }
        #[cfg(all(not(feature = "server"), target_arch = "wasm32"))]
        {
            let _ = sink;
            None
        }
    }

    /// Retains row identity order within each occurrence position.
    pub(super) fn sort_keys(&self, keys: &mut [RowKey]) {
        if self.row_order.is_empty() {
            return;
        }
        let position = |key: &RowKey| {
            self.row_order
                .get(key)
                .map_or((true, 0), |(position, _)| (false, *position))
        };
        // Resolve each position once on the server. The browser shares a
        // single stable sort across the different element types.
        #[cfg(not(target_arch = "wasm32"))]
        keys.sort_by_cached_key(position);
        #[cfg(target_arch = "wasm32")]
        stable_sort_by(keys, |a, b| position(a).cmp(&position(b)));
    }

    /// Resolves occurrence order with row identity as the final tie breaker.
    pub(crate) fn ordered_keys(&self, relation: RelationId) -> Vec<RowKey> {
        let mut keys = Vec::new();
        for (key, _) in self.rows.range(RowKey::start(relation)..) {
            if key.relation != relation {
                break;
            }
            keys.push(key.clone());
        }
        self.sort_keys(&mut keys);
        keys
    }

    /// Whether every omitted prefix can stay omitted for this entire batch.
    pub fn append_fits(&self, changes: &[Staged]) -> bool {
        self.append_positions.iter().all(|(&relation,&start)| {
            let count = changes.iter().filter(|entry| matches!(&entry.change, Change::Create(key,_) if key.relation == relation)).count();
            count==0 || (start!=u64::MAX && start.checked_add(count.saturating_sub(1) as u64).is_some())
        })
    }

    /// Returns the first free position after the stored order if every row
    /// has a position and all the new occurrences fit. An unpositioned row
    /// sorts after every explicit position, so it needs a dense assignment.
    fn append_start(&self, relation: RelationId, count: usize) -> Option<u64> {
        let start = RowKey::start(relation);
        let mut order = self.row_order.range(start.clone()..);
        let mut next = self.append_positions.get(&relation).copied().unwrap_or(0);
        for (key, _) in self.rows.range(start..) {
            if key.relation != relation {
                break;
            }
            let (ordered, (position, _)) = order.next()?;
            if ordered != key {
                return None;
            }
            next = next.max(position.checked_add(1)?);
        }
        next.checked_add(count as u64 - 1)?;
        Some(next)
    }
}

/// Applies a transaction's row changes to a private working snapshot.
pub fn apply_rows(world: &mut World, changes: &[Staged], partition: &[u8]) {
    apply_rows_tracking_order(world, changes, partition, |_| {});
}

/// Reports new and renumbered occurrences while applying the transaction.
/// A dense reorder can move rows outside the explicit write set.
pub fn apply_rows_tracking_order(
    world: &mut World,
    changes: &[Staged],
    partition: &[u8],
    mut changed: impl FnMut(&RowKey),
) {
    let mut edits = PlanTable::<RelationId, Vec<&Staged>>::new();
    for entry in changes {
        if let Change::Create(key, _) | Change::MoveAfter(key, _) = &entry.change {
            edits.entry(key.relation).or_default().push(entry);
        }
    }
    let mut sequences = Vec::with_capacity(edits.len());
    for (relation, entries) in edits {
        let moved = entries
            .iter()
            .any(|e| matches!(e.change, Change::MoveAfter(..)));
        // A pure append preserves sparse order keys. Renumbering the prefix
        // would force the writer to persist every unchanged row and index.
        let (mut keys, start) =
            if !moved && let Some(start) = world.append_start(relation, entries.len()) {
                (Vec::with_capacity(entries.len()), start)
            } else {
                (world.ordered_keys(relation), 0)
            };
        let label = &entries.last().expect("nonempty sequence").label;
        for entry in entries {
            entry.change.reorder(&mut keys);
        }
        sequences.push((keys, start, label, moved));
    }
    for entry in changes {
        match &entry.change {
            Change::Create(key, row) => {
                world.rows.insert(key.clone(), row.clone());
                world.partitions.insert(key.clone(), partition.to_vec());
                world.tombstones.remove(key);
            }
            Change::Set(key, field, value) => {
                if let Some(row) = world.rows.get_mut(key) {
                    row.fields.insert(*field, value.clone());
                }
            }
            Change::Remove(key) => {
                world.rows.remove(key);
                world.row_order.remove(key);
                world.tombstones.insert(key.clone(), entry.label.clone());
            }
            _ => {}
        }
        world.apply_text(entry);
    }
    for (keys, start, label, moved) in sequences {
        for (index, key) in keys.into_iter().enumerate() {
            if world.rows.contains_key(&key) {
                let next = start + index as u64;
                if let Some((position, prior)) = world.row_order.get_mut(&key) {
                    if *position != next {
                        changed(&key);
                        *position = next;
                    }
                    if moved {
                        *prior = label.clone();
                    }
                } else {
                    changed(&key);
                    world.row_order.insert(key, (next, label.clone()));
                }
            }
        }
    }
}
