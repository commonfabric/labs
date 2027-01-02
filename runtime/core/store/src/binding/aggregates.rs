//! Installs grouped partials in a store, and notices what other connections to
//! its file changed.

#![forbid(unsafe_code)]

use std::sync::atomic::Ordering;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use rusqlite::params;

use crate::{
    schema::RelationKey,
    tables::{
        Catalog,
        aggregate::{Combined, Definition},
    },
};

use super::{Result, Store, connection::Database};

pub(super) fn load(db: &Database, catalog: &mut Catalog) -> Result<()> {
    for def in db.query(
        "SELECT lineage,target,source,idx,grouping,summand FROM aggregate_defs",
        [],
        |r| {
            let lineage = LineageId(r.get(0)?);
            Ok(Definition {
                target: RelationKey {
                    lineage,
                    relation: RelationId(r.get(1)?),
                },
                source: RelationKey {
                    lineage,
                    relation: RelationId(r.get(2)?),
                },
                index: r.get(3)?,
                grouping: r.get(4)?,
                summand: r.get(5)?,
            })
        },
    )? {
        catalog.aggregates.entry(def.source).or_default().push(def);
    }
    Ok(())
}

pub(super) fn install(def: Definition, db: &Database, catalog: &Catalog) -> Result<()> {
    def.create(db, catalog)?;
    db.execute(
        "INSERT INTO aggregate_defs VALUES (?,?,?,?,?,?)",
        params![
            def.source.lineage.0,
            def.target.relation.0,
            def.source.relation.0,
            def.index,
            def.grouping,
            def.summand
        ],
    )?;
    Ok(())
}

impl Store {
    /// Installs a declared, class-led aggregate and initializes its partials.
    pub fn install_aggregate(&mut self, def: Definition) -> Result<()> {
        if self
            .catalog
            .aggregates
            .get(&def.source)
            .is_some_and(|defs| defs.contains(&def))
        {
            return Ok(());
        }
        self.transact(|db, catalog| install(def, db, catalog))?;
        self.catalog
            .aggregates
            .entry(def.source)
            .or_default()
            .push(def);
        Ok(())
    }

    /// Restores the last committed source after a failed removal.
    pub fn rebuild_aggregate(&mut self, target: RelationKey) -> Result<()> {
        let def = self.catalog.definition(target)?;
        self.transact(|db, catalog| def.rebuild(db, catalog))
    }
}

impl Combined {
    /// A reader's data version includes local commits. The writer's
    /// excludes them, so a change on the writer invalidates even prefixes
    /// whose table heads agree. `BEGIN IMMEDIATE` excludes another writer
    /// between this observation and the local write.
    pub(super) fn check_external(&self, db: &Database) -> Result<()> {
        // Until the first reader opens there are no shared orders or
        // label prefixes to validate. Ingress reservations need no reads.
        if db.memory || self.next_reader.load(Ordering::Relaxed) == 0 {
            return Ok(());
        }
        if let Some(data) = db.writer_data.borrow().as_ref()
            && db.unchanged_since(**data)?
        {
            return Ok(());
        }
        // The local dirty keys cannot describe another connection's writes.
        // Without a change set, finish() discards every shared order.
        db.changed_groups.take();
        self.external.store(self.epoch(), Ordering::Release);
        db.writer_data.take();
        db.writer_mark()?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[allow(dead_code)]
#[expect(
    clippy::duplicate_mod,
    reason = "The crash suite keeps its shared fixture private"
)]
#[path = "../../tests/crash/fixture.rs"]
mod fixture;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{
        binding::{Error, Reader},
        park::fault,
        schema::{Index, Value},
        tables::aggregate::name,
    };
    use commonfabric_core_ir::plan::{
        Direction, FieldId, IndexDef, OrderColumn, OrderKey, SearchIndexId,
    };
    use std::{
        io::{BufRead, BufReader},
        path::Path,
        process::{Command, Stdio},
    };

    const DEF: Definition = Definition {
        source: fixture::RELATION,
        target: RelationKey {
            relation: RelationId(2),
            ..fixture::RELATION
        },
        index: 1,
        grouping: 1,
        summand: None,
    };

    fn setup(path: &Path) -> Store {
        let mut plan = fixture::plan();
        plan.relations
            .get_mut(&DEF.source.relation)
            .unwrap()
            .indexes
            .insert(
                SearchIndexId(1),
                IndexDef::Ordered {
                    keys: vec![OrderKey {
                        column: OrderColumn::Field { field: FieldId(1) },
                        direction: Direction::Ascending,
                    }],
                },
            );
        let mut store = Store::open(path).unwrap();
        store.install_plan(&plan).unwrap();
        store.install_aggregate(DEF).unwrap();
        insert(&mut store, 1);
        store
    }

    fn insert(store: &mut Store, id: u64) {
        let mut row = fixture::row(id, 0);
        row.visibility.insert(Index::Declared(1), 0);
        row.fields.insert(1, Value::Int(7));
        store.write(|w| w.upsert(DEF.source, &row)).unwrap();
    }

    fn assert_rebuild(store: &mut Store, expected: i64) {
        let read = |store: &Store| {
            store
                .reader()
                .unwrap()
                .read(|s| {
                    let (total, key) = s.next_group(DEF.target, 0, None)?.unwrap();
                    assert_eq!(total, expected);
                    assert_eq!(s.scan_relation(DEF.source)?.len() as i64, total);
                    s.partials(DEF.target, &key, 0)
                })
                .unwrap()
        };
        let prior = read(store);
        assert_eq!(prior[0].count, expected);
        store.rebuild_aggregate(DEF.target).unwrap();
        assert_eq!(prior, read(store));
    }

    #[test]
    fn combined_order_uses_one_cache_entry_per_class_set() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(&dir.path().join("rows"));
        let mut reader = store.reader().unwrap();
        let original = reader
            .read(|s| s.combined_groups(DEF.target, &[1, 0, 0], 1, true))
            .unwrap()
            .unwrap();
        assert_eq!(original.len(), 1);
        assert_eq!(
            reader
                .read(|s| s.combined_groups(DEF.target, &[0, 1], 1, false))
                .unwrap(),
            Some(original)
        );
        store
            .write(|w| w.delete(DEF.source, &fixture::id(1)))
            .unwrap();
        assert_eq!(
            reader
                .read(|s| s.combined_groups(DEF.target, &[1, 0], 1, false))
                .unwrap(),
            Some(vec![])
        );
    }

    #[test]
    fn an_external_commit_retires_the_shared_group_order() {
        for local_write in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("groups");
            let mut store = setup(&path);
            let mut reader = store.reader().unwrap();
            let groups = |reader: &mut Reader| {
                reader
                    .read(|s| s.combined_groups(DEF.target, &[0], 1, true))
                    .unwrap()
                    .unwrap()
            };
            assert_eq!(groups(&mut reader).len(), 1);
            let sql = format!("DELETE FROM {}_totals", name(DEF.target));
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute(&sql, [])
                .unwrap();
            if local_write {
                store.write(|_| Ok(())).unwrap();
            }
            assert!(groups(&mut reader).is_empty());
            assert!(groups(&mut store.reader().unwrap()).is_empty());
        }
    }

    #[test]
    fn missing_contribution_faults_and_restores_the_committed_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(&dir.path().join("rows"));
        store
            .write(|writer| {
                writer.write_op(|db| db.batch(&format!("DELETE FROM {}", name(DEF.target))))
            })
            .unwrap();
        assert!(matches!(
            store.write(|w| w.delete(DEF.source, &fixture::id(1))),
            Err(Error::MissingContribution(_))
        ));
        assert_rebuild(&mut store, 1);
    }

    #[test]
    fn source_and_partial_recover_on_the_same_side_of_commit() {
        for (point, count) in [
            ("before batch commit", 1),
            ("during WAL write", 1),
            ("during WAL sync", 2),
            ("after aggregate commit", 2),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("rows");
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "binding::aggregates::tests::aggregate_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("CF_STORE_CRASH_POINT", point)
                .env("CF_AGGREGATE_PATH", &path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let ready = BufReader::new(child.stdout.take().unwrap())
                .lines()
                .any(|line| line.unwrap().ends_with(fault::READY));
            if !ready {
                panic!("child missed {point}: {}", child.wait().unwrap());
            }
            child.kill().unwrap();
            child.wait().unwrap();
            assert_rebuild(&mut Store::open(&path).unwrap(), count);
        }
    }

    #[test]
    #[ignore = "child entry point for process-kill recovery"]
    fn aggregate_child() {
        let Some(path) = std::env::var_os("CF_AGGREGATE_PATH") else {
            return;
        };
        let mut store = setup(Path::new(&path));
        fault::arm();
        insert(&mut store, 2);
        fault::crash("after aggregate commit");
    }
}
