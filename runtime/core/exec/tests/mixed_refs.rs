use commonfabric_core_exec::{
    Datum, Refusal, RowKey, Value,
    availability::{Reason, compute},
    label_test::{Candidate, Required},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, IntegrityPattern, Label, LabelDictionary, MemoPosition,
    make_principal,
};

fn id(n: u32) -> Id {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Id::from_bytes(bytes)
}

fn viewer(facts: &[Atom]) -> Clearance {
    Clearance::new(
        &make_principal(0, facts),
        &[],
        MemoPosition::default(),
        None,
    )
}

fn floor() -> Clearance {
    Clearance::new(
        &make_principal(0, &[]),
        &[IntegrityPattern::AuthoredBy {
            sender: Some("reviewer".into()),
            message_id: None,
        }],
        MemoPosition::default(),
        None,
    )
}

fn trusted() -> Label {
    Label {
        integrity: vec![IntegrityAtom::AuthoredBy {
            sender: "reviewer".into(),
            message_id: None,
        }],
        ..Default::default()
    }
}

#[test]
fn t_label_29_row_modes_handler_and_derived_consumers() {
    let mut labels = LabelDictionary::new();
    let good = Datum::new(Value::Int(1), labels.intern(trusted()).unwrap());
    let public = labels.public();
    let bad = Datum::new(Value::Int(2), public.clone());
    let mut rows = [good.clone(), bad.clone()]
        .into_iter()
        .enumerate()
        .map(|(n, field)| Candidate {
            field,
            key: RowKey {
                relation: RelationId(1),
                id: id(n as u32),
            },
            allow_skip: true,
        })
        .collect::<Vec<_>>();
    let mut reader = Required {
        viewer: &viewer(&[]),
        floor: &floor(),
        labels: &mut labels,
    };
    let mut audit = vec![];
    assert_eq!(
        reader
            .rows(RowSetMode::Strict, &public, &rows, |_| panic!())
            .unwrap_err()
            .reason,
        Reason::Refused
    );
    let result = reader
        .rows(RowSetMode::Skip, &public, &rows, |key| {
            audit.push(key.clone());
            Ok(())
        })
        .unwrap();
    let plain = rows
        .iter()
        .filter(|row| {
            reader
                .labels
                .satisfies_integrity_id(reader.floor, &row.field.label)
                == Ok(true)
        })
        .map(|row| row.key.clone())
        .collect::<Vec<_>>();
    assert_eq!(result.rows, plain);
    assert_eq!(result.rows, [rows[0].key.clone()]);
    assert_eq!(audit, [rows[1].key.clone()]);
    rows[1].allow_skip = false;
    assert!(
        reader
            .rows(RowSetMode::Skip, &public, &rows, |_| panic!())
            .is_err()
    );
    let mut writes = 0;
    reader
        .handler(std::slice::from_ref(&good), |_| writes += 1)
        .unwrap();
    assert!(
        reader
            .handler(&[good, bad.clone()], |_| writes += 1)
            .is_err()
    );
    assert_eq!(writes, 1);
    let derived = reader.derive(&Ok(bad), |_| panic!());
    assert_eq!(derived.as_ref().unwrap_err().reason, Reason::Refused);
    assert_eq!(
        compute(&[derived], |_| panic!()).unwrap_err().reason,
        Reason::Refused
    );
}

#[test]
fn t_label_29_membership_and_a_refusal_are_indistinguishable_across_private_worlds() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let fact = Atom::User("reader".into());
    let authorized = viewer(std::slice::from_ref(&fact));
    for reviewed in [true, false] {
        let secret = labels
            .intern(Label {
                confidentiality: vec![vec![fact.clone()]],
                integrity: if reviewed {
                    trusted().integrity
                } else {
                    vec![]
                },
            })
            .unwrap();
        let rows = [Candidate {
            field: Datum::new(Value::Int(7), secret.clone()),
            key: RowKey {
                relation: RelationId(3),
                id: id(2),
            },
            allow_skip: true,
        }];
        let mut reader = Required {
            viewer: &authorized,
            floor: &floor(),
            labels: &mut labels,
        };
        let result = reader
            .rows(RowSetMode::Skip, &public, &rows, |_| Ok(()))
            .unwrap();
        assert_eq!(result.rows.len(), usize::from(reviewed));
        assert_eq!(
            reader.labels.can_access_id(&viewer(&[]), &result.existence),
            Ok(false)
        );
        assert_eq!(
            result.deliver(&viewer(&[]), &mut labels),
            Err(Refusal::Unavailable)
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "../../tests/browser/fixture.rs"]
#[allow(dead_code)]
mod fixture;

#[cfg(not(target_arch = "wasm32"))]
mod durable {
    use super::fixture::*;
    use super::*;
    use commonfabric_core_exec::{
        Row, VerifiedPlan, World,
        cfc::Session,
        demand::{Cached, Consumer, Key, Views},
        eval::{
            EvalCounters, Evaluator,
            invalidation::{Change, Positions},
        },
        instances::{Field, Shape},
        members::{Interface, Listing, Member, Plans, Projection, Read, Window, Work},
    };
    use commonfabric_core_store::{
        binding::{self, Error, Result, Snapshot, Store, Writer},
        instances::Labeled,
        schema::{Index, RelationKey, Value as Stored, key::Kind},
    };
    use std::{collections::BTreeMap, path::PathBuf};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "mixed-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn open(&self, name: &str) -> Store {
            let mut store = Store::open(self.0.join(name)).unwrap();
            store.prepare_instances().unwrap();
            store
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    const TITLE: FieldId = FieldId(42);
    const SOURCE: RelationKey = RelationKey {
        lineage: LineageId([0; 32]),
        relation: REL,
    };

    fn name(s: &str) -> ExportName {
        ExportName {
            current: s.into(),
            former: Default::default(),
        }
    }

    fn plan(n: u32) -> ExecutablePlan {
        let mut plan = fixture();
        plan.header.lineage = LineageId(*id(n).as_bytes());
        plan.templates.clear();
        plan.functions.clear();
        plan.handlers.clear();
        plan.interface = Default::default();
        plan.types.truncate(3);
        plan.types.push(TypeDef::String);
        let title = field(TypeId(3));
        plan.types[ROW.0 as usize] = TypeDef::Row {
            fields: [(KEY, title.clone())].into(),
        };
        let relation = plan.relations.get_mut(&REL).unwrap();
        relation.fields.get_mut(&KEY).unwrap().ty = title.clone();
        relation.allow_skip = true;
        let mut query = point_query();
        query.parameters.clear();
        query.nodes[0].operator = Operator::Scan { relation: REL };
        plan.queries.insert(QUERY, query);
        let view = plan.views.get_mut(&VIEW).unwrap();
        view.row_type = ROW;
        view.template = None;
        plan.interface.outputs.insert(
            VIEW,
            ExportOutput {
                name: name("public"),
                row_type: ROW,
                label: LabelExpr::Dynamic,
                fields: [(
                    ExportFieldId(1),
                    ExportField {
                        name: name("title"),
                        field: KEY,
                        ty: title,
                    },
                )]
                .into(),
            },
        );
        plan
    }

    fn shape() -> Shape {
        Shape {
            allow_skip: true,
            fields: [(
                TITLE,
                Field {
                    kind: Kind::Text,
                    optional: false,
                    name: Some(name("title")),
                },
            )]
            .into(),
            ..Default::default()
        }
    }
    fn interface() -> Interface {
        Interface::new(id(55), VIEW, shape(), Shape::default()).unwrap()
    }

    fn evaluate(verified: &VerifiedPlan<'_>, instance: Id, title: Stored) -> Projection {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            viewer(&[]),
            vec![],
            vec![],
            0,
        );
        let Stored::Text(bytes) = title else { panic!() };
        let value = Datum::new(
            Value::Text(Text::from_index_key(&bytes).unwrap()),
            public.clone(),
        );
        let world = World {
            existence: [(REL, public.clone())].into(),
            field_labels: [((REL, KEY), public.clone())].into(),
            rows: [(
                RowKey {
                    relation: REL,
                    id: instance,
                },
                Row {
                    existence: public,
                    fields: [(KEY, value)].into(),
                },
            )]
            .into(),
            ..Default::default()
        };
        let mut counts = EvalCounters::default();
        let projection = Projection::evaluate(
            &Evaluator::new(
                verified,
                &world,
                &session,
                &commonfabric_core_ir::identity::SpaceIdentity::new(&[1; 32]),
                &Default::default(),
                &Default::default(),
            ),
            VIEW,
            &mut labels,
            10000,
            &mut counts,
            |_| Ok(0),
        )
        .unwrap();
        assert_eq!(counts.query_evaluations, 1);
        projection
    }

    fn text(n: u32) -> Stored {
        Stored::text(&Text::from(format!("{n:05}").as_str()))
    }
    fn put(writer: &Writer<'_>, instance: Id, n: u32) -> Result<()> {
        writer.upsert(
            SOURCE,
            &binding::Row {
                id: *instance.as_bytes(),
                partition: 0,
                owner: [0; 32],
                issuer: None,
                labels: Default::default(),
                expiry: None,
                version: 0,
                occurrence: None,
                fields: [(KEY.0, text(n))].into(),
                field_labels: Default::default(),
                reference_labels: Default::default(),
                visibility: [(Index::Owner, 0)].into(),
            },
        )
    }

    fn window(
        snapshot: &Snapshot<'_>,
        interface: &Interface,
        limit: usize,
        descending: bool,
        work: &mut Work,
    ) -> Result<Vec<Listing>> {
        let mut labels = LabelDictionary::new();
        let classes = [(0, labels.public())].into();
        interface.window(
            snapshot,
            &mut Read {
                classes: &classes,
                clearance: &viewer(&[]),
                labels: &mut labels,
                mode: RowSetMode::Strict,
                audit: &mut |_| panic!(),
            },
            &Window {
                order: TITLE,
                descending,
                predicates: Default::default(),
                limit,
            },
            work,
            |_| true,
        )
    }

    fn branch_projection(
        verified: &VerifiedPlan<'_>,
        classes: &commonfabric_core_store::labels::LabelStore,
        columns: &BTreeMap<u32, u32>,
        row: &mut commonfabric_core_store::instances::InterfaceRow,
        titles: &[Stored],
        ceiling: Label,
        declared: Label,
    ) -> Result<bool> {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            viewer(&[Atom::User("reader".into()), Atom::User("team".into())]),
            vec![],
            vec![],
            0,
        );
        let world = World {
            existence: [(REL, public.clone())].into(),
            existence_ceilings: [(REL, labels.intern(ceiling).unwrap())].into(),
            field_labels: [((REL, KEY), labels.intern(declared).unwrap())].into(),
            rows: titles
                .iter()
                .enumerate()
                .map(|(n, title)| {
                    let Stored::Text(bytes) = title else { panic!() };
                    let value = Datum::new(
                        Value::Text(Text::from_index_key(bytes).unwrap()),
                        public.clone(),
                    );
                    (
                        RowKey {
                            relation: REL,
                            id: id(n as u32 + 1),
                        },
                        Row {
                            existence: public.clone(),
                            fields: [(KEY, value)].into(),
                        },
                    )
                })
                .collect(),
            ..Default::default()
        };
        Projection::reproject(
            &Evaluator::new(
                verified,
                &world,
                &session,
                &commonfabric_core_ir::identity::SpaceIdentity::new(&[1; 32]),
                &Default::default(),
                &Default::default(),
            ),
            VIEW,
            &mut labels,
            classes,
            columns,
            row,
        )
    }

    #[test]
    fn stored_members_guard_present_and_absent_rows_on_main_and_fork() -> Result<()> {
        use commonfabric_core_store::{
            instances::{Instance, InterfaceSource},
            labels::LabelStore,
        };
        let dir = Directory::new();
        let mut store = dir.open("stored");
        let plan = plan(0);
        store.install_plan(&plan)?;
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let member = Instance {
            id: id(1),
            plan: executable_hash(&plan).unwrap(),
            owner: None,
            lineage: SOURCE.lineage,
        };
        let mut classes = LabelStore::open(&store).unwrap();
        let private = Label {
            confidentiality: vec![vec![Atom::User("team".into())]],
            ..Default::default()
        };
        let declared = Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        };
        let mut combined = private.clone();
        combined
            .confidentiality
            .extend(declared.confidentiality.clone());
        let ids = classes
            .intern_labels(
                &mut store,
                &[
                    Label::default(),
                    private.clone(),
                    declared.clone(),
                    combined,
                ],
            )
            .unwrap();
        store.write(|writer| {
            put(writer, member.id, 1)?;
            writer.project_interface(
                id(55),
                id(2),
                &member,
                InterfaceSource {
                    lineage: SOURCE.lineage.0,
                    relation: REL.0,
                    row: *member.id.as_bytes(),
                    columns: [(TITLE.0, KEY.0)].into(),
                },
                &[(TITLE, commonfabric_core_store::schema::key::Kind::Text)].into(),
            )
        })?;
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            viewer(&[]),
            vec![],
            vec![],
            0,
        );
        let world = World {
            existence: [(REL, public)].into(),
            existence_ceilings: [(REL, labels.intern(private).unwrap())].into(),
            field_labels: [((REL, KEY), labels.intern(declared).unwrap())].into(),
            ..Default::default()
        };
        let identity = commonfabric_core_ir::identity::SpaceIdentity::new(&[1; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        store.read(|s| {
            for batch in [None, Some(s.image_positions()?.batch)] {
                let mut read = |present: bool| {
                    s.projected_interfaces(
                        id(55),
                        Some(TITLE),
                        batch,
                        &[],
                        |source, row| {
                            let current = if present {
                                s.get(source.key(), &source.row)?
                            } else {
                                None
                            };
                            Projection::stored(
                                &evaluator,
                                &mut labels,
                                &classes,
                                source,
                                current.as_ref(),
                                row,
                            )
                        },
                        |_, _, _| panic!(),
                    )
                };
                let rows = read(true)?;
                assert_eq!(rows[0].1.existence, ids[1]);
                assert_eq!(rows[0].1.fields[&TITLE.0].label(), ids[3]);
                assert!(read(false).is_err());
            }
            Ok(())
        })
    }

    #[test]
    fn branch_scan_preserves_membership_ceiling_and_declared_field_class() -> Result<()> {
        use commonfabric_core_store::labels::LabelStore;
        let dir = Directory::new();
        let mut store = dir.open("strict");
        let plan = plan(0);
        store.install_plan(&plan)?;
        let member = Member {
            instance: id(1),
            plan: executable_hash(&plan).unwrap(),
        };
        let mut plans = Plans::new(1, |_| Ok(Some(encode_executable(&plan).unwrap())));
        let membership = Label {
            confidentiality: vec![vec![Atom::User("team".into())]],
            ..Default::default()
        };
        let declared = Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        };
        let mut combined = membership.clone();
        combined
            .confidentiality
            .extend(declared.confidentiality.clone());
        let mut classes = LabelStore::open(&store).unwrap();
        let ids = classes
            .intern_labels(
                &mut store,
                &[
                    Label::default(),
                    membership.clone(),
                    declared.clone(),
                    combined,
                ],
            )
            .unwrap();
        interface().commit(&mut store, |interface, w| {
            put(w, member.instance, 1)?;
            Ok((
                (),
                interface.maintain(w, id(2), member, &mut plans, |verified, _, instance, _| {
                    Ok(evaluate(verified, instance, text(1)))
                })?,
            ))
        })?;
        store.read(|snapshot| {
            let rows = snapshot.projected_interfaces(
                id(55),
                Some(TITLE),
                Some(snapshot.image_positions()?.batch),
                &[],
                |_, _| panic!("physical labels bypassed CFC"),
                |_, columns, row| {
                    branch_projection(
                        &plans.load(member.plan)?.verified(),
                        &classes,
                        columns,
                        row,
                        &[text(2)],
                        membership.clone(),
                        declared.clone(),
                    )
                },
            )?;
            assert_eq!(rows[0].1.existence, ids[1]);
            assert_eq!(rows[0].1.fields[&TITLE.0].label(), ids[3]);
            Ok(())
        })
    }

    #[test]
    fn maintained_member_resolves_fork_edits_and_tombstones_before_ordering() -> Result<()> {
        let dir = Directory::new();
        let mut store = dir.open("members");
        let mut plan = plan(0);
        // The exported title belongs to the first row by title on this image.
        plan.constants[0] = Constant::Value {
            ty: INT,
            value: Literal::Int { value: 1 },
        };
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes.push(QueryNode {
            row_type: ROW,
            operator: Operator::Window {
                from: query.output.clone(),
                spec: commonfabric_core_ir::plan::Window {
                    order: vec![
                        OrderKey {
                            column: OrderColumn::Field { field: KEY },
                            direction: Direction::Ascending,
                        },
                        OrderKey {
                            column: OrderColumn::RowIdentity,
                            direction: Direction::Ascending,
                        },
                    ],
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: ConstantId(0) },
                },
            },
        });
        query.output.node = NodeId(1);

        store.install_plan(&plan)?;
        let member = Member {
            instance: id(1),
            plan: executable_hash(&plan).unwrap(),
        };
        let mut plans = Plans::new(1, |_| Ok(Some(encode_executable(&plan).unwrap())));
        let mut relation = interface();
        relation.commit(&mut store, |interface, w| {
            put(w, member.instance, 1)?;
            Ok((
                (),
                interface.maintain(w, id(2), member, &mut plans, |verified, _, instance, _| {
                    Ok(evaluate(verified, instance, text(1)))
                })?,
            ))
        })?;
        let (batch, mut fork) = store.read(|s| {
            Ok((
                s.image_positions()?.batch,
                s.get(SOURCE, member.instance.as_bytes())?.unwrap(),
            ))
        })?;
        use commonfabric_core_store::{
            log::EventOutcome,
            sequencer::{
                BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer,
            },
        };
        // Replace the same occurrence on main in the next commit. Its old
        // source must remain addressable at the fork's batch.
        let replacement = Member {
            instance: id(3),
            ..member
        };
        let mut fresh = fork.clone();
        fresh.id = *replacement.instance.as_bytes();
        fresh.fields.insert(KEY.0, text(3));
        let event = QueuedEvent {
            ingress: 1,
            principal: [3; 32],
            target: vec![1],
            retry_key: None,
            plan_hash: member.plan.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 12,
            random_seed: [1; 32],
            provenance: None,
        };
        let mut refresh = None;
        let report = Sequencer::open(&mut store, BatchLimits::default())?.submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                edit.upserts.push((SOURCE, fresh.clone()));
                Ok(edit)
            },
            BatchOptions {
                write_plane: Some(Box::new(|w, _| {
                    refresh = Some(relation.maintain(
                        w,
                        id(2),
                        replacement,
                        &mut plans,
                        |verified, _, instance, _| {
                            Ok(evaluate(
                                verified,
                                instance,
                                w.get(SOURCE, instance.as_bytes())?.unwrap().fields[&KEY.0].clone(),
                            ))
                        },
                    )?);
                    Ok(())
                })),
                ..Default::default()
            },
        )?;
        assert_eq!(report.durable.batch, batch + 1);
        relation.publish(refresh.unwrap());
        fork.fields.insert(KEY.0, text(4));
        let mut classes = commonfabric_core_store::labels::LabelStore::open(&store).unwrap();
        classes
            .intern_labels(&mut store, &[Label::default()])
            .unwrap();
        store.read(|s| {
            for (at, expected) in [(Some(batch), text(2)), (None, text(3))] {
                let rows = s.projected_interfaces(
                    id(55),
                    Some(TITLE),
                    at,
                    &[],
                    |_, _| panic!("raw row bypassed evaluator"),
                    |view, columns, row| {
                        assert_eq!(row.instance, *member.instance.as_bytes());
                        assert_eq!(view, VIEW.0);
                        assert_eq!(columns[&TITLE.0], KEY.0);
                        branch_projection(
                            &plans.load(member.plan)?.verified(),
                            &classes,
                            columns,
                            row,
                            &[fork.fields[&KEY.0].clone(), text(2)],
                            Label::default(),
                            Label::default(),
                        )
                    },
                )?;
                assert_eq!(
                    rows[0].1.fields[&TITLE.0],
                    commonfabric_core_store::instances::InterfaceCell::Value(Labeled {
                        value: expected,
                        label: 0
                    })
                );
            }
            assert!(
                s.projected_interfaces(
                    id(55),
                    Some(TITLE),
                    Some(batch),
                    &[*member.instance.as_bytes()],
                    |_, _| panic!("removed member was read"),
                    |_, _, _| panic!("removed member was evaluated")
                )?
                .is_empty()
            );
            Ok(())
        })
    }

    #[test]
    fn t_data_12_10000_distinct_verified_plans_warm_and_after_park() {
        let dir = Directory::new();
        let mut store = dir.open("members");
        store.install_plan(&plan(0)).unwrap();
        let mut code = BTreeMap::new();
        let members = (1..=10000)
            .map(|n| {
                let executable = plan(n);
                let hash = executable_hash(&executable).unwrap();
                code.insert(hash, encode_executable(&executable).unwrap());
                Member {
                    instance: id(n),
                    plan: hash,
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(code.len(), 10000);
        let fetch = |hash| Ok(code.get(&hash).cloned());
        let mut plans = Plans::new(32, fetch);
        let mut relation = interface();
        for chunk in members.chunks(40) {
            let changes = store
                .write(|w| {
                    let mut changes = vec![];
                    for &member in chunk {
                        let n =
                            u32::from_be_bytes(member.instance.as_bytes()[..4].try_into().unwrap());
                        put(w, member.instance, 10001 - n)?;
                        changes.push(relation.maintain(
                            w,
                            member.instance,
                            member,
                            &mut plans,
                            |p, _, instance, map| {
                                assert_eq!(map[&TITLE], KEY);
                                Ok(evaluate(
                                    p,
                                    instance,
                                    w.get(SOURCE, instance.as_bytes())?.unwrap().fields[&KEY.0]
                                        .clone(),
                                ))
                            },
                        )?);
                    }
                    Ok(changes)
                })
                .unwrap();
            for change in changes {
                relation.publish(change);
            }
        }
        assert_eq!(
            (plans.work.plans_loaded, plans.work.plan_evals),
            (10000, 10000)
        );
        for phase in ["maintained", "wake"] {
            if phase == "wake" {
                store.park().unwrap();
                store = dir.open("members");
                relation = interface();
                plans = Plans::new(32, fetch);
            }
            plans.work = Work::default();
            let mut reader = store.reader().unwrap();
            reader.take_work();
            let rows = reader
                .read(|s| window(s, &relation, 20, false, &mut plans.work))
                .unwrap();
            let io = reader.take_work();
            assert_eq!(io.read_sorts, 0);
            assert!(io.read_steps < 1500, "{io:?}");
            assert_eq!(rows[0].occurrence, id(10000));
            assert_eq!(rows[19].occurrence, id(9981));
            let mut labels = LabelDictionary::new();
            let classes = [(0, labels.public())].into();
            let mut access = Read {
                classes: &classes,
                clearance: &viewer(&[]),
                labels: &mut labels,
                mode: RowSetMode::Strict,
                audit: &mut |_| panic!(),
            };
            let titles = relation.select(&rows, TITLE, &mut access, &mut plans, |_, _, _| panic!());
            assert_eq!(titles[0].as_ref().unwrap().value, text(1));
            assert_eq!(
                plans.work,
                Work {
                    rows_read: 20,
                    ..Default::default()
                }
            );
            println!("10000 members / 10000 plans {phase} {:?}", plans.work);
        }
        let mut views = Views::new(0, 10000);
        let key = Key {
            plan: PlanHash([0; 32]),
            view: VIEW,
            parameters: vec![],
            class: vec![],
            window: vec![],
        };
        let refresh = |store: &Store, relation: &Interface| {
            store
                .reader()
                .unwrap()
                .read(|s| {
                    Ok(Cached {
                        interests: relation.interests(s, Default::default())?,
                        positions: Positions::default(),
                        ranges: vec![],
                        bytes: 1,
                        value: window(s, relation, 1, false, &mut Work::default())?[0].occurrence,
                    })
                })
                .unwrap()
        };
        assert_eq!(
            *views.acquire(
                key.clone(),
                Consumer::Parent(1),
                0,
                0,
                &Positions::default(),
                |_| refresh(&store, &relation)
            ),
            id(10000)
        );
        plans.work = Work::default();
        let member = members[0];
        relation
            .commit(&mut store, |r, w| {
                put(w, member.instance, 0)?;
                Ok((
                    (),
                    r.maintain(
                        w,
                        member.instance,
                        member,
                        &mut plans,
                        |p, _, instance, _| {
                            Ok(evaluate(
                                p,
                                instance,
                                w.get(SOURCE, instance.as_bytes())?.unwrap().fields[&KEY.0].clone(),
                            ))
                        },
                    )?,
                ))
            })
            .unwrap();
        assert_eq!(
            plans.work,
            Work {
                plans_loaded: 1,
                plan_evals: 1,
                rows_read: 0
            }
        );
        println!("single-member edit {:?}", plans.work);
        assert_eq!(
            views.commit(
                &[Change::Input(&ViewInput::Relation { relation: REL })],
                |_, _| refresh(&store, &relation)
            ),
            1
        );
        assert_eq!(
            *views.acquire(
                key,
                Consumer::Parent(1),
                0,
                0,
                &Positions::default(),
                |_| panic!()
            ),
            id(1)
        );
        let rows = store
            .reader()
            .unwrap()
            .read(|s| window(s, &relation, 5, false, &mut Work::default()))
            .unwrap();
        plans.work = Work::default();
        let mut labels = LabelDictionary::new();
        let classes = [(0, labels.public())].into();
        let mut access = Read {
            classes: &classes,
            clearance: &viewer(&[]),
            labels: &mut labels,
            mode: RowSetMode::Strict,
            audit: &mut |_| panic!(),
        };
        let extra = relation.select(&rows, COUNT, &mut access, &mut plans, |_, _, ids| {
            Ok(ids
                .iter()
                .map(|&id| {
                    (
                        id,
                        Ok(Labeled {
                            value: Stored::Ref(*id.as_bytes()),
                            label: 0,
                        }),
                    )
                })
                .collect())
        });
        assert_eq!(extra.len(), 5);
        assert_eq!((plans.work.plans_loaded, plans.work.plan_evals), (4, 5));
    }

    #[test]
    fn view_22_generated_edits_match_a_fresh_evaluation_in_both_directions() {
        let dir = Directory::new();
        let mut store = dir.open("edits");
        store.install_plan(&plan(0)).unwrap();
        let executable = plan(1);
        let hash = executable_hash(&executable).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
        let mut plans = Plans::new(2, |_| Ok(Some(encode_executable(&executable)?)));
        let mut relation = interface();
        let mut source = BTreeMap::new();
        let mut seed = 9182u32;
        for step in 0..72 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let instance = id(seed % 13);
            let value = seed % 9;
            let member = Member {
                instance,
                plan: hash,
            };
            if step % 5 == 4 {
                source.remove(&instance);
                relation
                    .commit(&mut store, |r, w| {
                        w.delete(SOURCE, instance.as_bytes())?;
                        Ok(((), r.remove(w, instance)?))
                    })
                    .unwrap();
            } else {
                let result = relation.commit(&mut store, |r, w| {
                    put(w, instance, value)?;
                    let change = r.maintain(w, instance, member, &mut plans, |p, _, i, _| {
                        Ok(evaluate(p, i, text(value)))
                    })?;
                    if step % 11 == 0 {
                        return Err(Error::Format("Aborted edit"));
                    }
                    Ok(((), change))
                });
                if step % 11 == 0 {
                    assert!(result.is_err());
                } else {
                    result.unwrap();
                    source.insert(instance, value);
                }
            }
            if step % 17 == 0 {
                store.park().unwrap();
                store = dir.open("edits");
                relation = interface();
            }
            let mut rebuilt = source
                .iter()
                .map(|(&i, &v)| {
                    (
                        v,
                        Listing {
                            occurrence: i,
                            member: Member {
                                instance: i,
                                plan: hash,
                            },
                            existence: 0,
                            fields: [(
                                TITLE,
                                evaluate(&verified, i, text(v)).fields.remove(&KEY).unwrap(),
                            )]
                            .into(),
                        },
                    )
                })
                .collect::<Vec<_>>();
            let mut reader = store.reader().unwrap();
            for reverse in [true, false] {
                rebuilt.sort_by_key(|(v, row)| (if reverse { 9 - *v } else { *v }, row.occurrence));
                let actual = reader
                    .read(|s| window(s, &relation, 100, reverse, &mut Work::default()))
                    .unwrap();
                assert_eq!(
                    actual,
                    rebuilt
                        .iter()
                        .map(|(_, row)| row.clone())
                        .collect::<Vec<_>>()
                );
            }
            let actual = reader.read(|s| s.scan_relation(SOURCE)).unwrap();
            assert_eq!(actual.len(), source.len());
            for row in actual {
                assert_eq!(row.fields[&KEY.0], text(source[&Id::from_bytes(row.id)]));
            }
        }
    }

    #[test]
    fn view_85_marks_survive_reopen_without_transient_reasons() {
        let dir = Directory::new();
        let mut store = dir.open("marks");
        let executable = plan(1);
        let hash = executable_hash(&executable).unwrap();
        let mut plans = Plans::new(2, |_| Ok(Some(encode_executable(&executable)?)));
        let mut relation = interface();
        let reasons = [
            Reason::Pending,
            Reason::Refused,
            Reason::Obsolete {
                guidance: Some("upgrade".into()),
            },
            Reason::Error {
                kind: "export".into(),
                message: "unavailable".into(),
            },
        ];
        for n in 0..6 {
            let instance = id(n);
            let value = if n < 4 {
                Err((0, reasons[n as usize].clone()))
            } else {
                Ok(Labeled {
                    value: text(n),
                    label: 0,
                })
            };
            relation
                .commit(&mut store, |r, w| {
                    Ok((
                        (),
                        r.maintain(
                            w,
                            instance,
                            Member {
                                instance,
                                plan: hash,
                            },
                            &mut plans,
                            |_, _, _, _| {
                                Ok(Projection {
                                    existence: 0,
                                    fields: [(KEY, value)].into(),
                                })
                            },
                        )?,
                    ))
                })
                .unwrap();
        }
        for wake in [false, true] {
            if wake {
                store.park().unwrap();
                store = dir.open("marks");
                relation = interface();
            }
            for desc in [false, true] {
                let rows = store
                    .reader()
                    .unwrap()
                    .read(|s| window(s, &relation, 10, desc, &mut Work::default()))
                    .unwrap();
                assert_eq!(rows.len(), 6);
                assert_eq!(rows[0].occurrence, id(if desc { 5 } else { 4 }));
                for (i, reason) in reasons.iter().enumerate() {
                    let expected = if wake && i == 0 {
                        Reason::Syncing
                    } else {
                        reason.clone()
                    };
                    assert_eq!(rows[i + 2].fields[&TITLE], Err((0, expected)));
                }
            }
        }
    }

    use commonfabric_core_exec::{
        instances::{Contract, Creation, State, field_reference},
        label_test::{self, Authenticate, Gesture},
        members::from_reader,
        pattern_refs::{self, Access, Application, PerRowRef, Site},
    };
    use commonfabric_core_ir::{identity::SpaceIdentity, partition::Partition};
    use commonfabric_core_store::instances::{Link, Source};

    const SITE: SiteId = SiteId([7; 32]);
    const PARTITION: Partition<'static> = Partition::Space { space: "local" };
    const BOUND: InputId = InputId(0);
    const OPEN: InputId = InputId(1);

    fn number(n: i64) -> Labeled {
        Labeled {
            value: Stored::Int(n),
            label: 0,
        }
    }
    fn source(n: i64) -> Source {
        Source::Value(number(n))
    }
    fn dynamic_plan(n: u32) -> ExecutablePlan {
        let mut executable = plan(n);
        for input in [BOUND, OPEN] {
            executable.inputs.insert(
                input,
                InputDef {
                    wish: None,
                    scope: None,
                    ty: INT,
                    kind: InputKind::Value,
                    default: None,
                    requires_integrity: None,
                },
            );
        }
        executable
    }
    fn site() -> Site {
        Site::new(
            SITE,
            [(OPEN, Contract::Value(Kind::Int))].into(),
            Some((VIEW, shape())),
        )
    }
    fn app(slot: i64, n: i64) -> Application {
        Application {
            slot,
            location: 0,
            supplied: [(OPEN, source(n))].into(),
        }
    }
    fn creation(space: &SpaceIdentity, ingress: u64) -> Creation<'_> {
        Creation {
            space,
            site: SITE,
            ingress,
            ordinal: 0,
            owner: None,
        }
    }
    fn install_plan(store: &mut Store, n: u32) -> i64 {
        let executable = dynamic_plan(n);
        store.install_plan(&executable).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
        let mut p = pattern_refs::pattern(id(100), &verified).unwrap();
        p.bind(BOUND, source(n as i64), &Shape::default()).unwrap();
        store
            .write(|w| pattern_refs::store(w, &verified, &p.reference(), |_| Ok(Shape::default())))
            .unwrap()
    }

    #[test]
    fn t_data_22_binding_transfer_admission_and_fresh_state() {
        let dir = Directory::new();
        let mut store = dir.open("home");
        let executable = dynamic_plan(1);
        let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
        let mut p = pattern_refs::pattern(id(100), &verified).unwrap();
        let empty = Shape::default();
        assert!(p.bind(InputId(9), source(4), &empty).is_err());
        assert!(
            p.bind(
                BOUND,
                Source::Value(Labeled {
                    value: Stored::Bool(true),
                    label: 0
                }),
                &empty
            )
            .is_err()
        );
        p.bind(BOUND, source(1), &empty).unwrap();
        assert!(p.bind(BOUND, source(2), &empty).is_err());
        let reference = p.reference();
        let save = |w: &Writer<'_>| {
            pattern_refs::store(w, &verified, &reference, |_| Ok(Shape::default()))
        };
        assert!(store.write(save).is_err());
        store.install_plan(&executable).unwrap();
        let slot = store.write(save).unwrap();
        let read = store
            .reader()
            .unwrap()
            .read(|s| s.pattern_reference(slot))
            .unwrap()
            .unwrap();
        assert_eq!(reference, read);
        assert_eq!(
            slot,
            store
                .write(|w| pattern_refs::store(w, &verified, &read, |_| Ok(Shape::default())))
                .unwrap()
        );
        let mut other = dir.open("destination");
        let remote = other.write(|w| w.intern_pattern(&read)).unwrap();
        assert!(other.retained_plans().unwrap().is_empty());
        assert!(
            pattern_refs::resolve(&mut other, &read, |_, _| Err(Error::Format(
                "Home unreachable"
            )))
            .is_err()
        );
        assert!(
            pattern_refs::resolve(&mut other, &read, |_, _| Ok(encode_executable(&plan(2))?))
                .is_err()
        );
        assert!(other.retained_plans().unwrap().is_empty());
        let installed = pattern_refs::resolve(&mut other, &read, |home, hash| {
            assert_eq!((home, hash), (id(100), verified.hash()));
            Ok(encode_executable(&executable)?)
        })
        .unwrap();
        assert_eq!(installed.verified().hash(), verified.hash());
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let classes = [(0, public.clone())].into();
        let clearance = viewer(&[]);
        let mut access = Access {
            requirements: &BTreeMap::new(),
            labels: &mut labels,
            classes: &classes,
            viewer: &clearance,
            actor: &public,
            floor: &floor(),
            destination: 0,
        };
        let space = store.space_identity().unwrap();
        let mut site = site();
        let make =
            |w: &Writer<'_>, site: &mut Site, access: &mut Access<'_>, n, app: &Application| {
                site.instantiate(w, &verified, access, creation(&space, n), app, |_| {
                    Ok(Shape::default())
                })
            };
        assert!(
            store
                .write(|w| make(w, &mut site, &mut access, 1, &app(slot, 7)))
                .is_err()
        );
        access.floor = &clearance;
        let mut missing = app(slot, 7);
        missing.supplied.clear();
        assert!(
            store
                .write(|w| make(w, &mut site, &mut access, 1, &missing))
                .is_err()
        );
        let mut rebound = app(slot, 7);
        rebound.supplied.insert(BOUND, source(5));
        assert!(
            store
                .write(|w| make(w, &mut site, &mut access, 1, &rebound))
                .is_err()
        );
        let a = store
            .write(|w| make(w, &mut site, &mut access, 1, &app(slot, 7)))
            .unwrap();
        let b = store
            .write(|w| make(w, &mut site, &mut access, 2, &app(slot, 7)))
            .unwrap();
        assert_ne!(a, b);
        let key = State {
            lineage: a.lineage,
            site: SITE,
            default: number(0),
        };
        store
            .write(|w| key.handle(w, PARTITION, a.id, |_, _| Ok(number(3))))
            .unwrap();
        let values = store
            .reader()
            .unwrap()
            .read(|s| key.window(s, PARTITION, &[a.id, b.id]))
            .unwrap();
        assert_eq!(values, [number(3), number(0)]);
        let other_space = other.space_identity().unwrap();
        other
            .write(|w| {
                site.instantiate(
                    w,
                    &installed.verified(),
                    &mut access,
                    creation(&other_space, 1),
                    &app(remote, 7),
                    |_| Ok(Shape::default()),
                )
            })
            .unwrap();
        let link = Link {
            instance: *id(5).as_bytes(),
            relation: 0,
            row: *id(6).as_bytes(),
            field: 0,
            label: 0,
            supplier: 0,
            writable: true,
        };
        let mut linked = dynamic_plan(3);
        linked.types.push(TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: KEY,
            },
        });
        linked.inputs.insert(
            BOUND,
            InputDef {
                wish: None,
                scope: None,
                ty: TypeId(4),
                kind: InputKind::Reference {
                    reads: [KEY].into(),
                    writes: [KEY].into(),
                },
                default: None,
                requires_integrity: None,
            },
        );
        let linked_plan = commonfabric_core_verify::verify_plan(&linked).unwrap();
        store.install_plan(&linked).unwrap();
        let mut linked_ref = pattern_refs::pattern(id(100), &linked_plan).unwrap();
        let fields = Shape {
            fields: [(KEY, Field::required(Kind::Text))].into(),
            ..Default::default()
        };
        linked_ref
            .bind(BOUND, Source::Reference(link.clone()), &fields)
            .unwrap();
        let instance = store
            .write(|w| {
                let slot = pattern_refs::store(w, &linked_plan, &linked_ref.reference(), |_| {
                    Ok(fields.clone())
                })?;
                site.instantiate(
                    w,
                    &linked_plan,
                    &mut access,
                    creation(&space, 3),
                    &app(slot, 7),
                    |_| Ok(fields.clone()),
                )
            })
            .unwrap();
        let inputs = store
            .reader()
            .unwrap()
            .read(|s| s.bindings(instance.id))
            .unwrap();
        let Source::Reference(bound) = &inputs[&BOUND].source else {
            panic!()
        };
        assert_eq!(bound, &link);
        assert!(matches!(
            field_reference(bound, id(5), &classes, Some(&floor()), &mut labels),
            Err(Refusal::Denied(denied)) if denied.check() == commonfabric_core_kernel::Check::Integrity
        ));
    }

    #[test]
    fn t_view_1_per_row_reference_recomputation_swaps_deletes_and_wake() {
        let dir = Directory::new();
        let mut store = dir.open("per-row");
        let slots = (1..=10)
            .map(|n| install_plan(&mut store, n))
            .collect::<Vec<_>>();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let classes = [(0, public.clone())].into();
        let clearance = viewer(&[]);
        let mut access = Access {
            requirements: &BTreeMap::new(),
            labels: &mut labels,
            classes: &classes,
            viewer: &clearance,
            actor: &public,
            floor: &clearance,
            destination: 0,
        };
        let mut rows = (0..1000)
            .map(|n| (id(n), app(slots[n as usize % 10], n.into())))
            .collect::<Vec<_>>();
        let mut dynamic = site();
        let mut state = 0;
        let mut plans = from_reader(store.reader().unwrap(), 16);
        let mut seed = 0xabcd_9876u32;
        for step in 0..28 {
            match step {
                1 => {
                    state = 37;
                    store
                        .write(|w| {
                            State {
                                lineage: plan(1).header.lineage,
                                site: SITE,
                                default: number(0),
                            }
                            .handle(w, PARTITION, id(0), |_, _| Ok(number(state)))
                        })
                        .unwrap();
                }
                2 => rows[0].1 = app(slots[1], 12),
                3 => rows[0].1 = app(slots[0], 13),
                4 => {
                    drop(plans);
                    store.park().unwrap();
                    store = dir.open("per-row");
                    plans = from_reader(store.reader().unwrap(), 16);
                    dynamic = site();
                }
                5 => {
                    store.write(|w| w.remove_owned(id(0))).unwrap();
                    rows.remove(0);
                    state = 0;
                }
                6 => rows.insert(0, (id(0), app(slots[0], 7))),
                7 => rows.reverse(),
                8.. => {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let index = seed as usize % rows.len();
                    let slot = slots[(seed >> 16) as usize % slots.len()];
                    rows[index].1 = app(slot, i64::from(seed));
                }
                _ => {}
            }
            let mut operator = PerRowRef {
                site: &mut dynamic,
                partition: PARTITION,
                default: number(0),
                fallback: Some(number(-1)),
            };
            let mut calls = 0;
            plans.work = Work::default();
            let actual = store
                .reader()
                .unwrap()
                .read(|s| {
                    operator.apply(
                        s,
                        &mut plans,
                        &mut access,
                        &rows,
                        |_| Ok(Shape::default()),
                        |p, map, group| {
                            calls += 1;
                            assert_eq!(map[&TITLE], KEY);
                            Ok(group
                                .iter()
                                .map(|item| {
                                    assert_eq!(item.owner.pattern, p.executable().header.lineage);
                                    let value =
                                        |i: InputId| match &item.reference.inputs[&i.0].source {
                                            Source::Value(Labeled {
                                                value: Stored::Int(v),
                                                ..
                                            }) => *v,
                                            _ => panic!(),
                                        };
                                    let Stored::Int(count) = item.state.value else {
                                        panic!()
                                    };
                                    number(value(BOUND) + value(OPEN) + count)
                                })
                                .collect())
                        },
                    )
                })
                .unwrap();
            assert_eq!((calls, plans.work.plan_evals), (10, 10));
            let plain = rows
                .iter()
                .map(|(row, a)| {
                    let index = slots.iter().position(|slot| *slot == a.slot).unwrap();
                    let Source::Value(Labeled {
                        value: Stored::Int(v),
                        ..
                    }) = &a.supplied[&OPEN]
                    else {
                        panic!()
                    };
                    number(
                        1 + index as i64
                            + v
                            + if *row == id(0) && index == 0 {
                                state
                            } else {
                                0
                            },
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(
                actual.into_iter().map(|p| p.value).collect::<Vec<_>>(),
                plain
            );
            if step == 0 {
                let mut absent = Plans::new(1, |_| Ok(None));
                let fallback = store
                    .reader()
                    .unwrap()
                    .read(|s| {
                        operator.apply(
                            s,
                            &mut absent,
                            &mut access,
                            &rows[..2],
                            |_| panic!(),
                            |_, _, _| panic!(),
                        )
                    })
                    .unwrap();
                assert_eq!(
                    fallback.into_iter().map(|p| p.value).collect::<Vec<_>>(),
                    [number(-1), number(-1)]
                );
                operator.fallback = None;
                assert!(
                    store
                        .reader()
                        .unwrap()
                        .read(|s| operator.apply(
                            s,
                            &mut absent,
                            &mut access,
                            &rows[..2],
                            |_| panic!(),
                            |_, _, _| panic!()
                        ))
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn t_label_30_only_an_authenticated_exact_installation_releases_location() {
        use commonfabric_core_store::events::{
            Admission, EventAdmission, EventTarget, PrincipalId,
        };
        struct Reviewed(Vec<u8>);
        impl Authenticate for Reviewed {
            fn verify(&self, message: &[u8], evidence: &[u8]) -> bool {
                message == self.0 && evidence == b"attested"
            }
        }
        let dir = Directory::new();
        let mut store = dir.open("release");
        let slot = install_plan(&mut store, 1);
        let other = install_plan(&mut store, 2);
        let executable = dynamic_plan(1);
        let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
        let mut reference = store
            .reader()
            .unwrap()
            .read(|s| s.pattern_reference(slot))
            .unwrap()
            .unwrap();
        let mut events = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
        let mut admit = |destination: Id| match events
            .admit(
                PrincipalId([9; 32]),
                EventTarget {
                    instance: *destination.as_bytes(),
                    handler: 1,
                    owning_row: None,
                },
                None,
                0,
                0,
            )
            .unwrap()
        {
            Admission::New(event) => event,
            _ => panic!(),
        };
        let event = admit(id(10));
        let wrong = admit(id(11));
        let mut store = events.into_store();
        let reviewed = Reviewed(label_test::message(&event, reference.digest().unwrap()));
        let proof = || {
            Some(Gesture {
                verifier: &reviewed,
                evidence: b"attested",
            })
        };
        let mut labels = LabelDictionary::new();
        let principal = Atom::User("r".into());
        let public = labels.public();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![principal.clone()]],
                integrity: vec![],
            })
            .unwrap();
        let chat = labels
            .intern(Label {
                confidentiality: vec![vec![principal.clone(), Atom::User("recipient".into())]],
                integrity: vec![],
            })
            .unwrap();
        let classes = [(0, public.clone()), (1, private), (2, chat)].into();
        let clearance = viewer(&[principal]);
        let mut access = Access {
            requirements: &BTreeMap::new(),
            labels: &mut labels,
            classes: &classes,
            viewer: &clearance,
            actor: &public,
            floor: &clearance,
            destination: 2,
        };
        for (value, event, proof) in [
            (slot, &event, None),
            (slot, &wrong, proof()),
            (other, &event, proof()),
            (
                slot,
                &event,
                Some(Gesture {
                    verifier: &reviewed,
                    evidence: b"invalid",
                }),
            ),
        ] {
            assert!(
                store
                    .write(|w| label_test::install(w, &mut access, value, 1, event, proof))
                    .is_err()
            );
        }
        let space = store.space_identity().unwrap();
        let mut original = app(slot, 2);
        original.location = 1;
        assert!(
            store
                .write(|w| site().instantiate(
                    w,
                    &verified,
                    &mut access,
                    creation(&space, 1),
                    &original,
                    |_| Ok(Shape::default())
                ))
                .is_err()
        );
        reference.inputs.get_mut(&BOUND.0).unwrap().source = Source::Value(Labeled {
            value: Stored::Int(1),
            label: 1,
        });
        let secret = store
            .write(|w| pattern_refs::store(w, &verified, &reference, |_| Ok(Shape::default())))
            .unwrap();
        let bound = Reviewed(label_test::message(&event, reference.digest().unwrap()));
        assert!(
            store
                .write(|w| label_test::install(
                    w,
                    &mut access,
                    secret,
                    1,
                    &event,
                    Some(Gesture {
                        verifier: &bound,
                        evidence: b"attested"
                    })
                ))
                .is_err()
        );
        assert_eq!(
            store
                .reader()
                .unwrap()
                .read(|s| s.placed_pattern(id(10)))
                .unwrap(),
            None
        );
        assert!(
            store
                .write(|w| {
                    label_test::install(w, &mut access, slot, 1, &event, proof())?;
                    Err::<(), _>(Error::Format("Rollback"))
                })
                .is_err()
        );
        store
            .write(|w| label_test::install(w, &mut access, slot, 1, &event, proof()))
            .unwrap();
        store.park().unwrap();
        let mut store = dir.open("release");
        assert!(
            store
                .write(|w| label_test::install(w, &mut access, slot, 1, &event, proof()))
                .is_err()
        );
        let (stored, location) = store
            .reader()
            .unwrap()
            .read(|s| s.placed_pattern(id(10)))
            .unwrap()
            .unwrap();
        assert_eq!((stored, location), (slot, 2));
        let mut installed = app(stored, 2);
        installed.location = location;
        let instance = store
            .write(|w| {
                site().instantiate(
                    w,
                    &verified,
                    &mut access,
                    creation(&space, 2),
                    &installed,
                    |_| Ok(Shape::default()),
                )
            })
            .unwrap();
        store
            .reader()
            .unwrap()
            .read(|s| {
                assert_eq!(s.instance_label(instance.id)?, Some(2));
                assert_eq!(s.pattern_reference(secret)?.unwrap(), reference);
                assert_eq!(s.placed_pattern(id(11))?, None);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn view_76_late_join_refreshes_a_reader_and_skip_obeys_each_schema() {
        let dir = Directory::new();
        let mut store = dir.open("late");
        let mut relation = interface();
        let mut views = Views::new(0, 1024);
        let key = Key {
            plan: PlanHash([8; 32]),
            view: VIEW,
            parameters: vec![],
            class: vec![],
            window: vec![],
        };
        let collection = ViewInput::Relation {
            relation: RelationId(77),
        };
        let refresh = |store: &Store, r: &Interface| {
            store
                .reader()
                .unwrap()
                .read(|s| {
                    Ok(Cached {
                        value: s.interface_inputs(id(55))?,
                        positions: Positions::default(),
                        interests: r.interests(s, [collection.clone()].into())?,
                        ranges: vec![],
                        bytes: 32,
                    })
                })
                .unwrap()
        };
        assert!(
            views
                .acquire(
                    key.clone(),
                    Consumer::Parent(1),
                    0,
                    0,
                    &Positions::default(),
                    |_| refresh(&store, &relation)
                )
                .is_empty()
        );
        let mut code = BTreeMap::new();
        let hashes = [true, false].map(|skip| {
            let mut p = plan(if skip { 1 } else { 2 });
            p.relations.get_mut(&REL).unwrap().allow_skip = skip;
            let hash = executable_hash(&p).unwrap();
            code.insert(hash, encode_executable(&p).unwrap());
            hash
        });
        let mut plans = Plans::new(4, |h| Ok(code.get(&h).cloned()));
        let mut write = |r: &mut Interface, store: &mut Store, instance, plan, label| {
            r.commit(store, |r, w| {
                Ok((
                    (),
                    r.maintain(
                        w,
                        instance,
                        Member { instance, plan },
                        &mut plans,
                        |_, _, _, _| {
                            Ok(Projection {
                                existence: 0,
                                fields: [(
                                    KEY,
                                    Ok(Labeled {
                                        value: text(label),
                                        label,
                                    }),
                                )]
                                .into(),
                            })
                        },
                    )?,
                ))
            })
            .unwrap();
        };
        write(&mut relation, &mut store, id(1), hashes[0], 0);
        assert_eq!(
            views.commit(&[Change::Input(&collection)], |_, _| refresh(
                &store, &relation
            )),
            1
        );
        write(&mut relation, &mut store, id(2), hashes[0], 1);
        assert_eq!(
            views.commit(
                &[Change::Input(&ViewInput::Relation { relation: REL })],
                |_, _| refresh(&store, &relation)
            ),
            1
        );
        let read = |store: &Store, r: &Interface, mode, audit: &mut Vec<Id>| {
            let mut labels = LabelDictionary::new();
            let classes = [
                (0, labels.public()),
                (
                    1,
                    labels
                        .intern(Label {
                            confidentiality: vec![vec![Atom::User("private".into())]],
                            integrity: vec![],
                        })
                        .unwrap(),
                ),
            ]
            .into();
            let mut access = Read {
                classes: &classes,
                clearance: &viewer(&[]),
                labels: &mut labels,
                mode,
                audit: &mut |i| {
                    audit.push(i);
                    Ok(())
                },
            };
            store.reader().unwrap().read(|s| {
                r.window(
                    s,
                    &mut access,
                    &Window {
                        order: TITLE,
                        descending: false,
                        predicates: Default::default(),
                        limit: 2,
                    },
                    &mut Work::default(),
                    |_| true,
                )
            })
        };
        let mut audit = vec![];
        assert!(read(&store, &relation, RowSetMode::Strict, &mut audit).is_err());
        assert_eq!(
            read(&store, &relation, RowSetMode::Skip, &mut audit)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(audit, [id(2)]);
        write(&mut relation, &mut store, id(3), hashes[1], 1);
        assert!(read(&store, &relation, RowSetMode::Skip, &mut audit).is_err());
    }

    #[test]
    fn view_78_filter_and_search_see_committed_changes_without_member_loads() {
        use commonfabric_core_exec::members::{Search, SearchSite};
        use commonfabric_core_store::search;
        let dir = Directory::new();
        let mut store = dir.open("search");
        let mut relation = interface();
        let index = search::Index { id: 1, fields: 1 };
        store.write(|w| w.create_text_index(index)).unwrap();
        let site = || SearchSite {
            relation: 1,
            field: TITLE,
            index: Search::Text(index),
            contribution: |a, b| {
                assert_eq!(a, b);
                Ok(a)
            },
        };
        relation.search(site()).unwrap();
        let executable = plan(1);
        let member = Member {
            instance: id(4),
            plan: executable_hash(&executable).unwrap(),
        };
        let mut plans = Plans::new(1, |_| Ok(Some(encode_executable(&executable)?)));
        for title in [Some("alpha"), Some("beta"), Some("alpha"), None] {
            relation
                .commit(&mut store, |r, w| {
                    let change = match title {
                        Some(title) => {
                            r.maintain(w, member.instance, member, &mut plans, |p, _, i, _| {
                                Ok(evaluate(p, i, Stored::text(&title.into())))
                            })?
                        }
                        None => r.remove(w, member.instance)?,
                    };
                    Ok(((), change))
                })
                .unwrap();
            plans.work = Work::default();
            let mut labels = LabelDictionary::new();
            let classes = [(0, labels.public())].into();
            store
                .reader()
                .unwrap()
                .read(|s| {
                    let filter = Stored::text(&"alpha".into());
                    let rows = relation.window(
                        s,
                        &mut Read {
                            classes: &classes,
                            clearance: &viewer(&[]),
                            labels: &mut labels,
                            mode: RowSetMode::Strict,
                            audit: &mut |_| panic!(),
                        },
                        &Window {
                            order: TITLE,
                            descending: false,
                            predicates: [TITLE].into(),
                            limit: 4,
                        },
                        &mut plans.work,
                        |fields| fields[&TITLE].as_ref().unwrap().value == filter,
                    )?;
                    let hits = s
                        .search_text(
                            &[search::Source {
                                index,
                                equality: &[],
                            }],
                            &mut search::Access {
                                known_existence: &[0].into(),
                                readable: &classes,
                                dictionary: &mut labels,
                                mode: search::RowMode::Strict,
                            },
                            &Text::from("alpha"),
                            &Default::default(),
                            search::Window {
                                offset: 0,
                                limit: 4,
                                after: None,
                            },
                            |snapshot, _, key| {
                                let projection = snapshot
                                    .interface_row(
                                        id(55),
                                        Id::from_bytes(key.id.as_slice().try_into().unwrap()),
                                    )?
                                    .unwrap();
                                Ok(vec![site().text(&projection)?])
                            },
                        )
                        .unwrap();
                    assert_eq!(hits.hits.len(), usize::from(title == Some("alpha")));
                    assert_eq!(rows.len(), hits.hits.len());
                    Ok(())
                })
                .unwrap();
            assert_eq!((plans.work.plans_loaded, plans.work.plan_evals), (0, 0));
        }
    }

    #[test]
    fn view_78_vector_index_tracks_replacements_and_removals() {
        use commonfabric_core_exec::members::{Search, SearchSite};
        use commonfabric_core_oplib::{
            Fuel,
            vector::{Metric, Vector},
        };
        use commonfabric_core_store::vectors::{self, Data, Query, RowMode};
        let dir = Directory::new();
        let mut store = dir.open("vectors");
        let mut executable = plan(1);
        executable.types[3] = TypeDef::Vector {
            source: VectorSource::Numbers,
        };
        let hash = executable_hash(&executable).unwrap();
        let mut plans = Plans::new(1, |_| Ok(Some(encode_executable(&executable)?)));
        let mut minimum = shape();
        minimum.fields.get_mut(&TITLE).unwrap().kind = Kind::Compound;
        let mut relation = Interface::new(id(55), VIEW, minimum, Shape::default()).unwrap();
        let index = vectors::Index {
            id: 1,
            metric: Metric::Euclidean,
        };
        store.write(|w| w.create_vector_index(index)).unwrap();
        relation
            .search(SearchSite {
                relation: 1,
                field: TITLE,
                index: Search::Vector(index, "numbers".into()),
                contribution: |a, b| {
                    assert_eq!(a, b);
                    Ok(a)
                },
            })
            .unwrap();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let query = Query {
            sources: vec![vectors::Source {
                index,
                equality: vec![],
            }],
            target: Some(Vector::new("numbers", &[0.0, 0.0], &mut Fuel::new(100)).unwrap()),
            target_label: public.clone(),
            predicate_label: public.clone(),
            known_existence: [0].into(),
            readable: [(0, public.clone())].into(),
            key_labels: [(0, public)].into(),
            mode: RowMode::Strict,
            after: None,
            offset: 0,
            limit: 1,
        };
        for (n, value, closest) in [
            (1, Some(2f32), 1),
            (2, Some(1f32), 2),
            (2, Some(3f32), 1),
            (1, None, 2),
        ] {
            let instance = id(n);
            relation
                .commit(&mut store, |r, w| {
                    let update = if let Some(v) = value {
                        let field = Labeled {
                            value: Stored::Vector(vec![v.to_bits(), 0]),
                            label: 0,
                        };
                        r.maintain(
                            w,
                            instance,
                            Member {
                                instance,
                                plan: hash,
                            },
                            &mut plans,
                            |_, _, _, _| {
                                Ok(Projection {
                                    existence: 0,
                                    fields: [(KEY, Ok(field))].into(),
                                })
                            },
                        )?
                    } else {
                        r.remove(w, instance)?
                    };
                    Ok(((), update))
                })
                .unwrap();
            plans.work = Work::default();
            let results = store
                .reader()
                .unwrap()
                .read(|s| Ok(query.search(Data::Stored(s), &mut labels).unwrap()))
                .unwrap();
            assert_eq!(results.hits[0].cursor.row.id, id(closest).as_bytes());
            assert_eq!(plans.work, Work::default());
        }
    }

    #[test]
    fn t_label_29_verified_query_matches_plain_reader_integrity_checks() {
        use std::cell::RefCell;
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let trusted = labels.intern(trusted()).unwrap();
        let fact = Atom::User("reader".into());
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![fact.clone()]],
                ..Default::default()
            })
            .unwrap();
        let policy = PolicyId(0);
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            viewer(&[fact]),
            vec![],
            vec![],
            0,
        );
        let mut world = World {
            existence: [(REL, public.clone())].into(),
            field_labels: [((REL, KEY), public.clone())].into(),
            integrity: [(policy, floor())].into(),
            ..Default::default()
        };
        for (index, label) in [private.clone(), trusted.clone(), public.clone(), trusted]
            .into_iter()
            .enumerate()
        {
            world.rows.insert(
                RowKey {
                    relation: REL,
                    id: id(index as u32),
                },
                Row {
                    existence: public.clone(),
                    fields: [(KEY, Datum::new(Value::Text("field".into()), label))].into(),
                },
            );
        }
        let candidates = world
            .rows
            .iter()
            .map(|(key, row)| Candidate {
                key: key.clone(),
                field: row.fields[&KEY].clone(),
                allow_skip: true,
            })
            .collect::<Vec<_>>();
        for mode in [RowSetMode::Strict, RowSetMode::Skip] {
            let mut executable = plan(1);
            executable.policies.insert(
                policy,
                PolicyDef {
                    confidentiality: Confidentiality {
                        clauses: Default::default(),
                    },
                    integrity: IntegrityExpr::None,
                    authorship: None,
                    represented_principal: None,
                    authorized_writers: None,
                },
            );
            let relation = executable.relations.get_mut(&REL).unwrap();
            let ty = &mut relation.fields.get_mut(&KEY).unwrap().ty;
            ty.requires_integrity = Some(policy);
            executable.types[ROW.0 as usize] = TypeDef::Row {
                fields: [(KEY, ty.clone())].into(),
            };
            executable.interface.outputs.clear();
            executable.queries.get_mut(&QUERY).unwrap().row_set_mode = mode.clone();
            let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
            let audit = RefCell::new(vec![]);
            let record = |key: &RowKey| {
                audit.borrow_mut().push(key.clone());
                Ok(())
            };
            let identity = SpaceIdentity::new(&[1; 32]);
            let bindings = BTreeMap::new();
            let policies = BTreeMap::new();
            let mut eval =
                Evaluator::new(&verified, &world, &session, &identity, &bindings, &policies);
            eval.audit = Some(&record);
            let (actual, trace) = labels.traced(|labels| {
                eval.query(QUERY, &[], labels, 10000, &mut EvalCounters::default())
                    .map(|out| out.rows.into_iter().map(|r| r.id).collect::<Vec<_>>())
            });
            if mode == RowSetMode::Strict {
                // The first field decides the refusal before the scan can return a row.
                assert_eq!(labels.met(&trace, session.clearance()).unwrap(), private);
                assert_eq!(labels.met(&trace, &viewer(&[])).unwrap(), public);
            }
            let mut plain = Required {
                viewer: session.clearance(),
                floor: &floor(),
                labels: &mut labels,
            };
            let mut skipped = vec![];
            let expected = plain
                .rows(mode, &public, &candidates, |k| {
                    skipped.push(k.clone());
                    Ok(())
                })
                .map(|s| s.rows.into_iter().map(|r| r.id).collect::<Vec<_>>())
                .map_err(|error| error.reason);
            let actual = actual.map_err(|error| {
                assert!(matches!(error, Refusal::Denied(denied)
                    if denied.check() == commonfabric_core_kernel::Check::Integrity));
                Reason::Refused
            });
            assert_eq!(actual, expected);
            assert_eq!(audit.into_inner(), skipped);
        }
    }

    #[test]
    fn data_78_upgrades_preserve_bound_inputs_and_choose_one_version() {
        let dir = Directory::new();
        let mut store = dir.open("versions");
        let slot = install_plan(&mut store, 1);
        let prior = dynamic_plan(1);
        let mut next = prior.clone();
        next.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value: 9 },
        });
        let mut removed = prior.clone();
        removed.inputs.remove(&BOUND);
        let old = commonfabric_core_verify::verify_plan(&prior).unwrap();
        let new = commonfabric_core_verify::verify_plan(&next).unwrap();
        let bad = commonfabric_core_verify::verify_plan(&removed).unwrap();
        let reference = store
            .reader()
            .unwrap()
            .read(|s| s.pattern_reference(slot))
            .unwrap()
            .unwrap();
        let mut later = reference.clone();
        later.hash = new.hash().0;
        assert!(pattern_refs::resolve(&mut store, &later, |_, _| panic!()).is_err());
        store.install_plan(&removed).unwrap();
        assert!(
            store
                .write(|w| pattern_refs::upgrade(w, &old, &bad))
                .is_err()
        );
        store.install_plan(&next).unwrap();
        store
            .write(|w| pattern_refs::upgrade(w, &old, &new))
            .unwrap();
        store.park().unwrap();
        let mut store = dir.open("versions");
        for r in [reference, later] {
            assert_eq!(
                pattern_refs::resolve(&mut store, &r, |_, _| panic!())
                    .unwrap()
                    .verified()
                    .hash(),
                new.hash()
            );
        }
    }
}

#[test]
fn per_row_operator_dispatches_each_plan_once_and_preserves_owner_order() {
    use commonfabric_core_exec::{
        Reference,
        eval::{OutputRow, QueryBindings},
        pattern_refs::{RowBindings, grouped},
        runtime::QueryOrder,
    };
    use std::{cell::Cell, rc::Rc};
    let public = LabelDictionary::new().public();
    let pattern = FieldId(7);
    let rows = (0..1000)
        .map(|n| {
            let kind = Reference::Pattern {
                use_id: SubPlanUseId(n % 10),
                bindings: Default::default(),
            };
            let reference = Datum::new(Value::Reference(kind), public.clone());
            OutputRow {
                id: id(n),
                order: Rc::new(QueryOrder::Identity(id(n))),
                record: Datum::new(
                    Value::Record([(pattern.0, reference)].into()),
                    public.clone(),
                ),
            }
        })
        .collect::<Vec<_>>();
    let calls = Cell::new(0);
    let bindings = RowBindings {
        site: SubPlanUseId(10),
        existence: public.clone(),
        apply: |input: &[(&OutputRow, &Datum)]| {
            grouped(
                input.iter().map(|(row, reference)| {
                    let Value::Reference(Reference::Pattern { use_id, .. }) = &*reference.value
                    else {
                        panic!()
                    };
                    (PlanHash(*id(use_id.0).as_bytes()), row.record.clone())
                }),
                |_, group| {
                    calls.set(calls.get() + 1);
                    Ok(group)
                },
                || Refusal::InvalidInput,
            )
        },
    };
    let operator = Operator::PerRowRef {
        from: QueryEdge {
            node: NodeId(0),
            row_type: TypeId(0),
        },
        pattern,
        sub_plan: bindings.site,
    };
    let result = bindings.project(&operator, &rows).unwrap();
    assert_eq!(calls.get(), 10);
    assert_eq!(rows.len(), result.rows.len());
    for (a, b) in rows.iter().zip(result.rows) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.record, b.record);
    }
}
