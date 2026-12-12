//! Maintains projected text keys in the same write transaction as the base rows.

use super::*;
use commonfabric_core_exec::eval::postings::Site;
use commonfabric_core_store::{
    binding::{Error, Writer},
    search::{Document, RowKey},
    sequencer::{BatchView, DeriveHook, DerivedBatch, DerivedRows},
};
use std::cell::RefCell;

pub type Sites = BTreeMap<LineageId, BTreeMap<QueryId, Site>>;

pub(super) fn install(
    store: &mut Store,
    assets: &PlanAssets,
    sites: &mut Sites,
    demand: Option<(PlanHash, &BTreeSet<QueryId>)>,
) -> HostResult<()> {
    let mut ordinal = 0_u32;
    for (hash, asset) in assets.roots() {
        let verified = asset.installed.verified();
        let plan = verified.executable();
        for (&id, query) in &plan.queries {
            let Some(site) = Site::new(plan, query, ordinal) else {
                continue;
            };
            ordinal = ordinal.checked_add(1).ok_or("Too many search sites")?;
            if sites
                .get(&plan.header.lineage)
                .is_some_and(|known| known.contains_key(&id))
                || demand.is_some_and(|(h, queries)| *hash != h || !queries.contains(&id))
            {
                continue;
            }
            let mut definition = hash.0.to_vec();
            definition.extend(id.0.to_le_bytes());
            definition.extend(commonfabric_core_store::search::sqlite_version().as_bytes());
            if store.write(|w| w.prepare_text_site(site.index, &definition))? {
                if demand.is_none() {
                    continue;
                }
                let relation = key(plan, site.relation);
                let mut reader = store.reader()?;
                for class in reader.read(|s| s.live_classes(relation, Index::Owner, i64::MIN))? {
                    let mut cursor = None;
                    loop {
                        let rows = reader.read(|s| {
                            s.ordered_page(
                                relation,
                                binding::Window {
                                    index: Index::Owner,
                                    class,
                                    prefix: &[],
                                    reverse: false,
                                    limit: 64,
                                },
                                cursor.as_ref(),
                            )
                        })?;
                        let Some((_, last, _)) = rows.last() else {
                            break;
                        };
                        cursor = Some(last.clone());
                        for chunk in rows.chunks(8) {
                            store.write(|w| {
                                for (_, _, row) in chunk {
                                    change(w, &site, None, Some(row))?;
                                }
                                Ok(())
                            })?;
                        }
                        if rows.len() < 64 {
                            break;
                        }
                        store.write(|w| w.merge_text_index(site.index))?;
                    }
                }
                store.write(|w| w.publish_text_site(site.index, &definition))?;
            }
            sites
                .entry(plan.header.lineage)
                .or_default()
                .insert(id, site);
        }
    }
    if demand.is_none() {
        store.write(|w| w.retire_text_sites(ordinal))?;
    }
    Ok(())
}

fn change(
    writer: &Writer,
    site: &Site,
    old: Option<&Row>,
    new: Option<&Row>,
) -> binding::Result<()> {
    let Some(row) = old.or(new) else {
        return Ok(());
    };
    if let (Some(a), Some(b)) = (old, new)
        && a.occurrence == b.occurrence
        && a.labels == b.labels
        && site.fields.iter().all(|f| {
            a.fields.get(&f.0) == b.fields.get(&f.0)
                && a.field_labels.get(&f.0) == b.field_labels.get(&f.0)
        })
    {
        return Ok(());
    }
    let key = RowKey {
        relation: site.relation.0,
        id: row.id.to_vec(),
    };
    let before = old.map(|row| site.texts(row)).transpose()?;
    let after = new.map(|row| site.texts(row)).transpose()?;
    let document = |(row, fields): (&Row, _)| -> binding::Result<_> {
        let mut classes = vec![row.labels.existence];
        classes.extend(site.fields.iter().map(|f| {
            row.field_labels
                .get(&f.0)
                .copied()
                .unwrap_or(row.labels.derived)
        }));
        let position = row
            .occurrence
            .as_deref()
            .map(|b| {
                b.try_into()
                    .map(u64::from_be_bytes)
                    .map_err(|_| Error::Format("Invalid search row position"))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Document {
            key: &key,
            fields,
            position,
            existence: row.labels.existence,
            contribution: writer.text_class(site.index, &classes)?,
            equality: &[],
        })
    };
    let old = old.zip(before.as_deref()).map(document).transpose()?;
    let new = new.zip(after.as_deref()).map(document).transpose()?;
    writer.change_text_index(site.index, old.as_ref(), new.as_ref())
}

type Change = (Site, Option<Row>, Option<Row>);

#[derive(Default)]
pub(super) struct Batch(RefCell<Vec<Change>>);

pub(super) struct Prepare<'a>(pub Sites, pub &'a Batch);

impl DeriveHook for Prepare<'_> {
    fn flush(&mut self, _: RelationKey, _: &BatchView) -> binding::Result<DerivedRows> {
        Err(Error::Format("A text index is not a derived row relation"))
    }
    fn finish(&mut self, view: &BatchView) -> binding::Result<DerivedBatch> {
        let mut pending = self.1.0.borrow_mut();
        for ((k, _), row) in view.changes() {
            if let Some(sites) = self.0.get(&k.lineage) {
                for site in sites.values().filter(|site| site.relation == k.relation) {
                    pending.push((site.clone(), row.before.clone(), row.after.clone()));
                }
            }
        }
        Ok(DerivedBatch::default())
    }
}

impl Batch {
    pub fn write(&self, w: &Writer, compact: bool) -> binding::Result<()> {
        let changes = self.0.take();
        if compact {
            let mut seen = BTreeSet::new();
            for (site, old, new) in &changes {
                if (old.is_none() || new.is_none()) && seen.insert(site.index.id) {
                    w.merge_text_index(site.index)?;
                }
            }
        }
        for (site, old, new) in changes {
            change(w, &site, old.as_ref(), new.as_ref())?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{fixture::*, *};
    use commonfabric_core_exec::eval::{EvalCounters, postings::Postings};
    use commonfabric_core_kernel::LabelDictionary;

    fn search_plan() -> ExecutablePlan {
        let mut plan = fixture();
        plan.handlers.clear();
        plan.templates.clear();
        plan.functions.clear();
        plan.interface = InterfaceDef::default();
        plan.types.truncate(4);
        plan.types[1] = TypeDef::String;
        let relation = plan.relations.get_mut(&REL).unwrap();
        relation.fields.get_mut(&KEY).unwrap().storage = StorageClass::Column;
        relation.indexes.insert(
            SearchIndexId(0),
            IndexDef::Text {
                site: SiteId([3; 32]),
                fields: vec![TextSearchField {
                    column: KEY,
                    weight: Number::new(1.0),
                }],
                filter: None,
            },
        );
        plan.constants[0] = Constant::Value {
            ty: TypeId(1),
            value: Literal::String {
                value: "alp".into(),
            },
        };
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes[1] = QueryNode {
            row_type: ROW,
            operator: Operator::TextSearch {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: ROW,
                },
                index: SearchIndexId(0),
                text: QueryArgument::Constant { id: ConstantId(0) },
                mode: TextMatch::All,
                prefix: true,
            },
        };
        query.output.row_type = ROW;
        query.identity = ElementIdentity::Input { from: NodeId(0) };
        let view = plan.views.get_mut(&VIEW).unwrap();
        view.row_type = ROW;
        view.template = None;
        plan
    }

    #[test]
    fn indexed_text_matches_recomputation_after_edits_and_reopen() {
        let plan = search_plan();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let site = Site::new(&plan, &plan.queries[&QUERY], 0).unwrap();
        let sites = BTreeMap::from([(QUERY, site.clone())]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation).unwrap();
        store
            .write(|w| {
                w.prepare_text_site(site.index, b"test")?;
                w.publish_text_site(site.index, b"test")
            })
            .unwrap();
        for (id, value, class) in [
            (1, "alphabet", 0),
            (2, "alpha alpha", 0),
            (3, "none", 0),
            (1, "new", 0),
            (3, "other", 1),
        ] {
            let mut row = empty([id; 32], [0; 32], 0, &indexes);
            row.fields
                .insert(KEY.0, Stored::Text(Text::from(value).index_key().to_vec()));
            row.field_labels.insert(KEY.0, class);
            store
                .write(|w| {
                    let old = w.get(relation, &row.id)?;
                    w.upsert(relation, &row)?;
                    change(w, &site, old.as_ref(), Some(&row))
                })
                .unwrap();
            drop(store);
            store = Store::open(&path).unwrap();
            store
                .reader()
                .unwrap()
                .read(|snapshot| {
                    let rows =
                        snapshot
                            .scan_relation(relation)?
                            .into_iter()
                            .map(|row| ConfirmedRow {
                                relation: REL,
                                row: row.into(),
                            });
                    let mut dictionary = LabelDictionary::new();
                    let classes =
                        BTreeMap::from([(1, dictionary.intern(private("other")).unwrap())]);
                    let first = baseline(&plan);
                    let world =
                        client::materialize(&first.policy, &plan, rows, &mut dictionary, &classes)
                            .unwrap();
                    let (session, display) = first
                        .policy
                        .session(&first.session, 0, &dictionary)
                        .unwrap();
                    let identity = SpaceIdentity::new(&[9; 32]);
                    let bindings = BTreeMap::new();
                    let authority = BTreeMap::new();
                    let postings = Postings {
                        snapshot,
                        sites: &sites,
                        classes: &classes,
                        expired: &Default::default(),
                    };
                    let mut read = |indexed: bool| {
                        let mut evaluator = Evaluator::new(
                            &verified, &world, &session, &identity, &bindings, &authority,
                        );
                        evaluator.postings = indexed.then_some(&postings);
                        let mut counters = EvalCounters::default();
                        let output =
                            evaluator.query(QUERY, &[], &mut dictionary, 100000, &mut counters);
                        if indexed {
                            assert_eq!(counters.rows_scanned, 0);
                        }
                        views::pack(&evaluator, &display, VIEW, &output?, &mut dictionary)
                    };
                    let expected = read(false);
                    assert_eq!(expected.is_ok(), class == 0);
                    assert_eq!(read(true), expected);
                    Ok(())
                })
                .unwrap();
        }
    }
}
