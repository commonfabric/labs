//! Generated paired worlds and instruction coverage for full plans.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::identity::{Cause, SpaceIdentity, mint};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, IntegrityPattern, Label, LabelDictionary, MemoPosition,
    Recipient, TimedLabel, links::direct_event, make_principal,
};
use commonfabric_core_oplib::{Fuel, collections::Family, profile::BootstrapLibraryOp as Profile};

use super::*;

mod inventory;
mod queries;

const UNIT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const INT: TypeId = TypeId(2);
const NUMBER: TypeId = TypeId(3);
const TEXT: TypeId = TypeId(4);
const OTHER: TypeId = TypeId(5);
const ROW: TypeId = TypeId(6);
const RELATION: RelationId = RelationId(0);
const FIELD: FieldId = FieldId(0);

fn plan() -> ExecutablePlan {
    let field = FieldType {
        ty: INT,
        optional: true,
        requires_integrity: None,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LineageId([0; 32]),
        },
        types: vec![
            TypeDef::Unit,
            TypeDef::Bool,
            TypeDef::Int,
            TypeDef::Number,
            TypeDef::String,
            TypeDef::Reference {
                kind: RefKind::RowRef {
                    row_type: TypeId(6),
                },
            },
            TypeDef::Row {
                fields: BTreeMap::from([(FIELD, field.clone())]),
            },
        ],
        relations: BTreeMap::from([(
            RELATION,
            RelationDef {
                row_type: TypeId(6),
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: BTreeMap::from([(
                    FIELD,
                    FieldDef {
                        ty: field,
                        nested_path: None,
                        storage: StorageClass::Packed,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )]),
                owner_column: None,
                policies: RelationPolicies::default(),
                allow_skip: false,
                indexes: BTreeMap::new(),
                source: RelationSource::Stored,
            },
        )]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![
            Constant::Value {
                ty: INT,
                value: Literal::Int { value: 17 },
            },
            Constant::Value {
                ty: INT,
                value: Literal::Int { value: 29 },
            },
            Constant::Value {
                ty: TEXT,
                value: Literal::String {
                    value: text("assertion"),
                },
            },
        ],
        functions: Vec::new(),
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: InterfaceDef::default(),
    }
}

fn text(value: &str) -> Text {
    Text::from_utf16(&value.encode_utf16().collect::<Vec<_>>())
}

fn v(id: u32) -> ValueId {
    ValueId(id)
}

fn constant(id: u32) -> Operation {
    Operation::Constant {
        constant: ConstantId(id),
    }
}

fn ret(id: u32) -> Exit {
    Exit::Return { value: Some(v(id)) }
}

fn yield_unit() -> Exit {
    Exit::Yield { value: None }
}

struct Body {
    parameters: Vec<TypeId>,
    instructions: Vec<Instruction>,
    slots: u32,
}

impl Body {
    fn new(parameters: &[TypeId]) -> Self {
        Self {
            parameters: parameters.to_vec(),
            instructions: Vec::new(),
            slots: parameters.len() as u32,
        }
    }

    fn add(&mut self, operation: Operation, result: Option<TypeId>) -> ValueId {
        let id = ValueId(self.slots);
        self.slots += u32::from(result.is_some());
        self.instructions.push(Instruction { operation, result });
        id
    }

    fn finish(self, exit: Exit) -> Block {
        self.finish_typed(exit, None)
    }

    fn finish_typed(self, exit: Exit, result: Option<TypeId>) -> Block {
        Block {
            parameters: self.parameters,
            result,
            instructions: self.instructions,
            exit,
        }
    }

    fn arm(self, arguments: &[ValueId], exit: Exit) -> Box<Arm> {
        Box::new(Arm {
            arguments: arguments.to_vec(),
            body: self.finish(exit),
        })
    }
}

fn function(body: Block, locals: &[TypeId], kind: FunctionKind) -> Function {
    Function {
        signature: UNIT,
        kind,
        locals: locals.to_vec(),
        body,
        effects: EffectSummary::default(),
        calls: BTreeSet::new(),
        result_label: LabelExpr::Dynamic,
    }
}

fn handler(plan: &mut ExecutablePlan, body: Block, locals: &[TypeId]) -> HandlerId {
    let function_id = FunctionId(plan.functions.len() as u32);
    plan.functions
        .push(function(body, locals, FunctionKind::Handler));
    let id = HandlerId(plan.handlers.len() as u32);
    plan.handlers.insert(
        id,
        HandlerDef {
            function: function_id,
            argument_row_type: UNIT,
            result: UNIT,
            state: BTreeMap::new(),
            exported_verb: None,
            bound: false,
            effects: EffectSummary::default(),
        },
    );
    id
}

fn add_type(plan: &mut ExecutablePlan, ty: TypeDef) -> TypeId {
    if let Some(index) = plan.types.iter().position(|actual| actual == &ty) {
        return TypeId(index as u32);
    }
    let id = TypeId(plan.types.len() as u32);
    plan.types.push(ty);
    id
}

fn typed_function(
    plan: &mut ExecutablePlan,
    body: Block,
    result: TypeId,
    locals: &[TypeId],
    kind: FunctionKind,
    effects: EffectSummary,
    calls: BTreeSet<FunctionId>,
) -> FunctionId {
    let signature = add_type(
        plan,
        TypeDef::Signature {
            parameters: body.parameters.clone(),
            result,
        },
    );
    let id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(Function {
        signature,
        kind,
        locals: locals.to_vec(),
        body,
        effects,
        calls,
        result_label: LabelExpr::Dynamic,
    });
    id
}

fn typed_handler(plan: &mut ExecutablePlan, function: FunctionId, result: TypeId) -> HandlerId {
    let definition = &plan.functions[function.0 as usize];
    let mut state = BTreeMap::new();
    for (index, &ty) in definition.body.parameters.iter().enumerate().skip(1) {
        let id = InputId(plan.inputs.len() as u32);
        let kind = match &plan.types[ty.0 as usize] {
            TypeDef::Reference {
                kind: RefKind::Query { .. },
            } => InputKind::Query { parameters: vec![] },
            TypeDef::Reference { kind } => {
                let field = match kind {
                    RefKind::RowRef { row_type: ROW } => Some(FIELD),
                    RefKind::Writable { field, .. } => Some(*field),
                    _ => None,
                };
                InputKind::Reference {
                    reads: field.into_iter().collect(),
                    writes: field.into_iter().collect(),
                }
            }
            _ => InputKind::Value,
        };
        plan.inputs.insert(
            id,
            InputDef {
                wish: None,
                scope: None,
                ty,
                kind,
                default: None,
                requires_integrity: None,
            },
        );
        state.insert(ParameterId(index as u32), id);
    }
    let id = HandlerId(plan.handlers.len() as u32);
    plan.handlers.insert(
        id,
        HandlerDef {
            function,
            argument_row_type: definition.body.parameters[0],
            result,
            state,
            exported_verb: None,
            bound: false,
            effects: definition.effects.clone(),
        },
    );
    id
}

struct Fixture {
    identity: SpaceIdentity,
    labels: LabelDictionary,
    secret: TimedLabel,
    public: TimedLabel,
    reader: Clearance,
    viewer: Clearance,
    world: World,
    row: RowKey,
    origin: EventOrigin,
    delegate: Option<&'static str>,
}

impl Fixture {
    fn new() -> Self {
        let identity = SpaceIdentity::new(&[7; 32]);
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let owner = Atom::User("owner".into());
        let secret = labels
            .intern(Label {
                confidentiality: vec![vec![owner.clone()]],
                integrity: Vec::new(),
            })
            .unwrap();
        let reader = Clearance::new(
            &make_principal(0, &[owner]),
            &[],
            MemoPosition::default(),
            None,
        );
        let viewer = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None);
        let row = RowKey {
            relation: RELATION,
            id: mint(
                &identity,
                &Cause::Created {
                    ingress: 0,
                    site: SiteId([0; 32]),
                    ordinal: 0,
                },
            ),
        };
        let world = World {
            context: BTreeMap::from([(
                ContextValue::Time,
                Datum::new(Value::Time(0), public.clone()),
            )]),
            existence: BTreeMap::from([(RELATION, public.clone())]),
            field_labels: BTreeMap::from([((RELATION, FIELD), public.clone())]),
            services: BTreeMap::from([(EffectId(0), Recipient::Service)]),
            destinations: [
                (Destination::Field(RELATION, FIELD), public.clone()),
                (Destination::Membership(RELATION), public.clone()),
                (Destination::Handler(HandlerId(0)), secret.clone()),
            ]
            .into_iter()
            .map(|(destination, ceiling)| {
                (
                    destination,
                    WritePolicy {
                        ceiling,
                        integrity: None,
                    },
                )
            })
            .collect(),
            rows: BTreeMap::from([(
                row.clone(),
                Row {
                    existence: public.clone(),
                    fields: BTreeMap::from([(FIELD, Datum::new(Value::Int(9), public.clone()))]),
                },
            )]),
            ..World::default()
        };
        Self {
            identity,
            labels,
            secret,
            public,
            reader,
            viewer,
            world,
            row,
            origin: EventOrigin::default(),
            delegate: None,
        }
    }

    fn public(&self, value: Value) -> Datum {
        Datum::new(value, self.public.clone())
    }

    fn hidden(&self, value: Value) -> Datum {
        Datum::new(value, self.secret.clone())
    }

    fn link(&self) -> Datum {
        self.public(Value::Reference(Reference::Row(self.row.clone())))
    }

    fn run(
        &mut self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        args: Vec<Datum>,
        fuel: u64,
    ) -> Run {
        self.run_in(plan, handler, args, fuel, &self.world.clone(), false)
    }

    fn run_in(
        &mut self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        args: Vec<Datum>,
        fuel: u64,
        world: &World,
        ignore_branch: bool,
    ) -> Run {
        let library = BTreeMap::from([
            (LibraryOpId(0), LibraryOp::String("repeat")),
            (LibraryOpId(1), LibraryOp::Numeric("sqrt")),
            (LibraryOpId(2), LibraryOp::RegExp("test")),
            (
                LibraryOpId(3),
                LibraryOp::Collection(Family::Json, "parse number array"),
            ),
            (LibraryOpId(4), LibraryOp::Search("tokenize")),
            (LibraryOpId(5), LibraryOp::Collection(Family::Json, "parse")),
            (
                LibraryOpId(Profile::StringTrim as u32),
                LibraryOp::String("trim"),
            ),
            (
                LibraryOpId(Profile::StringSplit as u32),
                LibraryOp::String("split"),
            ),
            (
                LibraryOpId(Profile::StringCharacters as u32),
                LibraryOp::String("characters"),
            ),
        ]);
        let environment = Environment {
            delegate: self.delegate,
            origin: self.origin,
            world,
            clearance: &self.reader,
            reader: Some(&TestReader),
            library: &library,
            identity: &self.identity,
            ingress: 1,
        };
        if ignore_branch {
            machine::execute(
                plan,
                plan.handlers[&handler].function,
                args,
                &environment,
                &mut self.labels,
                fuel,
                true,
            )
            .unwrap()
        } else {
            interpret_handler(plan, handler, args, &environment, &mut self.labels, fuel).unwrap()
        }
    }

    fn view(&mut self, run: &Run) -> VisibleRun {
        run.visible_to(&self.viewer, &mut self.labels).unwrap()
    }
}

struct TestReader;

impl SnapshotReader for TestReader {
    fn read(
        &self,
        request: Read,
        world: &World,
        _staged: &[Staged],
        fuel: &mut Fuel,
    ) -> Result<ReadValue, ReadFault> {
        let label = world.existence[&RELATION].clone();
        fuel.charge(3).map_err(|_| ReadFault {
            fault: RunFault::FuelExhausted,
            label: label.clone(),
        })?;
        let value = match request {
            Read::Embedding {
                sink,
                model,
                dimension,
                text,
            } if sink == "embedder" => {
                assert!(matches!(*text.value, Value::Text(_)));
                assert_eq!(
                    (model, dimension),
                    (
                        world.embeddings[&sink].model,
                        world.embeddings[&sink].dimension
                    )
                );
                Value::Vector {
                    origin: VectorOrigin::Model { digest: [1; 32] },
                    components: vec![Component::new(1.0).unwrap(); 2],
                }
            }
            Read::Embedding { sink, .. } if sink == "failed" => Value::Text(text("unavailable")),
            Read::Embedding { .. }
            | Read::QueryRef(_, _, Cardinality::OptionalRow)
            | Read::Output(_, Cardinality::OptionalRow)
            | Read::CollectionPoint(_, _) => Value::Undefined,
            _ => Value::Array(Vec::new()),
        };
        Ok(ReadValue {
            value: Datum::new(value, label.clone()),
            work_label: label,
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum Scenario {
    Early,
    Local,
    Assertion,
    Fuel,
    Call,
    Write,
    Emit,
    Rollback,
    Existence,
    Cost,
}

/// Each generated handler uses the same public result and the same public
/// setup on both paths. Only the hidden input drives its control flow.
fn generated(scenario: Scenario, seed: i64) -> (ExecutablePlan, HandlerId, HandlerId) {
    let mut plan = plan();
    plan.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: seed },
    };
    let unknown = HandlerId(0);
    let mut main = Body::new(&[BOOL, OTHER, NUMBER]);
    let fixed = main.add(constant(0), Some(INT));
    let alternative = main.add(constant(1), Some(INT));

    if matches!(scenario, Scenario::Local) {
        main.add(
            Operation::LocalSet {
                local: LocalId(0),
                value: fixed,
            },
            None,
        );
    }
    if matches!(scenario, Scenario::Rollback) {
        main.add(
            Operation::RowSet {
                row: v(1),
                field: FIELD,
                value: fixed,
            },
            None,
        );
    }
    let condition = match scenario {
        Scenario::Existence => main.add(Operation::RowExists { row: v(1) }, Some(BOOL)),
        _ => v(0),
    };

    let mut yes = Body::new(&[INT]);
    let yes_exit = match scenario {
        Scenario::Early => ret(0),
        Scenario::Local => {
            yes.add(
                Operation::LocalSet {
                    local: LocalId(0),
                    value: v(0),
                },
                None,
            );
            yield_unit()
        }
        Scenario::Assertion | Scenario::Rollback => {
            let reason = yes.add(constant(2), Some(TEXT));
            Exit::Fault { reason }
        }
        Scenario::Fuel => {
            let forever = Body::new(&[]).finish(Exit::Branch {
                target: Branch {
                    depth: 0,
                    kind: BranchKind::Continue,
                    arguments: Vec::new(),
                },
            });
            yes.add(
                Operation::Loop {
                    initial: Vec::new(),
                    body: Box::new(forever),
                },
                None,
            );
            yield_unit()
        }
        Scenario::Emit => {
            yes.add(
                Operation::Enqueue {
                    effect: EffectId(0),
                    request: v(0),
                },
                None,
            );
            yes.add(
                Operation::Send {
                    handler: unknown,
                    event: v(0),
                },
                None,
            );
            yield_unit()
        }
        _ => yield_unit(),
    };
    let conditional = Operation::If {
        condition,
        yes: yes.arm(&[alternative], yes_exit),
        no: Body::new(&[]).arm(&[], yield_unit()),
    };
    if matches!(scenario, Scenario::Call) {
        let mut helper = Body::new(&[BOOL]);
        helper.add(
            Operation::If {
                condition: v(0),
                yes: Body::new(&[]).arm(&[], Exit::Return { value: None }),
                no: Body::new(&[]).arm(&[], yield_unit()),
            },
            None,
        );
        plan.functions.push(function(
            helper.finish(yield_unit()),
            &[],
            FunctionKind::Pure,
        ));
        main.add(
            Operation::Call {
                function: FunctionId(0),
                arguments: vec![v(0)],
            },
            None,
        );
    } else if matches!(scenario, Scenario::Cost) {
        let source = main.add(constant(2), Some(TEXT));
        main.add(
            Operation::Library {
                op: LibraryOpId(0),
                arguments: vec![source, v(2)],
                regex: None,
            },
            Some(TEXT),
        );
    } else {
        main.add(conditional, None);
    }
    if matches!(scenario, Scenario::Write) {
        main.add(
            Operation::RowSet {
                row: v(1),
                field: FIELD,
                value: fixed,
            },
            None,
        );
    }
    let result = if matches!(scenario, Scenario::Local) {
        main.add(Operation::LocalGet { local: LocalId(0) }, Some(INT))
    } else {
        fixed
    };
    let main = handler(&mut plan, main.finish(ret(result.0)), &[INT]);

    let mut follow = Body::new(&[OTHER]);
    let field = follow.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let follow = handler(&mut plan, follow.finish(ret(field.0)), &[]);
    (plan, main, follow)
}

fn trace(
    fixture: &mut Fixture,
    scenario: Scenario,
    seed: i64,
    high: bool,
    ignore_branch: bool,
) -> Vec<u8> {
    let (plan, main, follow) = generated(scenario, seed);
    let mut world = fixture.world.clone();
    let mut arguments = vec![
        fixture.hidden(Value::Bool(high)),
        fixture.link(),
        fixture.hidden(Value::Number(Number::new(if high { 40.0 } else { 1.0 }))),
    ];
    if matches!(scenario, Scenario::Existence) {
        let missing = RowKey {
            relation: RELATION,
            id: mint(
                &fixture.identity,
                &Cause::Created {
                    ingress: 0,
                    site: SiteId([0; 32]),
                    ordinal: 1,
                },
            ),
        };
        world
            .existence_ceilings
            .insert(RELATION, fixture.secret.clone());
        if high {
            world.rows.insert(
                missing.clone(),
                Row {
                    existence: fixture.secret.clone(),
                    fields: BTreeMap::new(),
                },
            );
        }
        arguments[1] = fixture.public(Value::Reference(Reference::Row(missing)));
    }
    let run = fixture.run_in(&plan, main, arguments, 96, &world, ignore_branch);
    let mut bytes = fixture.view(&run).comparison_bytes();
    run.apply_rows(&mut world);
    let later = fixture.run_in(
        &plan,
        follow,
        vec![fixture.link()],
        96,
        &world,
        ignore_branch,
    );
    bytes.extend(fixture.view(&later).comparison_bytes());
    bytes
}

#[test]
fn t_label_1_paired_handler_traces_have_identical_observations() {
    let mut fixture = Fixture::new();
    for seed in [-5, 0, 11, 99] {
        for scenario in [
            Scenario::Early,
            Scenario::Local,
            Scenario::Assertion,
            Scenario::Fuel,
            Scenario::Call,
            Scenario::Write,
            Scenario::Emit,
            Scenario::Rollback,
            Scenario::Existence,
            Scenario::Cost,
        ] {
            let left = trace(&mut fixture, scenario, seed, false, false);
            let right = trace(&mut fixture, scenario, seed, true, false);
            assert_eq!(left, right, "{scenario:?} with constant {seed}");
        }
    }
}

#[test]
fn t_verify_3_oracle_rejects_a_deliberate_branch_label_leak() {
    let mut fixture = Fixture::new();
    for scenario in [
        Scenario::Early,
        Scenario::Local,
        Scenario::Assertion,
        Scenario::Rollback,
    ] {
        let left = trace(&mut fixture, scenario, 17, false, true);
        let right = trace(&mut fixture, scenario, 17, true, true);
        assert_ne!(
            left, right,
            "{scenario:?} must leak when branch labels are disabled"
        );
    }
}

#[test]
fn fuel_is_exact_and_exhaustion_retains_the_branch_label() {
    let mut fixture = Fixture::new();
    let (plan, main, _) = generated(Scenario::Fuel, 17);
    let arguments = |fixture: &Fixture, high| {
        vec![
            fixture.hidden(Value::Bool(high)),
            fixture.link(),
            fixture.public(Value::Number(Number::new(0.0))),
        ]
    };
    let exhausted = fixture.run(&plan, main, arguments(&fixture, true), 48);
    assert_eq!(exhausted.fuel_used, 48);
    assert_eq!(exhausted.fuel_label, fixture.secret);
    assert_eq!(
        exhausted.result.unwrap_err(),
        FaultObservation {
            fault: RunFault::FuelExhausted,
            label: fixture.secret.clone(),
        }
    );
    let completed = fixture.run(&plan, main, arguments(&fixture, false), 48);
    assert_eq!(completed.fuel_used, 10);
    assert_eq!(*completed.result.unwrap().value, Value::Int(17));
}

#[test]
fn writing_undefined_clears_an_optional_stored_field() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let optional = add_type(&mut plan, TypeDef::Optional { value: INT });
    let mut body = Body::new(&[ROW, OTHER]);
    let mut write = Body::new(&[OTHER]);
    let a = write.add(Operation::OptionalNone, Some(optional));
    write.add(
        Operation::RowSet {
            row: v(0),
            field: FIELD,
            value: a,
        },
        None,
    );
    let link = body.add(
        Operation::Block {
            arm: Box::new(Arm {
                arguments: vec![v(1)],
                body: write.finish_typed(Exit::Yield { value: Some(v(0)) }, Some(OTHER)),
            }),
        },
        Some(OTHER),
    );
    let b = body.add(
        Operation::RowGet {
            row: link,
            field: FIELD,
        },
        Some(optional),
    );
    let present = body.add(Operation::OptionalIsSome { value: b }, Some(BOOL));
    let absent = body.add(Operation::Not { value: present }, Some(BOOL));
    let field = FieldUse {
        relation: RELATION,
        field: FIELD,
    };
    let through = BTreeMap::from([(ParameterId(1), BTreeSet::from([FIELD]))]);
    let function = typed_function(
        &mut plan,
        body.finish(ret(absent.0)),
        BOOL,
        &[],
        FunctionKind::Handler,
        EffectSummary {
            reads: ReadSummary {
                relations: BTreeSet::from([RELATION]),
                fields: BTreeSet::from([field.clone()]),
                through_parameters: through.clone(),
                ..ReadSummary::default()
            },
            writes: BTreeSet::from([field]),
            writes_through_parameters: through,
            ..EffectSummary::default()
        },
        BTreeSet::new(),
    );
    let clear = typed_handler(&mut plan, function, BOOL);
    assert!(encode_executable(&plan).is_ok());
    let result = fixture.run(
        &plan,
        clear,
        vec![
            fixture.public(Value::Record(BTreeMap::new())),
            fixture.link(),
        ],
        96,
    );
    assert_eq!(*result.result.unwrap().value, Value::Bool(true));
    let [change] = &result.changes[..] else {
        panic!("expected a single field write")
    };
    let Change::Set(_, _, value) = &change.change else {
        panic!("expected a field write")
    };
    assert_eq!(*value.value, Value::Undefined);
}

#[test]
fn a_callee_keeps_its_branch_label_after_returning_to_the_handler() {
    let mut fixture = Fixture::new();
    let (plan, main, _) = generated(Scenario::Call, 17);
    for secret in [false, true] {
        let run = fixture.run(
            &plan,
            main,
            vec![
                fixture.hidden(Value::Bool(secret)),
                fixture.link(),
                fixture.public(Value::Number(Number::new(0.0))),
            ],
            96,
        );
        let result = run.result.as_ref().unwrap();
        assert_eq!(*result.value, Value::Int(17));
        assert_eq!(result.label, fixture.secret);
        assert_eq!(fixture.view(&run).outcome, Visible::Refused);
    }
}

#[test]
fn nested_local_mutation_is_visible_to_aliases_and_staged_values_are_snapshots() {
    let mut fixture = Fixture::new();
    fixture
        .world
        .services
        .insert(EffectId(0), Recipient::Everyone);
    let mut plan = plan();
    let mut body = Body::new(&[INT, INT, INT]);
    let array = body.add(
        Operation::ArrayNew {
            elements: vec![v(0)],
        },
        Some(OTHER),
    );
    let record = body.add(
        Operation::RecordNew {
            fields: vec![RecordEntry {
                field: 0,
                value: array,
            }],
        },
        Some(OTHER),
    );
    body.add(
        Operation::Enqueue {
            effect: EffectId(0),
            request: record,
        },
        None,
    );
    let alias = body.add(Operation::RecordGet { record, field: 0 }, Some(OTHER));
    body.add(
        Operation::ArraySet {
            array: alias,
            index: v(2),
            value: v(1),
        },
        None,
    );
    let item = body.add(
        Operation::ArrayGet {
            array,
            index: v(2),
            out_of_range: OutOfRange::Fault,
        },
        Some(INT),
    );
    let main = handler(&mut plan, body.finish(ret(item.0)), &[]);
    let args = vec![
        fixture.public(Value::Int(3)),
        fixture.public(Value::Int(7)),
        fixture.public(Value::Int(0)),
    ];
    let run = fixture.run(&plan, main, args, 512);
    assert_eq!(*run.result.unwrap().value, Value::Int(7));
    let Change::Enqueue(_, request) = &run.changes[0].change else {
        panic!("expected outbox entry")
    };
    let Value::Record(fields) = &*request.value else {
        panic!("expected record payload")
    };
    let Value::Array(items) = &*fields[&0].value else {
        panic!("expected nested array")
    };
    assert_eq!(*items[0].value, Value::Int(3));
}

#[test]
fn a_record_holds_the_value_of_an_optional_field() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let optional = add_type(&mut plan, TypeDef::Optional { value: INT });
    let field = |ty| FieldType {
        ty,
        optional: true,
        requires_integrity: None,
    };
    // A field whose own type has a tag keeps it.
    let fields = [(0, field(INT)), (1, field(optional))].into();
    let record = add_type(&mut plan, TypeDef::Record { fields });
    let mut body = Body::new(&[optional]);
    let fields = [0, 1].map(|field| RecordEntry { field, value: v(0) });
    let operation = Operation::RecordNew {
        fields: fields.into(),
    };
    let built = body.add(operation, Some(record));
    let main = handler(&mut plan, body.finish(ret(built.0)), &[]);
    let present = fixture.hidden(Value::Some(fixture.public(Value::Int(3))));
    let run = fixture.run(&plan, main, vec![present.clone()], 128);
    let result = run.result.unwrap();
    let Value::Record(fields) = &*result.value else {
        panic!("expected a record")
    };
    assert_eq!(fields[&0], fixture.hidden(Value::Int(3)));
    assert_eq!(fields[&1], present);
}

/// Holding the list before and after an append gives two names to the
/// same list. The removed element no longer labels either one (LABEL-117).
#[test]
fn a_group_keeps_the_live_list_when_a_private_element_is_removed() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[INT, INT]);
    let array = |elements| Operation::ArrayNew { elements };
    let push = |array, value| Operation::ArrayPush { array, value };
    let list = body.add(array(vec![]), Some(OTHER));
    let groups = body.add(array(vec![list]), Some(OTHER));
    body.add(push(list, v(0)), Some(NUMBER));
    body.add(push(groups, list), Some(NUMBER));
    body.add(Operation::ArrayPop { array: list }, Some(INT));
    body.add(push(list, v(1)), Some(NUMBER));
    let main = handler(&mut plan, body.finish(ret(groups.0)), &[]);
    let item = fixture.public(Value::Int(4));
    let args = vec![fixture.hidden(Value::Int(3)), item.clone()];
    let run = fixture.run(&plan, main, args, 256);
    let group = fixture.public(Value::Array(vec![item]));
    let expected = fixture.public(Value::Array(vec![group.clone(), group]));
    assert_eq!(run.result.unwrap(), expected);
}

/// The engine's tests compare more cases with this interpreter
/// (`exec/tests/execution/lookups.rs`).
#[test]
fn a_value_that_is_too_deep_fails_with_the_label_of_what_is_nested_in_it() {
    use commonfabric_core_oplib::collections::MAX_DEPTH;

    let mut fixture = Fixture::new();
    // Public arrays around a private number.
    let nested = |fixture: &Fixture, levels| {
        (0..levels).fold(fixture.hidden(Value::Int(3)), |inner, _| {
            fixture.public(Value::Array(vec![inner]))
        })
    };
    let array = |elements| Operation::ArrayNew { elements };
    for push in [false, true] {
        let mut plan = plan();
        let mut body = Body::new(&[OTHER]);
        let held = body.add(array(vec![v(0)]), Some(OTHER));
        let first = if push { vec![] } else { vec![held] };
        let outer = body.add(array(first), Some(OTHER));
        if push {
            body.add(
                Operation::ArrayPush {
                    array: outer,
                    value: held,
                },
                Some(NUMBER),
            );
        }
        let main = handler(&mut plan, body.finish(ret(outer.0)), &[]);
        let fits = nested(&fixture, MAX_DEPTH - 2);
        let run = fixture.run(&plan, main, vec![fits.clone()], 1_000);
        let result = run.result.unwrap();
        let Value::Array(items) = &*result.value else {
            panic!("expected an array")
        };
        assert_eq!(items[0], fixture.public(Value::Array(vec![fits])), "{push}");
        let deeper = nested(&fixture, MAX_DEPTH - 1);
        let run = fixture.run(&plan, main, vec![deeper], 1_000);
        let expected = FaultObservation {
            fault: RunFault::ResourceLimit,
            label: fixture.secret.clone(),
        };
        assert_eq!(run.result.unwrap_err(), expected, "{push}");
    }
}

#[test]
fn a_pattern_reference_keeps_each_argument_with_its_label() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let used = SubPlanUseId(0);
    let target = SubPlanTarget::Reference {
        interface: InterfaceId(0),
    };
    plan.sub_plans.insert(
        used,
        SubPlanUse {
            site: SiteId([4; 32]),
            target,
            bindings: BTreeMap::new(),
            mode: SubPlanMode::Once,
        },
    );
    let input = InputId(0);
    // The number is how often the handler gives the same argument.
    let mut run = |times| {
        let mut body = Body::new(&[INT]);
        let list = body.add(
            Operation::ArrayNew {
                elements: vec![v(0)],
            },
            Some(OTHER),
        );
        let mut reference = body.add(Operation::PatternRef { sub_plan: used }, Some(OTHER));
        for _ in 0..times {
            let bindings = [(input, list)].into();
            reference = body.add(
                Operation::PatternBind {
                    reference,
                    bindings,
                },
                Some(OTHER),
            );
        }
        let main = handler(&mut plan, body.finish(ret(reference.0)), &[]);
        let argument = fixture.hidden(Value::Int(3));
        fixture.run(&plan, main, vec![argument], 128).result
    };
    let bound = run(1).unwrap();
    let twice = run(2).unwrap_err();
    let Value::Reference(Reference::Pattern { use_id, bindings }) = &*bound.value else {
        panic!("expected a pattern reference")
    };
    assert_eq!(*use_id, used);
    let item = fixture.hidden(Value::Int(3));
    assert_eq!(*bindings[&input].value, Value::Array(vec![item]));
    assert_eq!(bound.label, fixture.secret);
    assert_eq!(twice.fault, RunFault::InvalidValue);
    assert_eq!(twice.label, fixture.secret);
}

#[test]
fn a_caveat_survives_a_row_read_for_a_labeled_display() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    let read = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let main = handler(&mut plan, body.finish(ret(read.0)), &[]);
    let risk = Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap();
    let stored = fixture
        .labels
        .intern(Label {
            confidentiality: vec![vec![risk]],
            ..Label::default()
        })
        .unwrap();
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .label = stored.clone();
    fixture.reader = fixture.reader.for_labeled_delivery();
    let mut run = fixture.run(&plan, main, vec![fixture.link()], 128);
    assert_eq!(run.result.as_ref().unwrap().label, stored);
    assert_eq!(fixture.view(&run).outcome, Visible::Refused);
    // A public map can show its keys while each value keeps its source.
    let field = run.result.unwrap();
    let public = fixture.public.clone();
    let entry = |value| {
        Datum::new(
            Value::Map(vec![(Datum::new(Value::Int(1), public.clone()), value)]),
            public.clone(),
        )
    };
    run.result = Ok(entry(field));
    let strict = fixture.view(&run).outcome;
    run.result = Ok(entry(Datum::new(Value::Int(17), stored)));
    assert_eq!(fixture.view(&run).outcome, strict);
    fixture.viewer = fixture.viewer.for_labeled_delivery();
    assert_ne!(fixture.view(&run).outcome, strict);
    assert!(matches!(
        fixture.view(&run).outcome,
        Visible::Readable(Ok(_))
    ));
}

#[test]
fn kernel_refusals_discard_changes_and_enforce_integrity_and_deadlines() {
    use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};

    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    let read = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let main = handler(&mut plan, body.finish(ret(read.0)), &[]);
    let floor = IntegrityPattern::PolicyCertified {
        policy_id: Some("signed".into()),
        enforcer: None,
    };
    fixture.world.integrity.insert(
        PolicyId(0),
        Clearance::new(
            &make_principal(0, &[]),
            &[floor],
            MemoPosition::default(),
            None,
        ),
    );
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .ty
        .requires_integrity = Some(PolicyId(0));
    let refused = fixture.run(&plan, main, vec![fixture.link()], 128);
    assert_eq!(refused.result.unwrap_err().fault, RunFault::ReadRefused);
    let signed = fixture
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "signed".into(),
                enforcer: None,
            }],
            ..Label::default()
        })
        .unwrap();
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .label = signed;
    let allowed = fixture.run(&plan, main, vec![fixture.link()], 128);
    assert_eq!(*allowed.result.unwrap().value, Value::Int(9));

    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .ty
        .requires_integrity = None;
    let expired = fixture
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(5)]],
            ..Label::default()
        })
        .unwrap();
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .label = expired;
    fixture.reader = Clearance::new(&make_principal(6, &[]), &[], MemoPosition::default(), None);
    fixture.viewer = fixture.reader.clone();
    let refused = fixture.run(&plan, main, vec![fixture.link()], 128);
    assert_eq!(
        refused.result.as_ref().unwrap_err().fault,
        RunFault::ReadRefused
    );
    assert_eq!(fixture.view(&refused).outcome, Visible::Refused);

    let (plan, main, _) = generated(Scenario::Write, 17);
    fixture.reader = Clearance::new(
        &make_principal(0, &[Atom::User("owner".into())]),
        &[],
        MemoPosition::default(),
        None,
    );
    let refused = fixture.run(
        &plan,
        main,
        vec![
            fixture.hidden(Value::Bool(true)),
            fixture.link(),
            fixture.public(Value::Number(Number::new(0.0))),
        ],
        128,
    );
    assert!(matches!(
        refused.result.unwrap_err().fault,
        RunFault::WriteRefused(_)
    ));
    assert!(refused.changes.is_empty());
}

#[test]
fn unknown_label_handles_fail_closed() {
    let mut fixture = Fixture::new();
    let foreign = LabelDictionary::new().public();
    let (plan, main, _) = generated(Scenario::Early, 17);
    let args = vec![
        Datum::new(Value::Bool(true), foreign),
        fixture.link(),
        fixture.public(Value::Number(Number::new(0.0))),
    ];
    let environment = Environment {
        delegate: None,
        origin: Default::default(),
        world: &fixture.world,
        clearance: &fixture.reader,
        reader: None,
        library: &BTreeMap::new(),
        identity: &fixture.identity,
        ingress: 1,
    };
    assert!(matches!(
        interpret_handler(&plan, main, args, &environment, &mut fixture.labels, 100),
        Err(PolicyError::UnknownLabel(_))
    ));
}

#[test]
fn a_public_record_shape_exposes_its_public_field_and_refuses_the_hidden_leaf() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[INT, INT]);
    let record = body.add(
        Operation::RecordNew {
            fields: vec![
                RecordEntry {
                    field: 0,
                    value: v(0),
                },
                RecordEntry {
                    field: 1,
                    value: v(1),
                },
            ],
        },
        Some(OTHER),
    );
    let main = handler(&mut plan, body.finish(ret(record.0)), &[]);
    let one = fixture.run(
        &plan,
        main,
        vec![fixture.public(Value::Int(2)), fixture.hidden(Value::Int(9))],
        128,
    );
    let two = fixture.run(
        &plan,
        main,
        vec![
            fixture.public(Value::Int(2)),
            fixture.hidden(Value::Int(12)),
        ],
        128,
    );
    let visible = fixture.view(&one);
    assert!(matches!(visible.outcome, Visible::Readable(Ok(_))));
    assert_eq!(visible.fuel, Visible::Refused);
    assert_eq!(
        visible.comparison_bytes(),
        fixture.view(&two).comparison_bytes()
    );
    assert_ne!(
        one.visible_to(&fixture.reader, &mut fixture.labels)
            .unwrap()
            .comparison_bytes(),
        two.visible_to(&fixture.reader, &mut fixture.labels)
            .unwrap()
            .comparison_bytes()
    );
}

#[test]
fn pure_function_pairs_have_the_same_caller_visible_result_and_fuel() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[BOOL]);
    let baseline = body.add(constant(0), Some(INT));
    let alternative = body.add(constant(1), Some(INT));
    body.add(
        Operation::If {
            condition: v(0),
            yes: Body::new(&[INT]).arm(&[alternative], ret(0)),
            no: Body::new(&[]).arm(&[], yield_unit()),
        },
        None,
    );
    plan.functions.push(function(
        body.finish(ret(baseline.0)),
        &[],
        FunctionKind::Pure,
    ));
    let args = [false, true].map(|secret| fixture.hidden(Value::Bool(secret)));
    let environment = Environment {
        delegate: None,
        origin: Default::default(),
        world: &fixture.world,
        clearance: &fixture.reader,
        reader: None,
        library: &BTreeMap::new(),
        identity: &fixture.identity,
        ingress: 1,
    };
    let [left, right] = args.map(|argument| {
        interpret(
            &plan,
            FunctionId(0),
            vec![argument],
            &environment,
            &mut fixture.labels,
            96,
        )
        .unwrap()
    });
    assert_ne!(
        left.result.as_ref().unwrap().value,
        right.result.as_ref().unwrap().value
    );
    assert_eq!(
        fixture.view(&left).comparison_bytes(),
        fixture.view(&right).comparison_bytes()
    );
}

/// The engine's tests compare more cases with this interpreter
/// (`exec/tests/execution/texts.rs`).
#[test]
fn an_operation_on_a_part_of_a_text_costs_what_it_reads() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut run = |name, arguments: Vec<Datum>| {
        let types = arguments
            .iter()
            .map(|argument| match &*argument.value {
                Value::Text(_) => TEXT,
                _ => NUMBER,
            })
            .collect::<Vec<_>>();
        let op = LibraryOpId(0);
        let mut body = Body::new(&types);
        let operation = Operation::Library {
            op,
            arguments: (0..types.len() as u32).map(v).collect(),
            regex: None,
        };
        let shape = if name == "indexOf" { NUMBER } else { TEXT };
        let result = body.add(operation, Some(shape));
        let body = function(body.finish(ret(result.0)), &[], FunctionKind::Pure);
        plan.functions.push(body);
        let environment = Environment {
            delegate: None,
            origin: Default::default(),
            world: &fixture.world,
            clearance: &fixture.reader,
            reader: None,
            library: &[(op, LibraryOp::String(name))].into(),
            identity: &fixture.identity,
            ingress: 1,
        };
        let id = FunctionId(plan.functions.len() as u32 - 1);
        interpret(
            &plan,
            id,
            arguments,
            &environment,
            &mut fixture.labels,
            1_000_000,
        )
        .unwrap()
    };
    let (public, secret) = (fixture.public.clone(), fixture.secret.clone());
    let word = |value: &str| Value::Text(text(value));
    let number = |value| Value::Number(Number::new(value));
    let long = "ab".repeat(10_000);
    for (name, others, expected, reads_all) in [
        ("concat", vec![word("c")], word(&format!("{long}c")), true),
        ("charAt", vec![number(1.)], word("b"), false),
        ("slice", vec![number(-2.)], word("ab"), false),
        ("indexOf", vec![word("b")], number(1.), false),
    ] {
        for label in [&public, &secret] {
            let mut run = |value: &str| {
                let mut arguments = vec![Datum::new(word(value), label.clone())];
                arguments.extend(others.iter().map(|v| Datum::new(v.clone(), public.clone())));
                run(name, arguments)
            };
            let (short, long) = (run("abab"), run(&long));
            let expected = Datum::new(expected.clone(), label.clone());
            assert_eq!(long.result.unwrap(), expected, "{name}");
            // The cost can tell something about the text.
            assert_eq!(long.fuel_label, *label, "{name}");
            let more = long.fuel_used - short.fuel_used;
            assert_eq!(more > 100, reads_all, "{name}: {more}");
        }
    }
    let refused = run(
        "concat",
        vec![
            Datum::new(word("a"), public.clone()),
            Datum::new(number(1.), public.clone()),
        ],
    );
    assert_eq!(refused.result.unwrap_err().fault, RunFault::InvalidValue);
}

/// The engine's tests compare more cases with this interpreter
/// (`exec/tests/execution/elements.rs`).
#[test]
fn an_operation_that_chooses_elements_keeps_the_label_of_each() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let list = add_type(&mut plan, TypeDef::Array { element: TEXT });
    let found = add_type(&mut plan, TypeDef::Optional { value: TEXT });
    let mut run = |op: Profile, arguments: Vec<(TypeId, Datum)>| {
        let (types, arguments): (Vec<_>, _) = arguments.into_iter().unzip();
        let op = LibraryOpId(op as u32);
        let mut body = Body::new(&types);
        let operation = Operation::Library {
            op,
            arguments: (0..types.len() as u32).map(v).collect(),
            regex: None,
        };
        let result = match op.0 == Profile::ArrayAt as u32 {
            true => found,
            false => list,
        };
        let result = body.add(operation, Some(result));
        let body = function(body.finish(ret(result.0)), &[], FunctionKind::Pure);
        plan.functions.push(body);
        let environment = Environment {
            delegate: None,
            origin: Default::default(),
            world: &fixture.world,
            clearance: &fixture.reader,
            reader: None,
            library: &[(op, LibraryOp::Collection(Family::Array, "at"))].into(),
            identity: &fixture.identity,
            ingress: 1,
        };
        let id = FunctionId(plan.functions.len() as u32 - 1);
        interpret(
            &plan,
            id,
            arguments,
            &environment,
            &mut fixture.labels,
            1_000,
        )
        .unwrap()
        .result
    };
    let (public, secret) = (fixture.public.clone(), fixture.secret.clone());
    let word = |name: &str, label: &TimedLabel| Datum::new(Value::Text(text(name)), label.clone());
    let place = |n, label: &TimedLabel| {
        let place = Value::Number(Number::new(n));
        (NUMBER, Datum::new(place, label.clone()))
    };
    let (b, a, c) = (word("b", &public), word("a", &secret), word("c", &public));
    let many = |items: &[&Datum], label: &TimedLabel| {
        let items = items.iter().map(|&item| item.clone()).collect();
        Datum::new(Value::Array(items), label.clone())
    };
    let array = || (list, many(&[&b, &a], &public));
    let item = || (TEXT, c.clone());
    for (op, arguments, expected) in [
        (
            Profile::ArrayConcat,
            vec![array(), item(), array()],
            many(&[&b, &a, &c, &b, &a], &public),
        ),
        (
            Profile::ArrayWith,
            vec![array(), place(1., &public), item()],
            many(&[&b, &c], &public),
        ),
        (
            Profile::ArrayToSpliced,
            vec![array(), place(1., &secret)],
            many(&[&b], &secret),
        ),
        // The order says something about each text.
        (
            Profile::ArrayToSorted,
            vec![array()],
            many(&[&a, &b], &secret),
        ),
        (
            Profile::ArrayAt,
            vec![array(), place(0., &public)],
            b.clone(),
        ),
        (
            Profile::ArrayAt,
            vec![array(), place(1., &public)],
            a.clone(),
        ),
        (
            Profile::ArrayAt,
            vec![array(), place(0., &secret)],
            word("b", &secret),
        ),
        (
            Profile::ArrayAt,
            vec![array(), place(2., &public)],
            Datum::new(Value::Undefined, public.clone()),
        ),
    ] {
        assert_eq!(run(op, arguments).unwrap(), expected, "{op:?}");
    }
    for (op, arguments, fault) in [
        (
            Profile::ArrayWith,
            vec![array(), place(2., &public), item()],
            RunFault::Range,
        ),
        (
            Profile::ArrayConcat,
            vec![item(), array()],
            RunFault::InvalidValue,
        ),
    ] {
        assert_eq!(run(op, arguments).unwrap_err().fault, fault, "{op:?}");
    }
}

#[test]
fn a_call_result_joins_even_an_ignored_argument() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut callee = Body::new(&[BOOL]);
    let constant = callee.add(constant(0), Some(INT));
    let callee = typed_function(
        &mut plan,
        callee.finish(ret(constant.0)),
        INT,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let mut caller = Body::new(&[ROW, BOOL]);
    let result = caller.add(
        Operation::Call {
            function: callee,
            arguments: vec![v(1)],
        },
        Some(INT),
    );
    let caller = typed_function(
        &mut plan,
        caller.finish(ret(result.0)),
        INT,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::from([callee]),
    );
    let handler = typed_handler(&mut plan, caller, INT);

    let mut projected = Vec::new();
    for secret in [false, true] {
        let args = vec![
            fixture.public(Value::Record(BTreeMap::new())),
            fixture.hidden(Value::Bool(secret)),
        ];
        let run = fixture.run(&plan, handler, args, 96);
        let value = run.result.as_ref().unwrap();
        assert_eq!(*value.value, Value::Int(17));
        assert_eq!(value.label, fixture.secret);
        let view = fixture.view(&run);
        assert_eq!(view.outcome, Visible::Refused);
        projected.push(view);
    }
    assert_eq!(projected[0], projected[1]);

    let args = vec![
        fixture.public(Value::Record(BTreeMap::new())),
        fixture.public(Value::Bool(false)),
    ];
    let run = fixture.run(&plan, handler, args, 96);
    assert_eq!(run.result.unwrap().label, fixture.public);
}

#[test]
fn secret_collection_admission_labels_success_refusal_and_the_whole_batch() {
    for move_occurrence in [false, true] {
        let mut fixture = Fixture::new();
        let mut plan = plan();
        let mut body = Body::new(&[OTHER, OTHER, OTHER]);
        let result = body.add(constant(0), Some(INT));
        body.add(
            Operation::RowSet {
                row: v(2),
                field: FIELD,
                value: result,
            },
            None,
        );
        body.add(
            Operation::Enqueue {
                effect: EffectId(0),
                request: result,
            },
            None,
        );
        let edit = if move_occurrence {
            Operation::CollectionMove {
                collection: v(0),
                occurrence: v(1),
                before: None,
            }
        } else {
            Operation::CollectionRemove {
                collection: v(0),
                occurrence: v(1),
            }
        };
        body.add(edit, None);
        let entry = handler(&mut plan, body.finish(ret(result.0)), &[]);
        let mut follow = Body::new(&[OTHER]);
        let value = follow.add(
            Operation::RowGet {
                row: v(0),
                field: FIELD,
            },
            Some(INT),
        );
        let follow = handler(&mut plan, follow.finish(ret(value.0)), &[]);
        let accepted = fixture.row.id;
        let refused = mint(
            &fixture.identity,
            &Cause::Created {
                ingress: 3,
                site: SiteId([0; 32]),
                ordinal: 0,
            },
        );
        for (destination, ceiling) in [
            (Destination::Field(RELATION, FIELD), fixture.secret.clone()),
            (Destination::Collection(accepted), fixture.secret.clone()),
            (Destination::Collection(refused), fixture.public.clone()),
        ] {
            fixture.world.destinations.insert(
                destination,
                WritePolicy {
                    ceiling,
                    integrity: None,
                },
            );
        }
        let inputs = |fixture: &Fixture, id| {
            vec![
                fixture.hidden(Value::Reference(Reference::Handle(id))),
                fixture.public(Value::Reference(Reference::Handle(fixture.row.id))),
                fixture.link(),
            ]
        };
        let mut public_reads = Vec::new();
        for id in [accepted, refused] {
            let run = fixture.run(&plan, entry, inputs(&fixture, id), 128);
            assert!(matches!(
                run.result.as_ref().unwrap_err().fault,
                RunFault::WriteRefused(_)
            ));
            assert!(run.changes.is_empty());
            let mut snapshot = fixture.world.clone();
            run.apply_rows(&mut snapshot);
            let later = fixture.run_in(&plan, follow, vec![fixture.link()], 96, &snapshot, false);
            assert_eq!(*later.result.as_ref().unwrap().value, Value::Int(9));
            assert_eq!(later.result.as_ref().unwrap().label, fixture.public);
            assert_eq!(fixture.view(&run).outcome, Visible::Refused);
            public_reads.push(fixture.view(&later));
        }
        assert_eq!(public_reads[0], public_reads[1]);

        fixture
            .world
            .field_labels
            .insert((RELATION, FIELD), fixture.secret.clone());
        let success = fixture.run(&plan, entry, inputs(&fixture, accepted), 128);
        let value = success.result.as_ref().unwrap();
        assert_eq!(*value.value, Value::Int(17));
        assert_eq!(value.label, fixture.secret);
        let [write, outbox, edit] = &success.changes[..] else {
            panic!("expected the admitted batch")
        };
        assert!(
            success
                .changes
                .iter()
                .all(|entry| entry.label == fixture.secret)
        );
        let Change::Set(_, _, value) = &write.change else {
            panic!("expected a field write")
        };
        assert_eq!(value.label, fixture.secret);
        let Change::Enqueue(_, request) = &outbox.change else {
            panic!("expected an outbox entry")
        };
        assert_eq!(request.label, fixture.secret);
        assert!(matches!(edit.change, Change::Collection(_)));
        let failure = fixture.run(&plan, entry, inputs(&fixture, refused), 128);
        let fault = failure.result.as_ref().unwrap_err();
        assert!(matches!(fault.fault, RunFault::WriteRefused(_)));
        assert_eq!(fault.label, fixture.secret);
        assert!(failure.changes.is_empty());
        let view = fixture.view(&success);
        assert_eq!(view.outcome, Visible::Refused);
        assert!(view.changes.is_empty());
        assert_eq!(view, fixture.view(&failure));

        let mut later_views = Vec::new();
        for (run, expected) in [(success, 17), (failure, 9)] {
            let mut snapshot = fixture.world.clone();
            run.apply_rows(&mut snapshot);
            let later = fixture.run_in(&plan, follow, vec![fixture.link()], 96, &snapshot, false);
            assert_eq!(*later.result.as_ref().unwrap().value, Value::Int(expected));
            let view = fixture.view(&later);
            assert_eq!(view.outcome, Visible::Refused);
            later_views.push(view);
        }
        assert_eq!(later_views[0], later_views[1]);
    }
}

#[test]
fn a_refused_batch_keeps_a_certified_field_for_later_reads() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let (certified, floor) = policy_certificate(&mut fixture, "field");
    fixture.world.existence.insert(RELATION, certified.clone());
    fixture
        .world
        .existence_ceilings
        .insert(RELATION, certified.clone());
    fixture.world.rows.get_mut(&fixture.row).unwrap().existence = certified.clone();
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .label = certified.clone();
    fixture
        .world
        .field_labels
        .insert((RELATION, FIELD), certified.clone());
    fixture.viewer = floor.clone();
    let accepted = fixture.row.id;
    let refused = mint(
        &fixture.identity,
        &Cause::Created {
            ingress: 3,
            site: SiteId([0; 32]),
            ordinal: 0,
        },
    );
    for (id, integrity) in [(accepted, None), (refused, Some(floor.clone()))] {
        fixture.world.destinations.insert(
            Destination::Collection(id),
            WritePolicy {
                ceiling: fixture.public.clone(),
                integrity,
            },
        );
    }

    let mut batch = Body::new(&[OTHER, INT, OTHER, OTHER]);
    batch.add(
        Operation::RowSet {
            row: v(0),
            field: FIELD,
            value: v(1),
        },
        None,
    );
    batch.add(
        Operation::CollectionRemove {
            collection: v(2),
            occurrence: v(3),
        },
        None,
    );
    let batch = handler(&mut plan, batch.finish(Exit::Return { value: None }), &[]);
    let mut read = Body::new(&[OTHER]);
    let field = read.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let read = handler(&mut plan, read.finish(ret(field.0)), &[]);
    let link = Datum::new(
        Value::Reference(Reference::Row(fixture.row.clone())),
        certified.clone(),
    );
    let inputs = |id, evidence: &TimedLabel| {
        vec![
            link.clone(),
            Datum::new(Value::Int(17), certified.clone()),
            Datum::new(Value::Reference(Reference::Handle(id)), evidence.clone()),
            Datum::new(
                Value::Reference(Reference::Handle(accepted)),
                evidence.clone(),
            ),
        ]
    };
    let control = fixture.run(&plan, batch, inputs(accepted, &certified), 128);
    assert!(control.result.is_ok());
    assert_eq!(control.changes.len(), 2);

    // The field declares no requirement, so it takes a value without evidence.
    let accepted = fixture.run(&plan, batch, inputs(accepted, &fixture.public), 128);
    assert!(accepted.result.is_ok());
    assert_eq!(accepted.changes.len(), 2);

    let run = fixture.run(&plan, batch, inputs(refused, &fixture.public), 128);
    assert!(matches!(
        run.result.as_ref().unwrap_err().fault,
        RunFault::WriteRefused(_)
    ));
    assert!(run.changes.is_empty());
    let mut snapshot = fixture.world.clone();
    run.apply_rows(&mut snapshot);
    let writer = std::mem::replace(&mut fixture.reader, floor.clone());
    let later = fixture.run_in(&plan, read, vec![link.clone()], 96, &snapshot, false);
    fixture.reader = writer;
    assert_eq!(
        later.result,
        Ok(Datum::new(Value::Int(9), certified.clone()))
    );
}

#[test]
fn certified_overwrite_satisfies_the_floor_and_stores_its_certificate() {
    assert_certified_overwrite(true);
}

#[test]
fn certified_overwrite_stores_its_certificate_without_a_floor() {
    assert_certified_overwrite(false);
}

#[test]
fn overwrite_with_a_sibling_certificate_satisfies_the_floor_and_stores_it() {
    let mut fixture = Fixture::new();
    let [previous, replacement] = ["enforcer-a", "enforcer-b"].map(|enforcer| {
        fixture
            .labels
            .intern(Label {
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "field".into(),
                    enforcer: Some(Atom::Service(enforcer.into())),
                }],
                ..Label::default()
            })
            .unwrap()
    });
    let floor = Clearance::new(
        &make_principal(0, &[]),
        &[IntegrityPattern::PolicyCertified {
            policy_id: Some("field".into()),
            enforcer: None,
        }],
        MemoPosition::default(),
        None,
    );
    assert!(floor.allows(fixture.labels.resolve(&previous).unwrap()));
    assert!(floor.allows(fixture.labels.resolve(&replacement).unwrap()));
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .insert(FIELD, Datum::new(Value::Int(9), previous));
    fixture
        .world
        .destinations
        .get_mut(&Destination::Field(RELATION, FIELD))
        .unwrap()
        .integrity = Some(floor);

    let replacement = Datum::new(Value::Int(17), replacement);
    let run = overwrite_field(&mut fixture, replacement.clone());
    assert!(run.result.is_ok(), "{:?}", run.result);
    let mut snapshot = fixture.world.clone();
    run.apply_rows(&mut snapshot);
    assert_eq!(snapshot.rows[&fixture.row].fields[&FIELD], replacement);
}

#[test]
fn certified_overwrite_accepts_restricted_admission_that_fits_the_ceiling() {
    let mut fixture = Fixture::new();
    let (certified, floor) = policy_certificate(&mut fixture, "field");
    let restricted = fixture
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            integrity: fixture
                .labels
                .resolve(&certified)
                .unwrap()
                .integrity()
                .to_vec(),
        })
        .unwrap();
    assert!(!floor.allows(fixture.labels.resolve(&restricted).unwrap()));
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .insert(FIELD, Datum::new(Value::Int(9), fixture.secret.clone()));
    fixture
        .world
        .field_labels
        .insert((RELATION, FIELD), fixture.secret.clone());
    fixture.world.destinations.insert(
        Destination::Field(RELATION, FIELD),
        WritePolicy {
            ceiling: fixture.secret.clone(),
            integrity: Some(floor),
        },
    );

    let replacement = Datum::new(Value::Int(17), restricted.clone());
    let run = overwrite_field(&mut fixture, replacement.clone());
    assert!(run.result.is_ok(), "{:?}", run.result);
    assert_eq!(run.changes.len(), 1);
    assert_eq!(run.changes[0].label, restricted);
    let mut snapshot = fixture.world.clone();
    run.apply_rows(&mut snapshot);
    assert_eq!(snapshot.rows[&fixture.row].fields[&FIELD], replacement);
}

/// Checks admission and the stored label for a certified replacement.
fn assert_certified_overwrite(requires_floor: bool) {
    let mut fixture = Fixture::new();
    let (certified, floor) = policy_certificate(&mut fixture, "field");
    fixture
        .world
        .destinations
        .get_mut(&Destination::Field(RELATION, FIELD))
        .unwrap()
        .integrity = requires_floor.then_some(floor);

    let replacement = Datum::new(Value::Int(17), certified);
    let run = overwrite_field(&mut fixture, replacement.clone());
    // The handler returns its argument unchanged.
    assert_eq!(run.result.as_ref().unwrap(), &replacement);
    let mut snapshot = fixture.world.clone();
    run.apply_rows(&mut snapshot);
    assert_eq!(snapshot.rows[&fixture.row].fields[&FIELD], replacement);
}

#[test]
fn a_certified_edit_of_a_private_text_stays_private_and_keeps_its_certificate() {
    let mut fixture = Fixture::new();
    let (certified, floor) = policy_certificate(&mut fixture, "field");
    let private = fixture.secret.clone();
    let row = fixture.world.rows.get_mut(&fixture.row).unwrap();
    let previous = Datum::new(Value::Text(text("previous")), private.clone());
    row.fields.insert(FIELD, previous);
    let (place, destination) = ((RELATION, FIELD), Destination::Field(RELATION, FIELD));
    fixture.world.field_labels.insert(place, private.clone());
    let policy = WritePolicy {
        ceiling: private.clone(),
        integrity: Some(floor),
    };
    fixture.world.destinations.insert(destination, policy);

    let replacement = Datum::new(Value::Text(text("replacement")), certified.clone());
    let plan = text_plan(StorageClass::CollaborativeText);
    let run = overwrite_field_in(plan, &mut fixture, replacement);
    assert!(run.result.is_ok(), "{:?}", run.result);
    let mut snapshot = fixture.world.clone();
    run.apply_rows(&mut snapshot);
    let stored = &snapshot.rows[&fixture.row].fields[&FIELD].label;
    let [stored, private, certified] =
        [stored, &private, &certified].map(|label| fixture.labels.resolve(label).unwrap());
    assert_eq!(stored.confidentiality(), private.confidentiality());
    assert_eq!(stored.integrity(), certified.integrity());
}

/// Runs a field overwrite whose row lookup carries the attempted certificate.
fn overwrite_field(fixture: &mut Fixture, replacement: Datum) -> Run {
    overwrite_field_in(plan(), fixture, replacement)
}

fn overwrite_field_in(mut plan: ExecutablePlan, fixture: &mut Fixture, value: Datum) -> Run {
    let certified = value.label.clone();
    fixture.world.existence.insert(RELATION, certified.clone());
    fixture
        .world
        .existence_ceilings
        .insert(RELATION, certified.clone());
    fixture.world.rows.get_mut(&fixture.row).unwrap().existence = certified.clone();

    let field = plan.relations[&RELATION].fields[&FIELD].ty.ty;
    let mut body = Body::new(&[OTHER, field]);
    body.add(
        Operation::RowSet {
            row: v(0),
            field: FIELD,
            value: v(1),
        },
        None,
    );
    let write = handler(&mut plan, body.finish(ret(1)), &[]);
    let mut link = fixture.link();
    link.label = certified;
    fixture.run(&plan, write, vec![link, value], 256)
}

/// A plan whose field is a text in the given storage.
fn text_plan(storage: StorageClass) -> ExecutablePlan {
    let mut plan = plan();
    let field = FieldType {
        ty: TEXT,
        optional: false,
        requires_integrity: None,
    };
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        panic!()
    };
    fields.insert(FIELD, field.clone());
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let column = relation.fields.get_mut(&FIELD).unwrap();
    column.ty = field;
    column.storage = storage;
    plan
}

#[test]
fn the_label_of_a_replaced_value_does_not_decide_a_write() {
    let mut fixture = Fixture::new();
    fixture.reader = fixture.viewer.clone();
    fixture
        .world
        .field_labels
        .insert((RELATION, FIELD), fixture.secret.clone());
    fixture
        .world
        .destinations
        .get_mut(&Destination::Field(RELATION, FIELD))
        .unwrap()
        .ceiling = fixture.secret.clone();
    let certified = fixture
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "field".into(),
                enforcer: None,
            }],
        })
        .unwrap();

    let mut plan = plan();
    let mut body = Body::new(&[OTHER, INT]);
    body.add(
        Operation::RowSet {
            row: v(0),
            field: FIELD,
            value: v(1),
        },
        None,
    );
    let write = handler(&mut plan, body.finish(ret(1)), &[]);
    let inputs = vec![fixture.link(), fixture.public(Value::Int(17))];

    let mut views = Vec::new();
    for previous in [fixture.secret.clone(), certified] {
        let mut world = fixture.world.clone();
        world
            .rows
            .get_mut(&fixture.row)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .label = previous;
        let run = fixture.run_in(&plan, write, inputs.clone(), 128, &world, false);
        assert_eq!(*run.result.as_ref().unwrap().value, Value::Int(17));
        assert_eq!(run.changes.len(), 1);
        views.push(fixture.view(&run));
    }
    assert_eq!(views[0], views[1]);
    assert_ne!(views[0].outcome, Visible::Refused);
}

#[test]
fn only_the_collaborative_text_edit_observes_the_previous_string() {
    let mut fixture = Fixture::new();
    fixture.reader = fixture.viewer.clone();
    fixture
        .world
        .field_labels
        .insert((RELATION, FIELD), fixture.secret.clone());
    fixture
        .world
        .destinations
        .get_mut(&Destination::Field(RELATION, FIELD))
        .unwrap()
        .ceiling = fixture.secret.clone();
    let old = fixture.hidden(Value::Text(text("previous")));
    fixture
        .world
        .rows
        .get_mut(&fixture.row)
        .unwrap()
        .fields
        .insert(FIELD, old);

    for (storage, refused) in [
        (StorageClass::Packed, false),
        (StorageClass::CollaborativeText, true),
    ] {
        let mut plan = text_plan(storage);
        let mut body = Body::new(&[OTHER, TEXT]);
        body.add(
            Operation::RowSet {
                row: v(0),
                field: FIELD,
                value: v(1),
            },
            None,
        );
        let edit = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
        let next = fixture.public(Value::Text(text("replacement")));
        let run = fixture.run(&plan, edit, vec![fixture.link(), next], 256);
        assert!(run.result.is_ok(), "{:?}", run.result);
        assert_eq!(run.changes.len(), 1);
        assert_eq!(fixture.view(&run).outcome == Visible::Refused, refused);
    }
}

/// Creates a witness and the clearance that requires it.
fn policy_certificate(fixture: &mut Fixture, policy: &str) -> (TimedLabel, Clearance) {
    let label = fixture
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: policy.into(),
                enforcer: None,
            }],
            ..Label::default()
        })
        .unwrap();
    let floor = Clearance::new(
        &make_principal(0, &[]),
        &[IntegrityPattern::PolicyCertified {
            policy_id: Some(policy.into()),
            enforcer: None,
        }],
        MemoPosition::default(),
        None,
    );
    (label, floor)
}

#[test]
fn hidden_copy_size_labels_later_public_memory_exhaustion() {
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;

    let mut fixture = Fixture::new();
    let mut plan = plan();
    let bytes = add_type(&mut plan, TypeDef::Bytes);
    let constant_id = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: bytes,
        value: Literal::Bytes {
            value: Bytes(vec![0; 256]),
        },
    });
    let mut body = Body::new(&[ROW, bytes]);
    body.add(Operation::Copy { value: v(1) }, Some(bytes));
    let result = body.add(
        Operation::Constant {
            constant: constant_id,
        },
        Some(bytes),
    );
    let function = typed_function(
        &mut plan,
        body.finish(ret(result.0)),
        bytes,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let handler = typed_handler(&mut plan, function, bytes);
    let inputs = |fixture: &Fixture, size| {
        vec![
            fixture.public(Value::Record(BTreeMap::new())),
            fixture.hidden(Value::Bytes(Bytes(vec![0; size]))),
        ]
    };
    let budget = 2 * MAX_VALUE_BYTES as u64;
    let small = fixture.run(&plan, handler, inputs(&fixture, 1), budget);
    let value = small.result.as_ref().unwrap();
    assert_eq!(*value.value, Value::Bytes(Bytes(vec![0; 256])));
    assert_eq!(value.label, fixture.secret);
    let big = fixture.run(
        &plan,
        handler,
        inputs(&fixture, MAX_VALUE_BYTES - 128),
        budget,
    );
    assert_eq!(
        big.result.as_ref().unwrap_err().fault,
        RunFault::ResourceLimit
    );
    assert!(
        big.fuel_used >= (MAX_VALUE_BYTES - 128 + 256) as u64,
        "the later constant reached its allocation check"
    );
    let view = fixture.view(&small);
    assert_eq!(view.outcome, Visible::Refused);
    assert_eq!(view, fixture.view(&big));

    let short_budget = fixture.run(&plan, handler, inputs(&fixture, 1024), 64);
    assert_eq!(
        short_budget.result.as_ref().unwrap_err().fault,
        RunFault::FuelExhausted
    );
    assert_eq!(short_budget.result.unwrap_err().label, fixture.secret);
}

#[test]
fn copy_charges_a_portable_allocation_for_each_array_slot() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let array = add_type(&mut plan, TypeDef::Array { element: INT });
    let mut body = Body::new(&[array]);
    body.add(Operation::Copy { value: v(0) }, Some(array));
    let handler = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
    let empty = fixture.public(Value::Array(Vec::new()));
    let filled = fixture.public(Value::Array(vec![fixture.public(Value::Int(1)); 8]));
    let empty_run = fixture.run(&plan, handler, vec![empty], 4096);
    let filled_run = fixture.run(&plan, handler, vec![filled], 4096);
    assert!(empty_run.result.is_ok());
    assert!(filled_run.result.is_ok());
    assert_eq!(filled_run.fuel_used - empty_run.fuel_used, 8 * 64);
}

#[test]
fn copying_a_one_field_record_requires_the_portable_btree_charge() {
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;

    let mut fixture = Fixture::new();
    let mut plan = plan();
    let bytes = add_type(&mut plan, TypeDef::Bytes);
    let mut body = Body::new(&[ROW, bytes]);
    body.add(Operation::Copy { value: v(1) }, Some(bytes));
    body.add(Operation::Copy { value: v(0) }, Some(ROW));
    let write = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);

    let one_field = Value::Record(BTreeMap::from([(FIELD.0, fixture.public(Value::Int(1)))]));
    assert_eq!(one_field.allocation_bytes(), 1_048);
    let one_field = fixture.public(one_field);
    let bytes_overhead = Value::Bytes(Bytes(Vec::new())).allocation_bytes();
    for (remaining, expected) in [(672, Err(RunFault::ResourceLimit)), (1_048, Ok(()))] {
        // The first copy leaves exactly this budget for the record copy.
        let padding = fixture.public(Value::Bytes(Bytes(vec![
            0;
            MAX_VALUE_BYTES
                - remaining
                - bytes_overhead
        ])));
        let run = fixture.run(
            &plan,
            write,
            vec![one_field.clone(), padding],
            2 * MAX_VALUE_BYTES as u64,
        );
        assert_eq!(
            run.result.map(|_| ()).map_err(|error| error.fault),
            expected
        );
    }
}

#[test]
fn removing_a_row_requires_its_field_writer_even_when_the_field_is_absent() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut remover = || {
        let mut body = Body::new(&[OTHER]);
        body.add(Operation::RowRemove { row: v(0) }, None);
        handler(&mut plan, body.finish(Exit::Return { value: None }), &[])
    };
    let writer = remover();
    let other = remover();
    let policy = PolicyId(0);
    let named = PolicyAtom {
        kind: atom_kind::HANDLER,
        parameters: vec![AtomParameter::Int {
            value: writer.0.into(),
        }],
        guards: BTreeMap::new(),
        evidence: BTreeMap::new(),
    };
    plan.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: BTreeSet::new(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: Some(Confidentiality {
                clauses: BTreeSet::from([PolicyClause {
                    alternatives: BTreeSet::from([named]),
                }]),
            }),
        },
    );
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .write_ceiling = Some(policy);

    for present in [true, false] {
        if !present {
            fixture
                .world
                .rows
                .get_mut(&fixture.row)
                .unwrap()
                .fields
                .clear();
        }
        let refused = fixture.run(&plan, other, vec![fixture.link()], 96);
        assert!(matches!(
            refused.result.unwrap_err().fault,
            RunFault::WriteRefused(_)
        ));
        assert!(refused.changes.is_empty());
        let accepted = fixture.run(&plan, writer, vec![fixture.link()], 96);
        assert!(accepted.result.is_ok());
        let mut after = fixture.world.clone();
        accepted.apply_rows(&mut after);
        assert!(!after.rows.contains_key(&fixture.row));
    }
}

#[test]
fn an_uncertified_membership_transition_cannot_produce_a_certified_row_exists() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let (certified, floor) = policy_certificate(&mut fixture, "membership");
    fixture.world.existence.insert(RELATION, certified.clone());
    fixture
        .world
        .existence_ceilings
        .insert(RELATION, certified.clone());
    fixture.world.rows.get_mut(&fixture.row).unwrap().existence = certified.clone();
    let mut remove = Body::new(&[OTHER]);
    remove.add(Operation::RowRemove { row: v(0) }, None);
    let remove = handler(&mut plan, remove.finish(Exit::Return { value: None }), &[]);
    let mut read = Body::new(&[OTHER]);
    let exists = read.add(Operation::RowExists { row: v(0) }, Some(BOOL));
    let read = handler(&mut plan, read.finish(ret(exists.0)), &[]);
    let link = Datum::new(
        Value::Reference(Reference::Row(fixture.row.clone())),
        certified,
    );

    let before = fixture.world.clone();
    let removal = fixture.run(&plan, remove, vec![fixture.link()], 96);
    assert!(removal.result.is_ok());
    assert_eq!(removal.changes.len(), 1);
    assert_eq!(removal.changes[0].label, fixture.public);
    let mut after = before.clone();
    removal.apply_rows(&mut after);

    fixture.viewer = floor.clone();
    for (snapshot, expected) in [(&before, true), (&after, false)] {
        let run = fixture.run_in(&plan, read, vec![link.clone()], 96, snapshot, false);
        assert_eq!(run.result, Ok(fixture.public(Value::Bool(expected))));
        assert_eq!(fixture.view(&run).outcome, Visible::Refused);
    }
    fixture.reader = floor;
    for snapshot in [&before, &after] {
        let run = fixture.run_in(&plan, read, vec![link.clone()], 96, snapshot, false);
        assert_eq!(run.result.unwrap_err().fault, RunFault::ReadRefused);
    }
}

#[test]
fn row_exists_uses_the_same_clearance_and_label_for_presence_tombstone_and_absence() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    let exists = body.add(Operation::RowExists { row: v(0) }, Some(BOOL));
    let handler = handler(&mut plan, body.finish(ret(exists.0)), &[]);
    let key = RowKey {
        relation: RELATION,
        id: mint(
            &fixture.identity,
            &Cause::Created {
                ingress: 3,
                site: SiteId([0; 32]),
                ordinal: 1,
            },
        ),
    };
    let owner = Atom::User("owner".into());
    let certified = fixture
        .labels
        .intern(Label {
            confidentiality: vec![vec![owner.clone()]],
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "membership".into(),
                enforcer: None,
            }],
        })
        .unwrap();
    for required in [
        vec![],
        vec![IntegrityPattern::PolicyCertified {
            policy_id: Some("membership".into()),
            enforcer: None,
        }],
    ] {
        let observed = if required.is_empty() {
            fixture.secret.clone()
        } else {
            certified.clone()
        };
        fixture.viewer = Clearance::new(
            &make_principal(0, &[]),
            &required,
            MemoPosition::default(),
            None,
        );
        let mut world = fixture.world.clone();
        if !required.is_empty() {
            world.existence.insert(RELATION, observed.clone());
        }
        world.existence_ceilings.insert(RELATION, observed.clone());
        let link = Datum::new(
            Value::Reference(Reference::Row(key.clone())),
            if required.is_empty() {
                fixture.public.clone()
            } else {
                observed.clone()
            },
        );
        let absent = fixture.run_in(&plan, handler, vec![link.clone()], 96, &world, false);
        world.rows.insert(
            key.clone(),
            Row {
                existence: fixture.secret.clone(),
                fields: BTreeMap::new(),
            },
        );
        let present = fixture.run_in(&plan, handler, vec![link.clone()], 96, &world, false);
        world.rows.remove(&key);
        world.tombstones.insert(key.clone(), fixture.secret.clone());
        let tombstoned = fixture.run_in(&plan, handler, vec![link], 96, &world, false);
        let view = fixture.view(&absent);
        assert_eq!(view.outcome, Visible::Refused);
        for (run, expected) in [(absent, false), (present, true), (tombstoned, false)] {
            let value = run.result.as_ref().unwrap();
            assert_eq!(*value.value, Value::Bool(expected));
            assert_eq!(value.label, fixture.secret);
            assert_eq!(fixture.view(&run), view);
        }
    }
}

/// The answer and its label tell a reader nothing about a row that only somebody
/// else may know of.
#[test]
fn a_row_of_another_reader_exists_no_more_than_a_removed_one() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    let exists = body.add(Operation::RowExists { row: v(0) }, Some(BOOL));
    let exists = handler(&mut plan, body.finish(ret(exists.0)), &[]);
    let mut present = fixture.world.clone();
    present.rows.get_mut(&fixture.row).unwrap().existence = fixture.secret.clone();
    let mut removed = present.clone();
    removed.rows.remove(&fixture.row);
    let hidden = fixture.secret.clone();
    removed.tombstones.insert(fixture.row.clone(), hidden);
    let link = fixture.link();
    let owner = std::mem::replace(&mut fixture.reader, fixture.viewer.clone());
    for snapshot in [&present, &removed] {
        let run = fixture.run_in(&plan, exists, vec![link.clone()], 96, snapshot, false);
        assert_eq!(run.result, Ok(fixture.public(Value::Bool(false))));
    }
    fixture.reader = owner;
    let run = fixture.run_in(&plan, exists, vec![link], 96, &present, false);
    assert_eq!(*run.result.unwrap().value, Value::Bool(true));
}

/// A program can ask whether a reference still leads to its row. A removed row
/// is an error, and so is a row that only somebody else may know of. No event
/// removed a row that nobody knows, so that is a fault.
#[test]
fn a_probe_tells_a_removed_row_from_an_unknown_one() {
    let mut fixture = Fixture::new();
    let mut removed = fixture.world.clone();
    removed.rows.remove(&fixture.row);
    let unknown = removed.clone();
    let public = fixture.public.clone();
    removed.tombstones.insert(fixture.row.clone(), public);
    let present = fixture.world.clone();
    let mut hidden = fixture.world.clone();
    hidden.rows.get_mut(&fixture.row).unwrap().existence = fixture.secret.clone();
    for (reason, expected) in [
        (None, true),
        (Some(UnavailableReason::Error), true),
        (Some(UnavailableReason::Pending), false),
    ] {
        let mut plan = plan();
        let mut body = Body::new(&[OTHER]);
        let probe = Operation::RowProbe {
            relation: RELATION,
            row: v(0),
            field: FIELD,
            reason,
        };
        let gone = body.add(probe, Some(BOOL));
        let gone = handler(&mut plan, body.finish(ret(gone.0)), &[]);
        for (world, answer) in [(&present, false), (&removed, expected)] {
            let link = fixture.link();
            let run = fixture.run_in(&plan, gone, vec![link], 96, world, false);
            assert_eq!(*run.result.unwrap().value, Value::Bool(answer));
        }
        let link = fixture.link();
        let owner = std::mem::replace(&mut fixture.reader, fixture.viewer.clone());
        let run = fixture.run_in(&plan, gone, vec![link.clone()], 96, &hidden, false);
        assert_eq!(*run.result.unwrap().value, Value::Bool(expected));
        fixture.reader = owner;
        let run = fixture.run_in(&plan, gone, vec![link], 96, &unknown, false);
        assert_eq!(run.result.unwrap_err().fault, RunFault::MissingRow);
    }
}

#[test]
fn a_probe_observes_a_removal_in_the_same_handler() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    body.add(Operation::RowRemove { row: v(0) }, None);
    let probe = body.add(
        Operation::RowProbe {
            relation: RELATION,
            row: v(0),
            field: FIELD,
            reason: Some(UnavailableReason::Error),
        },
        Some(BOOL),
    );
    let main = handler(&mut plan, body.finish(ret(probe.0)), &[]);
    let run = fixture.run(&plan, main, vec![fixture.link()], 256);
    assert_eq!(run.result, Ok(fixture.public(Value::Bool(true))));
    assert_eq!(run.changes.len(), 1);
    assert_eq!(run.changes[0].change, Change::Remove(fixture.row));
}

#[test]
fn collection_append_and_insert_keep_nested_null() {
    for insert in [false, true] {
        let mut fixture = Fixture::new();
        let mut plan = plan();
        let mut body = Body::new(&[OTHER, OTHER, OTHER]);
        let edit = if insert {
            Operation::CollectionInsert {
                collection: v(0),
                value: v(1),
                before: v(2),
            }
        } else {
            Operation::CollectionAppend {
                collection: v(0),
                value: v(1),
            }
        };
        let occurrence = body.add(edit, Some(OTHER));
        let handler = handler(&mut plan, body.finish(ret(occurrence.0)), &[]);
        let handle = fixture.row.id;
        fixture.world.destinations.insert(
            Destination::Collection(handle),
            WritePolicy {
                ceiling: fixture.public.clone(),
                integrity: None,
            },
        );
        let collection = fixture.public(Value::Reference(Reference::Handle(handle)));
        for leaf in [Value::Int(9), Value::Null] {
            let value = fixture.public(Value::Record(BTreeMap::from([(
                0,
                fixture.public(Value::Array(vec![fixture.public(leaf.clone())])),
            )])));
            let run = fixture.run(
                &plan,
                handler,
                vec![collection.clone(), value, collection.clone()],
                256,
            );
            assert!(run.result.is_ok());
            assert_eq!(run.changes.len(), 1);
            let (Change::Collection(CollectionEdit::Append { value, .. })
            | Change::Collection(CollectionEdit::Insert { value, .. })) = &run.changes[0].change
            else {
                panic!("{:?}", run.changes[0])
            };
            let Value::Record(fields) = &*value.value else {
                panic!("{value:?}")
            };
            let Value::Array(items) = &*fields[&0].value else {
                panic!("{value:?}")
            };
            assert_eq!((fields.len(), items.len()), (1, 1));
            assert_eq!(*items[0].value, leaf);
        }
        // The identifier of the new entry begins with the event's time (DATA-17).
        fixture.world.context.clear();
        let entry = fixture.public(Value::Int(9));
        let args = vec![collection.clone(), entry, collection];
        let run = fixture.run(&plan, handler, args, 256);
        assert_eq!(run.result.unwrap_err().fault, RunFault::PolicyUnavailable);
    }
}

#[test]
fn required_claims_match_the_authenticated_subject_and_do_not_substitute_for_each_other() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[OTHER]);
    let read = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let main = handler(&mut plan, body.finish(ret(read.0)), &[]);
    let id = PolicyId(0);
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .ty
        .requires_integrity = Some(id);
    fixture.world.context.insert(
        ContextValue::Principal,
        fixture.public(Value::Principal(text("alice"))),
    );
    for kind in [
        atom_kind::AUTHORED_BY,
        atom_kind::AUTHORED_FOR,
        atom_kind::REPRESENTS_PRINCIPAL,
    ] {
        plan.policies.insert(
            id,
            PolicyDef {
                integrity: IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        kind,
                        parameters: vec![AtomParameter::Context {
                            value: ContextValue::Principal,
                        }],
                        guards: BTreeMap::new(),
                        evidence: BTreeMap::new(),
                    },
                },
                confidentiality: Confidentiality {
                    clauses: BTreeSet::new(),
                },
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        for subject in ["alice", "bob"] {
            for (claim, evidence) in [
                (
                    atom_kind::AUTHORED_BY,
                    IntegrityAtom::AuthoredBy {
                        sender: subject.into(),
                        message_id: None,
                    },
                ),
                (
                    atom_kind::AUTHORED_FOR,
                    IntegrityAtom::AuthoredFor {
                        principal: subject.into(),
                        delegate: "agent".into(),
                    },
                ),
                (
                    atom_kind::REPRESENTS_PRINCIPAL,
                    IntegrityAtom::RepresentsPrincipal {
                        subject: subject.into(),
                    },
                ),
            ] {
                let label = fixture
                    .labels
                    .intern(Label {
                        integrity: vec![evidence],
                        ..Label::default()
                    })
                    .unwrap();
                fixture
                    .world
                    .rows
                    .get_mut(&fixture.row)
                    .unwrap()
                    .fields
                    .get_mut(&FIELD)
                    .unwrap()
                    .label = label;
                let run = fixture.run(&plan, main, vec![fixture.link()], 256);
                let met = claim == kind
                    || (claim, kind) == (atom_kind::AUTHORED_BY, atom_kind::AUTHORED_FOR);
                if met && subject == "alice" {
                    assert_eq!(*run.result.unwrap().value, Value::Int(9));
                } else {
                    assert_eq!(run.result.unwrap_err().fault, RunFault::ReadRefused);
                }
            }
        }
    }
}

#[test]
fn a_handler_uses_only_state_inputs_with_the_required_integrity() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let optional = add_type(&mut plan, TypeDef::Optional { value: INT });
    // The first handler only hands the input to a block that ignores it.
    let mut body = Body::new(&[UNIT, optional]);
    let arm = Body::new(&[optional]).arm(&[v(1)], Exit::Yield { value: None });
    body.add(Operation::Block { arm }, None);
    let one = body.add(constant(0), Some(INT));
    let same = Operation::IntCompare {
        op: Comparison::Equal,
        left: one,
        right: one,
    };
    let answer = body.add(same, Some(BOOL));
    let function = typed_function(
        &mut plan,
        body.finish(ret(answer.0)),
        BOOL,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let idle = typed_handler(&mut plan, function, BOOL);
    let mut body = Body::new(&[UNIT, optional]);
    let present = body.add(Operation::OptionalIsSome { value: v(1) }, Some(BOOL));
    let function = typed_function(
        &mut plan,
        body.finish(ret(present.0)),
        BOOL,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let main = typed_handler(&mut plan, function, BOOL);
    let input = plan.handlers[&main].state[&ParameterId(1)];
    let listed = plan.handlers.get_mut(&idle).unwrap();
    listed.state.insert(ParameterId(1), input);
    let floor = IntegrityPattern::PolicyCertified {
        policy_id: Some("signed".into()),
        enforcer: None,
    };
    fixture.world.integrity.insert(
        PolicyId(0),
        Clearance::new(
            &make_principal(0, &[]),
            &[floor],
            MemoPosition::default(),
            None,
        ),
    );
    let signed = fixture
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "signed".into(),
                enforcer: None,
            }],
            ..Label::default()
        })
        .unwrap();
    let some = |label: &TimedLabel| {
        let value = Datum::new(Value::Int(3), label.clone());
        Datum::new(Value::Some(value), label.clone())
    };
    let values = [
        some(&fixture.public),
        some(&signed),
        fixture.public(Value::Undefined),
    ];
    let mut run = |plan: &ExecutablePlan, handler, bound: bool| {
        values.clone().map(|value| {
            let mut world = fixture.world.clone();
            if bound {
                world.inputs.insert(input, value.clone());
            }
            let args = vec![fixture.public(Value::Record(BTreeMap::new())), value];
            let run = fixture.run_in(plan, handler, args, 128, &world, false);
            run.result
                .map(|value| (*value.value).clone())
                .map_err(|e| e.fault)
        })
    };
    let answer = |present| Ok(Value::Bool(present));
    let unchecked = [answer(true), answer(true), answer(false)];
    let checked = [Err(RunFault::ReadRefused), answer(true), answer(false)];
    assert_eq!(run(&plan, main, false), unchecked);
    plan.inputs.get_mut(&input).unwrap().requires_integrity = Some(PolicyId(0));
    assert_eq!(run(&plan, main, false), checked);
    assert_eq!(
        run(&plan, idle, false),
        [answer(true), answer(true), answer(true)]
    );
    // An unbound wish was checked when it resolved.
    plan.inputs.get_mut(&input).unwrap().wish = Some(WishSpec {
        source: WishSource::Home,
        name: "count".into(),
    });
    assert_eq!(run(&plan, main, false), unchecked);
    assert_eq!(run(&plan, main, true), checked);
}

#[test]
fn t_label_45_a_write_claims_only_what_its_origin_shows() {
    let by = IntegrityAtom::AuthoredBy {
        sender: "alice".into(),
        message_id: None,
    };
    let for_alice = IntegrityAtom::AuthoredFor {
        principal: "alice".into(),
        delegate: "agent".into(),
    };
    let represents = IntegrityAtom::RepresentsPrincipal {
        subject: "alice".into(),
    };
    for (origin, delegate, authored) in [
        (EventOrigin::Session, None, Some(by)),
        (EventOrigin::Delegate, Some("agent"), Some(for_alice)),
        (EventOrigin::Delegate, None, None),
        (EventOrigin::Engine, None, None),
    ] {
        for kind in [atom_kind::AUTHORED_BY, atom_kind::AUTHORED_FOR] {
            let mut fixture = Fixture::new();
            fixture.origin = origin;
            fixture.delegate = delegate;
            let alice = fixture.public(Value::Principal(text("alice")));
            fixture
                .world
                .context
                .insert(ContextValue::Principal, alice.clone());

            let mut plan = plan();
            let claim = |kind| PolicyAtom {
                kind,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                guards: BTreeMap::new(),
                evidence: BTreeMap::new(),
            };
            plan.policies.insert(
                PolicyId(0),
                PolicyDef {
                    integrity: IntegrityExpr::None,
                    confidentiality: Confidentiality {
                        clauses: BTreeSet::new(),
                    },
                    authorship: Some(claim(kind)),
                    represented_principal: Some(claim(atom_kind::REPRESENTS_PRINCIPAL)),
                    authorized_writers: None,
                },
            );
            let principal = add_type(&mut plan, TypeDef::Principal);
            let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
                panic!()
            };
            fields.get_mut(&FIELD).unwrap().ty = principal;
            let field = plan
                .relations
                .get_mut(&RELATION)
                .unwrap()
                .fields
                .get_mut(&FIELD)
                .unwrap();
            field.ty.ty = principal;
            field.floor = Some(PolicyId(0));

            let mut body = Body::new(&[ROW]);
            let row = body.add(
                Operation::RowCreate {
                    relation: RELATION,
                    site: SiteId([2; 32]),
                    record: v(0),
                },
                Some(OTHER),
            );
            let create = handler(&mut plan, body.finish(ret(row.0)), &[]);
            plan.handlers
                .get_mut(&create)
                .unwrap()
                .effects
                .creates
                .insert(RELATION);

            let record = fixture.public(Value::Record(BTreeMap::from([(FIELD.0, alice)])));
            let run = fixture.run(&plan, create, vec![record], 256);
            assert!(run.result.is_ok(), "{origin:?}: {:?}", run.result);
            let Change::Create(_, row) = &run.changes[0].change else {
                panic!()
            };
            let represented = (origin != EventOrigin::Engine).then(|| represents.clone());
            let expected: Vec<_> = authored.clone().into_iter().chain(represented).collect();
            let label = fixture.labels.resolve(&row.fields[&FIELD].label).unwrap();
            assert_eq!(label.integrity().len(), expected.len(), "{origin:?} {kind}");
            for atom in &expected {
                assert!(label.integrity().contains(atom), "{origin:?} {kind}");
            }
        }
    }
}

/// LABEL-109. A stored text has the mark of its own value and not that of the
/// text that it replaces. A text without the spaces around it is still its own.
#[test]
fn a_stored_text_keeps_the_mark_that_a_person_entered_it() {
    let mark = vec![direct_event("did:alice".into())];
    for (entered, trim) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut fixture = Fixture::new();
        let marked = fixture.labels.intern(Label {
            integrity: mark.clone(),
            ..Label::default()
        });
        let url = "https://example.org/";
        let input = if trim {
            "  https://example.org/  "
        } else {
            url
        };
        let [typed, plain] = [marked.unwrap(), fixture.public.clone()]
            .map(|label| Datum::new(Value::Text(text(input)), label));
        let (previous, next) = if entered {
            (plain, typed)
        } else {
            (typed, plain)
        };
        let row = fixture.world.rows.get_mut(&fixture.row).unwrap();
        row.fields.insert(FIELD, previous);

        let mut plan = plan();
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            panic!()
        };
        fields.get_mut(&FIELD).unwrap().ty = TEXT;
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().ty.ty = TEXT;
        let mut body = Body::new(&[OTHER, TEXT]);
        let trimmed = body.add(
            Operation::Library {
                op: LibraryOpId(Profile::StringTrim as u32),
                arguments: vec![v(1)],
                regex: None,
            },
            Some(TEXT),
        );
        body.add(
            Operation::RowSet {
                row: v(0),
                field: FIELD,
                value: if trim { trimmed } else { v(1) },
            },
            None,
        );
        let edit = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
        let run = fixture.run(&plan, edit, vec![fixture.link(), next], 256);
        assert!(run.result.is_ok(), "{:?}", run.result);
        let Change::Set(_, _, stored) = &run.changes[0].change else {
            panic!()
        };
        assert_eq!(*stored.value, Value::Text(text(url)));
        let expected = if entered { mark.as_slice() } else { &[] };
        let label = fixture.labels.resolve(&stored.label).unwrap();
        assert_eq!(label.integrity(), expected);
    }
}

/// Selecting a piece of entered text does not give that piece the entry
/// mark, even when it has the same characters as the input.
#[test]
fn a_piece_of_a_typed_text_is_computed() {
    for op in [Profile::StringSplit, Profile::StringCharacters] {
        let mut fixture = Fixture::new();
        let marked = fixture
            .labels
            .intern(Label {
                integrity: vec![direct_event("did:alice".into())],
                ..Label::default()
            })
            .unwrap();
        let mut plan = plan();
        let mut body = Body::new(&[TEXT, INT]);
        let array = body.add(
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments: vec![v(0)],
                regex: None,
            },
            Some(OTHER),
        );
        let item = body.add(
            Operation::ArrayGet {
                array,
                index: v(1),
                out_of_range: OutOfRange::Fault,
            },
            Some(TEXT),
        );
        let main = handler(&mut plan, body.finish(ret(item.0)), &[]);
        let args = vec![
            Datum::new(Value::Text(text("a")), marked),
            fixture.public(Value::Int(0)),
        ];
        let run = fixture.run(&plan, main, args, 512);
        let value = run.result.unwrap();
        assert_eq!(*value.value, Value::Text(text("a")));
        assert!(
            fixture
                .labels
                .resolve(&value.label)
                .unwrap()
                .integrity()
                .is_empty()
        );
    }
}

#[test]
fn moving_then_removing_the_anchor_keeps_the_staged_and_committed_order_identical() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let array = add_type(&mut plan, TypeDef::Array { element: OTHER });
    let mut body = Body::new(&[OTHER, OTHER]);
    let live = body.add(
        Operation::RowResolve {
            relation: RELATION,
            row: v(0),
        },
        Some(OTHER),
    );
    body.add(
        Operation::RowMoveAfter {
            row: live,
            previous: v(1),
        },
        None,
    );
    body.add(Operation::RowRemove { row: v(1) }, None);
    let scan = body.add(Operation::RowScan { relation: RELATION }, Some(array));
    let main = handler(&mut plan, body.finish(ret(scan.0)), &[]);
    let row = fixture.world.rows[&fixture.row].clone();
    let mut links = Vec::new();
    for i in 0..4 {
        let key = RowKey {
            relation: RELATION,
            id: mint(
                &fixture.identity,
                &Cause::Created {
                    ingress: 0,
                    site: SiteId([0; 32]),
                    ordinal: i,
                },
            ),
        };
        fixture.world.rows.insert(key.clone(), row.clone());
        fixture
            .world
            .row_order
            .insert(key.clone(), (i, fixture.public.clone()));
        links.push(fixture.public(Value::Reference(Reference::Row(key))));
    }
    let args = vec![links[0].clone(), links[2].clone()];
    let run = fixture.run(&plan, main, args.clone(), 2048);
    assert_eq!(
        *run.result.as_ref().unwrap().value,
        Value::Array(vec![links[1].clone(), links[0].clone(), links[3].clone()])
    );
    run.apply_rows(&mut fixture.world);
    let mut body = Body::new(&[]);
    let scan = body.add(Operation::RowScan { relation: RELATION }, Some(array));
    let view = handler(&mut plan, body.finish(ret(scan.0)), &[]);
    let read = fixture.run(&plan, view, vec![], 2048);
    assert_eq!(read.result, run.result);
    let failed = fixture.run(&plan, main, args, 2048);
    assert_eq!(failed.result.unwrap_err().fault, RunFault::MissingRow);
    assert!(failed.changes.is_empty());
}

#[test]
fn embeddings_check_the_bound_model_dimension_and_request_label() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[TEXT]);
    let response = body.add(
        Operation::Embedding {
            sink: "embedder".into(),
            text: v(0),
        },
        Some(ROW),
    );
    let main = handler(&mut plan, body.finish(ret(response.0)), &[]);
    let input = fixture.public(Value::Text(text("query")));
    let run = fixture.run(&plan, main, vec![input.clone()], 256);
    assert_eq!(run.result.unwrap_err().fault, RunFault::PolicyUnavailable);
    for (model, dimension) in [([2; 32], 2), ([1; 32], 1), ([1; 32], 2)] {
        fixture.world.embeddings.insert(
            "embedder".into(),
            EmbeddingBinding {
                model,
                dimension,
                recipient: Recipient::Everyone,
                response: fixture.secret.clone(),
            },
        );
        let run = fixture.run(&plan, main, vec![input.clone()], 256);
        if model == [1; 32] && dimension == 2 {
            let result = run.result.unwrap();
            let Value::Record(fields) = &*result.value else {
                panic!()
            };
            assert_eq!(fields[&2].label, fixture.secret);
        } else {
            assert_eq!(run.result.unwrap_err().fault, RunFault::InvalidValue);
        }
    }
    let hidden = fixture.hidden(Value::Text(text("private")));
    let run = fixture.run(&plan, main, vec![hidden], 256);
    let result = run.result.unwrap();
    assert_eq!(result.label, fixture.secret);
    let Value::Record(fields) = &*result.value else {
        panic!()
    };
    assert_eq!(
        *fields[&0].value,
        Value::Text(text("The service may not receive this text"))
    );
    assert_eq!(*fields[&1].value, Value::Bool(false));
    assert!(!fields.contains_key(&2));
}

/// A declaration of readers that names the acting person is stored with the
/// value. It limits neither the other writes of the event nor a later writer.
#[test]
fn a_value_keeps_the_acting_person_as_the_reader_of_its_place() {
    const OWN: PolicyId = PolicyId(0);
    const OPEN: FieldId = FieldId(1);
    let mut fixture = Fixture::new();
    let public = fixture.public.clone();
    let other = Label {
        confidentiality: vec![vec![Atom::User("other".into())]],
        ..Label::default()
    };
    let other = fixture.labels.intern(other).unwrap();
    let mut plan = plan();
    let person = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Context {
            value: ContextValue::Principal,
        }],
        guards: BTreeMap::new(),
        evidence: BTreeMap::new(),
    };
    plan.policies.insert(
        OWN,
        PolicyDef {
            integrity: IntegrityExpr::None,
            confidentiality: Confidentiality {
                clauses: BTreeSet::from([PolicyClause {
                    alternatives: BTreeSet::from([person]),
                }]),
            },
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        panic!()
    };
    fields.insert(OPEN, fields[&FIELD].clone());
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let open = relation.fields[&FIELD].clone();
    relation.fields.insert(OPEN, open);
    let ceiling = |label: &TimedLabel| WritePolicy {
        ceiling: label.clone(),
        integrity: None,
    };
    let world = &mut fixture.world;
    let place = |field| Destination::Field(RELATION, field);
    world.destinations.insert(place(OPEN), ceiling(&public));

    // The collection declares the readers.
    let mut private = plan.clone();
    let policies = &mut private.relations.get_mut(&RELATION).unwrap().policies;
    policies.existence = Some(OWN);
    policies.declared_floor = Some(OWN);
    let mut body = Body::new(&[ROW]);
    let row = body.add(
        Operation::RowCreate {
            relation: RELATION,
            site: SiteId([2; 32]),
            record: v(0),
        },
        Some(OTHER),
    );
    let create = handler(&mut private, body.finish(ret(row.0)), &[]);
    let record = fixture.public(Value::Int(4));
    let record = fixture.public(Value::Record(BTreeMap::from([(FIELD.0, record)])));
    let owner = fixture.secret.clone();
    for (name, readers) in [("other", &other), ("owner", &owner)] {
        let principal = fixture.public(Value::Principal(text(name)));
        fixture
            .world
            .context
            .insert(ContextValue::Principal, principal);
        fixture.world.policies.insert(OWN, readers.clone());
        fixture.reader = Clearance::new(
            &make_principal(0, &[Atom::User(name.into())]),
            &[],
            MemoPosition::default(),
            None,
        );
        let run = fixture.run(&private, create, vec![record.clone()], 256);
        let Change::Create(_, row) = &run.changes[0].change else {
            panic!("{run:?}")
        };
        assert_eq!(&row.existence, readers);
        assert_eq!(&row.fields[&FIELD].label, readers);
        // The change itself was decided by public values.
        assert_eq!(run.changes[0].label, public);
    }

    // One field declares them, and another person wrote its present value.
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.get_mut(&FIELD).unwrap().floor = Some(OWN);
    let world = &mut fixture.world;
    world.destinations.insert(place(FIELD), ceiling(&owner));
    for (field, declared, stored) in [(FIELD, &owner, other), (OPEN, &public, public.clone())] {
        world
            .field_labels
            .insert((RELATION, field), declared.clone());
        let row = world.rows.get_mut(&fixture.row).unwrap();
        row.fields.insert(field, Datum::new(Value::Int(9), stored));
    }
    let mut body = Body::new(&[OTHER, INT]);
    for field in [FIELD, OPEN] {
        body.add(
            Operation::RowSet {
                row: v(0),
                field,
                value: v(1),
            },
            None,
        );
    }
    let write = handler(&mut plan, body.finish(ret(1)), &[]);
    let args = vec![fixture.link(), fixture.public(Value::Int(4))];
    let run = fixture.run(&plan, write, args, 256);
    assert!(run.result.is_ok(), "{:?}", run.result);
    let labels = run.changes.iter().map(|entry| match &entry.change {
        Change::Set(_, _, value) => value.label.clone(),
        change => panic!("{change:?}"),
    });
    assert_eq!(labels.collect::<Vec<_>>(), [owner, public]);
}

/// Two people know a row. What only one of them may read does not decide that the
/// row goes or that its value changes, unless only that person can notice it.
#[test]
fn a_private_reason_does_not_change_what_another_person_knows() {
    const OWN: PolicyId = PolicyId(0);
    const BOTH: PolicyId = PolicyId(1);
    let mut fixture = Fixture::new();
    let people = ["owner", "other"].map(|name| Atom::User(name.into()));
    let both = Label {
        confidentiality: vec![people.into()],
        ..Label::default()
    };
    let both = fixture.labels.intern(both).unwrap();
    let (owner, public) = (fixture.secret.clone(), fixture.public.clone());
    let mut plan = plan();
    for (id, parameter) in [
        (
            OWN,
            AtomParameter::Context {
                value: ContextValue::Principal,
            },
        ),
        (BOTH, AtomParameter::Int { value: 1 }),
    ] {
        let readers = PolicyAtom {
            kind: atom_kind::USER,
            parameters: vec![parameter],
            guards: BTreeMap::new(),
            evidence: BTreeMap::new(),
        };
        let clause = PolicyClause {
            alternatives: BTreeSet::from([readers]),
        };
        let policy = PolicyDef {
            integrity: IntegrityExpr::None,
            confidentiality: Confidentiality {
                clauses: BTreeSet::from([clause]),
            },
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        };
        plan.policies.insert(id, policy);
    }
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.policies.existence = Some(OWN);
    relation.policies.declared_floor = Some(OWN);
    relation.fields.get_mut(&FIELD).unwrap().floor = Some(BOTH);

    let world = &mut fixture.world;
    world.policies = [(OWN, owner.clone()), (BOTH, both.clone())].into();
    world.existence.insert(RELATION, owner.clone());
    world.field_labels.insert((RELATION, FIELD), owner.clone());
    world.common_labels = [
        ((RELATION, None), public.clone()),
        ((RELATION, Some(FIELD)), both.clone()),
    ]
    .into();
    for place in [
        Destination::Membership(RELATION),
        Destination::Field(RELATION, FIELD),
    ] {
        world.destinations.get_mut(&place).unwrap().ceiling = owner.clone();
    }

    let mut body = Body::new(&[OTHER]);
    body.add(Operation::RowRemove { row: v(0) }, None);
    let remove = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
    let mut body = Body::new(&[OTHER]);
    let value = body.add(constant(0), Some(INT));
    let set = Operation::RowSet {
        row: v(0),
        field: FIELD,
        value,
    };
    body.add(set, None);
    let set = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
    let mut body = Body::new(&[OTHER]);
    let get = Operation::RowGet {
        row: v(0),
        field: FIELD,
    };
    let value = body.add(get, Some(INT));
    let get = handler(&mut plan, body.finish(ret(value.0)), &[]);

    // The reference to the row is where the private reason comes in.
    let known = fixture.link();
    let mut found = fixture.link();
    found.label = owner.clone();
    for (row, value, reason, removes, sets) in [
        (&both, &both, &known, true, true),
        (&both, &both, &found, false, false),
        (&owner, &both, &found, true, true),
        // Only the owner can read the value, and so notice that it is replaced.
        (&both, &owner, &found, false, true),
        // Nobody stored a label that names the readers of these.
        (&public, &public, &found, true, true),
        (&public, &both, &found, true, false),
    ] {
        let stored = Row {
            existence: row.clone(),
            fields: [(FIELD, Datum::new(Value::Int(9), value.clone()))].into(),
        };
        fixture.world.rows.insert(fixture.row.clone(), stored);
        for (change, commits) in [(remove, removes), (set, sets)] {
            let run = fixture.run(&plan, change, vec![reason.clone()], 256);
            match run.result {
                Ok(_) => assert!(commits, "{row:?} {value:?} {reason:?}"),
                Err(failure) => {
                    let refused = matches!(failure.fault, RunFault::WriteRefused(_));
                    assert!(refused && !commits, "{failure:?}");
                }
            }
            assert_eq!(run.changes.len(), usize::from(commits));
        }
        let run = fixture.run(&plan, get, vec![known.clone()], 256);
        let read = run.result.unwrap();
        assert_eq!(*read.value, Value::Int(9));
        // Where the store names both people, a read does not add its own reader.
        let shared = row == &both && value == &both;
        assert_eq!(&read.label, if shared { &both } else { &owner });
    }

    // A public row without the value does not say whose it is either.
    let row = fixture.world.rows.get_mut(&fixture.row).unwrap();
    row.fields.clear();
    let read = fixture.run(&plan, get, vec![known], 256).result.unwrap();
    assert_eq!(*read.value, Value::Undefined);
    assert_eq!(read.label, owner);
    let run = fixture.run(&plan, set, vec![found], 256);
    assert!(run.result.is_ok(), "{:?}", run.result);
}

#[test]
fn a_statement_overrides_a_supplied_issuer_and_keeps_it_immutable() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.kind = RowKind::Statement {
        subject: FieldId(1),
    };
    relation.owner_column = Some(FIELD);
    let mut body = Body::new(&[ROW]);
    let reference = body.add(
        Operation::RowCreate {
            relation: RELATION,
            site: SiteId([2; 32]),
            record: v(0),
        },
        Some(OTHER),
    );
    let create = handler(&mut plan, body.finish(ret(reference.0)), &[]);
    let mut body = Body::new(&[OTHER, TEXT]);
    body.add(
        Operation::RowSet {
            row: v(0),
            field: FIELD,
            value: v(1),
        },
        None,
    );
    let edit = handler(&mut plan, body.finish(Exit::Return { value: None }), &[]);
    let supplied = fixture.public(Value::Principal(text("bob")));
    let record = fixture.public(Value::Record(BTreeMap::from([(FIELD.0, supplied.clone())])));
    let run = fixture.run(&plan, create, vec![record.clone()], 256);
    assert_eq!(run.result.unwrap_err().fault, RunFault::PolicyUnavailable);
    let actor = fixture.public(Value::Principal(text("alice")));
    fixture
        .world
        .context
        .insert(ContextValue::Principal, actor.clone());
    let run = fixture.run(&plan, create, vec![record], 256);
    let Change::Create(_, row) = &run.changes[0].change else {
        panic!()
    };
    assert_eq!(row.fields[&FIELD], actor);
    run.apply_rows(&mut fixture.world);
    let denied = fixture.run(&plan, edit, vec![run.result.unwrap(), supplied], 256);
    assert!(matches!(
        denied.result.unwrap_err().fault,
        RunFault::WriteRefused(_)
    ));
    assert!(denied.changes.is_empty());
}

#[test]
fn json_text_converts_to_and_from_a_typed_value_with_the_label_of_the_text() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let field = |ty, optional| FieldType {
        ty,
        optional,
        requires_integrity: None,
    };
    let kind = add_type(
        &mut plan,
        TypeDef::Enum {
            cases: [(0, text("x")), (1, text("y"))].into(),
        },
    );
    let absent = add_type(&mut plan, TypeDef::Optional { value: NUMBER });
    let either = add_type(
        &mut plan,
        TypeDef::Union {
            cases: [(0, NUMBER), (1, TEXT)].into(),
        },
    );
    let record = add_type(
        &mut plan,
        TypeDef::Record {
            fields: [
                (0, field(kind, false)),
                (1, field(either, false)),
                (2, field(BOOL, true)),
            ]
            .into(),
        },
    );
    let pair = add_type(
        &mut plan,
        TypeDef::Record {
            fields: [(0, field(record, false)), (1, field(absent, false))].into(),
        },
    );
    let list = add_type(&mut plan, TypeDef::Array { element: pair });
    let base = plan.constants.len() as u32;
    let shape = |index| ConstantId(base + index);
    let named = |name, index| JsonField {
        name: text(name),
        shape: shape(index),
    };
    plan.constants.extend(
        [
            (kind, JsonShape::Scalar),
            (NUMBER, JsonShape::Scalar),
            (TEXT, JsonShape::Scalar),
            (BOOL, JsonShape::Scalar),
            (absent, JsonShape::Optional { value: shape(1) }),
            (
                either,
                JsonShape::Union {
                    cases: vec![shape(1), shape(2)],
                },
            ),
            (
                record,
                JsonShape::Record {
                    fields: vec![named("a", 0), named("b", 5), named("c", 3)],
                },
            ),
            (
                pair,
                JsonShape::Tuple {
                    elements: vec![shape(6), shape(4)],
                },
            ),
            (list, JsonShape::Array { element: shape(7) }),
        ]
        .map(|(ty, shape)| Constant::Json { ty, shape }),
    );
    let call = |op, argument| Operation::Library {
        op,
        arguments: vec![argument],
        regex: Some(shape(8)),
    };
    // The handler adds the first element again, so the parsed array is one
    // that a function can change.
    let mut body = Body::new(&[TEXT]);
    let parsed = body.add(call(LibraryOpId::JSON_PARSE, v(0)), Some(list));
    let zero = body.add(constant(3 + 9), Some(NUMBER));
    let first = body.add(
        Operation::ArrayGet {
            array: parsed,
            index: zero,
            out_of_range: OutOfRange::Fault,
        },
        Some(pair),
    );
    body.add(
        Operation::ArrayPush {
            array: parsed,
            value: first,
        },
        Some(INT),
    );
    let written = body.add(call(LibraryOpId::JSON_STRINGIFY, parsed), Some(TEXT));
    let handler = handler(&mut plan, body.finish(ret(written.0)), &[]);
    plan.constants.push(Constant::Value {
        ty: NUMBER,
        value: Literal::Number {
            value: Number::new(0.0),
        },
    });

    let source = r#"[[{"c":true,"b":"q","a":"y","z":0},4]]"#;
    let event = fixture.hidden(Value::Text(text(source)));
    let run = fixture.run(&plan, handler, vec![event], 100_000);
    let once = r#"[{"a":"y","b":"q","c":true},4]"#;
    let result = run.result.unwrap();
    assert_eq!(
        *result.value,
        Value::Text(text(&format!("[{once},{once}]")))
    );
    assert_eq!(result.label, fixture.secret);

    // The message carries the label of the text too.
    let event = fixture.hidden(Value::Text(text(r#"[[{"a":"q"},4]]"#)));
    let refused = fixture.run(&plan, handler, vec![event], 100_000);
    let observed = refused.result.unwrap_err();
    assert_eq!(
        observed.fault,
        RunFault::FailedAssertion(text(
            r#"JSON.parse at [0][0].a: expected "x" or "y", found another string"#
        ))
    );
    assert_eq!(observed.label, fixture.secret);

    // An operation without its shape gives no value.
    let Operation::Library { regex, .. } = &mut plan.functions[0].body.instructions[0].operation
    else {
        panic!("the first instruction parses")
    };
    *regex = None;
    let event = fixture.hidden(Value::Text(text(source)));
    let run = fixture.run(&plan, handler, vec![event], 100_000);
    assert_eq!(run.result.unwrap_err().fault, RunFault::InvalidPlan);
}

#[test]
fn a_byte_conversion_gives_bytes_text_or_the_reason_of_a_refusal() {
    let public = LabelDictionary::new().public();
    let run = |op, value| {
        let value = Datum::new(value, public.clone());
        LibraryOp::Bytes(op).run(&[value], None, &public, &mut Fuel::new(1_000))
    };
    let (bytes, hex) = (Value::Bytes(Bytes(vec![0, 255])), Value::Text(text("00ff")));
    for (op, value, expected) in [
        (Profile::BytesFromHex, hex.clone(), Ok(bytes.clone())),
        (Profile::BytesToHex, bytes, Ok(hex)),
        (
            Profile::BytesFromHex,
            Value::Text(text("0")),
            Err(RunFault::FailedAssertion(text(
                "Uint8Array.fromHex expects two hexadecimal digits for each byte",
            ))),
        ),
        (
            Profile::BytesToHex,
            Value::Null,
            Err(RunFault::InvalidValue),
        ),
    ] {
        assert_eq!(run(op, value), expected);
    }
}

#[test]
fn an_unknown_item_decodes_or_gives_the_reason_with_the_label_of_the_text() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let unknown = add_type(&mut plan, TypeDef::Opaque);
    let mut record = |second| {
        let field = |ty| FieldType {
            ty,
            optional: false,
            requires_integrity: None,
        };
        let fields = [(0, field(TEXT)), (1, field(second))].into();
        add_type(&mut plan, TypeDef::Record { fields })
    };
    let cases = [(0, record(NUMBER)), (1, record(TEXT))].into();
    let outcome = add_type(&mut plan, TypeDef::Union { cases });
    let base = plan.constants.len() as u32;
    let shape = |ty| Constant::Json {
        ty,
        shape: JsonShape::Scalar,
    };
    plan.constants.extend([unknown, NUMBER].map(shape));
    let call = |op, argument, shape| Operation::Library {
        op,
        arguments: vec![argument],
        regex: Some(ConstantId(base + shape)),
    };
    let mut reader = |op, shape, ty| {
        let mut body = Body::new(&[TEXT]);
        let item = body.add(call(LibraryOpId::JSON_PARSE, v(0), 0), Some(unknown));
        let read = body.add(call(op, item, shape), Some(ty));
        handler(&mut plan, body.finish(ret(read.0)), &[])
    };
    let decode = reader(LibraryOpId::JSON_DECODE, 1, outcome);
    let write = reader(LibraryOpId::JSON_STRINGIFY, 0, TEXT);
    let secret = fixture.secret.clone();
    let result = |tag, first: &str, second| {
        let datum = |value| Datum::new(value, secret.clone());
        let fields = [(0, datum(Value::Text(text(first)))), (1, datum(second))];
        let payload = datum(Value::Record(fields.into()));
        Value::Union { tag, payload }
    };
    let reason = "decode: expected a number, found a string";
    for (handler, source, expected) in [
        (
            decode,
            " 7.0",
            result(0, "fulfilled", Value::Number(Number::new(7.0))),
        ),
        (
            decode,
            r#""a""#,
            result(1, reason, Value::Text(text("rejected"))),
        ),
        (
            write,
            r#"{"b": 1.0, "a": [ ]}"#,
            Value::Text(text(r#"{"a":[],"b":1}"#)),
        ),
    ] {
        let event = fixture.hidden(Value::Text(text(source)));
        let run = fixture.run(&plan, handler, vec![event], 100_000);
        let found = run.result.unwrap();
        assert_eq!(*found.value, expected);
        assert_eq!(found.label, secret);
    }

    // The reader takes only an unknown value, and it pays for its work.
    let mut body = Body::new(&[TEXT]);
    let read = body.add(call(LibraryOpId::JSON_DECODE, v(0), 1), Some(outcome));
    let wrong = handler(&mut plan, body.finish(ret(read.0)), &[]);
    let event = fixture.hidden(Value::Text(text("7")));
    let run = fixture.run(&plan, wrong, vec![event.clone()], 100_000);
    assert_eq!(run.result.unwrap_err().fault, RunFault::InvalidValue);
    let enough = (0..1_000)
        .find(
            |&fuel| match fixture.run(&plan, decode, vec![event.clone()], fuel).result {
                Ok(_) => true,
                Err(observed) => {
                    assert_eq!(observed.fault, RunFault::FuelExhausted, "{fuel}");
                    false
                }
            },
        )
        .unwrap();
    assert!(enough > 10);
}

#[test]
fn only_a_number_that_is_nan_equals_nothing_also_as_a_case_of_a_union() {
    let fixture = Fixture::new();
    let number = |value: f64| Value::Number(Number::new(value));
    let case = |value| Value::Union {
        tag: 1,
        payload: fixture.public(value),
    };
    for value in [
        number(f64::NAN),
        case(number(f64::NAN)),
        Value::Some(fixture.public(case(number(f64::NAN)))),
    ] {
        assert!(value.is_nan(), "{value:?}");
    }
    for value in [
        number(0.0),
        case(number(0.0)),
        case(Value::Null),
        Value::Null,
    ] {
        assert!(!value.is_nan(), "{value:?}");
    }
}
