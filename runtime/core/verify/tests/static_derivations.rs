//! Static derivations checked against plan reads and the paired-worlds oracle.

use commonfabric_core_ir::{
    identity::{Cause, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, MemoPosition, make_principal,
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, InstalledPlan, PlanRejection, verify_plan,
};

// The oracle depends on verify. Build its plan interpreter in this test crate
// so both use the same IR and kernel without a production dependency cycle.
#[path = "../../reference/src/plan_exec/mod.rs"]
pub mod plan_exec;

use plan_exec::{Datum, Environment, Row, RowKey, Value, Visible, World, interpret};

const PUBLIC: PolicyId = PolicyId(1);
const ALICE: PolicyId = PolicyId(7);
const BOB: PolicyId = PolicyId(9);
const MAIN: FunctionId = FunctionId(0);
const REL: RelationId = RelationId(0);
const FIRST: FieldId = FieldId(0);
const SECOND: FieldId = FieldId(1);
const INT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);
const REF: TypeId = TypeId(3);
const REFS: TypeId = TypeId(4);
const SIG: TypeId = TypeId(5);

fn declared(policy: PolicyId) -> LabelExpr {
    LabelExpr::Declared { policy }
}

fn both() -> LabelExpr {
    LabelExpr::Join {
        terms: vec![declared(ALICE), declared(BOB)],
    }
}

fn atom(name: &str) -> PolicyAtom {
    PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal { value: name.into() }],
        guards: PlanTable::new(),
        evidence: PlanTable::new(),
    }
}

fn policy(name: Option<&str>) -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: name
                .into_iter()
                .map(|name| PolicyClause {
                    alternatives: [atom(name)].into(),
                })
                .collect(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn op(result: TypeId, operation: Operation) -> Instruction {
    Instruction {
        result: Some(result),
        operation,
    }
}

fn integer(id: u32) -> Instruction {
    op(
        INT,
        Operation::Constant {
            constant: ConstantId(id),
        },
    )
}

fn read(field: FieldId) -> Instruction {
    op(
        INT,
        Operation::RowGet {
            row: ValueId(2),
            field,
        },
    )
}

fn field_use(field: FieldId) -> FieldUse {
    FieldUse {
        relation: REL,
        field,
    }
}

fn plan() -> ExecutablePlan {
    let ty = FieldType {
        ty: INT,
        optional: false,
        requires_integrity: None,
    };
    let field = |floor| FieldDef {
        ty: ty.clone(),
        nested_path: None,
        storage: StorageClass::Packed,
        default: None,
        floor: Some(floor),
        write_ceiling: Some(floor),
    };
    let mut effects = EffectSummary::default();
    effects.reads.relations.insert(REL);
    effects.reads.fields.insert(field_use(FIRST));
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([0; 32]),
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Bool,
            TypeDef::Row {
                fields: [(FIRST, ty.clone()), (SECOND, ty.clone())].into(),
            },
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type: ROW },
            },
            TypeDef::Array { element: REF },
            TypeDef::Signature {
                parameters: vec![],
                result: INT,
            },
        ],
        relations: [(
            REL,
            RelationDef {
                row_type: ROW,
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                source: RelationSource::Stored,
                fields: [(FIRST, field(ALICE)), (SECOND, field(BOB))].into(),
                owner_column: None,
                policies: RelationPolicies {
                    existence: Some(PUBLIC),
                    ..Default::default()
                },
                allow_skip: false,
                indexes: PlanTable::new(),
            },
        )]
        .into(),
        constants: [0, 1]
            .map(|value| Constant::Value {
                ty: INT,
                value: Literal::Int { value },
            })
            .into(),
        functions: vec![Function {
            signature: SIG,
            kind: FunctionKind::Handler,
            locals: vec![],
            calls: PlanKeys::new(),
            effects,
            result_label: declared(ALICE),
            body: Block {
                parameters: vec![],
                result: None,
                instructions: vec![
                    op(REFS, Operation::RowScan { relation: REL }),
                    integer(0),
                    op(
                        REF,
                        Operation::ArrayGet {
                            array: ValueId(0),
                            index: ValueId(1),
                            out_of_range: OutOfRange::Fault,
                        },
                    ),
                    read(FIRST),
                ],
                exit: ret(3),
            },
        }],
        policies: [
            (PUBLIC, policy(None)),
            (ALICE, policy(Some("alice"))),
            (BOB, policy(Some("bob"))),
        ]
        .into(),
        inputs: PlanTable::new(),
        queries: PlanTable::new(),
        views: PlanTable::new(),
        handlers: PlanTable::new(),
        rules: PlanTable::new(),
        effects: PlanTable::new(),
        templates: PlanTable::new(),
        sub_plans: PlanTable::new(),
        labels: PlanTable::new(),
        interface: InterfaceDef::default(),
    }
}

fn ret(value: u32) -> Exit {
    Exit::Return {
        value: Some(ValueId(value)),
    }
}

fn control(looping: bool) -> ExecutablePlan {
    let mut plan = plan();
    let block = &mut plan.functions[0].body;
    block.instructions.push(op(
        BOOL,
        Operation::IntCompare {
            op: Comparison::Equal,
            left: ValueId(3),
            right: ValueId(1),
        },
    ));
    let arm = |id| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                result: Some(INT),
                instructions: vec![integer(id)],
                exit: Exit::Yield {
                    value: Some(ValueId(0)),
                },
            },
        })
    };
    let operation = if looping {
        Operation::Loop {
            initial: vec![ValueId(4)],
            body: Box::new(Block {
                parameters: vec![BOOL],
                result: Some(INT),
                instructions: vec![integer(1)],
                exit: Exit::BranchIf {
                    condition: ValueId(0),
                    yes: Branch {
                        depth: 0,
                        kind: BranchKind::Leave,
                        arguments: vec![ValueId(1)],
                    },
                    no: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: vec![ValueId(0)],
                    },
                },
            }),
        }
    } else {
        Operation::If {
            condition: ValueId(4),
            yes: arm(1),
            no: arm(0),
        }
    };
    block.instructions.push(op(INT, operation));
    block.exit = ret(5);
    plan
}

fn lookup() -> ExecutablePlan {
    let mut plan = plan();
    plan.relations.get_mut(&REL).unwrap().policies.existence = Some(ALICE);
    let main = &mut plan.functions[0];
    main.effects.reads.fields.clear();
    main.body.instructions.truncate(1);
    main.body
        .instructions
        .push(op(INT, Operation::ArrayLen { array: ValueId(0) }));
    main.body.exit = ret(1);
    plan
}

fn helper() -> ExecutablePlan {
    let mut plan = plan();
    let mut callee = plan.functions[0].clone();
    callee.result_label = LabelExpr::Dynamic;
    plan.functions.push(callee);
    let main = &mut plan.functions[0];
    main.calls.insert(FunctionId(1));
    main.body.instructions = vec![op(
        INT,
        Operation::Call {
            function: FunctionId(1),
            arguments: vec![],
        },
    )];
    main.body.exit = ret(0);
    plan
}

fn multiple() -> ExecutablePlan {
    let mut plan = plan();
    let main = &mut plan.functions[0];
    main.effects.reads.fields.insert(field_use(SECOND));
    main.body.instructions.extend([
        read(SECOND),
        op(
            INT,
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: ValueId(3),
                right: ValueId(4),
            },
        ),
    ]);
    main.body.exit = ret(5);
    main.result_label = both();
    plan
}

fn reject(mut plan: ExecutablePlan, narrower: LabelExpr) {
    let verified = verify_plan(&plan).unwrap();
    assert_eq!(
        verified.function_labels(MAIN).unwrap(),
        plan.functions[0].result_label
    );
    plan.functions[0].result_label = narrower;
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
    // Its rows can have too open a label, so no later plan takes them over.
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(
        commonfabric_core_verify::PlanSchema::stored(&plan, executable_hash(&plan).unwrap())
            .unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

#[test]
fn rejects_omitted_data_read() {
    reject(plan(), declared(PUBLIC));
}

#[test]
fn rejects_omitted_branch_selecting_constants() {
    reject(control(false), declared(PUBLIC));
}

#[test]
fn rejects_omitted_membership_and_absence() {
    reject(lookup(), declared(PUBLIC));
}

#[test]
fn rejects_omitted_loop_termination() {
    reject(control(true), declared(PUBLIC));
}

#[test]
fn rejects_omitted_helper_read() {
    reject(helper(), declared(PUBLIC));
}

#[test]
fn rejects_invented_integrity() {
    let mut plan = plan();
    let mut certified = policy(Some("alice"));
    certified.integrity = IntegrityExpr::Atom {
        atom: atom("certifier"),
    };
    plan.policies.insert(PolicyId(11), certified);
    reject(plan, declared(PolicyId(11)));
}

#[test]
fn rejects_either_missing_contributor() {
    reject(multiple(), declared(ALICE));
    reject(multiple(), declared(BOB));
}

fn write() -> ExecutablePlan {
    let mut plan = control(false);
    let main = &mut plan.functions[0];
    main.effects.writes.insert(field_use(FIRST));
    let site = InstructionSite {
        function: MAIN,
        block_path: vec![],
        instruction: main.body.instructions.len() as u32,
    };
    main.body.instructions.push(Instruction {
        result: None,
        operation: Operation::RowSet {
            row: ValueId(2),
            field: FIRST,
            value: ValueId(5),
        },
    });
    for target in [
        LabelTarget::SinkValue { site: site.clone() },
        LabelTarget::SinkDestination { site: site.clone() },
        LabelTarget::SinkBranch { site },
    ] {
        plan.labels.insert(target, declared(ALICE));
    }
    plan
}

#[test]
fn each_static_write_component_and_the_indexed_return_are_checked() {
    let mut plan = write();
    plan.labels
        .insert(LabelTarget::FunctionResult { function: MAIN }, both());
    let verified = verify_plan(&plan).unwrap();
    for (target, expression) in &plan.labels {
        assert_eq!(verified.site_label(target).as_ref(), Some(expression));
        let mut bad = plan.clone();
        bad.labels.insert(target.clone(), declared(PUBLIC));
        assert_eq!(
            verify_plan(&bad).unwrap_err(),
            PlanRejection::UnderivableFlow
        );
    }
    plan.functions[0].result_label = declared(PUBLIC);
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

#[test]
fn an_argument_only_read_needs_a_runtime_derivation() {
    let mut plan = plan();
    plan.types[SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![INT],
        result: INT,
    };
    let main = &mut plan.functions[0];
    main.effects = EffectSummary::default();
    main.body.parameters = vec![INT];
    main.body.instructions.clear();
    main.body.exit = ret(0);
    main.result_label = LabelExpr::Param {
        parameter: ParameterId(0),
    };
    assert_eq!(
        verify_plan(&plan).unwrap().function_labels(MAIN),
        Some(LabelExpr::Dynamic)
    );
    plan.functions[0].result_label = declared(PUBLIC);
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

#[test]
fn a_reference_probe_checks_the_declared_existence_even_with_a_runtime_key() {
    let mut plan = lookup();
    plan.types[SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![REF],
        result: BOOL,
    };
    let main = &mut plan.functions[0];
    main.body.parameters = vec![REF];
    main.body.instructions = vec![op(BOOL, Operation::RowExists { row: ValueId(0) })];
    main.body.exit = ret(1);
    assert_eq!(
        verify_plan(&plan).unwrap().function_labels(MAIN),
        Some(LabelExpr::Dynamic)
    );
    plan.functions[0].result_label = declared(PUBLIC);
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

fn run(plan: &ExecutablePlan, bit: i64, membership: bool) -> (Vec<u8>, Vec<u8>) {
    let installed = InstalledPlan::install(
        &encode_executable(plan).unwrap(),
        executable_hash(plan).unwrap(),
    )
    .unwrap();
    let verified = installed.verified();
    let derived = verified.function_labels(MAIN).unwrap();
    assert_ne!(derived, LabelExpr::Dynamic);
    assert_eq!(verified.static_result(MAIN), Some(&derived));
    assert_eq!(
        verified.site_label(&LabelTarget::FunctionResult { function: MAIN }),
        Some(derived.clone())
    );
    let identity = SpaceIdentity::new(&[8; 32]);
    let mut labels = LabelDictionary::new();
    let secret = |name: &str| Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        integrity: vec![],
    };
    let alice = labels.intern(secret("alice")).unwrap();
    let bob = labels.intern(secret("bob")).unwrap();
    let existence = if membership {
        alice.clone()
    } else {
        labels.public()
    };
    let mut world = World {
        existence: [(REL, existence.clone())].into(),
        destinations: [(
            plan_exec::Destination::Field(REL, FIRST),
            plan_exec::WritePolicy {
                ceiling: alice.clone(),
                integrity: None,
            },
        )]
        .into(),
        field_labels: [((REL, FIRST), alice.clone()), ((REL, SECOND), bob.clone())].into(),
        ..Default::default()
    };
    if !membership || bit == 1 {
        let key = RowKey {
            relation: REL,
            id: mint(
                &identity,
                &Cause::Created {
                    ingress: 0,
                    site: SiteId([0; 32]),
                    ordinal: 0,
                },
            ),
        };
        world.rows.insert(
            key,
            Row {
                existence,
                fields: [
                    (FIRST, Datum::new(Value::Int(bit), alice.clone())),
                    (SECOND, Datum::new(Value::Int(1), bob.clone())),
                ]
                .into(),
            },
        );
    }
    let clearance = |facts: &[Atom]| {
        Clearance::new(
            &make_principal(0, facts),
            &[],
            MemoPosition::default(),
            None,
        )
    };
    let reader = clearance(&[Atom::User("alice".into()), Atom::User("bob".into())]);
    let public = clearance(&[]);
    let env = Environment {
        delegate: None,
        origin: Default::default(),
        world: &world,
        clearance: &reader,
        reader: None,
        library: &Default::default(),
        identity: &identity,
        ingress: 0,
    };
    let mut run = interpret(verified.executable(), MAIN, vec![], &env, &mut labels, 128).unwrap();
    let bound = if derived == both() {
        labels.join_ids(&alice, &bob).unwrap()
    } else {
        assert_eq!(derived, declared(ALICE));
        alice
    };
    let reference = run.visible_to(&public, &mut labels).unwrap();
    let outcome = match &mut run.result {
        Ok(value) => &mut value.label,
        Err(error) => {
            assert_eq!(error.fault, plan_exec::RunFault::FuelExhausted);
            &mut error.label
        }
    };
    assert!(labels.can_write_ids(outcome, &bound).unwrap());
    assert!(labels.can_write_ids(&run.fuel_label, &bound).unwrap());
    *outcome = bound;
    assert_eq!(
        run.changes.len(),
        usize::from(!plan.functions[0].effects.writes.is_empty())
    );
    for entry in &mut run.changes {
        let target = LabelTarget::SinkValue {
            site: entry.site.clone(),
        };
        assert_eq!(verified.site_label(&target), Some(declared(ALICE)));
        let ceiling = &world.field_labels[&(REL, FIRST)];
        assert!(labels.can_write_ids(&entry.label, ceiling).unwrap());
        entry.label = ceiling.clone();
    }
    let visible = run.visible_to(&public, &mut labels).unwrap();
    assert_eq!(visible, reference);
    assert!(visible.changes.is_empty());
    assert_eq!(visible.outcome, Visible::Refused);
    assert_eq!(visible.fuel, Visible::Refused);
    (
        visible.comparison_bytes(),
        run.visible_to(&reader, &mut labels)
            .unwrap()
            .comparison_bytes(),
    )
}

#[test]
fn exact_and_stricter_derivations_preserve_public_observations_in_paired_worlds() {
    for (mut plan, membership) in [
        (plan(), false),
        (lookup(), true),
        (control(false), false),
        (control(true), false),
        (helper(), false),
        (multiple(), false),
        (write(), false),
    ] {
        for label in [plan.functions[0].result_label.clone(), both()] {
            plan.functions[0].result_label = label;
            let world_a = run(&plan, 0, membership);
            let world_b = run(&plan, 1, membership);
            assert_ne!(world_a.1, world_b.1);
            assert_eq!(world_a.0, world_b.0);
        }
    }
}

#[test]
fn a_write_in_a_helper_inherits_the_callers_reads() {
    let mut plan = write();
    let mut caller = plan.functions[0].clone();
    caller.result_label = both();
    caller.effects.reads.fields.insert(field_use(SECOND));
    caller.calls.insert(MAIN);
    caller.body.instructions.truncate(3);
    caller.body.instructions.extend([
        read(SECOND),
        op(
            INT,
            Operation::Call {
                function: MAIN,
                arguments: vec![],
            },
        ),
    ]);
    caller.body.exit = ret(4);
    plan.functions.push(caller);
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
    for label in plan.labels.values_mut() {
        *label = both();
    }
    verify_plan(&plan).unwrap();
}

#[test]
fn a_runtime_policy_cannot_hide_an_omitted_fixed_read() {
    let mut plan = multiple();
    plan.policies.get_mut(&BOB).unwrap().integrity = IntegrityExpr::Atom {
        atom: atom("issuer"),
    };
    plan.functions[0].result_label = declared(ALICE);
    assert_eq!(
        verify_plan(&plan).unwrap().function_labels(MAIN),
        Some(LabelExpr::Dynamic)
    );
    plan.functions[0].result_label = declared(PUBLIC);
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

#[test]
fn scan_membership_and_columns_have_independent_derivations() {
    let mut plan = plan();
    let query = QueryId(0);
    let node = NodeId(0);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: ROW,
                operator: Operator::Scan { relation: REL },
            }],
            output: QueryEdge {
                node,
                row_type: ROW,
            },
            viewer_dependent: false,
            inputs: [ViewInput::Relation { relation: REL }].into(),
            identity: ElementIdentity::Input { from: node },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    let column = LabelTarget::OperatorColumn {
        query,
        node,
        field: FIRST,
    };
    plan.labels.insert(column.clone(), declared(ALICE));
    plan.labels.insert(
        LabelTarget::ElementExistence { query, node },
        declared(PUBLIC),
    );
    plan.labels
        .insert(LabelTarget::ElementOrder { query, node }, declared(PUBLIC));
    let verified = verify_plan(&plan).unwrap();
    for (target, expression) in &plan.labels {
        assert_eq!(verified.site_label(target).as_ref(), Some(expression));
    }
    plan.labels.insert(column, declared(BOB));
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::UnderivableFlow
    );
}

#[test]
fn map_membership_retains_the_label_of_the_inserted_key() {
    let mut plan = plan();
    let map = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Map {
        key: INT,
        value: INT,
    });
    plan.types[SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![],
        result: BOOL,
    };
    let body = &mut plan.functions[0].body;
    body.instructions.extend([
        op(
            map,
            Operation::MapNew {
                entries: vec![MapEntry {
                    key: ValueId(3),
                    value: ValueId(1),
                }],
            },
        ),
        op(
            BOOL,
            Operation::MapHas {
                map: ValueId(4),
                key: ValueId(1),
            },
        ),
    ]);
    body.exit = ret(5);
    reject(plan, declared(PUBLIC));
}

#[test]
fn installed_results_use_only_proved_expressions_at_the_selected_site() {
    let mut plan = helper();
    let site = LabelTarget::FunctionResult { function: MAIN };
    for indexed in [both(), LabelExpr::Dynamic, declared(ALICE)] {
        plan.labels.insert(site.clone(), indexed.clone());
        let installed = InstalledPlan::install(
            &encode_executable(&plan).unwrap(),
            executable_hash(&plan).unwrap(),
        )
        .unwrap();
        let verified = installed.verified();
        assert_eq!(
            verified.static_result(MAIN),
            (indexed != LabelExpr::Dynamic).then_some(&indexed)
        );
        assert_eq!(verified.static_result(FunctionId(1)), None);
        assert_eq!(verified.static_result(FunctionId(2)), None);
    }
}
