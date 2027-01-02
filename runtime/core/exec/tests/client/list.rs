//! Shared per-row applications for native browser tests and checked Chrome deliveries.

use crate::fixture::*;
use commonfabric_core_exec::client::*;
use commonfabric_core_ir::plan::*;

fn parent(hash: PlanHash) -> ExecutablePlan {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let item = TemplateId(1);
    let sub_plan = SubPlanUseId(0);
    plan.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            target: SubPlanTarget::Plan { hash },
            mode: SubPlanMode::PerRow { query: QueryId(1) },
            bindings: Default::default(),
            site: SiteId([3; 32]),
        },
    );
    plan.templates.insert(
        item,
        TemplateDef {
            view: VIEW,
            root: TemplateNode::Application {
                sub_plan,
                bindings: Default::default(),
            },
            holes: Default::default(),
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

fn counter() -> ExecutablePlan {
    let mut plan = fixture();
    plan.header.lineage = LineageId([1; 32]);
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
            value: "red".into(),
        },
    );
    plan
}

fn item(kind: u8, index: u64) -> ConfirmedRow {
    let mut row = confirmed(kind, 1);
    row.row.occurrence = Some(index.to_be_bytes().to_vec());
    row
}

/// Installs the dependencies of a fixture in the order it supplies them.
pub fn imports(first: &First) -> Vec<commonfabric_core_verify::InstalledPlan> {
    let mut imports = Vec::new();
    for entry in first.plans.iter().skip(1) {
        let loaded = commonfabric_core_verify::InstalledPlan::install_with_imports(
            &entry.bytes,
            entry.hash,
            &imports.iter().collect::<Vec<_>>(),
        )
        .unwrap();
        imports.push(loaded);
    }
    imports
}

pub fn list() -> (ExecutablePlan, First) {
    let mut child = counter();
    let nested = child.clone();
    let hash = executable_hash(&nested).unwrap();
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
    let plan = parent(executable_hash(&child).unwrap());
    let mut first = baseline(&plan);
    first.rows.clear();
    for p in [nested, child] {
        first.plans.push(PlanBytes {
            hash: executable_hash(&p).unwrap(),
            bytes: encode_executable(&p).unwrap(),
        });
    }
    first.rows.extend([item(1, 1), item(2, 2)]);
    (plan, first)
}

pub fn reorder(policy: BrowserPolicy, sequence: u64) -> Frame {
    let plans = vec![];
    let edit = if sequence == 4 {
        RowEdit::Put(Box::new(item(4, 4)))
    } else if sequence == 2 {
        RowEdit::Put(Box::new(item(2, 0)))
    } else {
        RowEdit::Remove {
            relation: REL,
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
