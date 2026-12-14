//! Maintains exact grouped partials inside the source writer's transaction.

use super::*;
use crate::schema::{
    Column, Value, index_name,
    key::{self, Kind},
    table,
};

/// A grouped count or sum. The index covers the group and summand labels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Definition {
    pub target: RelationKey,
    pub source: RelationKey,
    pub index: u32,
    pub grouping: u32,
    pub summand: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Part {
    pub group: Vec<u8>,
    pub class: u32,
    pub integrity: u32,
    pub count: i64,
    pub value: i64,
}

fn name(key: RelationKey) -> String {
    format!("derived_{}", &table(key)[2..])
}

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

const OVERFLOW: Error = Error::Format("Aggregate exceeds its integer or decimal bound");

fn decode(bytes: Vec<u8>) -> Result<i64> {
    let Value::Int(n) = Kind::Int.load(&bytes)? else {
        unreachable!()
    };
    Ok(n)
}

impl Definition {
    fn contribution(&self, schema: &Schema, row: &Row) -> Result<Part> {
        if row.partition != 0 {
            return Err(Error::Format("Aggregate needs a space source"));
        }
        let class = *row
            .visibility
            .get(&Index::Declared(self.index))
            .ok_or(Error::Format("Missing contribution class"))?;
        let kind = schema
            .fields
            .get(&self.grouping)
            .ok_or(Error::Format("Unknown grouping field"))?
            .kind;
        let group = key::encode(kind, row.fields.get(&self.grouping), false)?;
        let value = match self.summand {
            None => 1,
            Some(field) => match row.fields.get(&field) {
                Some(Value::Int(n) | Value::Decimal { coefficient: n, .. }) => *n,
                _ => {
                    return Err(Error::Format(
                        "Incremental sum requires a bounded integer or decimal",
                    ));
                }
            },
        };
        Ok(Part {
            group,
            class,
            integrity: row.labels.integrity,
            count: 1,
            value,
        })
    }

    fn apply(&self, db: &Database, part: &Part, add: bool) -> Result<()> {
        // A separate class total keeps the ranking independent of the number
        // of integrity records. The labeled result always uses the partials.
        for (table, integrity) in [
            (name(self.target), part.integrity),
            (format!("{}_totals", name(self.target)), 0),
        ] {
            let key = params![part.group, part.class, integrity];
            let previous = db
                .query(
                    &format!("SELECT n,v_1 FROM {table} WHERE grp=? AND conf=? AND integ=?"),
                    key,
                    |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)),
                )?
                .pop();
            let (count, value) = match previous {
                Some((n, raw)) => (n, decode(raw)?),
                None if add => (0, 0),
                None => return Err(Error::MissingContribution(self.target)),
            };
            let (n, v) = if add {
                (
                    count.checked_add(1).ok_or(OVERFLOW)?,
                    value.checked_add(part.value).ok_or(OVERFLOW)?,
                )
            } else {
                (count - 1, value.checked_sub(part.value).ok_or(OVERFLOW)?)
            };
            if n == 0 {
                if v != 0 {
                    return Err(Error::MissingContribution(self.target));
                }
                db.execute(
                    &format!("DELETE FROM {table} WHERE grp=? AND conf=? AND integ=?"),
                    key,
                )?;
            } else {
                db.execute(
                    &format!("INSERT OR REPLACE INTO {table} VALUES (?,?,?,?,?)"),
                    params![
                        part.group,
                        part.class,
                        integrity,
                        n,
                        Kind::Int.store(&Value::Int(v))?
                    ],
                )?;
            }
        }
        Ok(())
    }

    fn rebuild(&self, db: &Database, catalog: &Catalog) -> Result<()> {
        let table = name(self.target);
        db.batch(&format!("DELETE FROM {table}; DELETE FROM {table}_totals;"))?;
        let snapshot = Snapshot {
            db,
            catalog,
            observe: None,
        };
        for row in snapshot.scan_relation(self.source)? {
            self.apply(
                db,
                &self.contribution(catalog.schema(self.source)?, &row)?,
                true,
            )?;
        }
        Ok(())
    }
}

/// Only direct column reads can use an index's contribution class.
pub fn projected_field(
    plan: &ExecutablePlan,
    function: commonfabric_core_ir::plan::FunctionId,
) -> Option<commonfabric_core_ir::plan::FieldId> {
    use commonfabric_core_ir::plan::{Exit, Instruction, Operation, ValueId};
    let body = &plan.functions.get(function.0 as usize)?.body;
    let [
        Instruction {
            operation:
                Operation::RowGet {
                    row: ValueId(0),
                    field,
                },
            ..
        },
    ] = body.instructions.as_slice()
    else {
        return None;
    };
    matches!(
        body.exit,
        Exit::Return {
            value: Some(ValueId(1))
        }
    )
    .then_some(*field)
}

impl Definition {
    /// Other source queries stay on the recomputing evaluator.
    pub(super) fn declared(plan: &ExecutablePlan, target: RelationId) -> Option<Self> {
        use commonfabric_core_ir::plan::*;
        let output = plan.relations.get(&target)?;
        let RelationSource::Derived {
            query,
            kind: DerivedKind::Grouped,
            key: fields,
        } = &output.source
        else {
            return None;
        };
        let query = plan.queries.get(query)?;
        let [scan, group] = query.nodes.as_slice() else {
            return None;
        };
        let Operator::Scan { relation } = scan.operator else {
            return None;
        };
        let Operator::Group {
            key, aggregates, ..
        } = &group.operator
        else {
            return None;
        };
        let source = plan.relations.get(&relation)?;
        if !query.parameters.is_empty()
            || query.viewer_dependent
            || query.output.node.0 != 1
            || source.scope != Scope::PerSpace
            || output.scope != Scope::PerSpace
            || aggregates.len() != 1
            || fields.len() != 1
            || aggregates.contains_key(&fields[0])
        {
            return None;
        }
        let grouping = projected_field(plan, *key)?;
        let (_, aggregate) = aggregates.first_key_value()?;
        if aggregate.predicate.is_some() {
            return None;
        }
        let summand = match (&aggregate.kind, aggregate.value) {
            (AggregateKind::Count, None) => None,
            (AggregateKind::Sum, Some(function)) => {
                let field = projected_field(plan, function)?;
                let ty = &source.fields.get(&field)?.ty;
                if ty.optional
                    || !matches!(
                        plan.types.get(ty.ty.0 as usize)?,
                        TypeDef::Int | TypeDef::Decimal { .. }
                    )
                {
                    return None;
                }
                Some(field)
            }
            _ => return None,
        };
        let index = source.indexes.iter().find_map(|(&id, index)| {
            let IndexDef::Ordered { keys } = index else {
                return None;
            };
            let columns = keys
                .iter()
                .filter_map(|key| match key.column {
                    OrderColumn::Field { field } => Some(field),
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            (columns == std::iter::once(grouping).chain(summand).collect()).then_some(id)
        })?;
        let lineage = plan.header.lineage;
        Some(Self {
            source: RelationKey { lineage, relation },
            target: RelationKey {
                lineage,
                relation: target,
            },
            index: index.0,
            grouping: grouping.0,
            summand: summand.map(|f| f.0),
        })
    }

    pub(super) fn install(self, db: &Database, catalog: &Catalog) -> Result<()> {
        let def = self;
        let schema = catalog.schema(def.source)?;
        let access = schema
            .indexes
            .get(&index_name(Index::Declared(def.index)))
            .ok_or(Error::Format("Unknown contribution index"))?;
        if def.source.lineage != def.target.lineage
            || def.source == def.target
            || [Some(def.grouping), def.summand]
                .into_iter()
                .flatten()
                .any(|f| {
                    !access.keys.iter().any(|(c, _)| *c == Column::Field(f))
                        || schema.fields[&f].path.is_some()
                })
            || def
                .summand
                .is_some_and(|f| !matches!(schema.fields[&f].kind, Kind::Int | Kind::Decimal(_)))
        {
            return Err(Error::Format(
                "Invalid aggregate source or contribution key",
            ));
        }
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
        let target = name(def.target);
        for table in [target.clone(), format!("{target}_totals")] {
            db.batch(&format!(
                "CREATE TABLE {table} (
                        grp BLOB NOT NULL, conf INTEGER NOT NULL, integ INTEGER NOT NULL,
                        n INTEGER NOT NULL CHECK(n>0), v_1 BLOB NOT NULL,
                        PRIMARY KEY(grp,conf,integ)) WITHOUT ROWID;
                    CREATE INDEX {table}_x1 ON {table}(conf,v_1 DESC,grp);"
            ))?;
        }
        def.rebuild(db, catalog)
    }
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
        self.transact(|db, catalog| def.install(db, catalog))?;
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

impl Catalog {
    fn definition(&self, target: RelationKey) -> Result<Definition> {
        self.aggregates
            .values()
            .flatten()
            .find(|d| d.target == target)
            .copied()
            .ok_or(Error::Format("Unknown aggregate"))
    }
}

impl Writer<'_> {
    pub(super) fn update_aggregates(
        &self,
        source: RelationKey,
        before: Option<&Row>,
        after: Option<&Row>,
    ) -> Result<()> {
        let schema = self.catalog.schema(source)?;
        for def in &self.catalog.aggregates[&source] {
            let project = |row: &Row| def.contribution(schema, row);
            let old = before.map(project).transpose()?;
            let new = after.map(project).transpose()?;
            if old != new {
                if let Some(part) = old {
                    def.apply(self.db, &part, false)?;
                }
                if let Some(part) = new {
                    def.apply(self.db, &part, true)?;
                }
            }
        }
        Ok(())
    }
}

impl Snapshot<'_> {
    /// Stored partials include contributions until physical removal. A clock
    /// sensitive read falls back while the source has expiring contributors.
    pub fn aggregate_has_expiries(&self, target: RelationKey) -> Result<bool> {
        let source = self.catalog.definition(target)?.source;
        let table = self.catalog.schema(source)?.table(source);
        let sql = format!(
            "SELECT 1 FROM {table} INDEXED BY {table}_exp WHERE expiry IS NOT NULL LIMIT 1"
        );
        Ok(!self.db.query(&sql, [], |_| Ok(()))?.is_empty())
    }

    /// Reads integrity multiplicities only for classes the caller cleared.
    pub fn partials(&self, target: RelationKey, group: &[u8], class: u32) -> Result<Vec<Part>> {
        self.db
            .query(
                &format!(
                    "SELECT integ,n,v_1 FROM {} WHERE grp=? AND conf=?",
                    name(target)
                ),
                params![group, class],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
            .into_iter()
            .map(|(integrity, count, value)| {
                Ok(Part {
                    group: group.to_vec(),
                    class,
                    integrity,
                    count,
                    value: decode(value)?,
                })
            })
            .collect()
    }

    /// Returns the next class total in decreasing order, breaking ties by group.
    pub fn next_group(
        &self,
        target: RelationKey,
        class: u32,
        after: Option<&(i64, Vec<u8>)>,
    ) -> Result<Option<(i64, Vec<u8>)>> {
        let table = format!("{}_totals", name(target));
        let sql = |range: &str| {
            format!(
                "SELECT v_1,grp FROM {table} WHERE conf=? {range} ORDER BY v_1 DESC,grp LIMIT 1"
            )
        };
        let read = |r: &rusqlite::Row<'_>| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?));
        let row = if let Some((value, group)) = after {
            let value = Kind::Int.store(&Value::Int(*value))?;
            let equal = self
                .db
                .query(
                    &sql("AND v_1=? AND grp>?"),
                    params![class, value, group],
                    read,
                )?
                .pop();
            if equal.is_some() {
                equal
            } else {
                self.db
                    .query(&sql("AND v_1<?"), params![class, value], read)?
                    .pop()
            }
        } else {
            self.db.query(&sql(""), [class], read)?.pop()
        };
        row.map(|(raw, group)| Ok((decode(raw)?, group)))
            .transpose()
    }

    /// Resolves a declared count at the same snapshot as the source.
    pub fn grouped_count(
        &self,
        source: RelationKey,
        index: u32,
        grouping: u32,
    ) -> Option<RelationKey> {
        self.catalog
            .aggregates
            .get(&source)?
            .iter()
            .find(|d| d.index == index && d.grouping == grouping && d.summand.is_none())
            .map(|d| d.target)
    }
}

/// Decodes one integer grouping key for a source index seek.
pub fn integer_group(mut group: &[u8]) -> Result<i64> {
    let bytes = key::take_ordered(&mut group, false)?.ok_or(Error::Format("Missing group key"))?;
    if !group.is_empty() {
        return Err(Error::Format("Trailing group key"));
    }
    decode(bytes)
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
    use crate::park::fault;
    use commonfabric_core_ir::plan::{
        Direction, FieldId, IndexDef, OrderColumn, OrderKey, SearchIndexId,
    };
    use std::{
        io::{BufRead, BufReader},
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
                    "binding::aggregate::tests::aggregate_child",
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
