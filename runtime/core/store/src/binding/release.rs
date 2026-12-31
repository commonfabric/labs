//! A private SQLite generation for a release. Ordinary writes continue
//! against the published tables. Triggers remember affected identities
//! until the last writer turn drains them and publishes the catalog.

use super::*;
use crate::labels::LabelPosition;
use std::collections::VecDeque;

type Id = [u8; 32];

/// Unpublished layouts, bound to the candidate and the exact source tables.
pub struct ReleaseMigration {
    _lease: Arc<()>,
    plan: PlanHash,
    jobs: BTreeMap<RelationKey, Job>,
    scans: VecDeque<Scan>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct MigrationImage {
    relation: u32,
    layout: u32,
    payload: MigrationPayload,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum MigrationPayload {
    Digest(Id),
    Rows(Vec<Row>),
}

struct Job {
    replay: Option<Vec<Row>>,
    schema: Schema,
    sources: BTreeMap<RelationKey, Schema>,
    indexes: Vec<Index>,
}

#[derive(Clone)]
struct Scan {
    dest: RelationKey,
    source: RelationKey,
    after: Vec<u8>,
}

const STALE: Error = Error::Format("Stale release migration");

impl ReleaseMigration {
    /// Installs private indexes before copying any data. The layout number
    /// gives every attempt a fresh name, including after a process crash.
    pub fn begin(
        store: &mut Store,
        candidate: &ExecutablePlan,
        work: BTreeMap<RelationId, BTreeSet<RelationId>>,
    ) -> Result<Self> {
        let migration = store.write_batch(|w| {
            steps::Step::Begin(
                encode_executable(candidate)?,
                work.iter()
                    .map(|(id, inputs)| (id.0, inputs.iter().map(|i| i.0).collect()))
                    .collect(),
            )
            .record(w.db())?;
            Self::prepare(w, candidate, work)
        })?;
        store
            .release_jobs
            .entry(candidate.header.lineage)
            .or_default()
            .push(Arc::downgrade(&migration._lease));
        Ok(migration)
    }

    pub(super) fn prepare(
        w: &Writer<'_>,
        candidate: &ExecutablePlan,
        work: BTreeMap<RelationId, BTreeSet<RelationId>>,
    ) -> Result<Self> {
        let plan = executable_hash(candidate)?;
        let lineage = candidate.header.lineage;
        let mut schemas = Schema::derive(candidate).map_err(Error::Format)?;
        let mut jobs = BTreeMap::new();
        let mut scans = VecDeque::new();
        w.write_op(|db| {
            let mut catalog = w.catalog.clone();
            db.batch(
                "CREATE TABLE IF NOT EXISTS release_spares(
                lineage BLOB, relation INTEGER, generation INTEGER, schema BLOB NOT NULL,
                PRIMARY KEY(lineage,relation,generation)) WITHOUT ROWID",
            )?;
            for (relation, inputs) in work {
                let dest = RelationKey { lineage, relation };
                if catalog.aggregates.contains_key(&dest) || inputs.is_empty() {
                    return Err(Error::Format("Invalid release rewrite"));
                }
                let mut schema = schemas.remove(&relation).ok_or(STALE)?;
                schema.layout = catalog
                    .layouts
                    .last_key_value()
                    .map_or(Some(1), |(&n, _)| n.checked_add(1))
                    .ok_or(STALE)?;
                schema.generation = schema.layout;
                let table = schema.table(dest);
                stage_table(db, &mut catalog, candidate, dest, &schema)?;
                let mut sources = BTreeMap::new();
                for relation in inputs {
                    let source = RelationKey { lineage, relation };
                    let old = catalog.schema(source)?;
                    let name = old.table(source);
                    for (op, row) in [("INSERT", "NEW"), ("DELETE", "OLD"), ("UPDATE", "NEW")] {
                        db.batch(&format!(
                            "CREATE TRIGGER {table}_{name}_{op} AFTER {op} ON {name}
                             BEGIN INSERT INTO {table}_dirty VALUES ({row}.id)
                             ON CONFLICT DO NOTHING; END"
                        ))?;
                    }
                    sources.insert(source, old.clone());
                    scans.push_back(Scan {
                        dest,
                        source,
                        after: vec![],
                    });
                }
                let indexes = schema.indexes.keys().map(|s| index_id(s)).collect();
                jobs.insert(
                    dest,
                    Job {
                        replay: None,
                        schema,
                        sources,
                        indexes,
                    },
                );
            }
            w.installed.set(catalog).map_err(|_| STALE)
        })?;
        Ok(Self {
            _lease: Arc::new(()),
            plan,
            jobs,
            scans,
        })
    }

    // The signed cutover only names generations. Each scan or dirty
    // page already committed its transformed rows with a replay step.
    pub(crate) fn image(&self, db: &Database) -> Result<Vec<MigrationImage>> {
        self.jobs
            .iter()
            .map(|(key, job)| {
                Ok(MigrationImage {
                    payload: MigrationPayload::Digest(page_digest(db, job.schema.layout)?),
                    relation: key.relation.0,
                    layout: job.schema.layout,
                })
            })
            .collect()
    }

    pub(crate) fn from_image(
        writer: &Writer<'_>,
        plan: &ExecutablePlan,
        image: Vec<MigrationImage>,
    ) -> Result<Self> {
        let mut schemas = Schema::derive(plan).map_err(Error::Format)?;
        let mut jobs = BTreeMap::new();
        for entry in image {
            let replay = match entry.payload {
                MigrationPayload::Digest(digest)
                    if page_digest(writer.db(), entry.layout)? == digest =>
                {
                    None
                }
                MigrationPayload::Digest(_) => return Err(STALE),
                MigrationPayload::Rows(rows) => Some(rows),
            };
            let relation = RelationId(entry.relation);
            let mut schema = schemas.remove(&relation).ok_or(STALE)?;
            schema.layout = entry.layout;
            schema.generation = entry.layout;
            jobs.insert(
                RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                },
                Job {
                    replay,
                    schema,
                    sources: Default::default(),
                    indexes: vec![],
                },
            );
        }
        Ok(Self {
            _lease: Arc::new(()),
            plan: executable_hash(plan)?,
            jobs,
            scans: VecDeque::new(),
        })
    }

    /// Copies one primary-key page, or revisits a page changed by writers.
    /// A page over the frame ceiling leaves the stage where it was, so the
    /// caller can retry with a smaller limit. Discard it after other errors.
    pub fn turn(
        &mut self,
        store: &mut Store,
        limit: u32,
        mut transform: impl FnMut(RelationId, BTreeMap<RelationId, Row>, &[Index]) -> Result<Row>,
    ) -> Result<bool> {
        self.turn_with_labels(store, limit, |dest, sources, indexes, _| {
            transform(dest, sources, indexes)
        })
    }

    /// Commits new class numbers and their atoms with the page that uses them.
    pub fn turn_with_labels(
        &mut self,
        store: &mut Store,
        limit: u32,
        mut transform: impl FnMut(
            RelationId,
            BTreeMap<RelationId, Row>,
            &[Index],
            &mut Vec<(u32, commonfabric_core_kernel::FactoredLabel)>,
        ) -> Result<Row>,
    ) -> Result<bool> {
        let mut additions = Vec::new();
        if limit == 0 {
            return Err(STALE);
        }
        let limit = limit.min(1024);
        let scans = self.scans.clone();
        let result = store.write_batch(|w| {
            w.write_op(|db| {
                let (dest, ids) = if let Some(scan) = self.scans.front_mut() {
                    let src = &self.jobs[&scan.dest].sources[&scan.source];
                    if w.catalog.schema(scan.source)? != src {
                        return Err(STALE);
                    }
                    let name = src.table(scan.source);
                    let ids = db.query(
                        &format!("SELECT id FROM {name} WHERE id>? ORDER BY id LIMIT ?"),
                        params![scan.after, limit],
                        |r| r.get::<_, Id>(0),
                    )?;
                    let dest = scan.dest;
                    (dest, ids)
                } else {
                    let Some(page) = self.dirty(db, limit)? else {
                        return Ok(true);
                    };
                    page
                };
                let job = &self.jobs[&dest];
                let count = ids.len();
                let mut changes = Vec::new();
                let mut bytes = 0;
                for id in ids {
                    let mut sources = BTreeMap::new();
                    for &source in job.sources.keys() {
                        if let Some(row) = w.get(source, &id)? {
                            sources.insert(source.relation, row);
                        }
                    }
                    if sources.is_empty() {
                        changes.push((id, None));
                    } else {
                        if sources.len() != job.sources.len() {
                            return Err(Error::Format("Missing migration input"));
                        }
                        let sql = "SELECT class,position FROM label_deadlines
                             WHERE lineage=? AND relation=? AND row_id=?";
                        let deadlines =
                            db.query(sql, params![dest.lineage.0, dest.relation.0, id], |r| {
                                Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?))
                            })?;
                        let held: Vec<_> = sources
                            .get(&dest.relation)
                            .filter(|_| !deadlines.is_empty())
                            .map(|row| crate::labels::row_label_positions(row).collect())
                            .unwrap_or_default();
                        let row = transform(dest.relation, sources, &job.indexes, &mut additions)?;
                        for (class, position) in deadlines {
                            // A removed slot takes its binding along, unless a
                            // migration moved the label to another field.
                            let moved = || {
                                crate::labels::row_label_positions(&row).any(|(p, c)| {
                                    c == class
                                        && !matches!(p, LabelPosition::Visibility(_))
                                        && !held.contains(&(p, c))
                                })
                            };
                            let kept = job.sources.get(&dest).is_none_or(|previous| {
                                LabelPosition::kept(position, previous, &job.schema)
                            });
                            if !kept && !moved() {
                                continue;
                            }
                            let preserved =
                                crate::labels::row_label_positions(&row).any(|(p, c)| {
                                    c == class && (position == -1 || p.encode() == position)
                                });
                            if !preserved {
                                return Err(Error::Format(
                                    "Migration changed a timed label binding",
                                ));
                            }
                        }
                        if row.id != id {
                            return Err(STALE);
                        }
                        bytes += to_bytes(&row)?.len();
                        changes.push((id, Some(row)));
                    }
                    if bytes >= 4 * 1024 * 1024 {
                        break;
                    }
                }
                if let Some(scan) = self.scans.front_mut() {
                    if changes.len() == count && count < limit as usize {
                        self.scans.pop_front();
                    } else {
                        scan.after = changes.last().ok_or(STALE)?.0.to_vec();
                    }
                }
                if !changes.is_empty() {
                    apply_page(w, dest, job.schema.layout, &changes)?;
                    // Even a page that reuses every class can depend on a
                    // dictionary prefix allocated since the last page.
                    let dictionary = steps::Dictionary::append(w, &additions)?;
                    let step = steps::Step::LabeledPage(
                        dest.lineage.0,
                        dest.relation.0,
                        job.schema.layout,
                        changes,
                        dictionary,
                    );
                    step.record(db)?;
                }
                Ok(self.scans.is_empty() && self.dirty(db, 1)?.is_none())
            })
        });
        if result.is_err() {
            self.scans = scans;
        }
        result
    }

    fn dirty(&self, db: &Database, limit: u32) -> Result<Option<(RelationKey, Vec<Id>)>> {
        for (&key, job) in &self.jobs {
            let name = job.schema.table(key);
            let ids = db.query(
                &format!("SELECT id FROM {name}_dirty ORDER BY id LIMIT ?"),
                [limit],
                |r| r.get(0),
            )?;
            if !ids.is_empty() {
                return Ok(Some((key, ids)));
            }
        }
        Ok(None)
    }

    /// Runs inside the signed installation. Dropping the dirty tables also
    /// changes SQLite's schema cookie so open readers reload their catalogs.
    pub(super) fn publish(
        &self,
        db: &Database,
        catalog: &mut Catalog,
        plan: &ExecutablePlan,
    ) -> Result<()> {
        for (&key, job) in &self.jobs {
            if let Some(rows) = &job.replay {
                let schema = &job.schema;
                let name = schema.table(key);
                if let Some((existing, _)) = catalog.layouts.get(&schema.layout) {
                    if *existing != name || staged_rows(db, catalog, key, schema)? != *rows {
                        return Err(STALE);
                    }
                } else {
                    db.batch(
                        "CREATE TABLE IF NOT EXISTS release_spares(
                        lineage BLOB, relation INTEGER, generation INTEGER, schema BLOB NOT NULL,
                        PRIMARY KEY(lineage,relation,generation)) WITHOUT ROWID",
                    )?;
                    stage_table(db, catalog, plan, key, schema)?;
                    for row in rows {
                        rows::upsert(db, catalog, &name, &name, schema, row)?;
                    }
                }
            }
            if catalog
                .layouts
                .get(&job.schema.layout)
                .is_none_or(|(name, _)| *name != job.schema.table(key))
            {
                return Err(STALE);
            }
        }
        if executable_hash(plan)? != self.plan
            || !self.scans.is_empty()
            || self.dirty(db, 1)?.is_some()
        {
            return Err(STALE);
        }
        for job in self.jobs.values() {
            for (&key, schema) in &job.sources {
                if catalog.schema(key)? != schema {
                    return Err(STALE);
                }
            }
        }
        for (&key, job) in &self.jobs {
            let schema = &job.schema;
            let name = schema.table(key);
            db.execute(
                "DELETE FROM meta WHERE k=?",
                [format!("stage/{}", schema.layout)],
            )?;
            detach(db, &name)?;
            db.batch(&format!("DROP TABLE {name}_dirty"))?;
            if db.execute(
                "DELETE FROM release_spares WHERE lineage=? AND relation=? AND generation=?",
                params![key.lineage.0, key.relation.0, schema.generation],
            )? != 1
            {
                return Err(STALE);
            }
            // A staged generation changes the charge only at publication.
            let ids = db.query(
                "SELECT row_id FROM sender_rows WHERE lineage=? AND relation=?",
                params![key.lineage.0, key.relation.0],
                |r| r.get::<_, Id>(0),
            )?;
            for id in ids {
                let select = format!(
                    "SELECT {} FROM {name} WHERE id=?",
                    schema.value_columns().join(", ")
                );
                if let Some(raw) = rows::select_rows(db, &select, [id], schema)?.pop() {
                    let row = raw.decode(db, catalog, &name, schema)?;
                    sender::refresh(db, key, schema, &row)?;
                } else {
                    sender::remove(db, (key, id))?;
                }
            }
            // A staged generation starts holding files only at publication.
            for (layout, adding) in [(catalog.schemas.get(&key), false), (Some(schema), true)] {
                if let Some(layout) = layout.filter(|s| s.can_hold_files()) {
                    let table = layout.table(key);
                    let select =
                        format!("SELECT {} FROM {table}", layout.value_columns().join(", "));
                    for raw in rows::select_rows(db, &select, [], layout)? {
                        let row = raw.decode(db, catalog, &table, layout)?;
                        files::change(db, (!adding).then_some(&row), adding.then_some(&row))?;
                    }
                }
            }
            if let Some(old) = catalog.schemas.insert(key, schema.clone()) {
                crate::sequencer::forget_redefined_indexes(db, key, &old, schema)?;
                crate::labels::retire_bindings(db, key, &old, schema)?;
                spare(db, key, &old)?;
            }
            db.execute(
                "INSERT OR REPLACE INTO relation_schema VALUES(?,?,?)",
                params![key.lineage.0, key.relation.0, to_bytes(schema)?],
            )?;
        }
        Ok(())
    }
}

fn page_digest(db: &Database, layout: u32) -> Result<Id> {
    Ok(db
        .query(
            "SELECT v FROM meta WHERE k=?",
            [format!("stage/{layout}")],
            |r| r.get(0),
        )?
        .pop()
        .unwrap_or_default())
}

pub(super) fn apply_page(
    w: &Writer<'_>,
    key: RelationKey,
    layout: u32,
    changes: &[(Id, Option<Row>)],
) -> Result<()> {
    let db = w.db();
    let bytes = db
        .query(
            "SELECT schema FROM release_spares WHERE lineage=? AND relation=? AND generation=?",
            params![key.lineage.0, key.relation.0, layout],
            |r| r.get::<_, Vec<u8>>(0),
        )?
        .pop()
        .ok_or(STALE)?;
    let schema: Schema = from_bytes(&bytes)?;
    let name = schema.table(key);
    let prior = page_digest(db, layout)?;
    let digest = commonfabric_core_ir::bundle::content_hash(&to_bytes(&(prior, changes))?);
    db.execute(
        "INSERT OR REPLACE INTO meta VALUES(?,?)",
        params![format!("stage/{layout}"), digest],
    )?;
    for (id, row) in changes {
        match row {
            Some(row) if row.id == *id => rows::upsert(db, w.catalog, &name, &name, &schema, row)?,
            Some(_) => return Err(STALE),
            None => remove(db, w.catalog, &name, &schema, *id)?,
        }
        db.execute(&format!("DELETE FROM {name}_dirty WHERE id=?"), [id])?;
    }
    Ok(())
}

fn staged_rows(
    db: &Database,
    catalog: &Catalog,
    key: RelationKey,
    schema: &Schema,
) -> Result<Vec<Row>> {
    let name = schema.table(key);
    let select = format!(
        "SELECT {} FROM {name} ORDER BY id",
        schema.value_columns().join(", ")
    );
    rows::select_rows(db, &select, [], schema)?
        .into_iter()
        .map(|raw| raw.decode(db, catalog, &name, schema))
        .collect()
}

fn stage_table(
    db: &Database,
    catalog: &mut Catalog,
    candidate: &ExecutablePlan,
    dest: RelationKey,
    schema: &Schema,
) -> Result<()> {
    let table = schema.table(dest);
    let packed = schema
        .fields
        .iter()
        .filter_map(|(&field, def)| (!def.column).then_some((field, def.kind)))
        .collect();
    let layout = Layout::new(schema.layout, packed);
    db.execute(
        "INSERT INTO layouts VALUES (?,?,?)",
        params![schema.layout, table, to_bytes(&layout)?],
    )?;
    catalog
        .layouts
        .insert(schema.layout, (table.clone(), layout));
    spare(db, dest, schema)?;
    db.batch(&schema.create_table(&table))?;
    for ddl in schema.create_indexes(&table) {
        db.batch(&ddl)?;
    }
    rows::cover_windows(db, candidate, dest, schema)?;
    db.batch(&format!(
        "CREATE TABLE {table}_dirty(id BLOB PRIMARY KEY) WITHOUT ROWID"
    ))?;
    Ok(())
}

fn spare(db: &Database, key: RelationKey, schema: &Schema) -> Result<()> {
    db.execute(
        "INSERT INTO release_spares VALUES(?,?,?,?)",
        params![
            key.lineage.0,
            key.relation.0,
            schema.generation,
            to_bytes(schema)?
        ],
    )?;
    Ok(())
}

fn detach(db: &Database, name: &str) -> Result<()> {
    for trigger in db.query(
        "SELECT name FROM sqlite_schema WHERE type='trigger' AND name GLOB ?",
        [format!("{name}_r_*")],
        |r| r.get::<_, String>(0),
    )? {
        if !trigger
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(STALE);
        }
        db.batch(&format!("DROP TRIGGER {trigger}"))?;
    }
    Ok(())
}

fn remove(db: &Database, catalog: &Catalog, name: &str, schema: &Schema, id: Id) -> Result<()> {
    let select = format!(
        "SELECT {} FROM {name} WHERE id=?",
        schema.value_columns().join(", ")
    );
    if let Some(row) = rows::select_rows(db, &select, [id], schema)?.pop() {
        for hash in row.blob_hashes(catalog, name, schema)? {
            release_blob(db, &hash)?;
        }
        db.execute(&format!("DELETE FROM {name} WHERE id=?"), [id])?;
    }
    Ok(())
}

impl Store {
    /// Detects changes such as promoting a packed column for a new query. A
    /// relation without a table does not count.
    pub fn changed_release_layouts(&self, candidate: &ExecutablePlan) -> Result<Vec<RelationId>> {
        let mut changed = Vec::new();
        for (relation, mut schema) in Schema::derive(candidate).map_err(Error::Format)? {
            if let Some(prior) = self.table(candidate, relation) {
                schema.generation = prior.generation;
                schema.layout = prior.layout;
                if &schema != prior {
                    changed.push(relation);
                }
            }
        }
        Ok(changed)
    }

    fn table(&self, plan: &ExecutablePlan, relation: RelationId) -> Option<&Schema> {
        self.catalog.schemas.get(&RelationKey {
            lineage: plan.header.lineage,
            relation,
        })
    }

    /// The relations of a plan whose stored tables cannot take each row of an
    /// instance that runs it. Such a table lacks a field of the plan, or has
    /// another type for one.
    pub fn unfit_tables(&self, plan: &ExecutablePlan) -> Result<Vec<RelationId>> {
        let mut unfit = Vec::new();
        for (relation, schema) in Schema::derive(plan).map_err(Error::Format)? {
            if let Some(table) = self.table(plan, relation) {
                let held = schema.fields.iter().all(|(id, field)| {
                    let stored = table.fields.get(id);
                    stored.is_some_and(|s| s.path == field.path && s.keeps_values(field))
                });
                if !held {
                    unfit.push(relation);
                }
            }
        }
        Ok(unfit)
    }

    /// Reports whether a save can give the stored tables the layout of a plan
    /// without a migration. The comparison with the plan that an instance runs
    /// does not show this, because the tables can follow another plan.
    pub fn layout_fits(&self, plan: &ExecutablePlan) -> Result<bool> {
        for (relation, schema) in Schema::derive(plan).map_err(Error::Format)? {
            let Some(previous) = self.table(plan, relation) else {
                continue;
            };
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            if (check_retained_fields(previous, &schema, true).is_err()
                || columns::lacks_default(plan, relation, previous, &schema))
                && !self.read(|s| s.relation_is_empty(key))?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reclaims a bounded page of a retired or abandoned generation. Run
    /// between attempts for this lineage, never on the opening path.
    pub fn reclaim_release(&mut self, lineage: LineageId, limit: u32) -> Result<bool> {
        if limit == 0 {
            return Err(STALE);
        }
        if let Some(jobs) = self.release_jobs.get_mut(&lineage) {
            jobs.retain(|job| job.strong_count() > 0);
            if !jobs.is_empty() {
                return Ok(false);
            }
        }
        if self
            .db
            .query(
                "SELECT 1 FROM sqlite_schema WHERE name='release_spares'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
            || self
                .db
                .query(
                    "SELECT 1 FROM release_spares WHERE lineage=? LIMIT 1",
                    [lineage.0],
                    |_| Ok(()),
                )?
                .is_empty()
        {
            return Ok(false);
        }
        // Deleting a row can rebalance every secondary index. SQLite
        // rolls the page back at its WAL bound, so retry from the same IDs.
        let mut rows = limit;
        loop {
            match self.write(|w| {
                let changed = reclaim_page(w, lineage, rows)?;
                if changed {
                    steps::Step::Reclaim(lineage.0, rows).record(w.db())?;
                }
                Ok(changed)
            }) {
                Err(Error::WalBudgetExceeded) if rows > 1 => rows /= 2,
                result => return result,
            }
        }
    }
}

pub(super) fn reclaim_page(w: &Writer<'_>, lineage: LineageId, limit: u32) -> Result<bool> {
    w.write_op(|db| {
        // Detach abandoned stages before deleting their former inputs.
        // Otherwise cleanup itself would generate a dirty ID per row.
        let sql = "SELECT relation,schema FROM release_spares
                   WHERE lineage=? ORDER BY generation DESC LIMIT 1";
        let Some((relation, bytes)) = db
            .query(sql, [lineage.0], |r| {
                Ok((RelationId(r.get(0)?), r.get::<_, Vec<u8>>(1)?))
            })?
            .pop()
        else {
            return Ok(false);
        };
        let key = RelationKey { lineage, relation };
        let schema: Schema = from_bytes(&bytes)?;
        if w.catalog
            .schemas
            .get(&key)
            .is_some_and(|live| live.generation == schema.generation)
        {
            return Err(STALE);
        }
        let name = schema.table(key);
        let dirty = format!("{name}_dirty");
        if !db
            .query(
                "SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?",
                [&dirty],
                |_| Ok(()),
            )?
            .is_empty()
        {
            db.execute(
                "DELETE FROM meta WHERE k=?",
                [format!("stage/{}", schema.layout)],
            )?;
            detach(db, &name)?;
            // A crash can leave an arbitrary number of concurrent writes
            // tracked. Reclaim their IDs under the same budget as row data.
            let sql = format!(
                "DELETE FROM {dirty} WHERE id IN
                             (SELECT id FROM {dirty} ORDER BY id LIMIT ?)"
            );
            if db.execute(&sql, [limit])? == limit as usize {
                return Ok(true);
            }
            db.batch(&format!("DROP TABLE {dirty}"))?;
            return Ok(true);
        }
        let sql = format!("SELECT id FROM {name} ORDER BY id LIMIT ?");
        let ids = db.query(&sql, [limit], |r| r.get::<_, Id>(0))?;
        for &id in &ids {
            remove(db, w.catalog, &name, &schema, id)?;
        }
        if ids.len() < limit as usize {
            db.batch(&format!("DROP TABLE {name}"))?;
            db.execute(
                "DELETE FROM release_spares WHERE lineage=? AND relation=? AND generation=?",
                params![lineage.0, relation.0, schema.generation],
            )?;
            db.execute("DELETE FROM layouts WHERE relation=?", [&name])?;
            let mut catalog = w.catalog.clone();
            catalog.layouts.retain(|_, (table, _)| table != &name);
            w.installed.set(catalog).map_err(|_| STALE)?;
        }
        Ok(true)
    })
}

#[test]
fn format_six_images_distinguish_rows_from_page_digests() -> Result<()> {
    let row = Row {
        id: [3; 32],
        owner: [4; 32],
        issuer: None,
        partition: 0,
        labels: Default::default(),
        expiry: None,
        version: 1,
        occurrence: None,
        fields: [(1, crate::schema::Value::Int(2))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: [(crate::schema::Index::Owner, 0)].into(),
    };
    let legacy = to_bytes(&(1u32, 2u32, vec![row; 32]))?;
    let image: MigrationImage = from_bytes(&legacy)?;
    assert!(matches!(&image.payload, MigrationPayload::Rows(rows) if rows.len() == 32));
    assert_eq!(to_bytes(&image)?, legacy);
    let digest = to_bytes(&(1u32, 2u32, [9u8; 32]))?;
    let image: MigrationImage = from_bytes(&digest)?;
    assert!(matches!(image.payload, MigrationPayload::Digest(id) if id == [9;32]));
    Ok(())
}
