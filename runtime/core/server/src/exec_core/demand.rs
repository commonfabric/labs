//! Determines which stored relations a mounted view and its gestures use.

use super::*;

pub(super) struct Demand {
    pub subscription: BrowserSubscription,
    pub relations: BTreeSet<RelationId>,
    pub targets: BTreeSet<RelationId>,
    pub mounted: BTreeSet<ViewId>,
    pub slots: BTreeSet<views::Slot>,
    pub remote: BTreeSet<ViewId>,
    pub controls: BTreeMap<FieldUse, (u64, views::Field)>,
    pub position: commonfabric_core_kernel::MemoPosition,
    pub cache: commonfabric_core_exec::demand::Views<
        Result<views::Output, commonfabric_core_exec::Refusal>,
    >,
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
        let mut slots = BTreeSet::from([(subscription.view, 0)]);
        let mut mounted = BTreeSet::from([subscription.view]);
        let mut inputs = BTreeSet::new();
        let mut templates = view.template.into_iter().collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        while let Some(id) = templates.pop() {
            if !visited.insert(id) {
                continue;
            }
            let template = &plan.templates[&id];

            let mut nodes = vec![&template.root];
            while let Some(node) = nodes.pop() {
                match node {
                    TemplateNode::Fragment { children } => nodes.extend(children),
                    TemplateNode::List {
                        view, item, window, ..
                    } => {
                        slots.insert((*view, checked(views::window_id(plan, window))?));
                        mounted.insert(*view);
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
                            if event.prediction == Prediction::ConfirmedOnly {
                                continue;
                            }
                            let EventBindingTarget::Handler { handler } = event.target else {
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
                    TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => {}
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

                _ => {}
            }
        }
        let mut targets = relations.clone();
        include_targets(plan, &mut targets);
        targets.retain(|r| !relations.contains(r));
        let remote: BTreeSet<_> = mounted
            .iter()
            .copied()
            .filter(|id| {
                let view = &plan.views[id];
                view.inputs.iter().any(|i| match i {
                    ViewInput::Relation { relation }
                    | ViewInput::BindingRelation { relation, .. }
                    | ViewInput::NextExpiry { relation } => !relations.contains(relation),
                    ViewInput::ThroughField { field, target } => {
                        !relations.contains(&field.relation) || !relations.contains(target)
                    }
                    ViewInput::View { .. } | ViewInput::Members { .. } => true,
                    _ => false,
                }) || plan.queries[&view.query].nodes.iter().any(|n| {
                    matches!(
                        n.operator,
                        Operator::TextSearch { .. }
                            | Operator::IndexedSearch { .. }
                            | Operator::RecomputedSearch { .. }
                    )
                })
            })
            .collect();
        slots.retain(|(id, _)| remote.contains(id));
        Ok(Self {
            slots,
            mounted,
            targets,
            remote,
            controls: Default::default(),
            position: policy.position,
            cache: commonfabric_core_exec::demand::Views::new(0, 0),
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

impl Demand {
    /// Follow only references reachable from the local handler image.
    /// Merely declaring a reference does not subscribe to every target.
    pub fn support(
        &self,
        root: &image::Root,
        plan: &ExecutablePlan,
        actor: PrincipalId,
        rows: &[ConfirmedRow],
    ) -> HostResult<Vec<ConfirmedRow>> {
        fn collect(value: &Stored, ids: &mut BTreeSet<[u8; 32]>) {
            match value {
                Stored::Ref(id) => {
                    ids.insert(*id);
                }
                Stored::Array(items) => {
                    for item in items.iter().flatten() {
                        collect(item, ids)
                    }
                }
                Stored::Record(fields) => {
                    for item in fields.values() {
                        collect(item, ids)
                    }
                }
                Stored::Union(_, Some(item)) => collect(item, ids),
                _ => {}
            }
        }
        if self.targets.is_empty() {
            return Ok(vec![]);
        }
        let mut pending = BTreeSet::new();
        for row in rows {
            for value in row.row.fields.values() {
                collect(value, &mut pending)
            }
        }
        let mut seen = rows.iter().map(|row| row.row.id).collect::<BTreeSet<_>>();
        let mut result = Vec::new();
        while let Some(id) = pending.pop_first() {
            if !seen.insert(id) {
                continue;
            }
            for &relation in &self.targets {
                let source = root
                    .relation(key(plan, relation))
                    .ok_or("Missing support relation")?;
                if let Some(row) = source.slot(&id).and_then(|slot| source.row(slot))
                    && visible(plan, relation, &row, actor)
                {
                    for value in row.fields.values() {
                        collect(value, &mut pending)
                    }
                    result.push(ConfirmedRow { relation, row });
                    break;
                }
            }
        }
        Ok(result)
    }
}
