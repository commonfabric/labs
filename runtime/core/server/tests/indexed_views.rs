//! Integration tests for indexed SQLite-backed views over compiled patterns.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_exec::{
    Datum, Reference, RowKey, Value, World, client,
    eval::{EvalCounters, Evaluator, indexed},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::{
        Arm, Block, Branch, BranchKind, Constant, ConstantId, ExecutablePlan, Exit, FieldId,
        Function, FunctionId, FunctionKind, LabelExpr, Literal, NodeId, Number, Operation,
        ParameterId, QueryArgument, QueryDef, QueryEdge, QueryId, QueryNode, RelationId, TypeDef,
        TypeId, ValueId, ViewId, decode_executable,
    },
};
use commonfabric_core_kernel::{Atom, Label, LabelDictionary, TimedLabel};
use commonfabric_core_store::binding::RowScope;
use commonfabric_core_store::{
    binding::{Row, Store},
    schema::{Index, RelationKey, Value as Stored},
};
use std::collections::BTreeMap;

#[path = "../../tests/browser/fixture.rs"]
#[allow(dead_code)]
mod fixture;

use fixture::{KEY, REF, REL, VIEW, baseline, fixture as base_fixture, instruction, point_query};

fn private(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Default::default()
    }
}

fn key(plan: &ExecutablePlan, relation: RelationId) -> RelationKey {
    RelationKey {
        lineage: plan.header.lineage,
        relation,
    }
}

fn empty(id: [u8; 32], owner: [u8; 32], partition: u32, indexes: &[Index]) -> Row {
    Row {
        id,
        owner,
        partition,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::new(),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: indexes.iter().map(|&i| (i, 0)).collect(),
    }
}

#[test]
fn topics_board_and_detail_use_declared_indexes() {
    check_topics_views(Board::Topics);
}

#[test]
fn a_false_capture_predicate_skips_the_lookup_build() {
    check_topics_views(Board::Guard);
}

#[test]
fn ascending_window_uses_the_number_index() {
    check_topics_views(Board::Ascending);
}

enum Board {
    Topics,
    Ascending,
    Guard,
}

fn compile_board(board: &Board) -> (ExecutablePlan, PlanLock) {
    let source = match board {
        Board::Topics => None,
        Board::Ascending => Some(
            r#"// @jsxImportSource @commonfabric/pattern-language
import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";
interface Topic {
  number: number;
  title: string;
  body: string;
  author: { kind: string; name: string; principal: Principal };
  lastActivityAt: number;
  commentCount: number;
}
interface Board {
  topics: PerSpace<Default<Topic[], []>>;
  shown: PerUser<Default<number, 50>>;
}
export const Topics = pattern((state: PatternState<Board>) => {
  const { topics, shown } = state;
  return {
    [UI]: (
      <section>
        {topics.toSorted((a, b) => a.number - b.number)
          .slice(0, shown).map((topic) => <div>{topic.number} {topic.title}</div>)}
      </section>
    ),
  };
});"#,
        ),
        Board::Guard => Some(
            r#"// @jsxImportSource @commonfabric/pattern-language
import { pattern, type Default, type PatternState, type PerSpace, type PerSession, UI } from "@commonfabric/pattern-language";
interface Board {
  topics: PerSpace<Default<{number:number}[], []>>;
  selected: PerSession<Default<number, 0>>;
  needle: PerSession<Default<string, "">>;
}
export const Topics = pattern((state: PatternState<Board>) => {
  const { topics, selected, needle } = state;
  return {
    [UI]: <section>{topics.filter((_row) => selected === 0 && needle.trim() === "")
      .slice(0, 1).map(topic => <div>{topic.number}</div>)}</section>
  };
});"#,
        ),
    };
    compile_view(source)
}

fn compile_view(source: Option<&str>) -> (ExecutablePlan, PlanLock) {
    let response = compile_in_process(&CompileRequest {
        entry: "ui.tsx".into(),
        modules: if let Some(source) = source {
            [("ui.tsx".into(), source.into())].into()
        } else {
            ["ui.tsx", "board.ts", "audit.ts"]
                .map(|name| {
                    (
                        name.into(),
                        std::fs::read_to_string(format!(
                            "{}/../../../patterns/apps/topics/{name}",
                            env!("CARGO_MANIFEST_DIR")
                        ))
                        .unwrap(),
                    )
                })
                .into()
        },
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    (
        decode_executable(&compiled.plan_bytes).unwrap(),
        compiled.updated_lock,
    )
}

/// Required fields shared by every row of a board.
fn board_columns(
    board: &Board,
    lock: &PlanLock,
    relation: RelationId,
    public: &TimedLabel,
) -> BTreeMap<FieldId, Datum> {
    if matches!(board, Board::Guard) {
        return BTreeMap::new();
    }
    let field = |name: &str| FieldId(lock.fields[&relation.0].active[name]);
    let datum = |value| Datum::new(value, public.clone());
    let text = datum(Value::Text("alpha".into()));
    let author = datum(Value::Record(
        [
            (0, datum(Value::Text("agent".into()))),
            (1, text.clone()),
            (2, datum(Value::Principal("reader".into()))),
        ]
        .into(),
    ));
    let mut fields = BTreeMap::from([
        (
            field("commentCount"),
            datum(Value::Number(Number::new(0.0))),
        ),
        (field("body"), text.clone()),
        (field("title"), text.clone()),
    ]);
    if matches!(board, Board::Topics) {
        let time = datum(Value::Number(Number::new(1.0)));
        fields.insert(
            field("filed"),
            datum(Value::Record([(0, time), (1, author)].into())),
        );
        fields.insert(field("author"), text);
        fields.insert(field("continuation"), datum(Value::Array(vec![])));
    } else {
        fields.insert(field("author"), author);
    }
    fields
}

fn check_topics_views(board: Board) {
    let (plan, lock) = compile_board(&board);
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let relation = RelationId(lock.relations.active["entry#Topics.topics"]);
    let field = |name: &str| FieldId(lock.fields[&relation.0].active[name]);
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store.install_plan(&plan).unwrap();
    let key = key(&plan, relation);
    let indexes = store.indexes(key).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let datum = |value| Datum::new(value, public.clone());
    let number = |n: u32| datum(Value::Number(Number::new(f64::from(n))));
    let mut world = World::default();
    world.existence.insert(relation, public.clone());
    for &id in plan.relations[&relation].fields.keys() {
        world.field_labels.insert((relation, id), public.clone());
    }
    let text = datum(Value::Text("alpha".into()));
    let columns = board_columns(&board, &lock, relation, &public);
    // The nested audit and continuation columns admit a smaller working
    // set in the viewer cache. Exercise all queries at the full scale.
    let budget_rows = if matches!(board, Board::Topics) {
        8_000
    } else {
        10_000
    };
    let mut budget_bytes = None;
    for start in (1..=10_000_u32).step_by(250) {
        store
            .write(|writer| {
                for n in start..start + 250 {
                    let mut id = [0; 32];
                    id[..4].copy_from_slice(&n.to_be_bytes());
                    let mut row = empty(id, [0; 32], 0, &indexes);
                    row.occurrence = Some(u64::from(n).to_be_bytes().to_vec());
                    // Sorting by number must differ from insertion order.
                    let topic = if matches!(board, Board::Ascending) {
                        10_001 - n
                    } else {
                        n
                    };
                    let mut fields = columns.clone();
                    fields.insert(field("number"), number(topic));
                    if !matches!(board, Board::Guard) {
                        fields.insert(field("lastActivityAt"), number(n / 3));
                    }
                    for (column, value) in &fields {
                        row.fields.insert(
                            column.0,
                            client::encode_field(
                                &plan,
                                plan.relations[&relation].fields[column].ty.ty,
                                value,
                            )
                            .unwrap(),
                        );
                    }
                    writer.upsert(key, &row)?;
                    let row_key = RowKey {
                        relation,
                        id: Id::from_bytes(id),
                    };
                    world
                        .row_order
                        .insert(row_key.clone(), (u64::from(n), public.clone()));
                    world.rows.insert(
                        row_key,
                        commonfabric_core_exec::Row {
                            fields,
                            existence: public.clone(),
                        },
                    );
                }
                Ok(())
            })
            .unwrap();
        if world.rows.len() == budget_rows {
            budget_bytes = Some(world.projection_bytes());
        }
    }
    let bytes = budget_bytes.expect("missing viewer cache sample");
    assert!(bytes <= 16 * 1024 * 1024, "{bytes}");
    assert_eq!(world.rows.len(), 10_000);
    let first = baseline(&plan);
    let (session, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let cases: &[(&str, u32, usize)] = match board {
        Board::Guard => &[("0", 1, 0)],
        Board::Ascending => &[("0", 50, 50)],
        Board::Topics => &[
            ("0", 50, 50),  // Activity
            ("3", 50, 50),  // Mention picker
            ("2", 9876, 1), // Selected topic
            ("2", 10001, 0),
        ],
    };
    for &(path, bound, expected) in cases {
        let view = ViewId(lock.views.active[&format!("entry#Topics.[UI]/list/{path}")]);
        let query = plan.views[&view].query;
        assert_eq!(
            plan.interface.index_reads.contains_key(&query),
            !matches!(board, Board::Guard),
            "{path}"
        );
        for (i, p) in plan.queries[&query].parameters.iter().enumerate() {
            if matches!(plan.types[p.ty.0 as usize], TypeDef::Number) {
                world.query_parameters.insert(
                    (query, p.id),
                    number(if i == 0 || matches!(board, Board::Guard) {
                        bound
                    } else {
                        0
                    }),
                );
            } else {
                assert!(matches!(plan.types[p.ty.0 as usize], TypeDef::String));
                world.query_parameters.insert((query, p.id), text.clone());
            }
        }
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut counts = EvalCounters::default();
        store.take_work();
        let output = store
            .read(|snapshot| {
                Ok(evaluator.read_view(
                    view,
                    &[],
                    Some(indexed::Access {
                        source: indexed::Source::Sqlite(snapshot, key),
                        classes: &[(0, public.clone())].into(),
                    }),
                    &mut labels,
                    16_777_216,
                    &mut counts,
                ))
            })
            .unwrap()
            .unwrap();
        assert_eq!(store.take_work().rows_decoded, 0);
        assert_eq!(output.rows.len(), expected);
        assert_eq!(counts.rows_scanned, 0);
        assert_eq!(
            counts.index_rows,
            if matches!(board, Board::Guard) {
                0
            } else {
                expected.max(1) as u64
            }
        );
        let reference = evaluator
            .query(
                query,
                &[],
                &mut labels,
                16_777_216,
                &mut EvalCounters::default(),
            )
            .unwrap();
        let tight = store
            .read(|snapshot| {
                Ok(evaluator.read_view(
                    view,
                    &[],
                    Some(indexed::Access {
                        source: indexed::Source::Sqlite(snapshot, key),
                        classes: &[(0, public.clone())].into(),
                    }),
                    &mut labels,
                    1000,
                    &mut EvalCounters::default(),
                ))
            })
            .unwrap();
        let full = evaluator.query(query, &[], &mut labels, 1000, &mut EvalCounters::default());
        assert!(matches!(full, Err(commonfabric_core_exec::Refusal::Limit)));
        assert_eq!(tight.err(), full.err(), "{path}");
        assert_eq!(output.existence, reference.existence);
        assert_eq!(output.rows.len(), reference.rows.len());
        for (actual, full) in output.rows.iter().zip(reference.rows) {
            assert_eq!(actual.id, full.id);
            assert_eq!(actual.record, full.record);
        }
    }

    // A private row outside the visible window (or a rejected predicate)
    // still contributes to strict membership. Neither path may omit it.
    let mut id = [0; 32];
    id[..4].copy_from_slice(&5000_u32.to_be_bytes());
    let mut hidden = store.read(|s| s.get(key, &id)).unwrap().unwrap();
    hidden.labels.existence = 1;
    hidden.visibility.values_mut().for_each(|v| *v = 1);
    store.write(|w| w.upsert(key, &hidden)).unwrap();
    let restricted = labels.intern(private("other")).unwrap();
    world
        .rows
        .get_mut(&RowKey {
            relation,
            id: Id::from_bytes(id),
        })
        .unwrap()
        .existence = restricted.clone();
    let classes = [(0, public), (1, restricted)].into();
    let view = ViewId(lock.views.active[&format!("entry#Topics.[UI]/list/{}", cases[0].0)]);
    let result = store
        .read(|snapshot| {
            Ok(Evaluator::new(
                &verified,
                &world,
                &session,
                &identity,
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .read_view(
                view,
                &[],
                Some(indexed::Access {
                    source: indexed::Source::Sqlite(snapshot, key),
                    classes: &classes,
                }),
                &mut labels,
                16_777_216,
                &mut EvalCounters::default(),
            ))
        })
        .unwrap();
    assert!(matches!(
        result,
        Err(commonfabric_core_exec::Refusal::Denied(_))
    ));
}

#[test]
fn topics_activity_filters_by_instance_before_limiting_the_prefix() {
    use commonfabric_core_store::TimestampSecs;

    let (plan, lock) = compile_board(&Board::Topics);
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let relation = RelationId(lock.relations.active["entry#Topics.topics"]);
    let key = key(&plan, relation);
    let field = |name: &str| FieldId(lock.fields[&relation.0].active[name]);
    let view = ViewId(lock.views.active["entry#Topics.[UI]/list/0"]);
    let query = plan.views[&view].query;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store.install_plan(&plan).unwrap();
    let indexes = store.indexes(key).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let restricted = labels.intern(private("other")).unwrap();
    let classes = [(0, public.clone()), (1, restricted.clone())].into();
    let datum = |value| Datum::new(value, public.clone());
    let number = |n: u8| datum(Value::Number(Number::new(f64::from(n))));
    let columns = board_columns(&Board::Topics, &lock, relation, &public);
    let mut board = World::default();
    board.existence.insert(relation, public.clone());
    for &id in plan.relations[&relation].fields.keys() {
        board.field_labels.insert((relation, id), public.clone());
    }
    for p in &plan.queries[&query].parameters {
        board.query_parameters.insert((query, p.id), number(50));
    }
    let detail = ViewId(lock.views.active["entry#Topics.[UI]/list/2"]);
    let detail_query = plan.views[&detail].query;
    for (i, parameter) in plan.queries[&detail_query].parameters.iter().enumerate() {
        let value = match plan.types[parameter.ty.0 as usize] {
            TypeDef::Number => number(if i == 0 { 99 } else { 0 }),
            TypeDef::String => datum(Value::Text("alpha".into())),
            _ => panic!("unexpected Topics detail parameter"),
        };
        board
            .query_parameters
            .insert((detail_query, parameter.id), value);
    }
    let mut boards = [([1; 32], board.clone()), ([2; 32], board)];
    // Ties straddle the 50-row boundary. Identity order opposes input order.
    let row_id = |owner: [u8; 32], n: u8| {
        let mut id = owner;
        id[0] = 100 - n;
        id
    };
    store
        .write(|writer| {
            for n in 1..=83 {
                for (owner, world) in &mut boards {
                    let id = row_id(*owner, n);
                    let mut row = empty(id, *owner, u32::from(n == 83), &indexes);
                    row.occurrence = Some(u64::from(n).to_be_bytes().to_vec());
                    row.expiry = match n {
                        82 => Some(TimestampSecs(99)),
                        81 => Some(TimestampSecs(100)),
                        _ => None,
                    };
                    let mut fields = columns.clone();
                    // Only the second board has a topic numbered 99.
                    let topic = if n == 1 && owner[0] == 2 { 99 } else { n };
                    fields.insert(field("number"), number(topic));
                    fields.insert(field("lastActivityAt"), number(n / 5));
                    for (column, value) in &fields {
                        row.fields.insert(
                            column.0,
                            client::encode_field(
                                &plan,
                                plan.relations[&relation].fields[column].ty.ty,
                                value,
                            )
                            .unwrap(),
                        );
                    }
                    writer.upsert(key, &row)?;
                    // The host supplies only live rows in the instance's space partition.
                    if n <= 81 {
                        let key = RowKey {
                            relation,
                            id: Id::from_bytes(id),
                        };
                        world
                            .row_order
                            .insert(key.clone(), (u64::from(n), public.clone()));
                        world.rows.insert(
                            key,
                            commonfabric_core_exec::Row {
                                fields,
                                existence: public.clone(),
                            },
                        );
                    }
                }
            }
            Ok(())
        })
        .unwrap();

    let first = baseline(&plan);
    let (session, display) = first.policy.session(&first.session, 100, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for hidden in [false, true] {
        if hidden {
            // A private row outside the prefix invalidates only its own board.
            let (owner, world) = &mut boards[0];
            let id = row_id(*owner, 1);
            let mut row = store.read(|s| s.get(key, &id)).unwrap().unwrap();
            row.labels.existence = 1;
            row.visibility.values_mut().for_each(|class| *class = 1);
            store.write(|w| w.upsert(key, &row)).unwrap();
            world
                .rows
                .get_mut(&RowKey {
                    relation,
                    id: Id::from_bytes(id),
                })
                .unwrap()
                .existence = restricted.clone();
        }
        for (owner, world) in &boards {
            let evaluator =
                Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
            let found = usize::from(owner[0] == 2);
            for (view, query, expected) in [(view, query, 50), (detail, detail_query, found)] {
                let mut counts = EvalCounters::default();
                // Warm the reader's catalog before measuring the prefix.
                store.read(|_| Ok(())).unwrap();
                let (result, work) = store
                    .read_counted(|snapshot| {
                        let index =
                            indexed::InstanceIndex::new(snapshot, key, RowScope::space(*owner));
                        let scoped = evaluator.with_instance_prefix(query, &index, &classes);
                        let selected = scoped.instance_window_ids(
                            view,
                            &display,
                            &[],
                            &mut labels,
                            16_777_216,
                        );
                        if hidden && owner[0] == 1 {
                            assert!(selected.is_none());
                        } else {
                            let selected = selected.unwrap();
                            assert_eq!(selected.len(), expected.max(1));
                            let bound = snapshot.collection_len(key, RowScope::space(*owner))?;
                            assert_eq!(bound, 82);
                            let mut page = world.clone();
                            page.rows.retain(|key, _| selected.contains(&key.id));
                            page.row_order.retain(|key, _| selected.contains(&key.id));
                            let read = |world: &World, labels: &mut LabelDictionary| {
                                scoped
                                    .with_instance_page(world, bound)
                                    .unwrap()
                                    .read_display(
                                        view,
                                        &display,
                                        &[],
                                        labels,
                                        16_777_216,
                                        &mut EvalCounters::default(),
                                    )
                            };
                            let rows = read(&page, &mut labels).unwrap();
                            let full = evaluator
                                .read_display(
                                    view,
                                    &display,
                                    &[],
                                    &mut labels,
                                    16_777_216,
                                    &mut EvalCounters::default(),
                                )
                                .unwrap();
                            assert!(
                                rows.rows
                                    .iter()
                                    .map(|r| r.id)
                                    .eq(full.rows.iter().map(|r| r.id))
                            );
                            page.rows.clear();
                            assert!(matches!(
                                read(&page, &mut labels),
                                Err(commonfabric_core_exec::Refusal::Missing)
                            ));
                        }
                        Ok(scoped.read_display(
                            view,
                            &display,
                            &[],
                            &mut labels,
                            16_777_216,
                            &mut counts,
                        ))
                    })
                    .unwrap();
                assert_eq!(work.rows_decoded, 0);
                if view != detail && !(hidden && owner[0] == 1) {
                    // Hydration and both reads share one prefix. The remaining
                    // reads check the schema, class, expiry and collection size.
                    assert!((50..60).contains(&work.rows_read), "{work:?}");
                }
                let reference = evaluator.read_display(
                    view,
                    &display,
                    &[],
                    &mut labels,
                    16_777_216,
                    &mut EvalCounters::default(),
                );
                if hidden && owner == &boards[0].0 {
                    if view != detail {
                        assert_eq!(counts.index_rows, 0);
                    }
                    assert!(matches!(
                        reference,
                        Err(commonfabric_core_exec::Refusal::Denied(_))
                    ));
                    assert_eq!(result.err(), reference.err());
                    continue;
                }
                let output = result.unwrap();
                let reference = reference.unwrap();
                // A caller supplying a global access cannot replace this mount.
                let global = store
                    .read(|snapshot| {
                        let index =
                            indexed::InstanceIndex::new(snapshot, key, RowScope::space(*owner));
                        let scoped = evaluator.with_instance_prefix(query, &index, &classes);
                        let access = indexed::Access {
                            source: indexed::Source::Sqlite(snapshot, key),
                            classes: &classes,
                        };
                        // A direct window has no reference lookup. The
                        // fallback must ignore the shared table even when
                        // the global index would happen to find a local row.
                        let mut fallback_work = EvalCounters::default();
                        let fallback = evaluator
                            .with_instance_lookup(query, snapshot, &classes, |_| None)
                            .read_view(
                                view,
                                &[],
                                Some(access),
                                &mut labels,
                                16_777_216,
                                &mut fallback_work,
                            )
                            .unwrap();
                        assert_eq!(fallback_work.index_rows, 0);
                        assert!(
                            fallback
                                .rows
                                .iter()
                                .map(|row| row.id)
                                .eq(reference.rows.iter().map(|row| row.id))
                        );
                        let mut work = EvalCounters::default();
                        let rows = scoped
                            .read_view(view, &[], Some(access), &mut labels, 16_777_216, &mut work)
                            .unwrap();
                        assert_eq!(work.rows_scanned, 0);
                        assert_eq!(work.index_rows, expected.max(1) as u64);
                        Ok(rows.rows.into_iter().map(|row| row.id).collect::<Vec<_>>())
                    })
                    .unwrap();
                assert_eq!(
                    global,
                    reference.rows.iter().map(|row| row.id).collect::<Vec<_>>()
                );
                assert_eq!(counts.rows_scanned, 0);
                // A miss probes one local row to preserve predicate observations.
                assert_eq!(counts.index_rows, expected.max(1) as u64);
                assert_eq!(output.existence, reference.existence);
                assert_eq!(output.rows.len(), expected);
                if view != detail {
                    // The two live leaders tie. Row 81 expires at this exact second.
                    assert_eq!(output.rows[0].id, Id::from_bytes(row_id(*owner, 80)));
                    assert_eq!(output.rows[1].id, Id::from_bytes(row_id(*owner, 81)));
                    assert_eq!(output.rows[49].id, Id::from_bytes(row_id(*owner, 32)));
                }
                assert_eq!(output.rows.len(), reference.rows.len());
                for (actual, full) in output.rows.iter().zip(reference.rows) {
                    assert_eq!(actual.id, full.id);
                    assert_eq!(actual.record, full.record);
                }
            }
        }
    }
}

#[test]
fn mounted_predicate_observes_a_row_forwarded_by_leave() {
    let mut plan = base_fixture();
    let boolean = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bool);
    let signature = TypeId(plan.types.len() as u32);
    let parameters = vec![REF, REF];
    plan.types.push(TypeDef::Signature {
        parameters: parameters.clone(),
        result: boolean,
    });
    let condition = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: boolean,
        value: Literal::Bool { value: true },
    });
    let leave = Box::new(Arm {
        arguments: vec![ValueId(1)],
        body: Block {
            parameters: vec![REF],
            result: Some(REF),
            instructions: vec![],
            exit: Exit::Branch {
                target: Branch {
                    depth: 0,
                    kind: BranchKind::Leave,
                    arguments: vec![ValueId(0)],
                },
            },
        },
    });
    let function = FunctionId(plan.functions.len() as u32);
    plan.functions.push(Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![],
        calls: Default::default(),
        effects: Default::default(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters,
            result: None,
            instructions: vec![
                instruction(
                    Some(boolean),
                    Operation::Constant {
                        constant: condition,
                    },
                ),
                instruction(
                    Some(REF),
                    Operation::If {
                        condition: ValueId(2),
                        yes: leave.clone(),
                        no: leave,
                    },
                ),
                instruction(
                    Some(boolean),
                    Operation::RefEq {
                        left: ValueId(3),
                        right: ValueId(0),
                    },
                ),
            ],
            exit: Exit::Return {
                value: Some(ValueId(4)),
            },
        },
    });
    let query = QueryId(1);
    let edge = |i| QueryEdge {
        node: NodeId(i),
        row_type: REF,
    };
    plan.queries.insert(
        query,
        QueryDef {
            nodes: vec![
                QueryNode {
                    row_type: REF,
                    operator: commonfabric_core_ir::plan::Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: REF,
                    operator: commonfabric_core_ir::plan::Operator::Project {
                        from: edge(0),
                        function,
                        sources: vec![],
                        arguments: vec![QueryArgument::Parameter { id: ParameterId(0) }],
                        filter: true,
                        first: false,
                    },
                },
            ],
            output: edge(1),
            ..point_query()
        },
    );
    let branch_view = ViewId(1);
    let mut view = plan.views[&VIEW].clone();
    view.template = None;
    view.query = query;
    view.row_type = REF;
    plan.views.insert(branch_view, view);
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("branch")).unwrap();
    store.install_plan(&plan).unwrap();
    let relation = key(&plan, REL);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut world = World::default();
    world.existence.insert(REL, public.clone());
    world.field_labels.insert((REL, KEY), public.clone());
    let target = RowKey {
        relation: REL,
        id: Id::from_bytes([7; 32]),
    };
    let mut row = empty([7; 32], [0; 32], 0, &store.indexes(relation).unwrap());
    row.fields.insert(KEY.0, Stored::Int(1));
    store.write(|w| w.upsert(relation, &row)).unwrap();
    world.rows.insert(
        target.clone(),
        commonfabric_core_exec::Row {
            existence: public.clone(),
            fields: [(KEY, Datum::new(Value::Int(1), public.clone()))].into(),
        },
    );
    let first = baseline(&plan);
    let (session, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let evaluator = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let args = [Datum::new(
        Value::Reference(Reference::Row(target)),
        labels.intern(private("reader")).unwrap(),
    )];
    let full = evaluator
        .query(
            query,
            &args,
            &mut labels,
            10000,
            &mut EvalCounters::default(),
        )
        .unwrap();
    assert_eq!(full.rows.len(), 1);
    let mounted = store
        .read(|snapshot| {
            Ok(evaluator.read_view(
                branch_view,
                &args,
                Some(indexed::Access {
                    source: indexed::Source::Sqlite(snapshot, relation),
                    classes: &[(0, public.clone())].into(),
                }),
                &mut labels,
                10000,
                &mut EvalCounters::default(),
            ))
        })
        .unwrap()
        .unwrap();
    assert_eq!(mounted.existence, full.existence);
    assert_eq!(mounted.rows.len(), 1);
    assert_eq!(mounted.rows[0].record, full.rows[0].record);
}

#[test]
fn reference_filter_preserves_visibility_order_and_residuals_before_slicing() {
    let (plan, lock) = compile_view(Some(
        r#"// @jsxImportSource @commonfabric/pattern-language
import { pattern, type Default, type PatternState, type PerSpace, type PerSession, UI } from "@commonfabric/pattern-language";
interface Shelf { code: number }
interface Stock {
  shelves: PerSpace<Default<Shelf[], []>>;
  items: PerSpace<Default<{ shelf: Shelf; quantity: number }[], []>>;
  selected: PerSession<Default<number, 0>>;
}
export const Inventory = pattern((state: PatternState<Stock>) => {
  const { shelves, items, selected } = state;
  return {
    [UI]: <section>
      {shelves.filter(s => s.code === selected).slice(0, 1).map(s => <div>{s.code}</div>)}
      {items.filter(i => i.shelf.code === selected && i.quantity > 0)
        .slice(0, 2).map(i => <div>{i.quantity}</div>)}
    </section>
  };
});"#,
    ));
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let shelves = RelationId(lock.relations.active["entry#Inventory.shelves"]);
    let items = RelationId(lock.relations.active["entry#Inventory.items"]);
    let view = ViewId(lock.views.active["entry#Inventory.[UI]/list/1"]);
    let query = plan.views[&view].query;
    assert!(commonfabric_core_verify::reference_lookup(&plan, query).is_some());
    // The reference stores an ID. Its row type must identify one target.
    let mut ambiguous = plan.clone();
    ambiguous
        .relations
        .insert(RelationId(u32::MAX), plan.relations[&shelves].clone());
    assert!(commonfabric_core_verify::reference_lookup(&ambiguous, query).is_none());
    let field = |r: RelationId, name: &str| FieldId(lock.fields[&r.0].active[name]);
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store.install_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let hidden = labels.intern(private("other")).unwrap();
    let mut classes = BTreeMap::from([(0, public.clone()), (1, hidden)]);
    let datum = |value| Datum::new(value, public.clone());
    let number = |n: u8| datum(Value::Number(Number::new(f64::from(n))));
    let owner = |relation| {
        if relation == shelves {
            [1; 32]
        } else {
            [2; 32]
        }
    };
    let id = |relation, n: u8| [if relation == shelves { 100 + n } else { n }; 32];
    let row_key = |relation, n| RowKey {
        relation,
        id: Id::from_bytes(id(relation, n)),
    };
    let mut world = World::default();
    for relation in [shelves, items] {
        world.existence.insert(relation, public.clone());
        for &id in plan.relations[&relation].fields.keys() {
            world.field_labels.insert((relation, id), public.clone());
        }
        let table = key(&plan, relation);
        let indexes = store.indexes(table).unwrap();
        store
            .write(|writer| {
                for n in 1u8..=if relation == shelves { 36 } else { 80 } {
                    let fields = if relation == shelves {
                        // Two shelves share a code.
                        BTreeMap::from([(
                            field(shelves, "code"),
                            number(match n {
                                1 | 2 => 7,
                                3 => 8,
                                _ => 10,
                            }),
                        )])
                    } else {
                        // The first candidate is out of stock. Occurrence order
                        // runs opposite to ID order across both matching shelves.
                        let shelf = match n {
                            76 => 36,
                            77.. => 1 + n % 2,
                            _ => 3,
                        };
                        BTreeMap::from([
                            (
                                field(items, "shelf"),
                                datum(Value::Reference(Reference::Row(row_key(shelves, shelf)))),
                            ),
                            (
                                field(items, "quantity"),
                                number(if n == 80 { 0 } else { n }),
                            ),
                        ])
                    };
                    let order = 100 - u64::from(n);
                    let mut row = empty(id(relation, n), owner(relation), 0, &indexes);
                    row.occurrence = Some(order.to_be_bytes().to_vec());
                    for (id, value) in &fields {
                        row.fields.insert(
                            id.0,
                            client::encode_field(
                                &plan,
                                plan.relations[&relation].fields[id].ty.ty,
                                value,
                            )
                            .unwrap(),
                        );
                    }
                    writer.upsert(table, &row)?;
                    if (relation == shelves && n == 1) || (relation == items && n == 79) {
                        // The same key in another installation must not participate.
                        row.id = id(relation, 99);
                        row.owner = [9; 32];
                        writer.upsert(table, &row)?;
                    }
                    world
                        .row_order
                        .insert(row_key(relation, n), (order, public.clone()));
                    world.rows.insert(
                        row_key(relation, n),
                        commonfabric_core_exec::Row {
                            fields,
                            existence: public.clone(),
                        },
                    );
                }
                Ok(())
            })
            .unwrap();
    }
    let first = baseline(&plan);
    let (session, display) = first.policy.session(&first.session, 100, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for (selected, budget, restricted) in [
        (7, 1_000_000, None),
        (9, 1_000_000, None),
        // More than 32 targets must fall back without truncation.
        (10, 1_000_000, None),
        // A narrowed read would fit, but the complete scan does not.
        (7, 450, None),
        (7, 1_000_000, Some(shelves)),
        (7, 1_000_000, Some(items)),
        (11, 1_000_000, None),
    ] {
        // Even a nonmatch must participate in the visibility check.
        for (relation, n) in [(shelves, 3), (items, 1)] {
            let table = key(&plan, relation);
            let class = u32::from(restricted == Some(relation));
            let mut row = store
                .read(|s| s.get(table, &id(relation, n)))
                .unwrap()
                .unwrap();
            row.labels.existence = class;
            row.visibility.values_mut().for_each(|v| *v = class);
            store.write(|w| w.upsert(table, &row)).unwrap();
            world.rows.get_mut(&row_key(relation, n)).unwrap().existence = classes[&class].clone();
        }
        if selected == 11 {
            // An index's public visibility class cannot prove that an
            // omitted reference carries consistent identity evidence.
            let conflict = labels
                .intern(Label {
                    integrity: ["a", "b"]
                        .map(|subject| {
                            commonfabric_core_kernel::IntegrityAtom::RepresentsPrincipal {
                                subject: subject.into(),
                            }
                        })
                        .into(),
                    ..Default::default()
                })
                .unwrap();
            let shelf = field(items, "shelf");
            classes.insert(2, conflict.clone());
            let table = key(&plan, items);
            let mut row = store
                .read(|s| s.get(table, &id(items, 1)))
                .unwrap()
                .unwrap();
            row.field_labels.insert(shelf.0, 2);
            store.write(|w| w.upsert(table, &row)).unwrap();
            world
                .rows
                .get_mut(&row_key(items, 1))
                .unwrap()
                .fields
                .get_mut(&shelf)
                .unwrap()
                .label = conflict;
        }
        for param in &plan.queries[&query].parameters {
            world
                .query_parameters
                .insert((query, param.id), number(selected));
        }
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut work = EvalCounters::default();
        let result = store
            .read(|snapshot| {
                Ok(evaluator
                    .with_instance_lookup(query, snapshot, &classes, |r| {
                        Some(RowScope::space(owner(r)))
                    })
                    .read_display(view, &display, &[], &mut labels, budget, &mut work))
            })
            .unwrap();
        let expected = evaluator.read_display(
            view,
            &display,
            &[],
            &mut labels,
            budget,
            &mut EvalCounters::default(),
        );
        if restricted.is_some() || budget == 450 || selected == 11 {
            assert!(expected.is_err());
            assert_eq!(result.err(), expected.err());
            continue;
        }
        let (actual, expected) = (result.unwrap(), expected.unwrap());
        assert_eq!(actual.existence, expected.existence);
        if selected != 10 {
            assert_eq!(work.rows_scanned, 0);
            assert_eq!(work.index_rows, if selected == 7 { 4 } else { 1 });
        }
        assert_eq!(
            actual.rows.len(),
            match selected {
                7 => 2,
                10 => 1,
                _ => 0,
            }
        );
        if selected == 10 {
            assert_eq!(actual.rows[0].id, row_key(items, 76).id);
        }
        assert_eq!(actual.rows.len(), expected.rows.len());
        for (a, b) in actual.rows.iter().zip(expected.rows) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.record, b.record);
        }
    }

    // A single omitted link to a sibling or expiring target must decline the
    // page, even when the selected code belongs to another shelf.
    let targets = key(&plan, shelves);
    let links = key(&plan, items);
    let valid = |store: &Store, supplier| {
        store
            .read(|s| {
                s.collection_references(
                    links,
                    RowScope::space(owner(items)),
                    field(items, "shelf").0,
                    targets,
                    RowScope::space(supplier),
                )
            })
            .unwrap()
    };
    assert!(valid(&store, owner(shelves)));
    assert!(!valid(&store, [9; 32]));
    let mut shelf = store
        .read(|s| s.get(targets, &id(shelves, 3)))
        .unwrap()
        .unwrap();
    shelf.expiry = Some(commonfabric_core_store::TimestampSecs(99));
    shelf.labels.derived = 2;
    shelf.field_labels.insert(field(shelves, "code").0, 0);
    store.write(|w| w.upsert(targets, &shelf)).unwrap();
    assert!(!valid(&store, owner(shelves)));
    let derived = |store: &Store| {
        store
            .read(|s| s.uses_derived_labels(targets, RowScope::space(owner(shelves))))
            .unwrap()
    };
    assert!(!derived(&store));
    shelf.field_labels.clear();
    store.write(|w| w.upsert(targets, &shelf)).unwrap();
    assert!(derived(&store));
}
