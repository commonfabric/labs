//! The last demanded partition's durable image. A batch edits a private copy.
use commonfabric_core_store::image::Relation;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub(super) struct PartitionImage {
    workload: String,
    scope: String,
    pub(super) revision: i64,
    loaded: BTreeMap<String, Relation>,
    touched: Option<Instant>,
    complete: bool,
}

impl PartitionImage {
    pub(super) fn at(&mut self, workload: &str, scope: &str, revision: i64) {
        if self.workload != workload
            || self.scope != scope
            || self.revision != revision
            || self
                .touched
                .is_some_and(|when| when.elapsed() >= Duration::from_secs(60))
        {
            self.workload = workload.into();
            self.scope = scope.into();
            self.revision = revision;
            self.loaded.clear();
            self.touched = None;
            self.complete = false;
        }
    }

    pub(super) fn get(&mut self, name: &str) -> Option<&Relation> {
        let relation = self.loaded.get(name)?;
        self.touched = Some(Instant::now());
        Some(relation)
    }

    pub(super) fn load(&mut self, name: &str, relation: Relation) {
        self.loaded.insert(name.into(), relation);
        self.touched = Some(Instant::now());
    }

    pub(super) fn snapshot(
        &mut self,
        tx: &rusqlite::Transaction<'_>,
        name: &str,
        scope: &str,
        revision: i64,
    ) -> crate::Result<Value> {
        self.at(name, scope, revision);
        self.touched = Some(Instant::now());
        if self.complete {
            return Ok(Value::Object(
                self.loaded
                    .iter()
                    .filter_map(|(name, relation)| {
                        let rows: Map<String, Value> = relation
                            .keys()
                            .map(|(id, slot)| (id.clone(), Value::Object(relation.row(*slot))))
                            .collect();
                        (!rows.is_empty()).then(|| (name.to_owned(), Value::Object(rows)))
                    })
                    .collect(),
            ));
        }
        let data = super::snapshot(tx, name, scope)?;
        for (table, rows) in data.as_object().expect("snapshot table map") {
            let mut relation = Relation::default();
            for (key, row) in rows.as_object().expect("snapshot row map") {
                let fields = row
                    .as_object()
                    .ok_or_else(|| crate::Failure::new(500, "Invalid stored row"))?;
                relation.write(key, Some(fields));
            }
            self.load(table, relation);
        }
        self.complete = true;
        Ok(data)
    }

    pub(super) fn write(&mut self, name: &str, key: &str, row: Option<&Map<String, Value>>) {
        if self.complete && row.is_some() && !self.loaded.contains_key(name) {
            self.loaded.insert(name.to_owned(), Relation::default());
        }
        if let Some(relation) = self.loaded.get_mut(name) {
            relation.write(key, row);
        }
    }
}
