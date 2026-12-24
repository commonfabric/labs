//! Rows that an event reads one at a time. The projection leaves their
//! relations out, and the engine asks for a row when the handler reaches it.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
};

use commonfabric_core_exec::{
    Refusal, Row, RowKey, World,
    client::{self, BrowserPolicy, ConfirmedRow},
    runtime::{KeyRange, SeekResult},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{self, Snapshot},
    labels::LabelStore,
    schema::{Index, RelationKey},
    snapshot::Reader,
};

/// The relations of a projection that hold rows which it left out.
#[derive(Default)]
pub(super) struct Omitted {
    pub relations: BTreeSet<RelationId>,
    /// The relation of each row that the projection loaded. Filled only where
    /// it left out others.
    loaded: BTreeMap<[u8; 32], RelationId>,
}

impl Omitted {
    pub fn new<'a>(
        relations: BTreeSet<RelationId>,
        rows: impl IntoIterator<Item = &'a ConfirmedRow>,
    ) -> Self {
        let mut loaded = BTreeMap::new();
        if !relations.is_empty() {
            loaded.extend(rows.into_iter().map(|r| (r.row.id, r.relation)));
        }
        Self { relations, loaded }
    }

    /// Returns the relation of each row that a field of `rows` refers to.
    pub fn targets<'a>(
        &self,
        snapshot: &Snapshot<'_>,
        lineage: LineageId,
        instance: &[u8; 32],
        rows: impl IntoIterator<Item = &'a ConfirmedRow>,
    ) -> binding::Result<BTreeMap<[u8; 32], RelationId>> {
        let mut found = BTreeMap::new();
        if self.relations.is_empty() {
            return Ok(found);
        }
        let mut ids = BTreeSet::new();
        for value in rows.into_iter().flat_map(|r| r.row.fields.values()) {
            crate::exec_core::demand::collect(value, &mut ids);
        }
        for id in ids {
            if let Some(&relation) = self.loaded.get(&id) {
                found.insert(id, relation);
                continue;
            }
            for &relation in &self.relations {
                let row = snapshot.get(RelationKey { lineage, relation }, &id)?;
                if row.is_some_and(|row| held(&row, instance)) {
                    found.insert(id, relation);
                    break;
                }
            }
        }
        Ok(found)
    }
}

/// Whether `row` is one that all users of `instance` share.
fn held(row: &binding::Row, instance: &[u8; 32]) -> bool {
    row.owner == *instance && row.partition == 0
}

/// The rows of one event's instance that its projection left out.
pub(super) struct ByKey<'a> {
    pub plan: &'a ExecutablePlan,
    pub instance: [u8; 32],
    pub policy: &'a BrowserPolicy,
    pub reader: &'a RefCell<Reader>,
    pub classes: &'a LabelStore,
    pub clearance: &'a Clearance,
    pub omitted: &'a Omitted,
    /// The label classes of the rows in each index that the handler reads.
    pub seeks: &'a BTreeMap<(RelationId, SearchIndexId), Vec<u32>>,
    /// The rows that the event has asked for.
    pub fetched: RefCell<World>,
}

impl ByKey<'_> {
    fn key(&self, relation: RelationId) -> RelationKey {
        RelationKey {
            lineage: self.plan.header.lineage,
            relation,
        }
    }

    fn label(&self, id: u32, labels: &mut LabelDictionary) -> Result<TimedLabel, Refusal> {
        let shape = super::cursor::resolved_class(self.classes, id).ok_or(Refusal::Refused)?;
        let label = super::bindings::portable(shape).ok_or(Refusal::Refused)?;
        labels.intern(label).map_err(|_| Refusal::Refused)
    }

    /// Returns the row that `key` names, with its position.
    pub fn fetch(
        &self,
        key: &RowKey,
        labels: &mut LabelDictionary,
    ) -> Result<Option<(Row, Option<u64>)>, Refusal> {
        if !self.omitted.relations.contains(&key.relation) {
            return Ok(None);
        }
        let known = |world: &World| {
            let row = world.rows.get(key)?.clone();
            Some((row, world.row_order.get(key).map(|p| p.0)))
        };
        if let Some(found) = known(&self.fetched.borrow()) {
            return Ok(Some(found));
        }
        let row = self
            .reader
            .borrow_mut()
            .read(|s| s.get(self.key(key.relation), key.id.as_bytes()))
            .map_err(|_| Refusal::InvalidInput)?;
        let Some(row) = row.filter(|row| held(row, &self.instance)) else {
            return Ok(None);
        };
        self.decode(vec![(key.relation, row)], BTreeMap::new(), labels)?;
        Ok(known(&self.fetched.borrow()))
    }

    /// Returns the rows in `range`, at most `limit` for each class of labels.
    pub fn seek(
        &self,
        range: &KeyRange,
        limit: usize,
        labels: &mut LabelDictionary,
    ) -> Result<Option<SeekResult>, Refusal> {
        let relation = range.relation;
        let Some(classes) = self.seeks.get(&(relation, range.index)) else {
            return Ok(None);
        };
        let fields = &self.plan.relations[&relation].fields;
        let prefix = (range.fields.iter().zip(&range.values))
            .map(|(field, value)| {
                client::encode_field(self.plan, fields[field].ty.ty, value).map(Some)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut result = SeekResult::default();
        let mut mapped = BTreeMap::new();
        for &id in classes {
            let label = self.label(id, labels)?;
            result.labels.push(label.clone());
            mapped.insert(id, label);
        }
        // The handler fails on a label that it may not read. Nothing is read
        // from the index before that.
        let readable = |label| labels.can_access_id(self.clearance, label).unwrap_or(false);
        if !result.labels.iter().all(readable) {
            return Ok(Some(result));
        }
        let index = Index::Declared(range.index.0);
        let mut selected = vec![];
        for &class in classes {
            let window = binding::Window {
                index,
                class,
                prefix: &prefix,
                reverse: false,
                limit: limit as u32,
            };
            let scope = Some((&self.instance, self.policy.time as i64));
            let rows = self
                .reader
                .borrow_mut()
                .read(|s| s.scoped_window(self.key(relation), window, scope))
                .map_err(|_| Refusal::InvalidInput)?;
            if rows
                .iter()
                .any(|row| row.visibility.get(&index) != Some(&class))
            {
                return Err(Refusal::Refused);
            }
            selected.extend(rows.into_iter().map(|row| (relation, row)));
        }
        for key in self.decode(selected, mapped, labels)? {
            let fetched = self.fetched.borrow();
            let position = fetched.row_order.get(&key).map(|p| p.0);
            result
                .rows
                .push((key.clone(), fetched.rows[&key].clone(), position));
        }
        Ok(Some(result))
    }

    /// Decodes stored rows as the projection of a whole relation does, and keeps
    /// them. Leaves out a row that has expired.
    fn decode(
        &self,
        rows: Vec<(RelationId, binding::Row)>,
        mut mapped: BTreeMap<u32, TimedLabel>,
        labels: &mut LabelDictionary,
    ) -> Result<Vec<RowKey>, Refusal> {
        for (_, row) in &rows {
            let ids = [&row.labels.existence, &row.labels.derived];
            for &id in row.field_labels.values().chain(ids) {
                if let Entry::Vacant(slot) = mapped.entry(id) {
                    slot.insert(self.label(id, labels)?);
                }
            }
        }
        #[cfg(feature = "measure")]
        crate::directory::measurement::record(crate::directory::measurement::Observation::Rows(
            rows.len(),
        ));
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(relation, row)| ConfirmedRow {
                relation,
                row: row.into(),
            })
            .collect();
        let references = self
            .reader
            .borrow_mut()
            .read(|s| {
                let lineage = self.plan.header.lineage;
                self.omitted.targets(s, lineage, &self.instance, &rows)
            })
            .map_err(|_| Refusal::InvalidInput)?;
        let mut page = World::default();
        client::update_rows(
            &mut page,
            self.policy,
            self.plan,
            rows,
            &mapped,
            &labels.public(),
            &references,
        )?;
        let keys = page.rows.keys().cloned().collect();
        let mut fetched = self.fetched.borrow_mut();
        fetched.rows.extend(page.rows);
        fetched.row_order.extend(page.row_order);
        Ok(keys)
    }
}
