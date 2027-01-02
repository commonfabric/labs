//! Gives handlers a durable snapshot with accepted predecessors layered over it.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fmt,
};

use crate::{
    binding::{Result, Row, Snapshot},
    log::sql_position,
    schema::{
        RelationKey, Schema,
        outcome::{ReasonClass, Unsupported},
    },
};

use super::{DeriveHook, RowId, RowWrites, SpacePositions, commit::load_schema};

/// Identifies a row across all installed plan lineages.
pub type RowKey = (RelationKey, RowId);

/// One row's durable value and the latest value accepted in this batch.
#[derive(Debug)]
pub struct RowChange {
    pub before: Option<Row>,
    pub after: Option<Row>,
}

impl RowChange {
    /// Whether the row was made or removed, or got other readers or another
    /// expiry. A change of its fields alone does none of that.
    pub(super) fn reshapes(&self) -> bool {
        let header = |row: &Row| (row.owner, row.partition, row.labels.existence, row.expiry);
        self.before.as_ref().map(header) != self.after.as_ref().map(header)
    }
}

/// Read access for derivation over the combined changes from accepted events.
pub struct BatchView<'a> {
    pub(super) snapshot: &'a Snapshot<'a>,
    pub(super) changes: &'a BTreeMap<RowKey, RowChange>,
}

impl BatchView<'_> {
    /// The durable state that the accepted writes apply to.
    pub fn snapshot(&self) -> &Snapshot<'_> {
        self.snapshot
    }

    /// Reads the most recent accepted row, falling through to durable state.
    pub fn get(&self, relation: RelationKey, id: &RowId) -> Result<Option<Row>> {
        match self.changes.get(&(relation, *id)) {
            Some(change) => Ok(change.after.clone()),
            None => self.snapshot.get(relation, id),
        }
    }

    /// Reads all rows in the relation, with accepted writes applied in ID order.
    pub fn scan(&self, relation: RelationKey) -> Result<Vec<Row>> {
        let mut rows = self
            .snapshot
            .scan_relation(relation)?
            .into_iter()
            .map(|row| (row.id, row))
            .collect::<BTreeMap<_, _>>();
        for ((_, id), change) in self
            .changes
            .range((relation, [0; 32])..=(relation, [255; 32]))
        {
            apply(&mut rows, *id, change.after.as_ref());
        }
        Ok(rows.into_values().collect())
    }

    /// Returns the net row changes, with one entry per relation and row ID.
    pub fn changes(&self) -> &BTreeMap<RowKey, RowChange> {
        self.changes
    }
}

/// The handler's view of preceding accepted writes and on-demand derivation.
pub struct OverlayView<'a> {
    pub(super) classes: &'a [(crate::LabelClassId, commonfabric_core_kernel::FactoredLabel)],
    pub(super) part_text: &'a [super::PartEdit],
    pub(super) owned: &'a [([u8; 32], super::OwnedWrite)],
    pub(super) current: &'a super::QueuedEvent,
    pub(super) replay_text: Option<&'a [super::PlaneRecord]>,
    pub(super) text: &'a [super::text::Operation],
    pub(super) predecessors: &'a [(crate::log::LoggedEvent, Option<Vec<u8>>)],
    pub(super) base: BatchView<'a>,
    pub(super) positions: &'a SpacePositions,
    pub(super) transient_deletes: &'a BTreeSet<RowKey>,
    pub(super) derive: Option<&'a mut dyn DeriveHook>,
    pub(super) derived: BTreeMap<RelationKey, BTreeMap<RowId, Option<Row>>>,
}

impl OverlayView<'_> {
    /// Restores provisional IDs from the accepted prefix after a refusal.
    pub fn staged_classes(
        &self,
    ) -> &[(crate::LabelClassId, commonfabric_core_kernel::FactoredLabel)] {
        self.classes
    }

    /// Reads the last accepted edit of a part in this batch.
    pub fn part_text(&self, target: &super::PartEdit) -> Option<&crate::instances::Labeled> {
        self.part_text
            .iter()
            .rev()
            .find(|edit| {
                edit.field == target.field
                    && edit.instance == target.instance
                    && edit.principal == target.principal
                    && edit.write.owner == target.write.owner
                    && edit.write.lineage == target.write.lineage
                    && edit.write.site == target.write.site
            })
            .map(|edit| &edit.write.value)
    }

    /// Returns only accepted writes from the current principal's partition.
    pub fn owned_writes(&self) -> impl Iterator<Item = &super::OwnedWrite> {
        self.owned.iter().filter_map(|(principal, write)| {
            (*principal == self.current.principal).then_some(write)
        })
    }

    /// Session state follows the same accepted prefix as durable rows.
    pub fn applied(&self, ingress: u64) -> bool {
        self.predecessors
            .iter()
            .any(|(e, _)| e.ingress == ingress && e.outcome.applied())
    }

    pub fn ingress(&self) -> u64 {
        self.current.ingress
    }

    /// Restores collaborative metadata at the verified head of this batch.
    /// The caller must replay accepted predecessors before exposing the text.
    pub fn durable_snapshot(&self) -> &Snapshot<'_> {
        self.base.snapshot
    }

    /// Resolves an unambiguous client event of this principal, including
    /// decisions already made in the current turn. An event can build on one of
    /// another instance whose tab values it takes along. Clients choose the
    /// identifiers, so an event of the same `instance` comes first.
    pub fn predecessor(
        &self,
        principal: &[u8; 32],
        instance: &[u8; 32],
        id: &[u8],
    ) -> Result<Option<crate::log::EventOutcome>> {
        let pending = self
            .predecessors
            .iter()
            .filter(|(event, retry)| &event.principal == principal && retry.as_deref() == Some(id));
        let (mut own, mut others) = (vec![], vec![]);
        for (event, _) in pending {
            let found = if event.target.starts_with(instance) {
                &mut own
            } else {
                &mut others
            };
            found.push(event.outcome.clone());
        }
        let durable = self.base.snapshot.db().query(
            "SELECT outcome, substr(target,1,32) = ?3 AS own FROM events
                WHERE principal = ?1 AND retry_key = ?2 AND outcome IS NOT NULL
                ORDER BY own DESC LIMIT 2",
            rusqlite::params![principal, id, instance],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?)),
        )?;
        for (bytes, same) in durable {
            let found = if same { &mut own } else { &mut others };
            found.push(crate::log::EventOutcome::decode(&bytes)?);
        }
        let mut found = if own.is_empty() { others } else { own };
        Ok(found.pop().filter(|_| found.is_empty()))
    }

    /// Checks a pre-batch observation and rejects preceding batch mutations.
    pub(super) fn matches_guard(
        &self,
        relation: RelationKey,
        id: &RowId,
        expected: Option<i64>,
    ) -> Result<bool> {
        let key = (relation, *id);
        if self.base.changes.contains_key(&key)
            || self.transient_deletes.contains(&key)
            || self
                .derived
                .get(&relation)
                .is_some_and(|rows| rows.contains_key(id))
        {
            return Ok(false);
        }
        let durable = self.base.snapshot.get(relation, id)?;
        Ok(match (durable, expected) {
            (None, None) => true,
            (Some(row), Some(version)) => {
                row.version == version
                    && u64::try_from(version).is_ok_and(|version| {
                        version <= partition_position(self.positions, row.partition)
                    })
            }
            _ => false,
        })
    }

    /// Reads through any derived updates flushed for this event.
    pub fn get(&self, relation: RelationKey, id: &RowId) -> Result<Option<Row>> {
        if let Some(row) = self.derived.get(&relation).and_then(|rows| rows.get(id)) {
            return Ok(row.clone());
        }
        self.base.get(relation, id)
    }

    /// Flushes pending changes for a derived relation before reading its rows.
    /// The preview is local to the event. Final derivation uses the batch diff.
    pub fn read_derived(&mut self, relation: RelationKey) -> Result<Vec<Row>> {
        if let Entry::Vacant(entry) = self.derived.entry(relation)
            && let Some(derive) = self.derive.as_deref_mut()
        {
            let writes = derive.flush(relation, &self.base)?;
            let mut updates = BTreeMap::new();
            for mut row in writes.upserts {
                row.version = next_version(self.positions, row.partition)?;
                updates.insert(row.id, Some(row));
            }
            for id in writes.deletes {
                updates.insert(id, None);
            }
            entry.insert(updates);
        }
        let rows = self.base.scan(relation)?;
        let Some(updates) = self.derived.get(&relation) else {
            return Ok(rows);
        };
        let mut rows = rows.into_iter().map(|row| (row.id, row)).collect();
        for (id, row) in updates {
            apply(&mut rows, *id, row.as_ref());
        }
        Ok(rows.into_values().collect())
    }
}

fn apply(rows: &mut BTreeMap<RowId, Row>, id: RowId, row: Option<&Row>) {
    match row {
        Some(row) => {
            rows.insert(id, row.clone());
        }
        None => {
            rows.remove(&id);
        }
    }
}

/// Assigns the pending batch version, shared by all writes to one partition.
pub(super) fn next_version(base: &SpacePositions, partition: u32) -> Result<i64> {
    sql_position(partition_position(base, partition) + 1)
}

fn partition_position(base: &SpacePositions, partition: u32) -> u64 {
    if partition == 0 {
        base.space_position
    } else {
        base.partition_positions
            .get(&partition)
            .copied()
            .unwrap_or(0)
    }
}

/// Holds coalesced writes and the first event principal to touch each partition.
#[derive(Default)]
pub(super) struct BatchRows {
    pub(super) sender_origins: crate::binding::sender::Origins,
    pub(super) changes: BTreeMap<RowKey, RowChange>,
    pub(super) personal_columns: BTreeSet<RowKey>,
    pub(super) parts: BTreeSet<([u8; 32], u32)>,
    /// Mutated rows that were absent at both ends of the batch diff.
    pub(super) transient_deletes: BTreeSet<RowKey>,
    pub(super) touched: BTreeMap<u32, Option<[u8; 32]>>,
    pub(super) schemas: BTreeMap<RelationKey, Schema>,
}

/// Why a table cannot hold a row. It names no value, because it is logged.
#[derive(Debug)]
pub struct Unfit {
    pub relation: RelationKey,
    pub field: Option<u32>,
    pub reason: &'static str,
}

impl Unfit {
    /// The class of the refusal that a caller gets.
    pub fn class(&self) -> ReasonClass {
        ReasonClass::Unsupported(Unsupported::Tables)
    }
}

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lineage = &self.relation.lineage.0[..6];
        write!(f, "lineage=")?;
        lineage.iter().try_for_each(|b| write!(f, "{b:02x}"))?;
        write!(f, " relation={}", self.relation.relation.0)?;
        if let Some(field) = self.field {
            write!(f, " field={field}")?;
        }
        write!(f, " error={}", self.reason)
    }
}

/// Brings the rows into the form of their tables, or says why a table cannot
/// hold one of them. `schemas` keeps the tables that the batch has loaded.
pub(super) fn fit(
    schemas: &mut BTreeMap<RelationKey, Schema>,
    snapshot: &Snapshot<'_>,
    upserts: &mut [(RelationKey, Row)],
) -> Result<std::result::Result<(), Unfit>> {
    for (relation, row) in upserts {
        let schema = match schemas.entry(*relation) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(load_schema(snapshot.db(), *relation)?),
        };
        if let Err(unfit) = fit_row(schema, *relation, row) {
            return Ok(Err(unfit));
        }
    }
    Ok(Ok(()))
}

fn fit_row(
    schema: &Schema,
    relation: RelationKey,
    row: &mut Row,
) -> std::result::Result<(), Unfit> {
    let mut fields = Cow::Owned(std::mem::take(&mut row.fields));
    let fits = schema.normalize_values(&mut fields, &row.field_labels);
    row.fields = fields.into_owned();
    let fits = fits.and_then(|()| schema.accepts_columns(row));
    fits.map_err(|reason| Unfit {
        relation,
        field: schema.unfit_field(row),
        reason,
    })
}

impl Snapshot<'_> {
    /// Brings rows that reach the store without the sequencer into the form of
    /// their tables, or says why a table cannot hold one of them.
    pub fn fit(
        &self,
        upserts: &mut [(RelationKey, Row)],
    ) -> Result<std::result::Result<(), Unfit>> {
        for (relation, row) in upserts {
            if let Err(unfit) = fit_row(self.schema(*relation)?, *relation, row) {
                return Ok(Err(unfit));
            }
        }
        Ok(Ok(()))
    }
}

impl BatchRows {
    /// Merges one accepted event or final derive pass in upsert-then-delete
    /// order. `fit` has prepared the rows.
    pub(super) fn merge(
        &mut self,
        snapshot: &Snapshot<'_>,
        base: &SpacePositions,
        principal: Option<[u8; 32]>,
        writes: RowWrites,
    ) -> Result<()> {
        for (relation, mut row) in writes.upserts {
            row.version = next_version(base, row.partition)?;
            let (change, prior) = change_entry(&mut self.changes, snapshot, (relation, row.id))?;
            if let Some(partition) = prior {
                self.touched.entry(partition).or_insert(principal);
            }
            self.touched.entry(row.partition).or_insert(principal);
            change.after = Some(row);
        }
        for (relation, id) in writes.deletes {
            let key = (relation, id);
            let (change, prior) = change_entry(&mut self.changes, snapshot, key)?;
            change.after = None;
            self.sender_origins.insert(key, None);
            if let Some(partition) = prior {
                self.touched.entry(partition).or_insert(principal);
            }
            if change.before.is_none() {
                self.changes.remove(&key);
                if prior.is_some() {
                    self.transient_deletes.insert(key);
                }
            }
        }
        Ok(())
    }
}

/// Returns the mutation slot and the partition of the row currently in view.
fn change_entry<'a>(
    changes: &'a mut BTreeMap<RowKey, RowChange>,
    snapshot: &Snapshot<'_>,
    (relation, id): RowKey,
) -> Result<(&'a mut RowChange, Option<u32>)> {
    Ok(match changes.entry((relation, id)) {
        Entry::Occupied(entry) => {
            let partition = entry.get().after.as_ref().map(|row| row.partition);
            (entry.into_mut(), partition)
        }
        Entry::Vacant(entry) => {
            let before = snapshot.get(relation, &id)?;
            let partition = before.as_ref().map(|row| row.partition);
            (
                entry.insert(RowChange {
                    before,
                    after: None,
                }),
                partition,
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_follows_a_change_of_owner_or_partition() {
        let row = Row {
            id: [1; 32],
            partition: 0,
            owner: [2; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 1,
            occurrence: None,
            fields: Default::default(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: Default::default(),
        };
        let changed = |after| {
            RowChange {
                before: Some(row.clone()),
                after: Some(after),
            }
            .reshapes()
        };
        let mut edited = row.clone();
        edited.fields.insert(1, crate::schema::Value::Int(7));
        assert!(!changed(edited));
        assert!(changed(Row {
            owner: [3; 32],
            ..row.clone()
        }));
        assert!(changed(Row {
            partition: 1,
            ..row.clone()
        }));
    }
}
