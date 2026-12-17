//! Determines which stored relations a mounted view and its gestures use.

use super::*;

pub(super) struct Demand {
    pub subscription: BrowserSubscription,
    pub request_id: u32,
    pub caller_digest: Option<[u8; 32]>,
    pub relations: BTreeSet<RelationId>,
    pub targets: BTreeSet<RelationId>,
    pub mounted: BTreeSet<ViewId>,
    pub children: BTreeSet<PlanHash>,
    // Dynamic providers in the last successfully released projection.
    pub applied: BTreeMap<Id, PlanHash>,
    pub member_interfaces: BTreeSet<InterfaceId>,
    pub slots: BTreeSet<views::Slot>,
    pub session_editors: BTreeMap<ViewId, BTreeMap<FieldId, FieldUse>>,
    pub text_properties: BTreeMap<ViewId, BTreeMap<FieldId, SinkClass>>,
    pub remote: BTreeSet<ViewId>,
    pub controls: BTreeMap<FieldUse, (u64, views::Field)>,
    pub position: commonfabric_core_kernel::MemoPosition,
    pub viewer_role: Option<Role>,
    pub role_revision: u64,
    pub links: links::LinkWindow,
    pub bindings: commonfabric_core_exec::eval::invalidation::Bindings,
    pub wishes: BTreeSet<InputId>,
    pub predicted: BTreeSet<(RelationId, [u8; 32])>,
    pub targets_read: BTreeSet<Target>,
    pub cache: commonfabric_core_exec::demand::Views<
        Result<views::Output, commonfabric_core_exec::Refusal>,
    >,
}

impl Demand {
    pub fn new(
        assets: &PlanAssets,
        plan: &ExecutablePlan,
        subscription: BrowserSubscription,
        policy: &BrowserPolicy,
    ) -> HostResult<Self> {
        let view = plan.views.get(&subscription.view).ok_or("Unknown view")?;
        // Every bound singleton is needed to resolve the browser's input table.
        let relations: BTreeSet<_> = policy.inputs.values().map(|f| f.relation).collect();
        let mut slots = BTreeSet::from([(subscription.view, 0)]);
        let mut mounted = BTreeSet::from([subscription.view]);
        let mut member_interfaces = BTreeSet::new();
        let mut session_editors = BTreeMap::<ViewId, BTreeMap<FieldId, FieldUse>>::new();
        let mut text_properties = BTreeMap::<ViewId, BTreeMap<FieldId, SinkClass>>::new();
        let verified = assets
            .root(subscription.plan)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let mut children_plans = BTreeSet::new();
        let mut templates = view.template.into_iter().collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        while let Some(id) = templates.pop() {
            if !visited.insert(id) {
                continue;
            }
            let template = &plan.templates[&id];

            // An ordinary property can refuse text that the viewer may read.
            // Send a checked projection so a local query cannot refill the hole.
            for (&hole_id, hole) in &template.holes {
                if let Some(editor) = verified.text_editor(id, hole_id) {
                    if let Some(field) = policy.inputs.get(&editor.input)
                        && plan.relations[&field.relation].scope == Scope::PerSession
                        && field.field == editor.field
                    {
                        session_editors
                            .entry(template.view)
                            .or_default()
                            .insert(hole.field, field.clone());
                    }
                    continue;
                }
                if let SinkClass::ComponentProperty { property } = &hole.sink
                    && property.index_key() == b"value"
                {
                    let mut ty = hole.ty;
                    while let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
                        ty = value;
                    }
                    if matches!(plan.types[ty.0 as usize], TypeDef::String) {
                        text_properties
                            .entry(template.view)
                            .or_default()
                            .insert(hole.field, hole.sink.clone());
                    }
                }
            }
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
                    TemplateNode::Element { children, .. }
                    | TemplateNode::Component { children, .. } => nodes.extend(children),
                    TemplateNode::Application { sub_plan, bindings } => {
                        let sub = &plan.sub_plans[sub_plan];
                        if plan.interface.ref_sites.contains_key(sub_plan) {
                            children_plans.extend(plan.sub_plans.values().filter_map(|s| {
                                match s.target {
                                    SubPlanTarget::Plan { hash } => Some(hash),
                                    _ => None,
                                }
                            }));
                        } else {
                            children_plans.insert(match sub.target {
                                SubPlanTarget::Plan { hash } => hash,
                                SubPlanTarget::Reference { interface } => {
                                    assets.provider(interface).ok_or("Unresolved application")?
                                }
                            });
                        }
                        for binding in sub.bindings.values().chain(bindings.values()) {
                            if let Binding::Output { view, .. } = binding
                                && plan.views.contains_key(view)
                            {
                                mounted.insert(*view);
                            }
                        }
                    }
                    TemplateNode::MemberView { interface, .. } => {
                        member_interfaces.insert(*interface);
                    }
                    TemplateNode::Guest { .. }
                    | TemplateNode::Text { .. }
                    | TemplateNode::Hole { .. } => {}
                }
            }
        }
        // A child has its own view and template IDs. Resolve its imports
        // without adding its slots to the parent's view namespace.
        let mut pending = children_plans.iter().copied().collect::<Vec<_>>();
        while let Some(hash) = pending.pop() {
            let child = assets
                .entries
                .get(&hash)
                .ok_or("Missing child plan")?
                .installed
                .verified()
                .executable();
            for sub in child.sub_plans.values() {
                let dependency = match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { interface } => assets.provider(interface),
                };
                if let Some(dependency) = dependency
                    && children_plans.insert(dependency)
                {
                    pending.push(dependency);
                }
            }
        }
        // The evaluator owns collection windows. A handler's effect set
        // describes potential work, never a license to send a collection.
        let mut targets = relations.clone();
        include_targets(plan, &mut targets);
        targets.retain(|r| !relations.contains(r));
        let mut remote: BTreeSet<_> = mounted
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
                    ViewInput::Binding { input } => {
                        plan.inputs[input].wish.is_some() && !policy.inputs.contains_key(input)
                    }
                    ViewInput::View { .. } | ViewInput::Members { .. } => true,
                    _ => false,
                }) || plan.queries[&view.query].nodes.iter().any(|n| {
                    matches!(
                        n.operator,
                        Operator::PerRow { .. }
                            | Operator::PerRowRef { .. }
                            | Operator::Members { .. }
                            | Operator::Input { .. }
                            | Operator::TextSearch { .. }
                            | Operator::IndexedSearch { .. }
                            | Operator::RecomputedSearch { .. }
                    )
                })
            })
            .collect();
        remote.extend(text_properties.keys());
        remote.extend(
            plan.templates
                .values()
                .filter(|t| {
                    mounted.contains(&t.view)
                        && t.holes.values().any(|h| {
                            matches!(
                                h.sink,
                                SinkClass::InsideLink
                                    | SinkClass::OutsideLink
                                    | SinkClass::Title
                                    | SinkClass::BlobSource
                            )
                        })
                })
                .map(|t| t.view),
        );
        if mounted
            .iter()
            .any(|v| plan.interface.text_editors.contains_key(v))
        {
            // All readers of the editor's column evaluate against the full
            // server image. The browser receives that column as version steps.
            remote.extend(&mounted);
        }
        let wishes = dependencies(
            plan,
            mounted
                .iter()
                .flat_map(|v| plan.views[v].inputs.iter().cloned()),
        )
        .into_iter()
        .filter_map(|it| match it {
            ViewInput::Binding { input }
            | ViewInput::BindingRelation { input, .. }
            | ViewInput::MirrorPosition { input }
                if plan.inputs[&input].wish.is_some() =>
            {
                Some(input)
            }
            _ => None,
        })
        .collect();
        slots.retain(|(id, _)| remote.contains(id));
        Ok(Self {
            wishes,
            predicted: Default::default(),
            children: children_plans,
            applied: BTreeMap::new(),
            member_interfaces,
            slots,
            mounted,
            targets,
            session_editors,
            text_properties,
            remote,
            controls: Default::default(),
            position: policy.position,
            viewer_role: policy.viewer_role,
            role_revision: 0,
            links: Default::default(),
            bindings: Default::default(),
            targets_read: Default::default(),
            cache: commonfabric_core_exec::demand::Views::new(0, 0),
            caller_digest: None,
            subscription,
            request_id: 0,
            relations,
        })
    }
}

// Row references can be nested in a compound value. Their targets must arrive
// in the same checked image even when the query never follows the reference.
pub(crate) fn include_targets(plan: &ExecutablePlan, relations: &mut BTreeSet<RelationId>) {
    let fields = |id: &RelationId| plan.relations[id].fields.values().map(|f| f.ty.ty);
    let work = relations.iter().flat_map(fields).collect::<Vec<_>>();
    if include_type_targets(plan, work, relations).is_none() {
        relations.extend(plan.relations.keys().copied());
    }
}

/// Adds the relations whose rows a value of one of `work`'s types can
/// reference, and the relations those rows can reference in turn.
pub(crate) fn include_type_targets(
    plan: &ExecutablePlan,
    mut work: Vec<TypeId>,
    relations: &mut BTreeSet<RelationId>,
) -> Option<()> {
    let fields = |id: &RelationId| plan.relations[id].fields.values().map(|f| f.ty.ty);
    let mut seen = BTreeSet::new();
    while let Some(ty) = work.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match plan.types.get(ty.0 as usize)? {
            TypeDef::Optional { value }
            | TypeDef::Available { value }
            | TypeDef::Set { element: value }
            | TypeDef::Array { element: value } => work.push(*value),
            TypeDef::Map { key, value } => work.extend([*key, *value]),
            TypeDef::Row { fields } => work.extend(fields.values().map(|f| f.ty)),
            TypeDef::Union { cases } => work.extend(cases.values()),
            TypeDef::Record { fields } => work.extend(fields.values().map(|f| f.ty)),
            TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. },
            } => {
                let mut found = false;
                for (&id, relation) in &plan.relations {
                    if relation.row_type == *row_type {
                        found = true;
                        if relations.insert(id) {
                            work.extend(fields(&id));
                        }
                    }
                }
                if !found {
                    return None;
                }
            }
            TypeDef::Reference {
                kind:
                    RefKind::Collection { .. }
                    | RefKind::Output { .. }
                    | RefKind::Query { .. }
                    | RefKind::Members { .. }
                    | RefKind::PerRowRef { .. }
                    | RefKind::PatternRef { .. }
                    | RefKind::Verb { .. }
                    | RefKind::Instance { .. },
            } => {}
            TypeDef::FunctionLocal { .. } | TypeDef::Signature { .. } => return None,
            TypeDef::Unit
            | TypeDef::Bool
            | TypeDef::Number
            | TypeDef::Int
            | TypeDef::Decimal { .. }
            | TypeDef::String
            | TypeDef::Bytes
            | TypeDef::Principal
            | TypeDef::Time
            | TypeDef::Date
            | TypeDef::Opaque
            | TypeDef::Enum { .. }
            | TypeDef::UnavailableReason
            | TypeDef::Vector { .. }
            | TypeDef::Blob => {}
        }
    }
    Some(())
}

impl Demand {
    /// Direct scan windows preserve storage identities. Pin only those
    /// rows, then pass them through the ordinary recipient clearance check.
    /// A projection that withheld a field must not leak it via prediction.
    pub(super) fn prediction(
        &self,
        store: &Store,
        root: &image::Root,
        plan: &ExecutablePlan,
        principal: PrincipalId,
        projected: &views::Image,
    ) -> HostResult<Vec<ConfirmedRow>> {
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        store.read(|snapshot| {
            for (&(view, _), output) in projected {
                let Some(def) = plan.views.get(&view) else {
                    continue;
                };
                let query = &plan.queries[&def.query];
                let [scan, rest @ ..] = query.nodes.as_slice() else {
                    continue;
                };
                let Operator::Scan { relation } = scan.operator else {
                    continue;
                };
                if self.relations.contains(&relation)
                    || self.targets.contains(&relation)
                    || !plan.templates.values().any(|t| t.view == view)
                    || !rest
                        .iter()
                        .all(|n| matches!(n.operator, Operator::Window { .. }))
                    || (rest.is_empty() && self.subscription.window.count.is_none())
                    || plan.relations[&relation].row_type != def.row_type
                {
                    continue;
                }
                let k = key(plan, relation);
                for shown in &output.rows {
                    let id = *shown.id.as_bytes();
                    if !seen.insert((relation, id)) {
                        continue;
                    }
                    let current = match root.relation(k) {
                        Some(source) => {
                            source.slot(&id).and_then(|slot| source.unindexed_row(slot))
                        }
                        None => snapshot.get(k, &id)?.map(image::Row::from),
                    };
                    let Some(row) = current else { continue };
                    if !visible(plan, relation, &row, principal)
                        || row.labels.declared != 0
                        || row.labels.integrity != 0
                        || row.labels.link != 0
                        || !row.reference_labels.is_empty()
                    {
                        continue;
                    }
                    let released = row.fields.iter().all(|(field, value)| {
                        let delivered = shown.fields.get(field).and_then(|f| f.value.as_ref());
                        if delivered == Some(value) {
                            return true;
                        }
                        // Link release replaces an admitted destination with an
                        // opaque address. A refusal always has an empty payload.
                        matches!(delivered, Some(Stored::Opaque(bytes)) if !bytes.is_empty())
                            && plan
                                .templates
                                .values()
                                .filter(|t| t.view == view)
                                .flat_map(|t| t.holes.values())
                                .any(|h| {
                                    h.field.0 == *field
                                        && matches!(
                                            h.sink,
                                            SinkClass::InsideLink | SinkClass::OutsideLink
                                        )
                                })
                    });
                    if released {
                        rows.push(confirmed_row(relation, row));
                    }
                }
            }
            Ok(())
        })?;
        Ok(rows)
    }

    /// Follow only references reachable from the local handler image.
    /// Merely declaring a reference does not subscribe to every target.
    pub fn support(
        &self,
        root: &image::Root,
        plan: &ExecutablePlan,
        actor: PrincipalId,
        rows: &[ConfirmedRow],
    ) -> HostResult<Vec<ConfirmedRow>> {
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
        let mut remaining = 1024usize;
        while let Some(id) = pending.pop_first() {
            if !seen.insert(id) {
                continue;
            }
            for &relation in &self.targets {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or("Support lookup limit exceeded")?;
                let source = root
                    .relation(key(plan, relation))
                    .ok_or("Missing support relation")?;
                if let Some(row) = source.slot(&id).and_then(|slot| source.row(slot))
                    && visible(plan, relation, &row, actor)
                {
                    for value in row.fields.values() {
                        collect(value, &mut pending)
                    }
                    result.push(confirmed_row(relation, row));
                    break;
                }
            }
        }
        Ok(result)
    }
}

/// Resolves transitive query dependencies from verified input summaries.
pub(crate) fn collections(
    plan: &ExecutablePlan,
    inputs: impl IntoIterator<Item = ViewInput>,
) -> BTreeSet<RelationId> {
    let mut relations = BTreeSet::new();
    for input in dependencies(plan, inputs) {
        match input {
            ViewInput::Relation { relation }
            | ViewInput::BindingRelation { relation, .. }
            | ViewInput::NextExpiry { relation }
            | ViewInput::Members {
                collection: CollectionSource::Relation { relation },
                ..
            } => {
                relations.insert(relation);
            }
            ViewInput::ThroughField { field, target } => relations.extend([field.relation, target]),
            ViewInput::Override { field } => {
                relations.insert(field.relation);
            }
            _ => {}
        }
    }
    relations
}

/// A nested view carries its own wish and clock dependencies. Its consumer
/// must advance on changes to those inputs even without a local batch.
pub(super) fn dependencies(
    plan: &ExecutablePlan,
    inputs: impl IntoIterator<Item = ViewInput>,
) -> BTreeSet<ViewInput> {
    let mut pending = inputs.into_iter().collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    while let Some(input) = pending.pop() {
        if !visited.insert(input.clone()) {
            continue;
        }
        match input {
            ViewInput::View { view } => pending.extend(plan.views[&view].inputs.iter().cloned()),
            ViewInput::Members {
                collection: CollectionSource::Query { query },
                ..
            } => pending.extend(plan.queries[&query].inputs.iter().cloned()),
            _ => {}
        }
    }
    visited
}

pub(super) fn collect(value: &Stored, ids: &mut BTreeSet<[u8; 32]>) {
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
