//! The last demanded partition's durable image. A batch edits a private copy.
use commonfabric_core_store::image::Relation;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::Path,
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
    pub(super) fn covers(&self, demand: &Demand) -> bool {
        self.complete
            && self.workload == demand.workload
            && self.scope == demand.scope
            && self.revision == demand.version.revision
            && self
                .touched
                .is_some_and(|when| when.elapsed() < Duration::from_secs(60))
    }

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

const MAX_DEMAND_ROWS: usize = 8192;
const MAX_DEMAND_BYTES: usize = 8 * 1024 * 1024;

#[derive(Eq, PartialEq)]
struct Version {
    store_id: String,
    generation: i64,
    plan: String,
    revision: i64,
}

fn version(db: &Connection, workload: &str, scope: &str) -> crate::Result<Option<Version>> {
    Ok(db
        .query_row(
            "SELECT writer_meta.store_id,writer_meta.generation,spaces.plan_hash,spaces.revision
         FROM spaces CROSS JOIN writer_meta WHERE workload=? AND scope=? AND singleton=1",
            params![workload, scope],
            |row| {
                Ok(Version {
                    store_id: row.get(0)?,
                    generation: row.get(1)?,
                    plan: row.get(2)?,
                    revision: row.get(3)?,
                })
            },
        )
        .optional()?)
}

pub(crate) struct Demand {
    workload: String,
    scope: String,
    version: Version,
}

impl Demand {
    pub(super) fn current(
        db: &Connection,
        workload: &str,
        scope: &str,
    ) -> crate::Result<Option<Self>> {
        Ok(version(db, workload, scope)?.map(|version| Self {
            workload: workload.to_owned(),
            scope: scope.to_owned(),
            version,
        }))
    }

    pub(super) fn revision(&self) -> i64 {
        self.version.revision
    }

    pub(crate) fn load(self, path: &Path) -> crate::Result<Option<Candidate>> {
        self.load_with(path, || {})
    }

    pub(super) fn load_with(
        self,
        path: &Path,
        after_snapshot_open: impl FnOnce(),
    ) -> crate::Result<Option<Candidate>> {
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // An optional demand build should fall back promptly during a checkpoint.
        db.busy_timeout(Duration::from_millis(100))?;
        let tx = db.transaction()?;
        if !self.matches(&tx, &self.workload, &self.scope)? {
            return Ok(None);
        }
        after_snapshot_open();
        let mut root = PartitionImage::default();
        root.at(&self.workload, &self.scope, self.version.revision);
        let mut tables = Map::new();
        let mut count = 0;
        let mut bytes = 0usize;
        {
            let mut query = tx.prepare(
                "SELECT relation,row_key,body FROM rows WHERE workload=? AND scope=?
                 ORDER BY relation,row_key LIMIT ?",
            )?;
            let mut rows = query.query(params![self.workload, self.scope, MAX_DEMAND_ROWS + 1])?;
            while let Some(row) = rows.next()? {
                let table = row.get_ref(0)?.as_str().map_err(crate::Failure::internal)?;
                let key = row.get_ref(1)?.as_str().map_err(crate::Failure::internal)?;
                let body = row
                    .get_ref(2)?
                    .as_bytes()
                    .map_err(crate::Failure::internal)?;
                count += 1;
                bytes = bytes.saturating_add(table.len() + key.len() + body.len());
                if count > MAX_DEMAND_ROWS || bytes > MAX_DEMAND_BYTES {
                    return Ok(None);
                }
                let parsed = serde_json::from_slice::<Map<String, Value>>(body)?;
                root.loaded
                    .entry(table.into())
                    .or_default()
                    .write(key, Some(&parsed));
                let table = tables
                    .entry(table)
                    .or_insert_with(|| Value::Object(Map::new()));
                table
                    .as_object_mut()
                    .expect("snapshot table map")
                    .insert(key.into(), Value::Object(parsed));
            }
        }
        tx.commit()?;
        root.complete = true;
        root.touched = Some(Instant::now());
        Ok(Some(Candidate {
            demand: self,
            root,
            snapshot: Value::Object(tables),
        }))
    }

    fn matches(&self, db: &Connection, workload: &str, scope: &str) -> crate::Result<bool> {
        Ok(self.workload == workload
            && self.scope == scope
            && version(db, workload, scope)?.as_ref() == Some(&self.version))
    }
}

pub(crate) struct Candidate {
    demand: Demand,
    root: PartitionImage,
    snapshot: Value,
}

impl Candidate {
    pub(super) fn accept(
        self,
        db: &Connection,
        workload: &str,
        scope: &str,
    ) -> crate::Result<Option<(PartitionImage, Value)>> {
        if self.demand.matches(db, workload, scope)? {
            Ok(Some((self.root, self.snapshot)))
        } else {
            Ok(None)
        }
    }
}
