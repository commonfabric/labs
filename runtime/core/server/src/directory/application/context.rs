//! Some declarations depend on the current principal, the invoking handler or
//! an input of the instance.
//! The verified machine checks these at invocation. The store's generic
//! history policy evaluator knows no invocation and cannot check them, so
//! carry those row changes with the directory's branch event. Merge always
//! replays the input and never imports these projections into main.

use super::*;
use commonfabric_core_store::{
    binding::{self, ReferenceLabels, Row},
    history::{self, Branch, BranchReader, is_checkable},
    log::{RebuiltState, RowHeader},
    schema::{Index, Value},
    sequencer::EventOverlay,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
pub(in crate::directory) struct Edit {
    lineage: [u8; 32],
    relation: u32,
    id: [u8; 32],
    value: Option<Payload>,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    header: RowHeader,
    fields: BTreeMap<u32, Value>,
    labels: BTreeMap<u32, u32>,
    /// Absent in records that inherit these labels from the previous row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<Metadata>,
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    reference_labels: BTreeMap<u32, ReferenceLabels>,
    visibility: BTreeMap<Index, u32>,
}

type Declared<'a> = (
    &'a BTreeMap<RelationId, RelationDef>,
    &'a BTreeMap<PolicyId, PolicyDef>,
);

/// The relations of `plan` whose rows the store cannot check. It checks a row
/// with the declarations of the plans that it retains, so a relation stays here
/// when a version of the branch ends such a declaration.
fn contextual(store: &Store, plan: &ExecutablePlan) -> binding::Result<BTreeSet<RelationId>> {
    let retained = store.retained_declarations()?;
    let lineage = plan.header.lineage;
    let retained = retained.plans.iter().filter(|p| p.lineage == lineage);
    let declared = retained
        .map(|p| (&p.relations, &p.policies))
        .chain([(&plan.relations, &plan.policies)])
        .collect::<Vec<_>>();
    let relations = plan.relations.keys().copied();
    Ok(relations
        .filter(|&relation| declared.iter().any(|&d| is_contextual(d, relation)))
        .collect())
}

fn is_contextual((relations, policies): Declared<'_>, relation: RelationId) -> bool {
    let Some(def) = relations.get(&relation) else {
        return false;
    };
    let p = &def.policies;
    let row = [p.declared_floor, p.existence, p.write_ceiling];
    let fields = def.fields.values().flat_map(|f| [f.floor, f.write_ceiling]);
    p.authorship.is_some()
        || p.represented_principal.is_some()
        || p.authorized_writers.is_some()
        || (def.fields.values()).any(|f| f.ty.requires_integrity.is_some())
        || (row.into_iter().chain(fields).flatten())
            .any(|id| !policies.get(&id).is_some_and(is_checkable))
}

/// Takes the rows for the directory's branch log out of what an event wrote. A
/// row that the log already has stays there, because it can have a field that no
/// plan of the store declares. The store checks the rows of other instances
/// that this page called, even when their relation numbers match this page's.
pub(super) fn extract(
    store: &Store,
    plan: &ExecutablePlan,
    logged: &Edits,
    overlay: &mut EventOverlay,
) -> history::Result<Vec<Edit>> {
    let own = |key: &RelationKey| {
        key.lineage == plan.header.lineage && plan.relations.contains_key(&key.relation)
    };
    // LABEL-112. A branch cannot record authorship. Check the plan of the
    // instance before either journal takes any part of the event. Other
    // versions affect where a row is kept, not what this instance declares.
    let writes = overlay
        .upserts
        .iter()
        .map(|(key, _)| key)
        .chain(overlay.deletes.iter().map(|(key, _)| key))
        .filter(|key| own(key))
        .map(|key| key.relation)
        .collect::<BTreeSet<_>>();
    for id in writes {
        let relation = &plan.relations[&id];
        if relation.policies.authorship.is_some()
            || relation.fields.values().any(|field| {
                field
                    .floor
                    .is_some_and(|id| plan.policies[&id].authorship.is_some())
            })
        {
            return Err(history::Error::UnsupportedOverlay);
        }
    }
    let contextual = contextual(store, plan)?;
    let stays = |key: RelationKey, id| {
        own(&key) && (contextual.contains(&key.relation) || logged.0.contains_key(&(key, id)))
    };
    let mut edits = vec![];
    for (key, row) in overlay
        .upserts
        .extract_if(.., |(key, row)| stays(*key, row.id))
    {
        let header = RowHeader {
            partition: row.partition,
            owner: row.owner,
            issuer: row.issuer,
            labels: row.labels,
            expiry: row.expiry,
            version: row.version,
            occurrence: row.occurrence,
        };
        edits.push(Edit {
            lineage: key.lineage.0,
            relation: key.relation.0,
            id: row.id,
            value: Some(Payload {
                header,
                fields: row.fields,
                labels: row.field_labels,
                metadata: Some(Metadata {
                    reference_labels: row.reference_labels,
                    visibility: row.visibility,
                }),
            }),
        });
    }
    for (key, id) in overlay.deletes.extract_if(.., |(key, id)| stays(*key, *id)) {
        edits.push(Edit {
            lineage: key.lineage.0,
            relation: key.relation.0,
            id,
            value: None,
        });
    }
    Ok(edits)
}

/// The rows whose last write is in the directory's branch log. A version that is
/// saved on the branch can make a relation contextual, so the last event that
/// wrote a row decides where its value is, and not the version.
#[derive(Default)]
pub(in crate::directory) struct Edits(BTreeMap<(RelationKey, [u8; 32]), Written>);

struct Written {
    value: Option<Payload>,
    /// The log also has a removal of the row before this value, so the value
    /// has nothing in common with the row in the store.
    replaces: bool,
}

impl Edits {
    /// Adds what one event wrote to the log.
    pub fn add(&mut self, edits: Vec<Edit>) {
        for mut edit in edits {
            let relation = RelationKey {
                lineage: LineageId(edit.lineage),
                relation: RelationId(edit.relation),
            };
            let key = (relation, edit.id);
            let before = self.0.remove(&key);
            let replaces = before
                .as_ref()
                .is_some_and(|b| b.replaces || b.value.is_none());
            if let Some(value) = &mut edit.value
                && value.metadata.is_none()
            {
                value.metadata = before.and_then(|b| b.value?.metadata);
            }
            self.0.insert(
                key,
                Written {
                    value: edit.value,
                    replaces,
                },
            );
        }
    }

    /// Forgets the rows that one event wrote to the store.
    pub fn supersede(&mut self, stored: &[(RelationKey, [u8; 32])]) {
        for key in stored {
            self.0.remove(key);
        }
    }

    /// The rows of a lineage that have a value in the log, with their owners.
    pub fn owned(
        &self,
        lineage: LineageId,
    ) -> impl Iterator<Item = ([u8; 32], RelationId, [u8; 32])> {
        self.0.iter().filter_map(move |(&(key, id), written)| {
            let value = written.value.as_ref().filter(|_| key.lineage == lineage)?;
            Some((value.header.owner, key.relation, id))
        })
    }

    /// The row that the log has, or `None` if the store has the last write.
    /// `before` is the row of the store.
    fn row(&self, key: RelationKey, id: [u8; 32], before: Option<&Row>) -> Option<Option<Row>> {
        let written = self.0.get(&(key, id))?;
        let before = before.filter(|_| !written.replaces);
        Some(written.value.as_ref().map(|value| {
            let h = &value.header;
            Row {
                id,
                owner: h.owner,
                partition: h.partition,
                issuer: h.issuer,
                labels: h.labels,
                expiry: h.expiry,
                version: h.version,
                occurrence: h.occurrence.clone(),
                fields: value.fields.clone(),
                field_labels: value.labels.clone(),
                reference_labels: value
                    .metadata
                    .as_ref()
                    .map(|m| &m.reference_labels)
                    .or_else(|| before.map(|r| &r.reference_labels))
                    .cloned()
                    .unwrap_or_default(),
                visibility: value
                    .metadata
                    .as_ref()
                    .map(|m| &m.visibility)
                    .or_else(|| before.map(|r| &r.visibility))
                    .cloned()
                    .unwrap_or_default(),
            }
        }))
    }
}

/// The rows of a branch that the store cannot give, because it has no such value
/// or cannot check it.
#[derive(Default)]
pub(super) struct Rows {
    relations: BTreeSet<RelationKey>,
    rows: BTreeMap<(RelationKey, [u8; 32]), Option<Row>>,
}

impl Rows {
    /// Returns the row, or `None` if the store has to give it.
    pub fn get(&self, key: RelationKey, id: [u8; 32]) -> Option<Option<&Row>> {
        match self.rows.get(&(key, id)) {
            Some(row) => Some(row.as_ref()),
            None => self.relations.contains(&key).then_some(None),
        }
    }

    pub fn remove(&mut self, key: RelationKey, id: [u8; 32]) -> Option<Row> {
        self.rows.remove(&(key, id)).flatten()
    }

    pub fn insert(&mut self, key: RelationKey, row: Row) {
        self.rows.insert((key, row.id), Some(row));
    }
}

/// Reads the rows of `keys` on a branch and gives each to `collect`. As on the
/// main line, the projection withholds what the person may not read, and a value
/// without evidence is withheld only from what asks for the evidence. Returns
/// the rows that a later read cannot take from the store.
pub(super) fn read(
    store: &Store,
    branch: &Branch,
    installed: &InstancePlan,
    labels: &LabelStore,
    reader: &mut BranchReader<'_, '_>,
    keys: impl IntoIterator<Item = (RelationKey, [u8; 32])>,
    mut collect: impl FnMut(RelationKey, Row),
) -> Option<Rows> {
    let plan = &installed.plan;
    let (_, image) = installed.branch.as_ref()?;
    let lineage = plan.header.lineage;
    // The labels of a row do not have what a later declaration of the space
    // asks for, so the store checks each row then.
    let changed = branch.overrides().keys().any(|key| key.0 == lineage)
        || (labels.policies().iter())
            .any(|(key, def)| key.0 == lineage && plan.policies.get(&key.1) != Some(def));
    let contextual = contextual(store, plan).ok()?;
    let mut rows = Rows::default();
    for (&relation, def) in &plan.relations {
        if def.scope != Scope::PerSession && contextual.contains(&relation) {
            rows.relations.insert(RelationKey { lineage, relation });
        }
    }
    for (key, id) in keys {
        let stored = reader.stored(key, &id);
        let logged = image.edits.row(key, id, stored);
        let elsewhere = logged.is_some();
        let Some(row) = logged.unwrap_or_else(|| stored.cloned()) else {
            if elsewhere {
                rows.rows.insert((key, id), None);
            }
            continue;
        };
        if changed {
            reader.check(key, &row).ok()?;
        }
        if elsewhere || rows.relations.contains(&key) {
            rows.insert(key, row.clone());
        }
        collect(key, row);
    }
    Some(rows)
}

/// A fresh fork has no shadowed rows. Check the retained declarations once
/// per relation so enumerating a public window does not decode every plan
/// once per row. Any label, declaration or overlay uses checked point reads,
/// and so does a row whose lineage has a plan that does not decode.
pub(super) fn public_base(
    branch: &Branch,
    store: &Store,
    plan: &ExecutablePlan,
    base: &mut RebuiltState,
    mut collect: impl FnMut(RelationKey, Row),
) -> Option<()> {
    if !branch.events().is_empty() || !branch.overrides().is_empty() {
        return Some(());
    }
    let retained = store.retained_declarations().ok()?;
    for (&key, rows) in base {
        if !retained.complete(key.lineage) {
            continue;
        }
        let retained = &retained.plans;
        let def = &plan.relations[&key.relation];
        let p = &def.policies;
        if p.declared_floor.is_some()
            || p.existence.is_some()
            || p.write_ceiling.is_some()
            || p.authorship.is_some()
            || p.authorized_writers.is_some()
            || p.represented_principal.is_some()
            || def.fields.values().any(|f| {
                f.floor.is_some() || f.ty.requires_integrity.is_some() || f.write_ceiling.is_some()
            })
            || !retained
                .iter()
                .any(|v| v.lineage == key.lineage && v.relations.get(&key.relation) == Some(def))
            || retained.iter().any(|v| {
                v.lineage == key.lineage && v.relations.get(&key.relation).is_some_and(|d| d != def)
            })
        {
            continue;
        }
        for (_, row) in rows.extract_if(.., |_, r| {
            r.labels == Default::default()
                && r.field_labels.values().all(|&id| id == 0)
                && r.reference_labels.is_empty()
                && r.visibility.values().all(|&id| id == 0)
        }) {
            collect(key, row);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: RelationKey = RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(2),
    };
    const ID: [u8; 32] = [3; 32];

    fn row(text: &str) -> Row {
        Row {
            id: ID,
            partition: 0,
            owner: [4; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 1,
            occurrence: None,
            fields: [(0, Value::Text(text.into()))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: [(commonfabric_core_store::schema::Index::Owner, 7)].into(),
        }
    }

    fn write(text: Option<&str>) -> Vec<Edit> {
        let value = text.map(|text| {
            let row = row(text);
            Payload {
                header: RowHeader {
                    partition: row.partition,
                    owner: row.owner,
                    issuer: row.issuer,
                    labels: row.labels,
                    expiry: row.expiry,
                    version: row.version,
                    occurrence: row.occurrence,
                },
                fields: row.fields,
                labels: row.field_labels,
                metadata: None,
            }
        });
        vec![Edit {
            lineage: KEY.lineage.0,
            relation: KEY.relation.0,
            id: ID,
            value,
        }]
    }

    /// An earlier server also moved a row from the log to the store.
    #[test]
    fn a_row_is_where_the_last_event_wrote_it() {
        let stored = row("in the store");
        let mut edits = Edits::default();
        assert_eq!(edits.row(KEY, ID, Some(&stored)), None);

        edits.add(write(Some("in the log")));
        let logged = edits.row(KEY, ID, Some(&stored)).unwrap().unwrap();
        assert_eq!(logged, row("in the log"));
        assert_eq!(edits.owned(KEY.lineage).count(), 1);
        assert_eq!(edits.owned(LineageId([9; 32])).count(), 0);

        let other = RelationKey {
            lineage: LineageId([9; 32]),
            ..KEY
        };
        edits.supersede(&[(other, ID)]);
        assert!(edits.row(KEY, ID, Some(&stored)).is_some());
        edits.supersede(&[(KEY, ID)]);
        assert_eq!(edits.row(KEY, ID, None), None);
        assert_eq!(edits.row(KEY, ID, Some(&stored)), None);
    }

    #[test]
    fn a_log_write_keeps_the_reference_and_index_labels_until_replaced() {
        let stored = row("base");
        let mut edits = Edits::default();
        let labels = ReferenceLabels {
            link: 8,
            supplier: 9,
            requirement: 10,
        };
        let mut first = write(Some("first"));
        first[0].value.as_mut().unwrap().metadata = Some(Metadata {
            reference_labels: [(1, labels)].into(),
            visibility: [(Index::Declared(2), 11)].into(),
        });
        for change in [first, write(Some("inherited"))] {
            let bytes = crate::persistence::encode(&change).unwrap();
            edits.add(crate::persistence::decode(&bytes).unwrap());
            let read = edits.row(KEY, ID, Some(&stored)).unwrap().unwrap();
            assert_eq!(read.reference_labels, [(1, labels)].into());
            assert_eq!(read.visibility, [(Index::Declared(2), 11)].into());
        }
        let mut last = write(Some("cleared"));
        last[0].value.as_mut().unwrap().metadata = Some(Metadata {
            reference_labels: Default::default(),
            visibility: Default::default(),
        });
        edits.add(last);
        let read = edits.row(KEY, ID, Some(&stored)).unwrap().unwrap();
        assert!(read.reference_labels.is_empty());
        assert!(read.visibility.is_empty());
    }

    /// A row that the log removed has nothing in common with a later one.
    #[test]
    fn a_new_row_keeps_nothing_of_a_removed_one() {
        let stored = row("in the store");
        let mut edits = Edits::default();
        edits.add(write(None));
        assert_eq!(edits.row(KEY, ID, Some(&stored)), Some(None));
        assert_eq!(edits.owned(KEY.lineage).count(), 0);

        for text in ["new", "newer"] {
            edits.add(write(Some(text)));
            let new = edits.row(KEY, ID, Some(&stored)).unwrap().unwrap();
            assert_eq!(new.fields, row(text).fields);
            assert!(new.visibility.is_empty());
        }
    }
}
