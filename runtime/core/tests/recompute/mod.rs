//! Checks each view at every event against a fresh evaluation at the same position.

use crate::{
    Datum, Refusal, Row, RowKey, Value, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator, QueryOutput},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, MemoPosition, make_principal};
use commonfabric_core_verify::verify_plan;

use crate::browser_fixture::*;

#[cfg(not(target_arch = "wasm32"))]
mod durable;

fn same_order(a: &crate::runtime::QueryOrder, b: &crate::runtime::QueryOrder) {
    use crate::runtime::QueryOrder::*;
    match (a, b) {
        (
            Scan {
                occurrence: a,
                id: i,
            },
            Scan {
                occurrence: b,
                id: j,
            },
        ) => assert_eq!((a, i), (b, j)),
        (Ordinal(a), Ordinal(b)) => assert_eq!(a, b),
        (Identity(a), Identity(b)) => assert_eq!(a, b),
        (
            Field {
                value: a,
                direction: d,
            },
            Field {
                value: b,
                direction: e,
            },
        ) => assert_eq!((a, d), (b, e)),
        (
            Tuple {
                keys: a,
                direction: d,
            },
            Tuple {
                keys: b,
                direction: e,
            },
        ) => {
            assert_eq!((a.len(), d), (b.len(), e));
            for (l, r) in a.iter().zip(b) {
                same_order(l, r);
            }
        }
        _ => panic!("different order variants"),
    }
}

fn compare(actual: Result<QueryOutput, Refusal>, expected: Result<QueryOutput, Refusal>) {
    match (actual, expected) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a.existence, b.existence);
            assert_eq!(a.rows.len(), b.rows.len());
            assert_eq!(a.cursors.len(), b.cursors.len());
            for (id, cursor) in &a.cursors {
                let expected = &b.cursors[id];
                assert_eq!(cursor.fields, expected.fields);
                same_order(&cursor.input_order, &expected.input_order);
            }
            for (left, right) in a.rows.iter().zip(&b.rows) {
                assert_eq!(left.id, right.id);
                same_order(&left.order, &right.order);
                assert_eq!(left.record, right.record);
            }
        }
        (Err(a), Err(b)) => assert_eq!(a, b),
        (Err(error), _) => panic!("unexpected refusal {error:?}"),
        (_, Err(error)) => panic!("expected refusal {error:?}"),
    }
}

fn check_views(
    plan: &ExecutablePlan,
    world: &World,
    viewers: &[Session],
    labels: &mut LabelDictionary,
    mut read: impl FnMut(&Evaluator<'_>, ViewId, &mut LabelDictionary) -> Result<QueryOutput, Refusal>,
) {
    let verified = verify_plan(plan).unwrap();
    let identity = SpaceIdentity::new(&[8; 32]);
    for viewer in viewers {
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(&verified, world, viewer, &identity, &bindings, &authority);
        for (&id, view) in &plan.views {
            let expected = eval.query(
                view.query,
                &[],
                labels,
                10_000_000,
                &mut EvalCounters::default(),
            );
            compare(read(&eval, id, labels), expected);
        }
    }
}

fn viewer(name: &str) -> Session {
    Session::authenticated(
        name.into(),
        LabelDictionary::new().public(),
        Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None),
        vec![],
        vec![],
        0,
    )
}

fn window_plan(count: i64, grouped: bool) -> ExecutablePlan {
    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    plan.templates.clear();
    plan.functions.truncate(2);
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.template = None;
    let query = plan.queries.get_mut(&QUERY).unwrap();
    if !grouped {
        query.nodes.truncate(1);
        query.output = QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        };
        query.identity = ElementIdentity::Input { from: NodeId(0) };
        view.row_type = ROW;
    }
    let mut order = vec![
        OrderKey {
            column: OrderColumn::Field {
                field: if grouped { COUNT } else { KEY },
            },
            direction: Direction::Descending,
        },
        OrderKey {
            column: OrderColumn::InputOrder,
            direction: Direction::Ascending,
        },
        OrderKey {
            column: OrderColumn::RowIdentity,
            direction: Direction::Ascending,
        },
    ];
    if grouped {
        let mut keys = order.clone();
        keys[0].column = OrderColumn::Field { field: KEY };
        plan.relations
            .get_mut(&REL)
            .unwrap()
            .indexes
            .insert(SearchIndexId(0), IndexDef::Ordered { keys });
        order.insert(
            1,
            OrderKey {
                column: OrderColumn::Field { field: KEY },
                direction: Direction::Ascending,
            },
        );
    } else {
        plan.relations.get_mut(&REL).unwrap().indexes.insert(
            SearchIndexId(0),
            IndexDef::Ordered {
                keys: order.clone(),
            },
        );
    }
    plan.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: count },
    };
    query.nodes.push(QueryNode {
        row_type: view.row_type,
        operator: Operator::Window {
            from: query.output.clone(),
            spec: Window {
                order,
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        },
    });
    query.output.node.0 += 1;
    plan
}

fn world(labels: &LabelDictionary, items: impl IntoIterator<Item = ([u8; 32], i64)>) -> World {
    let public = labels.public();
    let mut world = World {
        existence: [(REL, public.clone())].into(),
        field_labels: [((REL, KEY), public.clone())].into(),
        ..World::default()
    };
    for (id, n) in items {
        world.rows.insert(
            RowKey {
                relation: REL,
                id: Id::from_bytes(id),
            },
            Row {
                existence: public.clone(),
                fields: [(KEY, Datum::new(Value::Int(n), public.clone()))].into(),
            },
        );
    }
    world
}

use crate::{
    availability::{Reason, Unavailable, compute, guard},
    demand::{Cached, Consumer, Key as CacheKey, Views},
    eval::invalidation::{Change, Interest, Positions},
};
use commonfabric_core_kernel::{Atom, Label};

fn key() -> CacheKey {
    CacheKey {
        plan: PlanHash([1; 32]),
        view: VIEW,
        parameters: vec![],
        class: vec![0],
        window: vec![],
    }
}

fn cached<T>(value: T, positions: &Positions) -> Cached<T> {
    Cached {
        value,
        positions: positions.clone(),
        interests: positions
            .inputs
            .keys()
            .cloned()
            .map(Interest::Input)
            .collect(),
        ranges: vec![],
        bytes: 512,
    }
}

#[test]
fn no_consumers_do_no_work_and_each_cold_transition_frees_the_result() {
    use std::rc::Rc;
    let input = ViewInput::Relation { relation: REL };
    let position = Positions {
        batch: 1,
        inputs: [(input.clone(), 1)].into(),
        ..Default::default()
    };
    let subscriber = Consumer::Subscription { session: 9, id: 1 };
    let key = key();
    for trigger in 0..4 {
        let mut views = Views::new(5, if trigger == 0 { 1 } else { 2048 });
        let changes = [Change::Input(&input)];
        assert_eq!(views.commit(&changes, |_, _| panic!()), 0);
        let first = views.acquire(key.clone(), subscriber, 1, 0, &position, |_| {
            cached(Rc::new(vec![1; 512]), &position)
        });
        let handle = Rc::downgrade(first);
        views.acquire(
            key.clone(),
            Consumer::Parent(1),
            1,
            0,
            &position,
            |_| panic!(),
        );
        views.acquire(
            key.clone(),
            Consumer::Rule(2),
            1,
            0,
            &position,
            |_| panic!(),
        );
        views.disconnect(9, 1);
        views.release(&key, Consumer::Parent(1), 1);
        assert_eq!(views.state(&key), Demand::Maintained);
        views.release(&key, Consumer::Rule(2), 1);
        assert_eq!(views.commit(&changes, |_, _| panic!()), 0);
        if trigger != 0 {
            assert_eq!(views.state(&key), Demand::Parked);
            let reused = views.acquire(key.clone(), subscriber, 2, 0, &position, |_| panic!());
            assert!(Rc::ptr_eq(reused, &handle.upgrade().unwrap()));
            views.disconnect(9, 2);
        }
        match trigger {
            0 => {}
            1 => views.trim(7, 0),
            2 => views.park(),
            _ => views.trim(2, 2),
        }
        assert_eq!(views.state(&key), Demand::Cold);
        assert_eq!(views.parked_bytes(), 0);
        assert!(handle.upgrade().is_none());
    }
}

#[test]
fn all_five_reasons_propagate_in_written_order_and_only_guards_run() {
    let mut labels = LabelDictionary::new();
    let plan = window_plan(1, false);
    let session = viewer("a");
    let reasons = [
        Reason::Error {
            kind: "type".into(),
            message: "type mismatch".into(),
        },
        Reason::Obsolete {
            guidance: Some("replacement".into()),
        },
        Reason::Refused,
        Reason::Pending,
        Reason::Syncing,
    ];
    let tags = [
        UnavailableReason::Error,
        UnavailableReason::Obsolete,
        UnavailableReason::Refused,
        UnavailableReason::Pending,
        UnavailableReason::Syncing,
    ];
    for (i, reason) in reasons.iter().enumerate() {
        let unavailable = Unavailable {
            label: labels.public(),
            reason: reason.clone(),
        };
        for (j, other) in reasons.iter().enumerate() {
            let second = Unavailable {
                label: labels.public(),
                reason: other.clone(),
            };
            let expected = if i.max(2) <= j.max(2) {
                &unavailable
            } else {
                &second
            };
            let out: Result<(), _> = compute::<(), _>(
                &[Err(unavailable.clone()), Err(second.clone())],
                |_| panic!(),
            );
            assert_eq!(out.unwrap_err(), *expected);
        }
        let mut value = Err::<(), _>(unavailable.clone());
        guard(&value, session.clearance(), &mut labels, |x| {
            assert_eq!(x.unwrap_err(), unavailable)
        });
        for _ in 0..3 {
            value = compute(&[value], |_| panic!());
        }
        assert_eq!(value.unwrap_err(), unavailable);
        let mut data = world(&labels, [([0; 32], 1)]);
        let field = Datum::new(Value::Reason(tags[i]), labels.public());
        data.rows
            .values_mut()
            .next()
            .unwrap()
            .fields
            .insert(KEY, field.clone());
        let verified = verify_plan(&plan).unwrap();
        let identity = SpaceIdentity::new(&[3; 32]);
        let bindings = Default::default();
        let writers = Default::default();
        let eval = Evaluator::new(&verified, &data, &session, &identity, &bindings, &writers);
        let result =
            eval.available_query(QUERY, &[], &mut labels, 10000, &mut EvalCounters::default());
        assert_eq!(
            std::mem::discriminant(&result.err().unwrap().reason),
            std::mem::discriminant(reason)
        );
        assert!(matches!(
            eval.handler(HANDLER, vec![field], 1, &mut labels, 10000),
            Err(Refusal::Refused)
        ));
        let mut views = Views::new(5, 2048);
        let positions = Positions::default();
        let result = views.acquire(key(), Consumer::Rule(1), 1, 0, &positions, |_| {
            cached(
                eval.available_query(QUERY, &[], &mut labels, 10000, &mut EvalCounters::default()),
                &positions,
            )
        });
        assert_eq!(
            std::mem::discriminant(&result.as_ref().err().unwrap().reason),
            std::mem::discriminant(reason)
        );
    }
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("hidden".into())]],
            integrity: vec![],
        })
        .unwrap();
    let hidden = Unavailable {
        reason: reasons[0].clone(),
        label: private,
    };
    assert_eq!(
        hidden.deliver(session.clearance(), &mut labels).reason,
        Reason::Refused
    );
}

#[test]
fn skip_withholds_refused_rows_but_propagates_transient_reasons() {
    let mut plan = window_plan(2, false);
    plan.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Skip;
    plan.relations.get_mut(&REL).unwrap().allow_skip = true;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let session = viewer("a");
    for tag in [
        UnavailableReason::Pending,
        UnavailableReason::Syncing,
        UnavailableReason::Refused,
    ] {
        let mut data = world(&labels, [([0; 32], 1), ([1; 32], 2)]);
        data.rows
            .values_mut()
            .next()
            .unwrap()
            .fields
            .insert(KEY, Datum::new(Value::Reason(tag), labels.public()));
        let skipped = std::cell::Cell::new(0);
        let audit = |_: &RowKey| {
            skipped.set(skipped.get() + 1);
            Ok(())
        };
        let identity = SpaceIdentity::new(&[3; 32]);
        let bindings = Default::default();
        let writers = Default::default();
        let mut eval = Evaluator::new(&verified, &data, &session, &identity, &bindings, &writers);
        eval.audit = Some(&audit);
        let result =
            eval.available_query(QUERY, &[], &mut labels, 10000, &mut EvalCounters::default());
        if tag == UnavailableReason::Refused {
            assert_eq!(result.unwrap().rows.len(), 1);
            assert_eq!(skipped.get(), 1);
        } else {
            assert_eq!(
                result.err().unwrap().reason,
                if tag == UnavailableReason::Pending {
                    Reason::Pending
                } else {
                    Reason::Syncing
                }
            );
            assert_eq!(skipped.get(), 0);
        }
    }
}

#[test]
fn generated_views_match_recomputation_for_each_class_after_every_edit() {
    use crate::eval::indexed::{Access, Source};
    use commonfabric_core_store::{
        image::{self, OrderColumn as Col, OrderKey as SortKey},
        schema::{Index, RelationKey, Value as Stored, key::Kind},
    };
    let source = RelationKey {
        lineage: LineageId([1; 32]),
        relation: REL,
    };
    let index = Index::Declared(0);
    let mut seed = 0x547bc24fu32;
    for size in [1, 3, 7] {
        let plan = window_plan(size, false);
        let mut labels = LabelDictionary::new();
        let secret = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("member".into())]],
                ..Default::default()
            })
            .unwrap();
        let classes = [(0, labels.public()), (1, secret.clone())].into();
        let mut stored = std::collections::BTreeMap::new();
        let spec = image::RelationColumnSpec {
            fields: [(0, image::FieldKind::Value(Kind::Int))].into(),
            indexes: [(
                index,
                vec![
                    SortKey {
                        column: Col::Field(0),
                        descending: true,
                    },
                    SortKey {
                        column: Col::Occurrence,
                        descending: false,
                    },
                    SortKey {
                        column: Col::Id,
                        descending: false,
                    },
                ],
            )]
            .into(),
        };
        for step in 0..48 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let id = [(seed % 11) as u8; 32];
            let class = u32::from(step % 7 == 3);
            if step % 5 == 4 {
                stored.remove(&id);
            } else {
                stored.insert(
                    id,
                    image::Row {
                        id,
                        fields: [(0, Stored::Int(i64::from(seed % 23)))].into(),
                        expiry: (step % 6 == 0).then_some(step + 2),
                        labels: image::RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                        visibility: [(index, class)].into(),
                        ..Default::default()
                    },
                );
            }
            let image = image::MemoryImage::new(Default::default());
            let loaded = image
                .accounting()
                .build_relation(source, &spec, stored.values().cloned())
                .unwrap();
            let live: Vec<_> = stored
                .values()
                .filter(|r| r.expiry.is_none_or(|end| end >= step))
                .collect();
            let mut current = world(&labels, []);
            for row in live {
                let Stored::Int(value) = row.fields[&0] else {
                    panic!()
                };
                current.rows.insert(
                    RowKey {
                        relation: REL,
                        id: Id::from_bytes(row.id),
                    },
                    Row {
                        existence: if row.labels.existence == 0 {
                            labels.public()
                        } else {
                            secret.clone()
                        },
                        fields: [(KEY, Datum::new(Value::Int(value), labels.public()))].into(),
                    },
                );
            }
            let session = |name: &str, granted: bool| {
                let facts = if granted {
                    vec![Atom::User("member".into())]
                } else {
                    vec![]
                };
                Session::authenticated(
                    name.into(),
                    labels.public(),
                    Clearance::new(
                        &make_principal(step as u64, &facts),
                        &[],
                        MemoPosition::default(),
                        None,
                    ),
                    vec![],
                    vec![],
                    step,
                )
            };
            let mut viewers = vec![session("one", true), session("two", step % 4 == 0)];
            if step > 2 {
                viewers.push(session("three", true));
            }
            check_views(
                &plan,
                &current,
                &viewers,
                &mut labels,
                |eval, view, labels| {
                    eval.indexed_query(
                        eval.plan().views[&view].query,
                        Access {
                            source: Source::Loaded(&loaded),
                            classes: &classes,
                        },
                        labels,
                        100000,
                        &mut EvalCounters::default(),
                    )?
                    .ok_or(Refusal::Missing)
                },
            );
        }
    }
}

#[test]
fn installed_view_requires_expiry_mirror_override_and_access_positions() {
    let mut plan = window_plan(3, false);
    let input = InputId(9);
    plan.inputs.insert(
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
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.parameters.push(Parameter {
        id: ParameterId(9),
        ty: INT,
        source: ParameterSource::Input { input },
    });
    query.inputs.insert(ViewInput::Binding { input });
    let required = [
        ViewInput::NextExpiry { relation: REL },
        ViewInput::MirrorPosition { input },
        ViewInput::Override {
            field: FieldUse {
                relation: REL,
                field: KEY,
            },
        },
        ViewInput::PolicyPosition,
        ViewInput::GrantPosition,
    ];
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.inputs.insert(ViewInput::Binding { input });
    view.inputs.extend(required.iter().cloned());
    let verify = |plan: &ExecutablePlan| {
        verify_plan(plan)?.verify_view_inputs(
            VIEW,
            &[REL].into(),
            &[input].into(),
            &Default::default(),
        )
    };
    verify(&plan).unwrap();
    for dep in required {
        let mut invalid = plan.clone();
        invalid.views.get_mut(&VIEW).unwrap().inputs.remove(&dep);
        assert_eq!(
            verify(&invalid),
            Err(commonfabric_core_verify::PlanRejection::UndeclaredQueryInput)
        );
    }
}

#[test]
fn each_key_range_routes_old_and_new_keys_and_open_ends() {
    use crate::eval::invalidation::Stream;
    use commonfabric_core_store::schema::{Index, RelationKey};
    let stream = Stream {
        relation: RelationKey {
            lineage: LineageId([1; 32]),
            relation: REL,
        },
        index: Index::Declared(0),
        partition: 0,
        class: 1,
    };
    let mut views = Views::new(5, 65536);
    let pos = Positions::default();
    for n in 0..100u8 {
        let mut key = key();
        key.parameters = vec![n];
        views.acquire(key, Consumer::Rule(1), 0, 0, &pos, |_| {
            let mut entry = cached(n, &pos);
            entry.interests.push(Interest::Keys {
                stream,
                start: vec![n],
                end: (n < 99).then(|| vec![n + 1]),
            });
            entry
        });
    }
    let mut hits = vec![];
    let changed = views.commit(
        &[Change::Keys {
            stream,
            before: Some(&[2]),
            after: Some(&[121]),
        }],
        |_, entry| {
            hits.push(entry.value);
            Cached {
                interests: entry.interests.clone(),
                ..cached(entry.value, &pos)
            }
        },
    );
    assert_eq!(changed, 2);
    assert_eq!(hits, [2, 99]);
}

#[test]
fn mirror_grant_policy_expiry_and_bucket_changes_refresh_even_without_row_writes() {
    let mut views = Views::new(10, 4096);
    let key = key();
    let sub = Consumer::Subscription { session: 1, id: 1 };
    let mut pos = Positions {
        inputs: [
            (ViewInput::MirrorPosition { input: InputId(1) }, 1),
            (ViewInput::PolicyPosition, 1),
            (ViewInput::GrantPosition, 1),
            (ViewInput::CurrentDate, 0),
            (ViewInput::TimeBucket { seconds: 10 }, 0),
            (ViewInput::NextExpiry { relation: REL }, 10),
        ]
        .into(),
        ..Default::default()
    };
    for dep in pos.inputs.clone().keys() {
        for state in [Demand::Maintained, Demand::Parked, Demand::Cold] {
            views.park();
            views.acquire(key.clone(), sub, 0, 0, &pos, |_| cached(true, &pos));
            if state != Demand::Maintained {
                views.disconnect(1, 0);
            }
            if state == Demand::Cold {
                views.park();
            }
            let previous = pos.clone();
            *pos.inputs.get_mut(dep).unwrap() += 1;
            assert!(!previous.current(&pos));
            assert_eq!(
                views.commit(&[Change::Input(dep)], |_, _| cached(false, &pos)),
                usize::from(state == Demand::Maintained)
            );
            let value = views.acquire(key.clone(), sub, 1, 0, &pos, |old| {
                assert_eq!(old.is_some(), state == Demand::Parked);
                cached(false, &pos)
            });
            assert!(!value);
        }
    }
    pos.tick(86400);
    assert_eq!(pos.inputs[&ViewInput::TimeBucket { seconds: 10 }], 8640);
    assert_eq!(pos.inputs[&ViewInput::NextExpiry { relation: REL }], 0);
    assert_eq!(pos.inputs[&ViewInput::CurrentDate], 1);
}

#[test]
fn a_reference_read_only_in_a_filter_refreshes_a_per_user_list() {
    use crate::demand::{Installed, Request, Sources};
    let mut plan = window_plan(1, false);
    let holder = RelationId(1);
    let row = TypeId(plan.types.len() as u32);
    let boolean = TypeId(row.0 + 1);
    let signature = TypeId(row.0 + 2);
    plan.types.extend([
        TypeDef::Row {
            fields: [(KEY, field(REF))].into(),
        },
        TypeDef::Bool,
        TypeDef::Signature {
            parameters: vec![row],
            result: boolean,
        },
    ]);
    let mut source = plan.relations[&REL].clone();
    source.scope = Scope::PerUser;
    source.indexes.clear();
    source.row_type = row;
    source.fields.get_mut(&KEY).unwrap().ty = field(REF);
    plan.relations.insert(holder, source);
    let function = &mut plan.functions[0];
    function.signature = signature;
    function.effects.reads.relations.insert(holder);
    function.effects.reads.fields = [FieldUse {
        relation: holder,
        field: KEY,
    }]
    .into();
    function.body.parameters = vec![row];
    function.body.instructions = vec![
        instruction(
            Some(REF),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(Some(boolean), Operation::RowExists { row: ValueId(1) }),
    ];
    function.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes = vec![
        QueryNode {
            row_type: row,
            operator: Operator::Scan { relation: holder },
        },
        QueryNode {
            row_type: row,
            operator: Operator::Filter {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: row,
                },
                predicate: FunctionId(0),
            },
        },
    ];
    query.output.row_type = row;
    query.viewer_dependent = true;
    query
        .inputs
        .insert(ViewInput::Relation { relation: holder });
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.row_type = row;
    view.inputs = query.inputs.clone();
    view.inputs
        .extend([ViewInput::GrantPosition, ViewInput::PolicyPosition]);
    for relation in [holder, REL] {
        view.inputs.insert(ViewInput::Override {
            field: FieldUse {
                relation,
                field: KEY,
            },
        });
    }
    let dependency = ViewInput::Relation { relation: REL };
    let mut missing = plan.clone();
    missing
        .queries
        .get_mut(&QUERY)
        .unwrap()
        .inputs
        .remove(&dependency);
    assert!(matches!(
        verify_plan(&missing),
        Err(commonfabric_core_verify::PlanRejection::UndeclaredQueryInput)
    ));
    let verified = verify_plan(&plan).unwrap();
    let installed = Installed::new(&verified, VIEW, &Sources::default()).unwrap();
    let mut key = key();
    key.plan = verified.hash();
    let mut views = Views::new(5, 4096);
    let mut positions = Positions {
        inputs: plan.views[&VIEW]
            .inputs
            .iter()
            .cloned()
            .map(|input| (input, 1))
            .collect(),
        ..Default::default()
    };
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut data = world(&labels, []);
    data.existence.insert(holder, public.clone());
    data.field_labels.insert((holder, KEY), public.clone());
    let target = RowKey {
        relation: REL,
        id: Id::from_bytes([1; 32]),
    };
    let link = RowKey {
        relation: holder,
        id: Id::from_bytes([2; 32]),
    };
    data.partitions.insert(link.clone(), vec![]);
    data.rows.insert(
        link,
        Row {
            existence: public.clone(),
            fields: [(
                KEY,
                Datum::new(
                    Value::Reference(crate::Reference::Row(target.clone())),
                    public.clone(),
                ),
            )]
            .into(),
        },
    );
    for step in 0..3 {
        if step == 1 {
            data.rows.insert(
                target.clone(),
                Row {
                    existence: public.clone(),
                    fields: [(KEY, Datum::new(Value::Int(9), public.clone()))].into(),
                },
            );
        } else if step == 2 {
            data.rows.remove(&target);
        }
        *positions.inputs.get_mut(&dependency).unwrap() += 1;
        check_views(
            &plan,
            &data,
            &[viewer("reader")],
            &mut labels,
            |eval, id, labels| {
                let request = Request {
                    key: key.clone(),
                    consumer: Consumer::Subscription { session: 1, id: 1 },
                    now: step,
                    floor: 0,
                    current: &positions,
                };
                let mut read = || {
                    cached(
                        eval.read_view(id, &[], None, labels, 100000, &mut EvalCounters::default()),
                        &positions,
                    )
                };
                let result = if step == 0 {
                    installed.acquire(&mut views, request, |_| read())?
                } else {
                    assert_eq!(
                        views.commit(&[Change::Input(&dependency)], |_, _| read()),
                        1
                    );
                    installed.acquire(&mut views, request, |_| panic!())?
                };
                assert_eq!(result.as_ref().unwrap().rows.len(), usize::from(step == 1));
                result.clone()
            },
        );
    }
}

#[test]
fn revoked_access_replaces_the_readable_result_in_each_demand_state() {
    let plan = window_plan(1, false);
    let mut labels = LabelDictionary::new();
    let member = Atom::User("member".into());
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![member.clone()]],
            ..Default::default()
        })
        .unwrap();
    let mut data = world(&labels, [([3; 32], 7)]);
    data.rows.values_mut().next().unwrap().existence = private;
    let input = ViewInput::GrantPosition;
    let sub = Consumer::Subscription { session: 4, id: 9 };
    let key = key();
    for state in [Demand::Maintained, Demand::Parked, Demand::Cold] {
        let mut views = Views::new(10, 4096);
        for granted in [true, false] {
            let session = Session::authenticated(
                "reader".into(),
                labels.public(),
                Clearance::new(
                    &make_principal(
                        0,
                        if granted {
                            std::slice::from_ref(&member)
                        } else {
                            &[]
                        },
                    ),
                    &[],
                    MemoPosition::default(),
                    None,
                ),
                vec![],
                vec![],
                0,
            );
            let positions = Positions {
                inputs: [(input.clone(), if granted { 1 } else { 2 })].into(),
                ..Default::default()
            };
            check_views(&plan, &data, &[session], &mut labels, |eval, id, labels| {
                let mut read = || {
                    cached(
                        eval.read_view(id, &[], None, labels, 10000, &mut EvalCounters::default()),
                        &positions,
                    )
                };
                if !granted {
                    assert_eq!(
                        views.commit(&[Change::Input(&input)], |_, _| read()),
                        usize::from(state == Demand::Maintained)
                    );
                }
                let result = views.acquire(key.clone(), sub, 0, 0, &positions, |_| read());
                assert_eq!(
                    result.as_ref().err(),
                    (!granted).then_some(&Refusal::Refused)
                );
                result.clone()
            });
            if state != Demand::Maintained {
                views.disconnect(4, 0);
            }
            if state == Demand::Cold {
                views.park();
            }
        }
    }
}

/// A view of a list that holds a row above its reader's clearance evaluates
/// without the index, so its cost grows with the relation.
#[test]
fn a_window_without_its_index_reads_every_row_within_the_budget() {
    for grouped in [false, true] {
        let plan = window_plan(3, grouped);
        let verified = verify_plan(&plan).unwrap();
        for n in [100_u32, 10_000] {
            let mut labels = LabelDictionary::new();
            let items = (0..n).map(|i| {
                let mut id = [0; 32];
                id[..4].copy_from_slice(&i.to_be_bytes());
                (id, i64::from(i % 10))
            });
            let world = world(&labels, items);
            let viewer = viewer("reader");
            let identity = SpaceIdentity::new(&[7; 32]);
            let (bindings, authority) = Default::default();
            let evaluator =
                Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
            let mut counts = EvalCounters::default();
            let shown = evaluator
                .query(QUERY, &[], &mut labels, 1_048_576, &mut counts)
                .unwrap();
            assert_eq!((shown.rows.len(), counts.rows_scanned), (3, n.into()));
            eprintln!("grouped {grouped}, {n} rows: fuel {}", counts.fuel_used);
        }
    }
}
