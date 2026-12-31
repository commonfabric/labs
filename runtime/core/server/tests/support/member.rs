//! A verified reader and a provider with independent verb IDs and state.

use super::fixture::*;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_store::{
    binding::Store,
    instances::{InterfaceCell, InterfaceRow, Labeled},
    schema::{Value as Stored, key::Kind},
};
use serde_json::json;

const CONTRACT: InterfaceId = InterfaceId(13);
const VERB: VerbId = VerbId(44);
const HANDLE: TypeId = TypeId(9);
const ITEM: TypeId = TypeId(10);
const MEMBERS: TypeId = TypeId(11);
const INPUT: InputId = InputId(9);

fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

pub fn plans() -> [ExecutablePlan; 2] {
    let mut child = fixture();
    child.header.lineage = LineageId([2; 32]);
    let mut parent = fixture();
    for plan in [&mut child, &mut parent] {
        plan.types.extend([
            TypeDef::Reference {
                kind: RefKind::Instance {
                    interface: CONTRACT,
                },
            },
            TypeDef::Row {
                fields: [(KEY, field(INT)), (COUNT, field(HANDLE))].into(),
            },
            TypeDef::Reference {
                kind: RefKind::Members {
                    interface: CONTRACT,
                },
            },
        ]);
    }
    let contract = MinimumInterface {
        inputs: Default::default(),
        outputs: [
            (
                ExportFieldId(0),
                ContractField {
                    name: name("rank"),
                    ty: field(INT),
                },
            ),
            (
                ExportFieldId(1),
                ContractField {
                    name: name("item"),
                    ty: field(HANDLE),
                },
            ),
        ]
        .into(),
        verbs: [(
            VERB,
            ContractVerb {
                name: name("add"),
                argument_row_type: ROW,
                result: UNIT,
                caller_requirements: None,
            },
        )]
        .into(),
        queries: [(
            ExportQueryId(27),
            ContractQuery {
                name: name("UI"),
                parameters: vec![],
                row_type: GROUP,
            },
        )]
        .into(),
        allow_skip: false,
    };
    // The provider reads an installed singleton in addition to the argument.
    let input = InputId(7);
    let mut singleton = child.relations[&REL].clone();
    singleton.row_type = TypeId(child.types.len() as u32);
    child.types.push(child.types[ROW.0 as usize].clone());
    singleton.fields.get_mut(&KEY).unwrap().default = Some(ConstantId(1));
    child.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 23 },
    });
    child.relations.insert(RelationId(1), singleton);
    child.inputs.insert(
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
    child.types[6] = TypeDef::Signature {
        parameters: vec![ROW, INT],
        result: UNIT,
    };
    let f = &mut child.functions[1];
    f.body.parameters.push(INT);
    f.effects.reads.inputs.insert(input);
    f.body.instructions.insert(
        0,
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: KEY.0,
                    value: ValueId(1),
                }],
            },
        ),
    );
    let Operation::RowCreate { record, .. } = &mut f.body.instructions[1].operation else {
        unreachable!()
    };
    *record = ValueId(2);
    let handler = child.handlers.get_mut(&HANDLER).unwrap();
    handler.state.insert(ParameterId(1), input);
    handler.effects = f.effects.clone();
    child.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = f.effects.clone();

    child.interface.provides.insert(CONTRACT, contract.clone());
    child.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: name("UI"),
            row_type: GROUP,
            label: LabelExpr::Dynamic,
            fields: Default::default(),
        },
    );
    parent.interface.requires.insert(CONTRACT, contract);
    parent.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: MEMBERS,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    scan_template(&mut parent, REL, ITEM);
    let query = parent.queries.get_mut(&QueryId(1)).unwrap();
    query.nodes = vec![
        QueryNode {
            row_type: HANDLE,
            operator: Operator::Input {
                input: INPUT,
                arguments: Default::default(),
            },
        },
        QueryNode {
            row_type: ITEM,
            operator: Operator::Members {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: HANDLE,
                },
                interface: CONTRACT,
            },
        },
    ];
    query.inputs = [
        ViewInput::Binding { input: INPUT },
        ViewInput::Members {
            collection: CollectionSource::Binding { input: INPUT },
            interface: CONTRACT,
        },
    ]
    .into();
    query.output.node = NodeId(1);
    query.identity = ElementIdentity::Untraced;
    parent.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    let template = parent.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.insert(
        HoleId(0),
        Hole {
            field: COUNT,
            ty: HANDLE,
            sink: SinkClass::ComponentProperty {
                property: "member".into(),
            },
        },
    );
    parent.handlers.get_mut(&HANDLER).unwrap().bound = false;
    template.root = TemplateNode::MemberView {
        member: HoleId(0),
        interface: CONTRACT,
        view: ViewId(27),
    };
    let f = &mut parent.functions[1];
    parent.types[6] = TypeDef::Signature {
        parameters: vec![ITEM],
        result: UNIT,
    };
    f.body.parameters = vec![ITEM];
    f.body.instructions = vec![
        instruction(
            Some(HANDLE),
            Operation::RowGet {
                row: ValueId(0),
                field: COUNT,
            },
        ),
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: 0,
                    value: ValueId(2),
                }],
            },
        ),
        instruction(
            Some(REF),
            Operation::RowCreate {
                relation: REL,
                site: SiteId([3; 32]),
                record: ValueId(3),
            },
        ),
        instruction(
            None,
            Operation::SendMember {
                member: ValueId(1),
                interface: CONTRACT,
                verb: VERB,
                event: ValueId(3),
            },
        ),
    ];
    f.effects.sends.insert(EventTarget::Member {
        interface: CONTRACT,
        verb: VERB,
    });
    let handler = parent.handlers.get_mut(&HANDLER).unwrap();
    handler.argument_row_type = ITEM;
    handler.effects = f.effects.clone();
    let export = parent.interface.verbs.get_mut(&VerbId(0)).unwrap();
    export.argument_row_type = ITEM;
    export.effects = f.effects.clone();
    [parent, child]
}

pub fn install(db: &std::path::Path, child: &ExecutablePlan) -> (Id, serde_json::Value) {
    let hash = executable_hash(child).unwrap();
    let mut store = Store::open(db).unwrap();
    store.prepare_instances().unwrap();
    let provider = store.configured_instance(child.header.lineage).unwrap();
    store
        .write(|w| {
            for n in [10, 11] {
                w.put_interface(
                    Id::from_bytes([8; 32]),
                    Id::from_bytes([n; 32]),
                    &InterfaceRow {
                        instance: *provider.as_bytes(),
                        plan: hash.0,
                        existence: 0,
                        allow_skip: false,
                        fields: [
                            (
                                0,
                                InterfaceCell::Value(Labeled {
                                    label: 0,
                                    value: Stored::Int(n.into()),
                                }),
                            ),
                            (
                                1,
                                InterfaceCell::Value(Labeled {
                                    label: 0,
                                    value: Stored::Ref(*provider.as_bytes()),
                                }),
                            ),
                        ]
                        .into(),
                    },
                    &[(KEY, Kind::Int), (COUNT, Kind::Ref)].into(),
                    &[],
                )?;
            }
            Ok(())
        })
        .unwrap();
    (
        provider,
        json!({"inputs":[[7,1,0]],"members":{"9":{"collection":vec![8;32],"order":0}}}),
    )
}
