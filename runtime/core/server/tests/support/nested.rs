//! A list whose item sorts before the entry view in the executable.

use super::fixture;
use commonfabric_core_ir::plan::*;

pub fn plan() -> ExecutablePlan {
    let mut plan = fixture::fixture();
    let item = ViewId(1);
    let root = ViewId(99);
    let view = plan.views.remove(&fixture::VIEW).unwrap();
    plan.templates.get_mut(&TemplateId(0)).unwrap().view = item;
    plan.views.insert(item, view.clone());
    plan.views.insert(
        root,
        ViewDef {
            template: Some(TemplateId(1)),
            ..view
        },
    );
    plan.templates.insert(
        TemplateId(1),
        TemplateDef {
            view: root,
            holes: Default::default(),
            root: TemplateNode::Fragment {
                children: vec![TemplateNode::List {
                    view: item,
                    item: TemplateId(0),
                    key: plan.queries[&fixture::QUERY].identity.clone(),
                    window: Window {
                        order: vec![OrderKey {
                            column: OrderColumn::RowIdentity,
                            direction: Direction::Ascending,
                        }],
                        anchor: WindowAnchor::Start,
                        direction: Direction::Ascending,
                        offset: None,
                        count: QueryArgument::Constant { id: ConstantId(0) },
                    },
                }],
            },
        },
    );
    plan
}
