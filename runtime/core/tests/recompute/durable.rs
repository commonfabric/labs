use super::*;
use commonfabric_core_exec::eval::indexed::{Source, WindowRead};
use commonfabric_core_store::{
    binding::{Row as StoredRow, RowLabels, Snapshot, Store},
    image,
    schema::{Index, RelationKey, Value as Stored},
};

const SOURCE: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: REL,
};
const INDEX: Index = Index::Declared(0);

struct File(std::path::PathBuf);

impl File {
    fn new(plan: &ExecutablePlan) -> (Self, Store) {
        let path = std::env::temp_dir().join(format!(
            "view-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&path).unwrap();
        let file = Self(path.join("space.db"));
        let mut store = Store::open(&file.0).unwrap();
        store.install_plan(plan).unwrap();
        (file, store)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

fn id(n: u32) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    bytes
}

fn row(n: u32, score: i64, class: u32) -> StoredRow {
    StoredRow {
        id: id(n),
        owner: [0; 32],
        issuer: None,
        partition: 0,
        version: 1,
        labels: RowLabels {
            existence: class,
            ..Default::default()
        },
        expiry: None,
        occurrence: None,
        fields: [(KEY.0, Stored::Int(score))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: [(INDEX, class), (Index::Owner, class)].into(),
    }
}

fn items(rows: impl IntoIterator<Item = image::Row>) -> impl Iterator<Item = ([u8; 32], i64)> {
    rows.into_iter().map(|r| {
        let Stored::Int(n) = r.fields[&0] else {
            panic!()
        };
        (r.id, n)
    })
}

fn read(snapshot: &Snapshot<'_>, count: usize, classes: &[u32]) -> Vec<image::Row> {
    WindowRead::new(INDEX, count)
        .read(Source::Sqlite(snapshot, SOURCE), classes)
        .unwrap()
}

#[test]
fn lowering_or_removing_an_entire_prefix_exposes_the_next_winner() {
    for (size, count, changed) in [(257, 1, 256), (1000, 3, 300)] {
        let plan = window_plan(count, false);
        let (file, mut store) = File::new(&plan);
        store
            .write(|writer| {
                for n in 0..size {
                    writer.upsert(SOURCE, &row(n, n.into(), u32::from(n >= size - 256)))?;
                }
                Ok(())
            })
            .unwrap();
        for edit in [false, true] {
            if edit {
                store
                    .write(|writer| {
                        for n in size - changed..size {
                            if count == 1 {
                                writer.upsert(SOURCE, &row(n, -1, 1))?;
                            } else {
                                assert!(writer.delete(SOURCE, &id(n))?);
                            }
                        }
                        Ok(())
                    })
                    .unwrap();
            }
            store.park().unwrap();
            store = Store::open(&file.0).unwrap();
            store
                .reader()
                .unwrap()
                .read(|snap| {
                    for classes in [&[0, 1][..], &[0]] {
                        let mut labels = LabelDictionary::new();
                        let current = world(
                            &labels,
                            items(
                                snap.scan_relation(SOURCE)?
                                    .into_iter()
                                    .filter(|r| classes.contains(&r.labels.existence))
                                    .map(Into::into),
                            ),
                        );
                        let selected = world(&labels, items(read(snap, count as usize, classes)));
                        check_views(
                            &plan,
                            &current,
                            &[viewer("a"), viewer("b")],
                            &mut labels,
                            |eval, _, labels| {
                                Evaluator {
                                    world: &selected,
                                    ..*eval
                                }
                                .query(
                                    QUERY,
                                    &[],
                                    labels,
                                    1000000,
                                    &mut EvalCounters::default(),
                                )
                            },
                        );
                    }
                    Ok(())
                })
                .unwrap();
        }
    }
}

use commonfabric_core_store::{
    binding::aggregate::Definition,
    log::EventOutcome,
    park::{ParkedSpace, SpaceLifecycle},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
const TARGET: RelationKey = RelationKey {
    relation: RelationId(9),
    ..SOURCE
};

fn aggregate() -> Definition {
    Definition {
        source: SOURCE,
        target: TARGET,
        index: 0,
        grouping: 0,
        summand: None,
    }
}

fn events(store: &mut Store, start: u32, count: u32, score: impl Fn(u32) -> i64) {
    let mut sequencer = Sequencer::open(store, Default::default()).unwrap();
    for base in (start..start + count).step_by(50) {
        let batch = (base..(base + 50).min(start + count))
            .map(|n| QueuedEvent {
                ingress: n.into(),
                principal: [1; 32],
                target: vec![1],
                retry_key: None,
                plan_hash: [2; 32],
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 0,
                random_seed: [1; 32],
                provenance: None,
            })
            .collect();
        let report = sequencer
            .submit(
                batch,
                &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let n = event.ingress as u32;
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    overlay.upserts.push((SOURCE, row(n, score(n), 0)));
                    Ok(overlay)
                },
                BatchOptions::default(),
            )
            .unwrap();
        assert!(report.accepted > 0);
    }
}

#[test]
fn first_reads_after_writes_and_by_new_viewers_are_flat() {
    let mut baseline = None;
    for size in [100, 1000, 10000] {
        let plan = window_plan(50, false);
        let verified = verify_plan(&plan).unwrap();
        let (_file, mut store) = File::new(&plan);
        events(&mut store, 1, size, i64::from);
        for phase in 0..4 {
            if phase == 1 {
                events(&mut store, size + 1, 1, |_| 50000);
            }
            let mut reader = store.reader().unwrap();
            reader.take_work();
            let mut labels = LabelDictionary::new();
            let data = world(&labels, []);
            let session = viewer(if phase < 2 { "a" } else { "b" });
            let identity = SpaceIdentity::new(&[8; 32]);
            let bindings = Default::default();
            let writers = Default::default();
            let eval = Evaluator::new(&verified, &data, &session, &identity, &bindings, &writers);
            let classes = [(0, labels.public())].into();
            let window = reader
                .read(|snap| {
                    Ok(eval
                        .read_view(
                            VIEW,
                            &[],
                            Some(crate::eval::indexed::Access {
                                source: Source::Sqlite(snap, SOURCE),
                                classes: &classes,
                            }),
                            &mut labels,
                            100000,
                            &mut EvalCounters::default(),
                        )
                        .unwrap()
                        .rows)
                })
                .unwrap();
            let work = reader.take_work();
            assert_eq!(window.len(), 50);
            assert_eq!(
                window[0].id,
                Id::from_bytes(id(size + u32::from(phase > 0)))
            );
            assert_eq!(work.rows_decoded, 50);
            assert_eq!(work.read_sorts, 0);
            assert_eq!(work.rows_written, 0);
            let retained = window
                .iter()
                .map(|r| std::rc::Rc::downgrade(&r.record.value))
                .collect::<Vec<_>>();
            drop(window);
            assert!(retained.iter().all(|weak| weak.upgrade().is_none()));
            assert_eq!(*baseline.get_or_insert(work.rows_read), work.rows_read);
            eprintln!(
                "rows {size}, phase {phase}: {} reads, {} pages",
                work.rows_read, work.pages_read
            );
        }
    }
}

#[test]
fn mixed_class_threshold_reads_only_the_leading_groups() {
    let (_file, mut store) = File::new(&window_plan(50, false));
    store.install_aggregate(aggregate()).unwrap();
    for base in (0..10000).step_by(50) {
        store
            .write(|writer| {
                for n in base..base + 50 {
                    for class in 0..2 {
                        writer.upsert(SOURCE, &row(2 * n + class, n.into(), class))?;
                    }
                }
                Ok(())
            })
            .unwrap();
    }
    for classes in [&[0, 1][..], &[1]] {
        let mut reader = store.reader().unwrap();
        let groups = reader
            .read(|snap| Ok(crate::eval::derived::top(snap, TARGET, classes, 50).unwrap()))
            .unwrap();
        let work = reader.take_work();
        assert_eq!(groups.len(), 50);
        assert!(groups.iter().all(|g| g.value == classes.len() as i64));
        assert!(work.rows_read <= 220, "{work:?}");
        assert!(work.read_steps < 30000, "{work:?}");
        eprintln!("{} classes: {work:?}", classes.len());
    }
}

#[test]
fn wake_and_first_window_are_independent_of_unrelated_history() {
    let mut baseline = None;
    for history in [100, 1000, 10000] {
        let plan = window_plan(50, false);
        let (file, mut store) = File::new(&plan);
        events(&mut store, 1, 100, i64::from);
        // Keep the relation size fixed while the log and change index grow.
        let mut sequencer = Sequencer::open(&mut store, Default::default()).unwrap();
        for base in (101..101 + history).step_by(50) {
            let batch = (base..base + 50)
                .map(|n| QueuedEvent {
                    ingress: n,
                    principal: [1; 32],
                    target: vec![1],
                    retry_key: None,
                    plan_hash: [2; 32],
                    arguments: vec![],
                    evidence: None,
                    admitted_at_ms: 0,
                    random_seed: [1; 32],
                    provenance: None,
                })
                .collect();
            sequencer
                .submit(
                    batch,
                    &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        overlay
                            .upserts
                            .push((SOURCE, row(1, -(event.ingress as i64), 0)));
                        Ok(overlay)
                    },
                    BatchOptions::default(),
                )
                .unwrap();
        }
        let spec = image::RelationColumnSpec {
            fields: [(
                0,
                image::FieldKind::Value(commonfabric_core_store::schema::key::Kind::Int),
            )]
            .into(),
            indexes: store.image_indexes(SOURCE).unwrap(),
        };
        store.park().unwrap();
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&file.0));
        let live = space.open_space(0, |_| Ok(())).unwrap();
        let wake = live.take_work();
        let (rows, work) = live.read(|snapshot| Ok(read(snapshot, 50, &[0]))).unwrap();
        assert_eq!(rows.len(), 50);
        assert_eq!(work.rows_decoded, 50);
        eprintln!(
            "history {history}: wake {} pages, window {} pages",
            wake.pages_read, work.pages_read
        );
        assert_eq!(
            *baseline.get_or_insert((wake.pages_read, work.pages_read)),
            (wake.pages_read, work.pages_read)
        );
        live.load_relation(SOURCE, &spec).unwrap();
        let accounting = live.image_accounting();
        let loaded = live.loaded_relation(SOURCE).unwrap();
        assert_eq!(
            rows,
            WindowRead::new(INDEX, 50)
                .read(Source::Loaded(loaded), &[0])
                .unwrap()
        );
        assert!(accounting.total_bytes() > 0);
        let mut views = Views::new(10, 2048);
        let pos = Positions::default();
        let value = views.acquire(key(), Consumer::Rule(1), 0, 0, &pos, |_| {
            cached(std::rc::Rc::new(rows), &pos)
        });
        let handle = std::rc::Rc::downgrade(value);
        space
            .park_with_views(&Default::default(), |_| Ok(()), || views.park())
            .unwrap();
        assert_eq!(accounting.total_bytes(), 0);
        assert_eq!(views.retained(), 0);
        assert!(handle.upgrade().is_none());
        assert!(space.is_parked());
    }
}

#[test]
fn positioned_catch_up_reads_only_changes_inside_the_registered_key() {
    use crate::eval::invalidation::*;
    let (_file, mut store) = File::new(&window_plan(50, false));
    store.name_index(SOURCE, INDEX).unwrap();
    events(&mut store, 1, 10000, |n| i64::from(n) + 1);
    events(&mut store, 10001, 50, |_| 1);
    let input = ViewInput::Relation { relation: REL };
    let positions = |p| Positions {
        generation: 0,
        batch: p,
        inputs: [(input.clone(), p)].into(),
    };
    let range = Range {
        input: input.clone(),
        stream: Stream {
            relation: SOURCE,
            index: INDEX,
            partition: 0,
            class: 0,
        },
        lower: vec![Some(Stored::Int(1)), None, Some(Stored::Ref([0; 32]))],
        upper: vec![Some(Stored::Int(1)), None, Some(Stored::Ref([255; 32]))],
    };
    let mut reader = store.reader().unwrap();
    reader
        .read(|s| {
            assert_eq!(
                catch_up(
                    s,
                    &positions(0),
                    &positions(201),
                    0,
                    std::slice::from_ref(&range)
                )?,
                Freshness::Changed
            );
            Ok(())
        })
        .unwrap();
    let work = reader.take_work();
    assert!(
        (50..60).contains(&work.rows_read) && work.read_steps < 5000,
        "{work:?}"
    );
    reader.read(|_| Ok(())).unwrap();
    let overhead = reader.take_work().rows_read;
    reader
        .read(|s| {
            assert_eq!(
                catch_up(s, &positions(201), &positions(201), 0, &[range])?,
                Freshness::Current
            );
            assert_eq!(
                catch_up(s, &positions(1), &positions(201), 2, &[])?,
                Freshness::Cold
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(reader.take_work().rows_read, overhead);
}

#[test]
fn stable_equal_scores_resume_and_expire_without_a_write() {
    let (_file, mut store) = File::new(&window_plan(1, false));
    for moved in [false, true] {
        store
            .write(|writer| {
                for (id, pos) in [(1, if moved { 0u64 } else { 2 }), (2, 1)] {
                    let mut r = row(id, 7, id);
                    r.occurrence = Some(pos.to_be_bytes().to_vec());
                    r.expiry = (id == 2).then_some(commonfabric_core_store::TimestampSecs(5));
                    writer.upsert(SOURCE, &r)?;
                }
                Ok(())
            })
            .unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let mut window = WindowRead::new(INDEX, 1);
                let source = || Source::Sqlite(snapshot, SOURCE);
                let (first, cursor) = window.seek(source(), &[1, 2]).unwrap();
                assert_eq!(first[0].id, id(if moved { 1 } else { 2 }));
                window.after = cursor.as_ref();
                assert_eq!(
                    window.read(source(), &[1, 2]).unwrap()[0].id,
                    id(if moved { 2 } else { 1 })
                );
                assert_eq!(snapshot.next_expiry(SOURCE, 0)?, Some(5));
                window.after = None;
                window.now = 5;
                assert_eq!(snapshot.live_classes(SOURCE, INDEX, 5)?, [1, 2]);
                assert_eq!(window.read(source(), &[1, 2]).unwrap()[0].id, first[0].id);
                window.now = 6;
                assert_eq!(snapshot.live_classes(SOURCE, INDEX, 6)?, [1]);
                assert_eq!(window.read(source(), &[1, 2]).unwrap()[0].id, id(1));
                assert_eq!(snapshot.next_expiry(SOURCE, 5)?, None);
                Ok(())
            })
            .unwrap();
    }
}

fn groups(store: &Store, classes: &[u32]) -> Vec<crate::eval::derived::Group> {
    store
        .reader()
        .unwrap()
        .read(|s| Ok(crate::eval::derived::top(s, TARGET, classes, 100).unwrap()))
        .unwrap()
}

#[test]
fn removing_the_last_contributor_restores_confidentiality_and_integrity() {
    use commonfabric_core_kernel::IntegrityAtom;
    let (file, mut store) = File::new(&window_plan(3, false));
    store.install_aggregate(aggregate()).unwrap();
    let mut labels = LabelDictionary::new();
    let witness = IntegrityAtom::PolicyCertified {
        policy_id: "verified".into(),
        enforcer: None,
    };
    let classes = (0..70).collect::<Vec<_>>();
    let mut dictionary = std::collections::BTreeMap::new();
    for &class in &classes {
        let label = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(class.to_string())]],
                integrity: vec![witness.clone()],
            })
            .unwrap();
        dictionary.insert((class, 1), label);
    }
    dictionary.insert((1, 0), labels.public());
    store
        .write(|w| {
            for &class in &classes {
                let mut r = row(class, 7, class);
                r.labels.integrity = 1;
                w.upsert(SOURCE, &r)?;
            }
            Ok(())
        })
        .unwrap();
    let read_label = |store: &Store, labels: &mut LabelDictionary| {
        let result = groups(store, &classes);
        let group = &result[0];
        let label = group
            .label(labels, |c, i| dictionary.get(&(c, i)).cloned())
            .unwrap();
        (group.count, label)
    };
    for _ in 0..2 {
        assert_eq!(read_label(&store, &mut labels).0, 70);
    }
    store.write(|w| w.delete(SOURCE, &id(69))).unwrap();
    let (count, label) = read_label(&store, &mut labels);
    assert_eq!(count, 69);
    let resolved = labels.resolve(&label).unwrap();
    assert_eq!(resolved.confidentiality().len(), 69);
    assert_eq!(resolved.integrity(), std::slice::from_ref(&witness));
    store.write(|w| w.upsert(SOURCE, &row(80, 7, 1))).unwrap();
    let (_, weaker) = read_label(&store, &mut labels);
    assert!(labels.resolve(&weaker).unwrap().integrity().is_empty());
    store.write(|w| w.delete(SOURCE, &id(80))).unwrap();
    store.park().unwrap();
    let mut store = Store::open(&file.0).unwrap();
    assert_eq!(read_label(&store, &mut labels), (count, label.clone()));
    store.rebuild_aggregate(TARGET).unwrap();
    assert_eq!(read_label(&store, &mut labels), (count, label));
}

#[test]
fn exact_integer_and_decimal_sums_round_trip_after_removal() {
    for decimal in [false, true] {
        let mut plan = window_plan(3, false);
        let relation = plan.relations.get_mut(&REL).unwrap();
        let mut def = relation.fields[&KEY].clone();
        if decimal {
            def.ty.ty = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::Decimal { scale: 2 });
        }
        relation.fields.insert(COUNT, def);
        let IndexDef::Ordered { keys } = relation.indexes.get_mut(&SearchIndexId(0)).unwrap()
        else {
            panic!()
        };
        keys.insert(
            1,
            OrderKey {
                column: OrderColumn::Field { field: COUNT },
                direction: Direction::Ascending,
            },
        );
        let (_file, mut store) = File::new(&plan);
        store
            .install_aggregate(Definition {
                summand: Some(COUNT.0),
                ..aggregate()
            })
            .unwrap();
        for (id, n) in [(1, 125), (2, -23)] {
            let mut r = row(id, 1, 0);
            r.fields.insert(
                COUNT.0,
                if decimal {
                    Stored::Decimal {
                        coefficient: n,
                        scale: 2,
                    }
                } else {
                    Stored::Int(n)
                },
            );
            store.write(|w| w.upsert(SOURCE, &r)).unwrap();
        }
        assert_eq!(groups(&store, &[0])[0].value, 102);
        store.write(|w| w.delete(SOURCE, &id(2))).unwrap();
        assert_eq!(groups(&store, &[0])[0].value, 125);
    }
}

#[test]
fn grouped_count_feeds_the_window_after_every_edit_restart_and_rebuild() {
    let mut plan = window_plan(3, true);
    let mut grouped = plan.queries[&QUERY].clone();
    grouped.nodes.pop();
    grouped.output.node = NodeId(1);
    plan.queries.insert(QueryId(1), grouped);
    let mut target = plan.relations[&REL].clone();
    target.row_type = GROUP;
    target.indexes.clear();
    target.fields.insert(COUNT, target.fields[&KEY].clone());
    target.source = RelationSource::Derived {
        query: QueryId(1),
        key: vec![KEY],
        kind: DerivedKind::Grouped,
    };
    plan.relations.insert(TARGET.relation, target);
    let (file, mut store) = File::new(&plan);
    let mut labels = LabelDictionary::new();
    let classes = [(0, labels.public()), (1, labels.public())].into();
    for step in 0..36 {
        store
            .write(|w| {
                if step % 5 == 4 {
                    w.delete(SOURCE, &id(step - 1))?;
                } else {
                    w.upsert(
                        SOURCE,
                        &row(step % 17, i64::from((step * 7) % 6) - 2, step % 2),
                    )?;
                }
                Ok(())
            })
            .unwrap();
        store.park().unwrap();
        store = Store::open(&file.0).unwrap();
        for rebuild in [false, true] {
            if rebuild {
                store.rebuild_aggregate(TARGET).unwrap();
            }
            store
                .reader()
                .unwrap()
                .read(|s| {
                    let data = world(
                        &labels,
                        items(s.scan_relation(SOURCE)?.into_iter().map(Into::into)),
                    );
                    check_views(
                        &plan,
                        &data,
                        &[viewer("a"), viewer("b")],
                        &mut labels,
                        |eval, view, labels| {
                            let query = eval.plan().views[&view].query;
                            let access = crate::eval::indexed::Access {
                                source: Source::Sqlite(s, SOURCE),
                                classes: &classes,
                            };
                            // Global counts cannot answer a single instance's query.
                            let index = crate::eval::indexed::InstanceIndex::new(
                                s,
                                SOURCE,
                                commonfabric_core_store::binding::RowScope::space([1; 32]),
                            );
                            let scoped = eval.with_instance_prefix(query, &index, &classes);
                            assert!(
                                scoped
                                    .indexed_query(
                                        query,
                                        access,
                                        labels,
                                        100000,
                                        &mut EvalCounters::default()
                                    )?
                                    .is_none()
                            );
                            eval.indexed_query(
                                query,
                                access,
                                labels,
                                100000,
                                &mut EvalCounters::default(),
                            )?
                            .ok_or(Refusal::Missing)
                        },
                    );
                    Ok(())
                })
                .unwrap();
        }
    }
}

#[test]
fn parked_window_reuses_only_current_ranges_and_refills_after_trim_and_expiry() {
    use crate::demand::{Installed, Request, Sources};
    let mut plan = window_plan(2, false);
    let relation = ViewInput::Relation { relation: REL };
    plan.views.get_mut(&VIEW).unwrap().inputs.extend([
        ViewInput::PolicyPosition,
        ViewInput::GrantPosition,
        ViewInput::NextExpiry { relation: REL },
        ViewInput::Override {
            field: FieldUse {
                relation: REL,
                field: KEY,
            },
        },
    ]);
    let verified = verify_plan(&plan).unwrap();
    let installed = Installed::new(
        &verified,
        VIEW,
        &Sources {
            expiring: [REL].into(),
            ..Default::default()
        },
    )
    .unwrap();
    let (_file, mut store) = File::new(&plan);
    store.name_index(SOURCE, INDEX).unwrap();
    let mut key = key();
    key.plan = verified.hash();
    let mut views = Views::new(100, 64000);
    let mut pos = Positions {
        inputs: plan.views[&VIEW]
            .inputs
            .iter()
            .cloned()
            .map(|i| (i, 0))
            .collect(),
        ..Default::default()
    };
    let mut refreshes = 0;
    for (step, score, expected, fills) in [
        (1, 20, vec![1], 1),
        (2, 10, vec![1, 2], 2),
        (3, 1, vec![1, 2], 2),
        (4, 100, vec![4, 1], 3),
        (5, 2, vec![4, 1], 4),
        (6, 200, vec![6, 4], 5),
        (7, 0, vec![6, 4], 5),
        (8, 0, vec![4, 1], 6),
    ] {
        if step < 6 {
            events(&mut store, step, 1, |_| score);
        } else if step == 6 {
            let mut r = row(6, score, 0);
            r.expiry = Some(commonfabric_core_store::TimestampSecs(7));
            store.write(|w| w.upsert(SOURCE, &r)).unwrap();
        }
        if step <= 6 {
            pos.batch = step.into();
            pos.inputs.insert(relation.clone(), step.into());
        }
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                pos.tick(step.into());
                pos.schedule_expiry(s, SOURCE, step.into())?;
                let request = Request {
                    key: key.clone(),
                    consumer: Consumer::Subscription { session: 1, id: 1 },
                    now: step.into(),
                    floor: if step >= 5 { 5 } else { 0 },
                    current: &pos,
                };
                let ids = installed
                    .acquire_at(&mut views, request, s, || {
                        refreshes += 1;
                        let mut window = WindowRead::new(INDEX, 2);
                        window.now = step.into();
                        let selected = window.tracked(Source::Sqlite(s, SOURCE), &[0], 0).unwrap();
                        Cached {
                            value: selected.rows.into_iter().map(|r| r.id).collect::<Vec<_>>(),
                            interests: selected.interests,
                            ranges: selected.ranges,
                            bytes: 2048,
                            positions: pos.clone(),
                        }
                    })
                    .unwrap();
                assert_eq!(ids, &expected.into_iter().map(id).collect::<Vec<_>>());
                assert_eq!(refreshes, fills);
                Ok(())
            })
            .unwrap();
        assert_eq!(reader.take_work().rows_written, 0);
        views.disconnect(1, step.into());
    }
}

#[test]
fn t_view_23_opposing_class_orders_build_once_and_track_changed_scores() {
    let mut plan = window_plan(50, false);
    let relation = plan.relations.get_mut(&REL).unwrap();
    relation.fields.insert(COUNT, relation.fields[&KEY].clone());
    let IndexDef::Ordered { keys } = relation.indexes.get_mut(&SearchIndexId(0)).unwrap() else {
        panic!()
    };
    keys.insert(
        1,
        OrderKey {
            column: OrderColumn::Field { field: COUNT },
            direction: Direction::Ascending,
        },
    );
    let (_file, mut store) = File::new(&plan);
    store
        .install_aggregate(Definition {
            summand: Some(COUNT.0),
            ..aggregate()
        })
        .unwrap();
    let contribution = |n: u32, class: u32, value: i64| {
        let mut r = row(n * 2 + class, n.into(), class);
        r.fields.insert(COUNT.0, Stored::Int(value));
        r
    };
    for base in (0..10_000).step_by(100) {
        store
            .write(|writer| {
                for n in base..base + 100 {
                    writer.upsert(SOURCE, &contribution(n, 0, n.into()))?;
                    writer.upsert(
                        SOURCE,
                        &contribution(n, 1, 10_000 - i64::from(n) + i64::from(n == 5000)),
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }
    let mut viewers = Vec::new();
    for turn in 0..4 {
        if turn == 3 {
            viewers.clear();
        }
        if turn == 2 {
            store
                .write(|w| w.upsert(SOURCE, &contribution(3000, 0, 3002)))
                .unwrap();
        }
        let mut reader = store.reader().unwrap();
        let groups = reader
            .read(|s| Ok(crate::eval::derived::top(s, TARGET, &[1, 0], 50).unwrap()))
            .unwrap();
        assert_eq!(groups.len(), 50);
        assert_eq!(groups[0].value, if turn >= 2 { 10_002 } else { 10_001 });
        let work = reader.take_work();
        viewers.push(reader);
        let built = turn == 0 || turn == 3;
        assert_eq!(work.combined_builds, u64::from(built));
        if !built {
            assert!(work.rows_read < 160, "{work:?}");
        }
    }
}
