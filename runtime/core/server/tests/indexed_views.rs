//! Integration tests for indexed SQLite-backed views over compiled patterns.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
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
use commonfabric_core_kernel::{Atom, Label, LabelDictionary};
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
    // We supply SQLite access directly here. Scoped directory instances
    // evaluate these views against their owner-filtered world instead.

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

fn check_topics_views(board: Board) {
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
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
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
    let author = datum(Value::Record(
        [
            (0, datum(Value::Text("agent".into()))),
            (1, text.clone()),
            (2, datum(Value::Principal("reader".into()))),
        ]
        .into(),
    ));
    let filed = datum(Value::Record([(0, number(1)), (1, author.clone())].into()));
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
                    let mut fields = BTreeMap::from([(field("number"), number(topic))]);
                    if !matches!(board, Board::Guard) {
                        fields.extend([
                            (field("lastActivityAt"), number(n / 3)),
                            (field("commentCount"), number(0)),
                            (field("body"), text.clone()),
                            (field("title"), text.clone()),
                        ]);
                        if matches!(board, Board::Topics) {
                            fields.insert(field("filed"), filed.clone());
                            fields.insert(field("author"), text.clone());
                            fields.insert(field("continuation"), datum(Value::Array(vec![])));
                        } else {
                            fields.insert(field("author"), author.clone());
                        }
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
        Err(commonfabric_core_exec::Refusal::Refused)
    ));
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
