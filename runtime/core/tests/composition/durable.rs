use std::{cell::RefCell, path::PathBuf};

use commonfabric_core_exec::{
    eval::{
        QueryBindings,
        indexed::{Access as IndexAccess, Source as IndexSource},
    },
    instances::{BoundQuery, Contract, Creation, Inputs, Pattern, RangeSource, State, plan_query},
};
use commonfabric_core_ir::partition::{AuthenticatedScope, Scope as PartitionScope, SessionRows};
use commonfabric_core_store::{
    binding::{self, Row as StoredRow, Store, Window},
    instances::{Labeled, Link, Source},
    schema::{Index, RelationKey, Value as Stored},
};

use super::*;

const RELATION: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: REL,
};
const INDEX: Index = Index::Declared(1);
const SITE: SiteId = SiteId([6; 32]);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "composition-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> Store {
        let mut store = Store::open(self.0.join("space.sqlite")).unwrap();
        store.prepare_instances().unwrap();
        store
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn labeled(n: i64) -> Labeled {
    Labeled {
        value: Stored::Int(n),
        label: 0,
    }
}

fn row(n: u32, field: FieldId, value: i64) -> StoredRow {
    StoredRow {
        id: *id(n).as_bytes(),
        partition: 0,
        owner: [0; 32],
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(field.0, Stored::Int(value))].into(),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: [(INDEX, 0), (Index::Owner, 0)].into(),
    }
}

fn seed(store: &mut Store, plan: &ExecutablePlan, field: FieldId, count: u32) {
    store.install_plan(plan).unwrap();
    for start in (0..count).step_by(100) {
        store
            .write(|writer| {
                for n in start..(start + 100).min(count) {
                    writer.upsert(RELATION, &row(n, field, (n / 2) as i64))?;
                }
                Ok(())
            })
            .unwrap();
    }
}

fn link(n: u32) -> Link {
    Link {
        instance: *id(30).as_bytes(),
        relation: REL.0,
        row: *id(n).as_bytes(),
        field: FIELD.0,
        label: 0,
        supplier: 0,
        writable: true,
    }
}

fn creation(space: &SpaceIdentity, ingress: u64) -> Creation<'_> {
    Creation {
        space,
        ingress,
        site: SITE,
        ordinal: 0,
        owner: Some(id(5)),
    }
}

#[test]
fn t_data_10_18_two_providers_seek_two_matches_at_the_source() {
    let mut required = shape(1);
    required.parameters.insert(ParameterId(8), Kind::Int);
    required.fields.get_mut(&FieldId(1)).unwrap().name = Some(ExportName {
        current: Text::from("score"),
        former: BTreeSet::new(),
    });
    let input = Contract::Query(required);
    let mut executable = plan(FieldId(1));
    executable.header.lineage = LineageId([2; 32]);
    executable.types.extend([
        TypeDef::Signature {
            parameters: vec![TypeId(0)],
            result: TypeId(1),
        },
        TypeDef::Reference {
            kind: RefKind::Query {
                signature: TypeId(3),
            },
        },
    ]);
    executable.inputs.insert(
        InputId(1),
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(4),
            kind: InputKind::Query {
                parameters: vec![Parameter {
                    id: ParameterId(8),
                    ty: TypeId(0),
                    source: ParameterSource::Caller,
                }],
            },
            default: None,
            requires_integrity: None,
        },
    );
    let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
    for (size, field) in [(100, FIELD), (10000, FieldId(17))] {
        let directory = Directory::new();
        let plan = plan(field);
        let mut store = directory.open();
        seed(&mut store, &plan, field, size);
        let mut exports = shape(field.0);
        exports.parameters.insert(ParameterId(8), Kind::Int);
        exports.fields.get_mut(&field).unwrap().name = Some(ExportName {
            current: Text::from("points"),
            former: [Text::from("score")].into(),
        });
        let source = Source::Query {
            target_instance: *id(size).as_bytes(),
            query_id: 7,
            parameters: BTreeMap::new(),
        };
        let checked = input.bind(source.clone(), &exports).unwrap();
        exports.parameters.insert(ParameterId(8), Kind::Text);
        assert!(input.bind(source, &exports).is_err());
        let mut pattern = Pattern::new(
            id(1),
            verified.hash(),
            executable.header.lineage,
            [(InputId(1), input.clone())].into(),
        );
        exports.parameters.insert(ParameterId(8), Kind::Int);
        pattern
            .bind(InputId(1), checked.source.clone(), &exports)
            .unwrap();
        let space = store.space_identity().unwrap();
        let instance = store
            .write(|w| pattern.instantiate(w, creation(&space, 1), |_, _| Ok(&verified)))
            .unwrap();
        drop(store);
        let store = directory.open();
        let mut reader = store.reader().unwrap();
        let bindings = reader
            .read(|s| {
                assert_eq!(s.instance(instance.id)?, Some(instance));
                s.bindings(instance.id)
            })
            .unwrap();
        assert_eq!(bindings[&InputId(1)], checked);
        let query =
            plan_query(&bindings[&InputId(1)], |_| panic!("no captured arguments")).unwrap();
        let bindings = [(InputId(1), query)].into();
        let labels = RefCell::new(LabelDictionary::new());
        let public = labels.borrow().public();
        let viewer = session(&public, true, Default::default());
        let world = world(field, &public);
        reader.take_work();
        let output = reader
            .read(|snapshot| {
                let classes = [(0, public.clone())].into();
                let inputs = Inputs {
                    bindings: &bindings,
                    projections: None,
                    execute: |binding: &BoundQuery, parameters: &BTreeMap<ParameterId, Datum>| {
                        assert_eq!(
                            (binding.target_instance, binding.query_id),
                            (id(size), QueryId(7))
                        );
                        RangeSource {
                            plan: &plan,
                            relation: REL,
                            index: INDEX,
                            keys: &[(ParameterId(8), TypeId(0))],
                            access: IndexAccess {
                                source: IndexSource::Sqlite(snapshot, RELATION),
                                classes: &classes,
                            },
                            session: &viewer,
                            world: &world,
                            limit: size,
                        }
                        .execute(
                            parameters,
                            &binding.fields,
                            &mut labels.borrow_mut(),
                        )
                    },
                };
                Ok(inputs
                    .input(
                        InputId(1),
                        &[(ParameterId(8), Datum::new(Value::Int(11), public.clone()))].into(),
                    )
                    .unwrap())
            })
            .unwrap();
        let work = reader.take_work();
        assert_eq!(work.rows_decoded, 2, "{work:?}");
        assert_eq!(
            work.rows_read, 3,
            "two matches and the snapshot schema version: {work:?}"
        );
        assert_eq!(work.read_sorts, 0);
        assert!(work.read_steps < 500, "{work:?}");
        assert_eq!(output.rows.len(), 2);
        for result in output.rows {
            assert_eq!(*result.field(FieldId(1)).unwrap().value, Value::Int(11));
        }
    }
}

fn state() -> State {
    State {
        lineage: LINEAGE,
        site: SITE,
        default: labeled(0),
    }
}

#[test]
fn t_data_7_8_15_window_work_and_state_survive_filter_move_and_restart() {
    let user = AuthenticatedScope::new("a", "alice", "tab1").partition(PartitionScope::User);
    let mut work = vec![];
    for count in [120, 10000] {
        let directory = Directory::new();
        let mut store = directory.open();
        seed(&mut store, &plan(FIELD), FIELD, count);
        let state = state();
        let owners: Vec<_> = (0..50).map(id).collect();
        let mut reader = store.reader().unwrap();
        reader.read(|_| Ok(())).unwrap();
        reader.take_work();
        let defaults = reader.read(|s| state.window(s, user, &owners)).unwrap();
        assert_eq!(defaults, vec![labeled(0); 50]);
        assert_eq!(reader.take_work().rows_read, 1);
        drop(reader);
        store
            .write(|w| {
                for n in 0..50 {
                    state.handle(w, user, id(n), |owner, prior| {
                        assert_eq!(owner, id(n));
                        assert_eq!(*prior, labeled(0));
                        Ok(labeled(n as i64 + 1))
                    })?;
                }
                Ok(())
            })
            .unwrap();
        drop(store);
        let mut store = directory.open();
        let mut reader = store.reader().unwrap();
        reader.read(|_| Ok(())).unwrap();
        reader.take_work();
        let values = reader
            .read(|s| {
                let rows = s.window(
                    RELATION,
                    Window {
                        index: INDEX,
                        class: 0,
                        prefix: &[],
                        limit: 50,
                        reverse: false,
                    },
                )?;
                let ids = rows
                    .into_iter()
                    .map(|r| Id::from_bytes(r.id))
                    .collect::<Vec<_>>();
                assert_eq!(ids, owners);
                state.window(s, user, &ids)
            })
            .unwrap();
        let measured = reader.take_work();
        assert_eq!(measured.rows_decoded, 50);
        assert_eq!(measured.rows_read, 101);
        work.push(measured.rows_read);
        assert_eq!(values[3], labeled(4));
        reader
            .read(|s| {
                assert_eq!(state.window(s, user, &[id(4)])?, vec![labeled(5)]);
                assert_eq!(
                    state.window(s, user, &[id(4), id(3)])?,
                    vec![labeled(5), labeled(4)]
                );
                Ok(())
            })
            .unwrap();
        store
            .write(|w| {
                w.delete(RELATION, id(3).as_bytes())?;
                w.remove_owned(id(3))
            })
            .unwrap();
        assert_eq!(
            reader.read(|s| state.window(s, user, &[id(3)])).unwrap(),
            vec![labeled(0)]
        );
    }
    assert_eq!(work[0], work[1]);
}

#[test]
fn t_data_13_drafts_stay_local_preferences_reopen_and_space_changes_propagate() {
    let directory = Directory::new();
    let mut store = directory.open();
    let a = AuthenticatedScope::new("a", "alice", "tab1");
    let b = AuthenticatedScope::new("a", "alice", "tab2");
    let c = AuthenticatedScope::new("a", "bob", "tab1");
    let mut drafts = [
        SessionRows::default(),
        SessionRows::default(),
        SessionRows::default(),
    ];
    drafts[0].put("draft".into(), labeled(7));
    assert_eq!(drafts[0].get("draft"), Some(&labeled(7)));
    assert!(drafts[1..].iter().all(|tab| tab.get("draft").is_none()));
    let state = state();
    assert!(
        store
            .write(
                |w| state.handle(w, a.partition(PartitionScope::Session), id(1), |_, _| Ok(
                    labeled(7)
                ))
            )
            .is_err()
    );
    store
        .write(|w| {
            state.handle(w, a.partition(PartitionScope::User), id(1), |_, _| {
                Ok(labeled(3))
            })?;
            state.handle(w, a.partition(PartitionScope::Space), id(1), |_, _| {
                Ok(labeled(9))
            })
        })
        .unwrap();
    drop(store);
    let store = directory.open();
    for (tab, preference) in [(a, 3), (b, 3), (c, 0)] {
        store
            .reader()
            .unwrap()
            .read(|s| {
                assert_eq!(
                    state.window(s, tab.partition(PartitionScope::User), &[id(1)])?,
                    vec![labeled(preference)]
                );
                assert_eq!(
                    state.window(s, tab.partition(PartitionScope::Space), &[id(1)])?,
                    vec![labeled(9)]
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn t_data_19_20_replay_and_another_issuer_cannot_replace_an_existing_statement() {
    use commonfabric_core_store::events::{Admission, EventAdmission, EventTarget, PrincipalId};
    let directory = Directory::new();
    let mut store = directory.open();
    store.install_plan(&plan(FIELD)).unwrap();
    let identity = store.space_identity().unwrap();
    let mut events = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let target = EventTarget {
        instance: [1; 32],
        handler: 1,
        owning_row: None,
    };
    let mut admit = |issuer| match events
        .admit(PrincipalId([issuer; 32]), target, None, 0, 0)
        .unwrap()
    {
        Admission::New(event) => event,
        _ => panic!("expected new ingress"),
    };
    let first = admit(1);
    let replay = admit(1);
    let other = admit(2);
    let replacement = admit(1);
    let mut store = events.into_store();
    let create = |store: &mut Store, event| {
        store.write(|w| w.create_statement(RELATION, row(0, FIELD, 55), event, &identity, SITE, 0))
    };
    let a = create(&mut store, &first).unwrap();
    assert!(create(&mut store, &first).is_err());
    let b = create(&mut store, &replay).unwrap();
    let c = create(&mut store, &other).unwrap();
    assert_eq!(BTreeSet::from([a, b, c]).len(), 3);
    assert!(
        store
            .write(|w| w.edit_statement(RELATION, a, other.principal(), |_| Ok(false)))
            .is_err()
    );
    assert!(
        store
            .write(|w| w.edit_statement(RELATION, c, first.principal(), |row| {
                row.fields.clear();
                Ok(true)
            }))
            .is_err()
    );
    store
        .reader()
        .unwrap()
        .read(|s| {
            let rows = s.scan_relation(RELATION)?;
            assert_eq!(rows.len(), 3);
            assert!(
                rows.iter()
                    .all(|row| row.fields[&FIELD.0] == Stored::Int(55))
            );
            Ok(())
        })
        .unwrap();
    store
        .write(|w| w.edit_statement(RELATION, a, first.principal(), |_| Ok(false)))
        .unwrap();
    let fresh = create(&mut store, &replacement).unwrap();
    assert_ne!(fresh, a);
    store
        .reader()
        .unwrap()
        .read(|s| {
            assert!(s.get(RELATION, a.as_bytes())?.is_none());
            assert!(s.get(RELATION, fresh.as_bytes())?.is_some());
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_data_17_22_pattern_references_round_trip_and_instances_share_only_the_bound_field() {
    use commonfabric_core_exec::instances::field_reference;
    use commonfabric_core_ir::partition::Partition;
    let directory = Directory::new();
    let mut store = directory.open();
    let space = store.space_identity().unwrap();
    let required = BTreeMap::from([
        (InputId(1), Contract::Value(Kind::Int)),
        (InputId(2), Contract::Reference(shape(2))),
    ]);
    let mut executable = handler_plan();
    executable.inputs.insert(
        InputId(1),
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(0),
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let mut pattern = Pattern::new(
        id(21),
        executable_hash(&executable).unwrap(),
        LINEAGE,
        required.clone(),
    );
    let empty = Shape::default();
    assert!(
        pattern
            .bind(InputId(3), Source::Value(labeled(1)), &empty)
            .is_err()
    );
    assert!(
        pattern
            .bind(
                InputId(1),
                Source::Value(Labeled {
                    value: Stored::Bool(false),
                    label: 0
                }),
                &empty
            )
            .is_err()
    );
    pattern
        .bind(InputId(1), Source::Value(labeled(1)), &empty)
        .unwrap();
    assert!(
        pattern
            .bind(InputId(1), Source::Value(labeled(1)), &empty)
            .is_err()
    );
    let slot = store
        .write(|w| w.intern_pattern(&pattern.reference()))
        .unwrap();
    let reference = store
        .reader()
        .unwrap()
        .read(|s| s.pattern_reference(slot))
        .unwrap()
        .unwrap();
    assert_eq!(store.write(|w| w.intern_pattern(&reference)).unwrap(), slot);
    let mut copy = Pattern::restore(reference, required, |_| Ok(Shape::default())).unwrap();
    assert_eq!(pattern, copy);
    let mut destination = Store::open(directory.0.join("destination.sqlite")).unwrap();
    destination.prepare_instances().unwrap();
    destination
        .write(|w| w.intern_pattern(&copy.reference()))
        .unwrap();
    assert!(destination.retained_plans().unwrap().is_empty());
    assert!(
        copy.install(&mut destination, |_, _| Err(binding::Error::Format(
            "Home unreachable"
        )))
        .is_err()
    );
    assert!(
        copy.install(&mut destination, |_, _| Ok(encode_executable(&plan(
            FIELD
        ))?))
        .is_err()
    );
    assert!(destination.retained_plans().unwrap().is_empty());
    let installed = copy
        .install(&mut destination, |home, hash| {
            assert_eq!((home, hash), (id(21), copy.hash));
            Ok(encode_executable(&executable)?)
        })
        .unwrap();
    let verified = installed.verified();
    assert_eq!(destination.retained_plans().unwrap(), vec![executable]);
    let make = |store: &mut Store, pattern: &Pattern, ingress| {
        store.write(|w| pattern.instantiate(w, creation(&space, ingress), |_, _| Ok(&verified)))
    };
    assert!(make(&mut store, &copy, 2).is_err());
    for p in [&mut pattern, &mut copy] {
        p.bind(InputId(2), Source::Reference(link(1)), &shape(2))
            .unwrap();
    }
    assert!(
        store
            .write(|w| copy.instantiate(w, creation(&space, 2), |_, _| Err(
                binding::Error::Format("Home unreachable")
            )))
            .is_err()
    );
    assert!(
        store
            .write(|w| copy.instantiate(w, creation(&space, 2), |_, _| Err(
                binding::Error::Format("Collection write refused")
            )))
            .is_err()
    );
    let foreign = destination.space_identity().unwrap();
    let remote = destination
        .write(|w| copy.instantiate(w, creation(&foreign, 2), |_, _| Ok(&verified)))
        .unwrap();
    let a = make(&mut store, &pattern, 2).unwrap();
    assert_ne!(a.id, remote.id);
    let b = make(&mut store, &copy, 3).unwrap();
    assert_ne!(a.id, b.id);
    let partition = Partition::Space { space: "a" };
    store
        .write(|w| state().handle(w, partition, a.id, |_, _| Ok(labeled(3))))
        .unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let classes = [(0, public.clone())].into();
    let mut reader = store.reader().unwrap();
    let [left, right] = reader
        .read(|s| {
            assert_eq!(
                state().window(s, partition, &[a.id, b.id])?,
                vec![labeled(3), labeled(0)]
            );
            let mut resolve = |instance| {
                let inputs = s.bindings(instance).unwrap();
                assert_eq!(inputs[&InputId(1)].source, Source::Value(labeled(1)));
                let Source::Reference(ref link) = inputs[&InputId(2)].source else {
                    panic!()
                };
                field_reference(link, id(30), &classes, None, &mut labels).unwrap()
            };
            Ok([resolve(a.id), resolve(b.id)])
        })
        .unwrap();
    let floor = Clearance::new(
        &make_principal(0, &[]),
        &[commonfabric_core_kernel::IntegrityPattern::AuthoredBy {
            sender: Some("alice".into()),
            message_id: None,
        }],
        MemoPosition::default(),
        None,
    );
    assert!(matches!(
        field_reference(&link(1), id(30), &classes, Some(&floor), &mut labels),
        Err(Refusal::Denied(_))
    ));
    assert_eq!(
        field_reference(&link(1), id(99), &classes, None, &mut labels),
        Err(Refusal::Missing)
    );
    let kept = left.clone();
    let mut world = world(FIELD, &public);
    let viewer = session(&public, true, Default::default());
    let plan = handler_plan();
    writable(&mut world, &public);
    for (source, n) in [(&left, 4), (&right, 5)] {
        let next = Datum::new(Value::Int(n), public.clone());
        let changes = handler(&plan, &world, &viewer, &mut labels, source, next.clone()).unwrap();
        assert_eq!(changes.len(), 1);
        commonfabric_core_exec::runtime::apply_rows(&mut world, &changes, &[]);
        for reference in [&left, &right, &kept] {
            let mut access = Access {
                world: &world,
                session: &viewer,
                plan: &plan,
                labels: &mut labels,
            };
            assert_eq!(access.dereference(reference), Ok(Some(next.clone())));
        }
    }
    store.write(|w| w.remove_owned(id(5))).unwrap();
    reader
        .read(|s| {
            assert_eq!(s.instance(a.id)?, None);
            assert!(s.bindings(b.id)?.is_empty());
            assert_eq!(state().window(s, partition, &[a.id])?, vec![labeled(0)]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_data_9_11_14_direct_columns_skip_redirects_and_first_override_rebuilds_once() {
    use commonfabric_core_exec::{
        demand::{Cached, Consumer, Key, Views},
        eval::invalidation::{Interest, Positions},
        sources::{self, Origin, Planned, Window as Projection},
    };
    use commonfabric_core_store::instances::{Column, Mark};
    let directory = Directory::new();
    let mut store = directory.open();
    let column = Column {
        relation: RELATION,
        field: FIELD,
    };
    let other = Column {
        field: FieldId(3),
        ..column
    };
    let mut reader = store.reader().unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let viewer = session(&public, true, Default::default());
    let mut world = world(FIELD, &public);
    let mut plan = plan(FIELD);
    let mut ref_field = plan.relations[&REL].fields[&FIELD].clone();
    ref_field.ty.ty = TypeId(3);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::FieldRef {
            row_type: TypeId(1),
            field: FIELD,
        },
    });
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .insert(other.field, ref_field);
    world
        .field_labels
        .insert((REL, other.field), public.clone());
    world
        .rows
        .get_mut(&key(1))
        .unwrap()
        .fields
        .insert(other.field, reference(1, &public));
    world.rows.insert(key(4), world.rows[&key(1)].clone());
    world.rows.insert(
        key(3),
        Row {
            existence: public.clone(),
            fields: [(FIELD, Datum::new(Value::Int(8), public.clone()))].into(),
        },
    );
    let computed = [((id(1), FIELD), Datum::new(Value::Int(0), public.clone()))].into();
    let inputs = [(InputId(1), reference(1, &public))].into();
    let mut access = Access {
        world: &world,
        session: &viewer,
        plan: &plan,
        labels: &mut labels,
    };
    let mut projection = Projection {
        access: &mut access,
        relation: REL,
        computed: &computed,
        inputs: &inputs,
    };
    let reader_fields = BTreeMap::from([(FieldId(77), FIELD)]);
    for origin in [
        Origin::Stored(FIELD),
        Origin::Computed(FIELD),
        Origin::Bound(InputId(1)),
        Origin::Reference(other.field),
    ] {
        let planned = sources::plan(&reader_fields, &[(FIELD, origin)].into()).unwrap();
        assert_eq!(
            *planned[&FieldId(77)]
                .read(&mut projection, &[id(1)])
                .unwrap()[0]
                .value,
            Value::Int(0)
        );
    }
    assert_eq!(
        Origin::Bound(InputId(2))
            .read(&mut projection, &[id(1)])
            .unwrap_err()
            .reason,
        Reason::Syncing
    );
    assert_eq!(Origin::Stored(FIELD).read(&mut projection, &[]), Ok(vec![]));
    let mut views = Views::new(0, 0);
    let view = Key {
        plan: PlanHash([0; 32]),
        view: ViewId(1),
        parameters: vec![],
        class: vec![],
        window: vec![],
    };
    let interest = ViewInput::Override {
        field: FieldUse {
            relation: REL,
            field: FIELD,
        },
    };
    let build = |reader: &mut binding::Reader| Cached {
        value: reader
            .read(|s| Planned::new(s, column, Origin::Stored(FIELD)))
            .unwrap(),
        positions: Positions::default(),
        interests: vec![Interest::Input(interest.clone())],
        ranges: vec![],
        bytes: 0,
    };
    views.acquire(
        view.clone(),
        Consumer::Parent(1),
        0,
        0,
        &Positions::default(),
        |_| build(&mut reader),
    );
    store
        .write(|w| w.redirect(other, id(1), Some(&link(1))))
        .unwrap();
    let direct = reader
        .read(|s| Planned::new(s, column, Origin::Stored(FIELD)))
        .unwrap();
    reader.take_work();
    let result = reader
        .read(|s| {
            direct.read(s, &mut projection, &[id(1)], |_, _| {
                panic!("unexpected override read")
            })
        })
        .unwrap()
        .unwrap();
    assert_eq!(*result[0].value, Value::Int(0));
    assert_eq!(reader.take_work().rows_read, 1);
    let mut rebuilds = 0;
    for n in [1, 1, 2] {
        sources::redirect(
            &mut store,
            column,
            id(n),
            Some(&link(3)),
            &mut views,
            |_, _, mark| {
                assert_eq!(mark, Mark::First);
                rebuilds += 1;
                build(&mut reader)
            },
        )
        .unwrap();
    }
    assert_eq!(rebuilds, 1);
    let sparse = views.acquire(
        view,
        Consumer::Parent(1),
        0,
        0,
        &Positions::default(),
        |_| panic!("already maintained"),
    );
    reader.take_work();
    let values = reader
        .read(|s| {
            sparse.read(
                s,
                &mut projection,
                &[id(1), id(4), id(1)],
                |window, links| {
                    assert_eq!(links, [&link(3), &link(3)]);
                    window.redirected(links, id(30), &[(0, public.clone())].into())
                },
            )
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        values,
        [8, 0, 8].map(|n| Datum::new(Value::Int(n), public.clone()))
    );
    assert_eq!(reader.take_work().rows_read, 2);
    assert_eq!(
        store.write(|w| w.redirect(column, id(1), None)).unwrap(),
        Mark::Unchanged
    );
    assert_eq!(
        store.write(|w| w.redirect(column, id(2), None)).unwrap(),
        Mark::Last
    );
    assert!(!reader.read(|s| s.marked(column)).unwrap());
}

#[test]
fn t_data_6_15_22_duplicate_occurrences_keep_state_per_site_and_pattern() {
    use commonfabric_core_ir::identity::{Cause, mint};
    use commonfabric_core_ir::partition::Partition;
    let directory = Directory::new();
    let mut store = directory.open();
    let space = store.space_identity().unwrap();
    let occurrence = |ordinal| {
        mint(
            &space,
            &Cause::Occurrence {
                collection: id(99),
                ingress: 7,
                ordinal,
            },
        )
    };
    let [a, b, c] = [0, 1, 2].map(occurrence);
    let member = Member {
        instance: id(8),
        plan: PlanHash([8; 32]),
    };
    let mut collection = Collection::new(shape(2));
    collection.add(a, member, &shape(2)).unwrap();
    collection.add(b, member, &shape(2)).unwrap();
    collection.insert_before(c, member, &shape(2), b).unwrap();
    assert_eq!(collection.order(), &[a, c, b]);
    let state = state();
    let other = State {
        lineage: LineageId([2; 32]),
        ..self::state()
    };
    let site = State {
        site: SiteId([8; 32]),
        ..self::state()
    };
    let partition = Partition::Space { space: "a" };
    store
        .write(|w| {
            state.handle(w, partition, b, |_, _| Ok(labeled(6)))?;
            other.handle(w, partition, b, |_, _| Ok(labeled(8)))?;
            site.handle(w, partition, b, |_, _| Ok(labeled(10)))
        })
        .unwrap();
    collection.move_before(b, a).unwrap();
    assert_eq!(collection.remove(a), Some(member));
    let labels = LabelDictionary::new();
    let values = collection.read(&labels, |_, _, ids| {
        assert_eq!(ids, &[id(8)]);
        Ok([(id(8), Ok(9))].into())
    });
    assert_eq!(values, vec![Ok(9), Ok(9)]);
    store
        .reader()
        .unwrap()
        .read(|s| {
            for (app, expected) in [(&state, 6), (&other, 8), (&site, 10)] {
                assert_eq!(
                    app.window(s, partition, collection.order())?,
                    vec![labeled(expected), labeled(0)]
                );
            }
            Ok(())
        })
        .unwrap();
    let first = creation(&space, 1).id();
    let independent = Creation {
        site: SiteId([9; 32]),
        ..creation(&space, 1)
    }
    .id();
    assert_ne!(first, independent);
    assert_eq!(first, creation(&space, 1).id());
}

#[test]
fn t_data_18_captured_arguments_survive_reopen_and_cannot_be_replaced_by_the_reader() {
    let directory = Directory::new();
    let mut store = directory.open();
    let mut exports = shape(1);
    exports.parameters = [(ParameterId(1), Kind::Int), (ParameterId(2), Kind::Int)].into();
    let mut required = exports.clone();
    required.parameters.remove(&ParameterId(1));
    let contract = Contract::Query(required);
    let query = Source::Query {
        target_instance: *id(7).as_bytes(),
        query_id: 9,
        parameters: [(1, labeled(12))].into(),
    };
    let input = contract.bind(query, &exports).unwrap();
    let instance = commonfabric_core_store::instances::Instance {
        id: id(33),
        plan: PlanHash([1; 32]),
        lineage: LINEAGE,
        owner: None,
    };
    store
        .write(|w| w.create_instance(instance, &[(InputId(1), input.clone())].into()))
        .unwrap();
    drop(store);
    let store = directory.open();
    let bound = store
        .reader()
        .unwrap()
        .read(|s| s.bindings(instance.id))
        .unwrap();
    assert_eq!(bound[&InputId(1)], input);
    let labels = LabelDictionary::new();
    let captured = plan_query(&bound[&InputId(1)], |arg| {
        let Stored::Int(n) = arg.value else {
            return Err(Refusal::InvalidInput);
        };
        Ok(Datum::new(Value::Int(n), labels.public()))
    })
    .unwrap();
    let inputs = Inputs {
        bindings: &[(InputId(1), captured)].into(),
        projections: None,
        execute: |_: &BoundQuery, parameters: &BTreeMap<ParameterId, Datum>| {
            assert_eq!(*parameters[&ParameterId(1)].value, Value::Int(12));
            assert_eq!(*parameters[&ParameterId(2)].value, Value::Int(13));
            Ok(commonfabric_core_exec::eval::QueryOutput {
                rows: vec![],
                existence: labels.public(),
                cursors: BTreeMap::new(),
            })
        },
    };
    let supplied = Datum::new(Value::Int(13), labels.public());
    assert!(matches!(
        inputs.input(InputId(1), &[(ParameterId(1), supplied.clone())].into()),
        Err(Refusal::InvalidInput)
    ));
    assert!(
        inputs
            .input(InputId(1), &[(ParameterId(2), supplied)].into())
            .unwrap()
            .rows
            .is_empty()
    );
}
