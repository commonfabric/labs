//! Passes published text indexes to the executable that replaces theirs.

use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldId, PlanHash, QueryId, RelationId, RelationSource,
};

use super::*;
use crate::search::Layout;

/// What an index holds postings of, apart from its layout and format: a
/// relation, and its searched fields in order (SEARCH-14).
type Contents = (RelationId, Vec<FieldId>);

/// An index of the running executable that its successor may take over.
struct Site {
    idx: u32,
    definition: Vec<u8>,
    query: QueryId,
    contents: Contents,
}

/// Lists the searches over stored rows. An upgrade can change the query
/// behind a derived relation, and with it the relation's rows, so the index
/// of such a relation passes to no successor.
fn contents(plan: &ExecutablePlan) -> BTreeMap<QueryId, Contents> {
    plan.queries
        .iter()
        .filter_map(|(&id, query)| {
            let search = plan.stored_text_search(query)?;
            let stored = plan.relations[&search.relation].source == RelationSource::Stored;
            stored.then_some((id, (search.relation, search.fields)))
        })
        .collect()
}

impl Writer<'_> {
    /// Gives each text index of `prior` to a search of `plan` that reads the
    /// same postings (SEARCH-17). `prior` is the executable that ran until
    /// this transaction, so every commit wrote its indexes or unpublished
    /// them. No other executable's index has that guarantee, and each one is
    /// unpublished here. `installed` is the catalog under `plan`. `copies`
    /// tells that a new table holds the values of the one it replaces.
    ///
    /// An index that lacks a row is left to be built again. Stores hold such
    /// indexes from servers that created an instance with starting rows and
    /// wrote no postings for them.
    ///
    /// A scan-only directory site keeps that state. The indexes of `prior`
    /// that no search takes keep their definitions.
    pub(super) fn adopt_text(
        &self,
        prior: Option<PlanHash>,
        plan: &ExecutablePlan,
        hash: PlanHash,
        installed: &Catalog,
        copies: bool,
    ) -> Result<()> {
        let lineage = plan.header.lineage;
        self.reset_text(lineage, |site| {
            Ok(prior.is_none_or(|prior| !site.starts_with(&prior.0)))
        })?;
        let Some(prior) = prior.filter(|&prior| prior != hash) else {
            return Ok(());
        };
        let owned = self.write_op(|db| owned_sites(db, lineage, prior))?;
        if owned.is_empty() {
            return Ok(());
        }
        let bytes: Option<Vec<u8>> = self
            .db
            .query(
                "SELECT executable FROM plans WHERE hash=?",
                [prior.0],
                |row| row.get(0),
            )?
            .pop();
        // An executable that this build cannot read leaves its indexes to
        // be built again.
        let Some(previous) = bytes.and_then(|b| decode_retained_plan(prior, &b).ok()) else {
            return Ok(());
        };
        let previous = contents(&previous);
        for layout in [Layout::Root, Layout::Directory] {
            let mut sites = Vec::new();
            for held in owned.iter().filter(|held| Layout::of(held.idx) == layout) {
                let Some(query) = held.definition.get(64..).and_then(|b| b.first_chunk()) else {
                    continue;
                };
                let query = QueryId(u32::from_le_bytes(*query));
                let Some(contents) = previous.get(&query) else {
                    continue;
                };
                // The definition also names the storage format.
                if held.definition == layout.definition(lineage, prior, query)
                    && self.holds_every_row(held, contents.0, lineage, installed, copies)?
                {
                    sites.push(Site {
                        idx: held.idx,
                        definition: held.definition.clone(),
                        query,
                        contents: contents.clone(),
                    });
                }
            }
            let mut searches = contents(plan);
            // A search that keeps its number keeps its own index, even where
            // another search reads the same fields.
            for keep_number in [true, false] {
                let mut left = Vec::new();
                for site in sites {
                    let next = searches
                        .iter()
                        .find(|(id, c)| {
                            **c == site.contents && (!keep_number || **id == site.query)
                        })
                        .map(|(&id, _)| id);
                    let Some(id) = next else {
                        left.push(site);
                        continue;
                    };
                    searches.remove(&id);
                    let definition = layout.definition(lineage, hash, id);
                    self.write_op(|db| rename(db, layout, &site, &definition))?;
                }
                sites = left;
            }
        }
        Ok(())
    }

    /// Whether the index can serve the rows under the `installed` catalog.
    fn holds_every_row(
        &self,
        held: &Held,
        relation: RelationId,
        lineage: LineageId,
        installed: &Catalog,
        copies: bool,
    ) -> Result<bool> {
        let key = RelationKey { lineage, relation };
        let (Some(before), Some(after)) =
            (self.catalog.schemas.get(&key), installed.schemas.get(&key))
        else {
            return Ok(false);
        };
        // A lifecycle migration rewrites rows into a new generation without
        // writing their postings. Any other schema change leaves the values
        // and the labels of the existing fields as they are.
        if !copies && before.generation != after.generation {
            return Ok(false);
        }
        if !held.ready {
            return Ok(true);
        }
        let owned = match Layout::of(held.idx) {
            Layout::Root => "",
            Layout::Directory => " WHERE part=0",
        };
        let table = after.table(key);
        self.write_op(|db| {
            Ok(db.query(
                &format!(
                    "SELECT (SELECT count(*) FROM {table}{owned})
                          = (SELECT count(*) FROM search_members WHERE idx=?)"
                ),
                [held.idx],
                |r| r.get::<_, bool>(0),
            )? == [true])
        })
    }
}

/// A numbered index, published or scan-only.
struct Held {
    definition: Vec<u8>,
    idx: u32,
    ready: bool,
}

/// The published indexes of one executable and its scan-only directory sites.
fn owned_sites(db: &Database, lineage: LineageId, plan: PlanHash) -> Result<Vec<Held>> {
    let tables: Vec<String> = db.query(
        "SELECT name FROM sqlite_schema
         WHERE name IN ('search_formats','text_sites','directory_text_sites')",
        [],
        |r| r.get(0),
    )?;
    let present = |name| tables.iter().any(|t| t == name);
    let owner = [lineage.0, plan.0].concat();
    let mut sites = Vec::new();
    for (table, ready) in [("text_sites", 1), ("directory_text_sites", -1)] {
        if present("search_formats") && present(table) {
            sites.extend(db.query(
                &format!(
                    "SELECT definition, idx FROM {table} JOIN search_formats USING(idx)
                     WHERE ready=? AND substr(definition,1,64)=?"
                ),
                params![ready, owner],
                |r| {
                    Ok(Held {
                        definition: r.get(0)?,
                        idx: r.get(1)?,
                        ready: ready == 1,
                    })
                },
            )?);
        }
    }
    Ok(sites)
}

fn rename(db: &Database, layout: Layout, site: &Site, definition: &[u8]) -> Result<()> {
    db.execute(
        "UPDATE text_sites SET definition=? WHERE idx=?",
        params![definition, site.idx],
    )?;
    if layout == Layout::Directory {
        // An executable that ran earlier can hold a number under the new
        // definition. It takes the old one, so that its cleanup still finds
        // the lineage.
        let other: Option<u32> = db
            .query(
                "SELECT idx FROM directory_text_sites WHERE definition=?",
                [definition],
                |r| r.get(0),
            )?
            .pop();
        db.execute(
            "DELETE FROM directory_text_sites WHERE idx=? OR definition=?",
            params![site.idx, definition],
        )?;
        for (idx, definition) in [(Some(site.idx), definition), (other, &site.definition)] {
            if let Some(idx) = idx {
                db.execute(
                    "INSERT INTO directory_text_sites VALUES (?,?)",
                    params![idx, definition],
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use commonfabric_core_ir::{bundle::content_hash, identity::SiteId, plan::*};

    use super::*;
    use crate::{
        schema::Value,
        search::{DIRECTORY_BASE, Index},
    };

    const LINEAGE: LineageId = LineageId([4; 32]);

    /// A plan whose queries each search the given fields of one relation.
    fn plan(searches: &[(u32, u32, &[u32])]) -> ExecutablePlan {
        let ty = FieldType {
            ty: TypeId(0),
            optional: false,
            requires_integrity: None,
        };
        let field = FieldDef {
            ty: ty.clone(),
            nested_path: None,
            storage: StorageClass::Column,
            default: None,
            floor: None,
            write_ceiling: None,
        };
        let row_type = TypeId(1);
        let relation = RelationDef {
            row_type,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: (0..2).map(|id| (FieldId(id), field.clone())).collect(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: true,
            indexes: Default::default(),
            source: RelationSource::Stored,
        };
        let mut plan = ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: LINEAGE,
            },
            types: vec![
                TypeDef::String,
                TypeDef::Row {
                    fields: (0..2).map(|id| (FieldId(id), ty.clone())).collect(),
                },
            ],
            relations: (0..2)
                .map(|id| (RelationId(id), relation.clone()))
                .collect(),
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
        };
        for &(query, relation, fields) in searches {
            let relation = RelationId(relation);
            let index = SearchIndexId(query);
            let edge = |node| QueryEdge {
                node: NodeId(node),
                row_type,
            };
            let node = |operator| QueryNode { row_type, operator };
            let source = plan.relations.get_mut(&relation).unwrap();
            source.indexes.insert(
                index,
                IndexDef::Text {
                    site: SiteId([query as u8; 32]),
                    fields: fields
                        .iter()
                        .map(|&column| TextSearchField {
                            column: FieldId(column),
                            weight: Number::new(1.0),
                        })
                        .collect(),
                    filter: None,
                },
            );
            let search = Operator::TextSearch {
                from: edge(0),
                index,
                text: QueryArgument::Constant { id: ConstantId(0) },
                mode: TextMatch::All,
                prefix: false,
            };
            plan.queries.insert(
                QueryId(query),
                QueryDef {
                    parameters: vec![],
                    nodes: vec![node(Operator::Scan { relation }), node(search)],
                    output: edge(1),
                    viewer_dependent: false,
                    inputs: Default::default(),
                    identity: ElementIdentity::Input { from: NodeId(0) },
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Incremental,
                    guards: vec![],
                },
            );
        }
        plan
    }

    /// Changes the plan's hash and no declaration that a search reads.
    fn edited(mut plan: ExecutablePlan) -> ExecutablePlan {
        plan.header.execution_profile.0[0] += 1;
        plan
    }

    /// Saves `plan` as the lineage's next revision.
    fn save(store: &mut Store, plan: &ExecutablePlan) {
        store
            .install_plan_with_source(plan, Some(&bundle()))
            .unwrap();
    }

    fn bundle() -> SourceBundleRecord {
        let bytes = b"source".to_vec();
        SourceBundleRecord {
            bundle_hash: content_hash(&bytes),
            entry: "main.tsx".into(),
            compiler_version: "1".into(),
            bytes,
        }
    }

    fn definition(idx: u32, plan: &ExecutablePlan, query: u32) -> Vec<u8> {
        let hash = executable_hash(plan).unwrap();
        Layout::of(idx).definition(LINEAGE, hash, QueryId(query))
    }

    fn publish(store: &mut Store, idx: u32, definition: &[u8]) {
        let fields = 1;
        let index = Index { id: idx, fields };
        store
            .write(|w| {
                if Layout::of(idx) == Layout::Directory {
                    assert_eq!(w.directory_text_ordinal(definition)?, idx);
                }
                w.prepare_text_site(index, definition)?;
                w.publish_text_site(index, definition)
            })
            .unwrap();
    }

    fn published(store: &Store, idx: u32, plan: &ExecutablePlan, query: u32) -> bool {
        let definition = definition(idx, plan, query);
        store.read(|s| s.text_site(&definition)).unwrap() == Some(idx)
    }

    fn open() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        (dir, store)
    }

    const LAYOUTS: [u32; 2] = [0, DIRECTORY_BASE];

    // Servers hold indexes under these names. Changing them would build every
    // index again.
    #[test]
    fn a_definition_names_the_search_the_format_and_the_layout() {
        let mut bytes = [[4; 32], [5; 32]].concat();
        bytes.extend([6, 0, 0, 0]);
        bytes.extend([5, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend(crate::search::sqlite_version().as_bytes());
        let name = |layout: Layout| layout.definition(LINEAGE, PlanHash([5; 32]), QueryId(6));
        assert_eq!(name(Layout::Root), bytes);
        bytes.extend(b"owner:existence+searched-fields");
        assert_eq!(name(Layout::Directory), bytes);
    }

    #[test]
    fn a_write_without_text_indexes_skips_the_schema_scan() -> Result<()> {
        let (_dir, mut store) = open();
        let first = plan(&[(3, 0, &[0])]);
        save(&mut store, &first);
        store.write(|writer| {
            let db = writer.db();
            db.take_work();
            writer.reset_text(LINEAGE, |_| panic!("Unexpected text site"))?;
            let work = db.take_work();
            assert_eq!(work.rows_read, 0);
            assert!(work.read_steps <= 32, "{work:?}");

            db.batch("CREATE VIEW text_sites AS SELECT 1")?;
            writer.reset_text(LINEAGE, |_| panic!("Unexpected text site"))?;
            db.batch("DROP VIEW text_sites")?;
            Ok(())
        })?;

        let site = definition(0, &first, 3);
        publish(&mut store, 0, &site);
        assert!(published(&store, 0, &first, 3));
        store.write(|writer| writer.reset_text(LINEAGE, |_| Ok(true)))?;
        assert!(!published(&store, 0, &first, 3));
        Ok(())
    }

    #[test]
    fn an_upgrade_keeps_the_index_of_a_search_over_the_same_fields() {
        for idx in LAYOUTS {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            // The search moves to another number behind a new one.
            let second = plan(&[(3, 0, &[1]), (5, 0, &[0])]);
            save(&mut store, &first);
            publish(&mut store, idx, &definition(idx, &first, 3));
            save(&mut store, &edited(first.clone()));
            assert!(published(&store, idx, &edited(first.clone()), 3));
            save(&mut store, &second);
            assert!(published(&store, idx, &second, 5));
            assert!(!published(&store, idx, &second, 3));
            // Going back to the earlier source takes the index back.
            save(&mut store, &first);
            assert!(published(&store, idx, &first, 3));
        }
    }

    #[test]
    fn a_search_that_keeps_its_number_keeps_its_own_index() {
        let (_dir, mut store) = open();
        let first = plan(&[(1, 0, &[0]), (2, 0, &[0])]);
        let second = plan(&[(0, 0, &[0]), (2, 0, &[0])]);
        save(&mut store, &first);
        for (idx, query) in [(0, 1), (1, 2)] {
            publish(&mut store, idx, &definition(idx, &first, query));
        }
        save(&mut store, &second);
        assert!(published(&store, 1, &second, 2));
        assert!(published(&store, 0, &second, 0));
    }

    #[test]
    fn an_upgrade_resets_an_index_that_no_search_reads() {
        let searches: [&[(u32, u32, &[u32])]; 5] = [
            &[],
            &[(3, 0, &[1])],
            &[(3, 1, &[0])],
            &[(3, 0, &[0, 1])],
            &[(3, 0, &[1, 0])],
        ];
        for (idx, searches) in LAYOUTS.iter().flat_map(|&i| searches.map(|s| (i, s))) {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            let second = plan(searches);
            save(&mut store, &first);
            publish(&mut store, idx, &definition(idx, &first, 3));
            save(&mut store, &second);
            assert!(!published(&store, idx, &second, 3), "{searches:?}");
            assert!(store.read(|s| s.text_site_reset_pending(idx)).unwrap());
            // The index missed what happened while the second plan ran.
            save(&mut store, &first);
            assert!(!published(&store, idx, &first, 3), "{searches:?}");
        }
    }

    #[test]
    fn no_search_keeps_the_index_of_a_derived_relation() {
        let mut plan = plan(&[(3, 0, &[0]), (4, 1, &[0])]);
        plan.relations.get_mut(&RelationId(0)).unwrap().source = RelationSource::Derived {
            query: QueryId(4),
            key: vec![],
            kind: DerivedKind::PerRow,
        };
        assert_eq!(
            contents(&plan),
            [(QueryId(4), (RelationId(1), vec![FieldId(0)]))].into()
        );
    }

    #[test]
    fn an_upgrade_resets_an_index_that_the_running_plan_did_not_write() {
        for idx in LAYOUTS {
            let first = plan(&[(3, 0, &[0])]);
            let running = plan(&[]);
            for next in [first.clone(), edited(first.clone())] {
                let (_dir, mut store) = open();
                save(&mut store, &first);
                save(&mut store, &running);
                publish(&mut store, idx, &definition(idx, &first, 3));
                save(&mut store, &next);
                assert!(!published(&store, idx, &next, 3));
            }
        }
    }

    #[test]
    fn an_upgrade_resets_an_index_in_another_format() {
        for idx in LAYOUTS {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            let next = edited(first.clone());
            save(&mut store, &first);
            let mut old = definition(idx, &first, 3);
            old[68] -= 1;
            publish(&mut store, idx, &old);
            save(&mut store, &next);
            assert!(!published(&store, idx, &next, 3));
            assert!(store.read(|s| s.text_site_reset_pending(idx)).unwrap());
        }
    }

    #[test]
    fn an_upgrade_does_not_publish_an_unfinished_index() {
        for idx in LAYOUTS {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            let next = edited(first.clone());
            save(&mut store, &first);
            let bytes = definition(idx, &first, 3);
            store
                .write(|w| {
                    if idx == DIRECTORY_BASE {
                        w.directory_text_ordinal(&bytes)?;
                    }
                    w.prepare_text_site(Index { id: idx, fields: 1 }, &bytes)
                })
                .unwrap();
            save(&mut store, &next);
            assert!(!published(&store, idx, &next, 3));
        }
    }

    #[test]
    fn an_upgrade_does_not_keep_an_index_that_lacks_a_row() {
        for idx in LAYOUTS {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            let next = edited(first.clone());
            save(&mut store, &first);
            publish(&mut store, idx, &definition(idx, &first, 3));
            let relation = RelationKey {
                lineage: LINEAGE,
                relation: RelationId(0),
            };
            let text = Value::text(&"alpha".into());
            let row = Row {
                id: [1; 32],
                partition: 0,
                owner: [2; 32],
                issuer: None,
                labels: Default::default(),
                expiry: None,
                version: 1,
                occurrence: None,
                fields: [(0, text.clone()), (1, text)].into(),
                field_labels: Default::default(),
                reference_labels: Default::default(),
                visibility: store
                    .indexes(relation)
                    .unwrap()
                    .into_iter()
                    .map(|index| (index, 0))
                    .collect(),
            };
            store.write(|w| w.upsert(relation, &row)).unwrap();
            save(&mut store, &next);
            assert!(!published(&store, idx, &next, 3));
        }
    }

    #[test]
    fn an_upgrade_keeps_a_scan_only_site_scan_only() {
        let (_dir, mut store) = open();
        let first = plan(&[(3, 0, &[0])]);
        let next = edited(first.clone());
        let idx = DIRECTORY_BASE;
        save(&mut store, &first);
        publish(&mut store, idx, &definition(idx, &first, 3));
        let index = Index { id: idx, fields: 1 };
        store.write(|w| w.unpublish_text_site(index)).unwrap();
        save(&mut store, &next);
        let retired = |store: &Store, plan| {
            let bytes = definition(idx, plan, 3);
            store
                .read(|s| s.retired_directory_text_site(&bytes))
                .unwrap()
        };
        assert_eq!(retired(&store, &next), Some(idx));
        assert_eq!(retired(&store, &first), None);
    }

    #[test]
    fn a_directory_index_takes_the_name_that_an_earlier_one_left() {
        let (_dir, mut store) = open();
        let first = plan(&[(3, 0, &[0])]);
        let second = plan(&[(3, 0, &[1])]);
        let third = plan(&[(3, 0, &[1]), (4, 0, &[0])]);
        let [old, idx] = [DIRECTORY_BASE, DIRECTORY_BASE + 1];
        save(&mut store, &first);
        publish(&mut store, old, &definition(old, &first, 3));
        save(&mut store, &second);
        save(&mut store, &third);
        publish(&mut store, idx, &definition(idx, &third, 4));
        save(&mut store, &first);
        assert!(published(&store, idx, &first, 3));
        // The cleanup of the first index still finds it by its lineage.
        let unfinished = store.read(|s| s.unfinished_directory_text_sites(&LINEAGE.0));
        assert_eq!(unfinished.unwrap(), [old]);
    }

    #[test]
    fn a_save_keeps_an_index_over_rows_that_it_moves_to_a_new_table() {
        for idx in LAYOUTS {
            let (_dir, mut store) = open();
            let first = plan(&[(3, 0, &[0])]);
            let next = edited(first.clone());
            save(&mut store, &first);
            publish(&mut store, idx, &definition(idx, &first, 3));
            let relation = RelationId(0);
            let work = [(relation, [relation].into())].into();
            let mut stage = ReleaseMigration::begin(&mut store, &next, work).unwrap();
            let mut copy = |id, mut rows: BTreeMap<_, _>, _: &[crate::binding::Index]| {
                Ok(rows.remove(&id).unwrap())
            };
            while !stage.turn(&mut store, 8, &mut copy).unwrap() {}
            let plans = [SourcePlan {
                plan: &next,
                entry: "main.tsx",
                export: "default",
                debug: None,
            }];
            let record = bundle();
            let source = record.validate(&plans, None).unwrap();
            store
                .write(|w| w.install(&[], &plans, Some(&source), Some(&stage), &[], true, None))
                .unwrap();
            assert!(published(&store, idx, &next, 3));
        }
    }

    #[test]
    fn a_release_keeps_an_index_only_over_rows_that_it_does_not_rewrite() {
        for idx in LAYOUTS {
            for (rewritten, kept) in [(1, true), (0, false)] {
                let (_dir, mut store) = open();
                let first = plan(&[(3, 0, &[0])]);
                let next = edited(first.clone());
                save(&mut store, &first);
                publish(&mut store, idx, &definition(idx, &first, 3));
                let relation = RelationId(rewritten);
                let work = [(relation, [relation].into())].into();
                let mut stage = ReleaseMigration::begin(&mut store, &next, work).unwrap();
                while !stage
                    .turn(&mut store, 8, |id, mut rows, _| {
                        Ok(rows.remove(&id).unwrap())
                    })
                    .unwrap()
                {}
                store
                    .write(|w| w.install_release_schema(&next, Some(&stage)))
                    .unwrap();
                assert_eq!(published(&store, idx, &next, 3), kept);
            }
        }
    }
}
