//! Determines which stored relations a mounted view and its gestures use.

use super::*;

pub(super) struct Demand {
    pub subscription: BrowserSubscription,
    pub relations: BTreeSet<RelationId>,
}

impl Demand {
    pub fn new(
        plan: &ExecutablePlan,
        subscription: BrowserSubscription,
        policy: &BrowserPolicy,
    ) -> HostResult<Self> {
        let view = plan.views.get(&subscription.view).ok_or("Unknown view")?;
        // Every bound singleton is needed to resolve the browser's input table.
        let mut relations: BTreeSet<_> = policy.inputs.values().map(|f| f.relation).collect();
        let mut inputs = view.inputs.clone();
        let mut templates = view.template.into_iter().collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        while let Some(id) = templates.pop() {
            if !visited.insert(id) {
                continue;
            }
            let template = &plan.templates[&id];
            inputs.extend(plan.views[&template.view].inputs.iter().cloned());
            let mut nodes = vec![&template.root];
            while let Some(node) = nodes.pop() {
                match node {
                    TemplateNode::Fragment { children } => nodes.extend(children),
                    TemplateNode::List { view, item, .. } => {
                        inputs.extend(plan.views[view].inputs.iter().cloned());
                        templates.push(*item);
                    }
                    TemplateNode::Region { arms, default, .. } => {
                        templates.extend(arms.values());
                        templates.extend(default);
                    }
                    TemplateNode::Element {
                        events, children, ..
                    }
                    | TemplateNode::Component {
                        events, children, ..
                    } => {
                        nodes.extend(children);
                        for event in events.values() {
                            let EventBindingTarget::Handler { handler } = event.target else {
                                // A runtime-selected verb may read any installed relation.
                                relations.extend(plan.relations.keys());
                                continue;
                            };
                            let effects = &plan.handlers[&handler].effects;
                            relations.extend(&effects.reads.relations);
                            relations.extend(
                                effects
                                    .reads
                                    .fields
                                    .iter()
                                    .chain(&effects.writes)
                                    .map(|f| f.relation),
                            );
                            relations.extend(&effects.creates);
                            relations.extend(&effects.removes);
                            for q in effects
                                .reads
                                .queries
                                .iter()
                                .copied()
                                .chain(event.lookups.iter().map(|l| l.query))
                            {
                                inputs.extend(plan.queries[&q].inputs.iter().cloned());
                            }
                        }
                    }
                    TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => {
                        relations.extend(plan.relations.keys())
                    }
                    TemplateNode::Text { .. } | TemplateNode::Hole { .. } => {}
                }
            }
        }
        let mut views = BTreeSet::new();
        while let Some(input) = inputs.pop_first() {
            match input {
                ViewInput::Relation { relation }
                | ViewInput::BindingRelation { relation, .. }
                | ViewInput::NextExpiry { relation } => {
                    relations.insert(relation);
                }
                ViewInput::ThroughField { field, target } => {
                    relations.extend([field.relation, target])
                }
                ViewInput::Override { field } => {
                    relations.insert(field.relation);
                }
                ViewInput::View { view } if views.insert(view) => {
                    inputs.extend(plan.views[&view].inputs.iter().cloned())
                }
                ViewInput::Members { .. } => relations.extend(plan.relations.keys()),
                _ => {}
            }
        }
        include_targets(plan, &mut relations);
        Ok(Self {
            subscription,
            relations,
        })
    }
}

// Row references can be nested in a compound value. Their targets must arrive
// in the same checked image even when the query never follows the reference.
pub(super) fn include_targets(plan: &ExecutablePlan, relations: &mut BTreeSet<RelationId>) {
    let fields = |id: &RelationId| plan.relations[id].fields.values().map(|f| f.ty.ty);
    let mut work = relations.iter().flat_map(fields).collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    while let Some(ty) = work.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match &plan.types[ty.0 as usize] {
            TypeDef::Optional { value } | TypeDef::Array { element: value } => work.push(*value),
            TypeDef::Union { cases } => work.extend(cases.values()),
            TypeDef::Record { fields } => work.extend(fields.values().map(|f| f.ty)),
            TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. },
            } => {
                for (&id, relation) in &plan.relations {
                    if relation.row_type == *row_type && relations.insert(id) {
                        work.extend(fields(&id));
                    }
                }
            }
            _ => {}
        }
    }
}
