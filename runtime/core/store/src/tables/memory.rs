//! Tables in the memory of one process, such as a page in a browser. They have no
//! file or log, and end with their owner.

use super::{Catalog, Connection, Error, Result, Row, Tables, aggregate, rows};
use crate::schema::{RelationKey, Schema};
use commonfabric_core_ir::plan::{ExecutablePlan, LineageId};

/// The tables of some plans, each under a name that its owner chose.
pub struct Memory {
    db: Connection,
    catalog: Catalog,
}

impl Memory {
    pub fn new() -> Result<Self> {
        let db = Connection::in_memory()?;
        db.batch(crate::schema::BLOBS)?;
        Ok(Self {
            db,
            catalog: Catalog::default(),
        })
    }

    /// Makes the tables of `plan`. `name` stands for this plan in one space, and
    /// has the place of the lineage in the keys of its relations. Does nothing if
    /// they are there already.
    pub fn install(&mut self, name: LineageId, plan: &ExecutablePlan) -> Result<()> {
        let key = |relation| RelationKey {
            lineage: name,
            relation,
        };
        let schemas = Schema::derive(plan).map_err(Error::Format)?;
        if schemas
            .keys()
            .all(|&id| self.catalog.schemas.contains_key(&key(id)))
        {
            return Ok(());
        }
        let last = self.catalog.layouts.last_key_value();
        let mut layout = last.map_or(0, |(&id, _)| id);
        let mut added = Catalog::default();
        self.whole(|db| {
            for (id, mut schema) in schemas {
                layout += 1;
                schema.layout = layout;
                let table = schema.table(key(id));
                db.create(&schema, &table)?;
                rows::cover_windows(db, plan, key(id), &schema)?;
                added.layouts.insert(layout, (table, schema.packed()));
                added.schemas.insert(key(id), schema);
            }
            for &target in plan.relations.keys() {
                let Some(mut def) = aggregate::Definition::declared(plan, target) else {
                    continue;
                };
                def.source.lineage = name;
                def.target.lineage = name;
                def.create(db, &added)?;
                added.aggregates.entry(def.source).or_default().push(def);
            }
            Ok(())
        })?;
        self.catalog.schemas.append(&mut added.schemas);
        self.catalog.layouts.append(&mut added.layouts);
        self.catalog.aggregates.append(&mut added.aggregates);
        Ok(())
    }

    /// Adds a row, or replaces the one with the same identifier.
    pub fn put(&self, relation: RelationKey, row: &Row) -> Result<()> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        self.whole(|db| {
            if self.catalog.aggregates.contains_key(&relation) {
                let prior = self.read().get(relation, &row.id)?;
                self.catalog
                    .update_aggregates(db, relation, prior.as_ref(), Some(row))?;
            }
            rows::upsert(db, &self.catalog, &table, &table, schema, row)
        })
    }

    /// Takes a row out. Returns whether it was there.
    pub fn remove(&self, relation: RelationKey, id: &[u8; 32]) -> Result<bool> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        self.whole(|db| {
            let Some(prior) = rows::previous_row(db, &table, id, schema)? else {
                return Ok(false);
            };
            let hashes = prior.blob_hashes(&self.catalog, &table, schema)?;
            if self.catalog.aggregates.contains_key(&relation) {
                let prior = prior.decode(db, &self.catalog, &table, schema)?;
                self.catalog
                    .update_aggregates(db, relation, Some(&prior), None)?;
            }
            db.execute(&format!("DELETE FROM {table} WHERE id = ?"), [id])?;
            for hash in hashes {
                rows::release_blob(db, &hash)?;
            }
            Ok(true)
        })
    }

    pub fn read(&self) -> Tables<'_> {
        Tables::new(&self.db, &self.catalog)
    }

    /// Makes all changes of `change`, or none of them if it fails.
    fn whole<T>(&self, change: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.db.batch("SAVEPOINT whole")?;
        let result = change(&self.db);
        if result.is_err() {
            self.db.batch("ROLLBACK TO whole")?;
        }
        self.db.batch("RELEASE whole")?;
        result
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::collections::BTreeMap;

    use commonfabric_core_ir::plan::*;

    use super::*;
    use crate::{
        schema::{Index, Value},
        tables::{RowLabels, Window},
    };

    const PAGE: LineageId = LineageId([7; 32]);
    const TEXT: u32 = 1;
    const COUNT: u32 = 2;
    const BY_COUNT: SearchIndexId = SearchIndexId(3);

    fn relation(name: LineageId) -> RelationKey {
        RelationKey {
            lineage: name,
            relation: RelationId(1),
        }
    }

    /// A list of texts and numbers with an index on the numbers.
    fn plan() -> ExecutablePlan {
        let field = |ty| FieldDef {
            ty: FieldType {
                ty: TypeId(ty),
                optional: true,
                requires_integrity: None,
            },
            nested_path: None,
            storage: StorageClass::Column,
            default: None,
            floor: None,
            write_ceiling: None,
        };
        let fields = BTreeMap::from([(FieldId(TEXT), field(0)), (FieldId(COUNT), field(1))]);
        let types = fields.iter().map(|(&id, field)| (id, field.ty.clone()));
        let row = TypeDef::Row {
            fields: types.collect(),
        };
        let key = OrderKey {
            column: OrderColumn::Field {
                field: FieldId(COUNT),
            },
            direction: Direction::Ascending,
        };
        let list = RelationDef {
            row_type: TypeId(2),
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields,
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: BTreeMap::from([(BY_COUNT, IndexDef::Ordered { keys: vec![key] })]),
            source: RelationSource::Stored,
        };
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: LineageId([1; 32]),
            },
            types: vec![TypeDef::String, TypeDef::Int, row],
            relations: BTreeMap::from([(RelationId(1), list)]),
            inputs: Default::default(),
            queries: Default::default(),
            views: Default::default(),
            constants: vec![],
            functions: vec![],
            handlers: Default::default(),
            rules: Default::default(),
            effects: Default::default(),
            templates: Default::default(),
            sub_plans: Default::default(),
            policies: Default::default(),
            labels: Default::default(),
            interface: Default::default(),
        }
    }

    fn row(id: u8, text: &str, count: i64) -> Row {
        let indexes = [Index::Owner, Index::Declared(BY_COUNT.0)];
        Row {
            id: [id; 32],
            partition: 0,
            owner: [9; 32],
            issuer: None,
            labels: RowLabels::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: [
                (TEXT, Value::text(&text.into())),
                (COUNT, Value::Int(count)),
            ]
            .into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: indexes.map(|index| (index, 0)).into(),
        }
    }

    /// The rows in the order of their numbers.
    fn by_count(memory: &Memory, name: LineageId) -> Vec<[u8; 32]> {
        let window = Window {
            index: Index::Declared(BY_COUNT.0),
            class: 0,
            prefix: &[],
            reverse: false,
            limit: 10,
        };
        let ids = memory
            .read()
            .scoped_window_ids(relation(name), window, 0, None);
        ids.unwrap().into_iter().map(|(id, _)| id).collect()
    }

    fn large_values(memory: &Memory) -> usize {
        let sql = "SELECT hash FROM blobs";
        memory.db.query(sql, [], |_| Ok(())).unwrap().len()
    }

    #[test]
    fn finds_rows_through_an_index_and_replaces_and_removes_them() {
        let mut memory = Memory::new().unwrap();
        memory.install(PAGE, &plan()).unwrap();
        let list = relation(PAGE);
        memory.put(list, &row(1, "one", 30)).unwrap();
        memory.put(list, &row(2, "two", 20)).unwrap();
        assert_eq!(by_count(&memory, PAGE), [[2; 32], [1; 32]]);

        let changed = row(1, "first", 10);
        memory.put(list, &changed).unwrap();
        assert_eq!(by_count(&memory, PAGE), [[1; 32], [2; 32]]);
        assert_eq!(memory.read().get(list, &[1; 32]).unwrap(), Some(changed));

        assert!(memory.remove(list, &[1; 32]).unwrap());
        assert!(!memory.remove(list, &[1; 32]).unwrap());
        assert_eq!(by_count(&memory, PAGE), [[2; 32]]);
    }

    #[test]
    fn keeps_a_large_value_as_long_as_a_row_has_it() {
        let mut memory = Memory::new().unwrap();
        memory.install(PAGE, &plan()).unwrap();
        let list = relation(PAGE);
        let text = "word ".repeat(10_000);
        for id in [1, 2] {
            memory.put(list, &row(id, &text, 0)).unwrap();
        }
        assert_eq!(large_values(&memory), 1);
        memory.put(list, &row(1, "short", 0)).unwrap();
        let second = memory.read().get(list, &[2; 32]).unwrap();
        assert_eq!(second, Some(row(2, &text, 0)));
        memory.remove(list, &[2; 32]).unwrap();
        assert_eq!(large_values(&memory), 0);
    }

    #[test]
    fn two_spaces_with_one_pattern_have_separate_rows() {
        let other = LineageId([8; 32]);
        let mut memory = Memory::new().unwrap();
        for name in [PAGE, other, PAGE] {
            memory.install(name, &plan()).unwrap();
        }
        memory.put(relation(PAGE), &row(1, "one", 1)).unwrap();
        memory.put(relation(other), &row(2, "two", 2)).unwrap();
        assert_eq!(by_count(&memory, PAGE), [[1; 32]]);
        assert_eq!(by_count(&memory, other), [[2; 32]]);
    }

    /// The list with the number of its rows for each number in them.
    fn counted() -> Memory {
        let list = relation(PAGE);
        let counts = aggregate::Definition {
            source: list,
            target: COUNTS,
            index: BY_COUNT.0,
            grouping: COUNT,
            summand: None,
        };
        let mut memory = Memory::new().unwrap();
        memory.install(PAGE, &plan()).unwrap();
        counts.create(&memory.db, &memory.catalog).unwrap();
        memory.catalog.aggregates.insert(list, vec![counts]);
        memory
    }

    const COUNTS: RelationKey = RelationKey {
        lineage: PAGE,
        relation: RelationId(2),
    };

    /// How many rows have the most frequent number.
    fn most(memory: &Memory) -> Option<i64> {
        let group = memory.read().next_group(COUNTS, 0, None).unwrap();
        group.map(|(rows, _)| rows)
    }

    #[test]
    fn counts_of_groups_follow_their_rows() {
        let (memory, list) = (counted(), relation(PAGE));
        for id in [1, 2, 3] {
            memory.put(list, &row(id, "", 5)).unwrap();
        }
        assert_eq!(most(&memory), Some(3));
        memory.put(list, &row(3, "", 6)).unwrap();
        assert_eq!(most(&memory), Some(2));
        for id in [1, 2] {
            memory.remove(list, &[id; 32]).unwrap();
        }
        assert_eq!(most(&memory), Some(1));
    }

    #[test]
    fn a_change_that_fails_leaves_the_tables_as_they_were() {
        let (memory, list) = (counted(), relation(PAGE));
        memory.put(list, &row(1, "one", 1)).unwrap();
        // The counts change before the row is refused.
        let mut incomplete = row(2, "two", 1);
        incomplete.visibility.remove(&Index::Owner);
        assert!(memory.put(list, &incomplete).is_err());
        assert_eq!(most(&memory), Some(1));
        assert_eq!(by_count(&memory, PAGE), [[1; 32]]);
    }
}
