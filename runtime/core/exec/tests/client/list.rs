//! Shared member list for native browser tests and checked Chrome deliveries.

use crate::fixture::*;
use commonfabric_core_exec::client::*;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_store::schema::Value;

const CONTRACT: InterfaceId = InterfaceId(4);
const MEMBER: TypeId = TypeId(9);
const ITEMS: RelationId = RelationId(1);
const ITEM: TypeId = TypeId(10);
const TEXT: TypeId = TypeId(11);

fn name(value: &str) -> ExportName {
    ExportName {
        current: value.into(),
        former: Default::default(),
    }
}

fn contract() -> MinimumInterface {
    MinimumInterface {
        inputs: Default::default(),
        outputs: [(
            ExportFieldId(1),
            ContractField {
                name: name("title"),
                ty: field(TEXT),
            },
        )]
        .into(),
        queries: [(
            ExportQueryId(VIEW.0),
            ContractQuery {
                name: name("UI"),
                parameters: vec![],
                row_type: GROUP,
            },
        )]
        .into(),
        verbs: Default::default(),
        allow_skip: false,
    }
}

fn parent() -> ExecutablePlan {
    let mut plan = fixture();
    plan.interface.requires.insert(CONTRACT, contract());
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::Instance {
                interface: CONTRACT,
            },
        },
        TypeDef::Row {
            fields: [(KEY, field(MEMBER)), (COUNT, field(TEXT))].into(),
        },
        TypeDef::String,
    ]);
    let mut items = plan.relations[&REL].clone();
    items.row_type = ITEM;
    items.fields.get_mut(&KEY).unwrap().ty = field(MEMBER);
    let mut title = items.fields[&KEY].clone();
    title.ty = field(TEXT);
    items.fields.insert(COUNT, title);
    plan.relations.insert(ITEMS, items);
    scan_template(&mut plan, ITEMS, ITEM);
    let item = TemplateId(1);
    plan.templates.insert(
        item,
        TemplateDef {
            view: VIEW,
            root: TemplateNode::MemberView {
                member: HoleId(0),
                interface: CONTRACT,
                view: VIEW,
            },
            holes: [(
                HoleId(0),
                Hole {
                    field: KEY,
                    ty: MEMBER,
                    sink: SinkClass::Text,
                },
            )]
            .into(),
        },
    );
    let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    root.root = TemplateNode::List {
        view: VIEW,
        item,
        key: ElementIdentity::Input { from: NodeId(0) },
        window: Window {
            order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                .map(|column| OrderKey {
                    column,
                    direction: Direction::Ascending,
                })
                .into(),
            anchor: WindowAnchor::Start,
            direction: Direction::Ascending,
            offset: None,
            count: QueryArgument::Constant { id: ConstantId(0) },
        },
    };
    plan
}

fn provider(kind: u8) -> ExecutablePlan {
    let mut plan = fixture();
    plan.header.lineage = LineageId([kind; 32]);
    plan.types
        .extend([TypeDef::Int, TypeDef::Bool, TypeDef::String]);
    plan.interface.provides.insert(CONTRACT, contract());
    if kind != 3 {
        plan.interface.outputs.insert(
            VIEW,
            ExportOutput {
                name: name("UI"),
                row_type: GROUP,
                label: LabelExpr::Dynamic,
                fields: Default::default(),
            },
        );
    }
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let TemplateNode::Element {
        children, events, ..
    } = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    events.values_mut().next().unwrap().prediction = Prediction::SessionLocal;
    children.insert(
        0,
        TemplateNode::Text {
            value: match kind {
                1 => "red",
                4 => "green",
                _ => "blue",
            }
            .into(),
        },
    );
    plan
}

fn item(kind: u8, index: u64) -> ConfirmedRow {
    let mut row = confirmed(kind, 1);
    row.relation = ITEMS;
    row.row.occurrence = Some(index.to_be_bytes().to_vec());
    row.row.fields = [
        (KEY.0, Value::Ref([kind + 10; 32])),
        (COUNT.0, Value::text(&"plain <b>title</b>".into())),
    ]
    .into();
    row
}

pub fn list() -> (ExecutablePlan, First) {
    let plan = parent();
    let mut first = baseline(&plan);
    first.rows.clear();
    for kind in 1..=3 {
        let mut child = provider(kind);
        if kind == 1 {
            let nested = provider(1);
            let hash = executable_hash(&nested).unwrap();
            first.plans.push(PlanBytes {
                hash,
                bytes: encode_executable(&nested).unwrap(),
            });
            child.header.lineage = LineageId([5; 32]);
            let sub_plan = SubPlanUseId(0);
            child.sub_plans.insert(
                sub_plan,
                SubPlanUse {
                    target: SubPlanTarget::Plan { hash },
                    mode: SubPlanMode::Once,
                    bindings: Default::default(),
                    site: SiteId([5; 32]),
                },
            );
            let root = child.templates.get_mut(&TemplateId(0)).unwrap();
            root.holes.clear();
            child.handlers.get_mut(&HANDLER).unwrap().bound = false;
            root.root = TemplateNode::Application {
                sub_plan,
                bindings: Default::default(),
            };
        }
        let hash = executable_hash(&child).unwrap();
        first
            .policy
            .members
            .insert(Id::from_bytes([kind + 10; 32]), hash);
        first.plans.push(PlanBytes {
            hash,
            bytes: encode_executable(&child).unwrap(),
        });
        first.rows.push(item(kind, u64::from(kind)));
    }
    (plan, first)
}

pub fn reorder(mut policy: BrowserPolicy, sequence: u64) -> Frame {
    let mut plans = vec![];
    let edit = if sequence == 4 {
        let provider = provider(4);
        let hash = executable_hash(&provider).unwrap();
        plans.push(PlanBytes {
            hash,
            bytes: encode_executable(&provider).unwrap(),
        });
        policy.members.insert(Id::from_bytes([14; 32]), hash);
        RowEdit::Put(Box::new(item(4, 4)))
    } else if sequence == 2 {
        RowEdit::Put(Box::new(item(2, 0)))
    } else {
        RowEdit::Remove {
            relation: ITEMS,
            id: [1; 32],
        }
    };
    Frame {
        sequence,
        plans,
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            subscription: 1,
            window: None,
            request_id: None,
            policy: Some(policy),
            space_position: sequence,
            user_position: None,
            edits: vec![edit],
        }],
    }
}
