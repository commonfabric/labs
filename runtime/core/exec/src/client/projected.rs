//! Composes checked provider windows with the same renderer and gesture
//! bindings as a top-level subscription. Mount identity includes the parent
//! slot, so repeated occurrences of one instance keep separate DOM nodes.

use std::cell::OnceCell;

use super::*;
use crate::{
    Reference, Row, VerifiedPlan, cfc,
    render::{ChildKey, Command, Parent, SlotRef, replaced},
};

#[cfg(not(target_arch = "wasm32"))]
fn scalar(value: &Datum) -> bool {
    match &*value.value {
        Value::Text(text) => text.index_key().len() <= 4096,
        Value::Bool(_) => true,
        _ => false,
    }
}

/// Accepts one closed scalar projection. Every parameter comes from the
/// checked parent row. In particular, a pure function may still read time,
/// a relation or a provider, so purity alone cannot establish reuse.
#[cfg(not(target_arch = "wasm32"))]
pub fn leaf_input(
    eval: &Evaluator,
    view: ViewId,
    labels: &LabelDictionary,
) -> Option<views::Field> {
    use commonfabric_core_oplib::profile::BootstrapLibraryOp;
    let plan = eval.plan();
    let id = plan.views[&view].query;
    let query = &plan.queries[&id];
    let [node] = query.nodes.as_slice() else {
        return None;
    };
    let Operator::ApplyWithArguments {
        function,
        sources,
        arguments,
        ..
    } = &node.operator
    else {
        return None;
    };
    let f = &plan.functions[function.0 as usize];
    let closed = plan.views.len() == 1
        && plan.queries.len() == 1
        && plan.sub_plans.is_empty()
        && matches!(plan.views[&view].label, LabelExpr::Dynamic)
        && !plan.templates.values().any(|t| {
            !sites(&t.root).is_empty()
                || t.holes
                    .values()
                    .any(|hole| matches!(hole.sink, SinkClass::Trusted { .. }))
        })
        && sources.is_empty()
        && query.guards.is_empty()
        && query.parameters.len() == 1
        && eval.world.query_parameters.len() == 1
        && eval.world.reasons.is_empty()
        && matches!(query.parameters[0].source, ParameterSource::Input { input }
            if plan.inputs[&input].requires_integrity.is_none() && plan.inputs[&input].wish.is_none())
        && arguments
            .iter()
            .all(|a| matches!(a, QueryArgument::Parameter { .. }))
        && eval
            .world
            .query_parameters
            .values()
            .all(|v| match &*v.value {
                Value::Record(fields) => fields.len() <= 16 && fields.values().all(scalar),
                _ => scalar(v),
            })
        && f.kind == FunctionKind::Pure
        && f.effects == EffectSummary::default()
        && !f.body.contains_op(|op| {
            !matches!(
                op,
                Operation::Constant { .. }
                    | Operation::RecordGet { .. }
                    | Operation::RecordNew { .. }
                    | Operation::ArrayNew { .. }
                    | Operation::BoolEq { .. }
                    | Operation::Not { .. }
                    | Operation::If { .. }
            ) && !matches!(op, Operation::Library {op,..} if [
            BootstrapLibraryOp::StringConcat, BootstrapLibraryOp::StringSlice,
            BootstrapLibraryOp::StringLess, BootstrapLibraryOp::StringGreater,
        ].iter().any(|kind| *kind as u32==op.0))
        });
    if !closed {
        return None;
    }
    let parameter = &query.parameters[0];
    let value = eval.world.query_parameters.get(&(id, parameter.id))?;
    views::Field::pack(
        plan,
        &FieldType {
            ty: parameter.ty,
            optional: false,
            requires_integrity: None,
        },
        value,
        labels,
    )
    .ok()
}

pub(super) fn address(change: &Change) -> Option<InstanceRef> {
    match change {
        Change::Mount { instance, .. } => Some(InstanceRef::Explicit(*instance)),
        Change::SetRegion {
            instance, region, ..
        } => Some(InstanceRef::Region(Box::new(instance.clone()), *region)),
        _ => None,
    }
}

/// An optional projected reference retains its presence label in the row.
pub fn member(value: &Datum) -> Option<Id> {
    match &*value.value {
        Value::Some(inner) => match *inner.value {
            Value::Reference(crate::Reference::Handle(id)) => Some(id),
            _ => None,
        },
        Value::Reference(crate::Reference::Handle(id)) => Some(*id),
        _ => None,
    }
}

/// Read the selected export under the same display ceiling as a text hole.
pub(crate) fn slot_text(
    eval: &Evaluator,
    view: ViewId,
    field: FieldId,
    display: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
) -> Result<Datum, Refusal> {
    let def = &eval.plan().views[&view];
    let output = eval
        .as_view()
        .query(def.query, &[], labels, BUDGET, counters)?;
    let [row] = output.rows.as_slice() else {
        return Err(Refusal::Missing);
    };
    let mut text = row.field(field)?.clone();
    for value in [&output.existence, &row.record.label] {
        text.label = crate::cfc::observe(labels, &text.label, value)?;
    }
    if !matches!(*text.value, Value::Text(_))
        || !crate::cfc::readable(&text, eval.session.clearance(), labels)
            .map_err(|_| Refusal::Refused)?
        || !crate::cfc::sink_allowed(&SinkClass::Text, false, &text, eval.world, display, labels)?
    {
        return Err(Refusal::Refused);
    }
    Ok(text)
}

/// Local verb identity shared by the capture projector and its renderer.
pub fn endpoint(owner: Id, handler: HandlerId, input: InputId) -> Id {
    session_key(*owner.as_bytes(), RelationId(handler.0), input.0).id
}

/// Slots in template order, excluding nested templates, which own their slots.
pub fn sites(root: &TemplateNode) -> Vec<&TemplateNode> {
    let mut pending = vec![root];
    let mut result = vec![];
    while let Some(node) = pending.pop() {
        match node {
            TemplateNode::Fragment { children }
            | TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. } => pending.extend(children.iter().rev()),
            TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => result.push(node),
            _ => {}
        }
    }
    result
}

/// Whether any template hole targets a display destination checked on the server.
pub fn checked_destinations(plan: &ExecutablePlan) -> bool {
    plan.templates
        .values()
        .flat_map(|t| t.holes.values())
        .any(|h| {
            matches!(
                h.sink,
                SinkClass::InsideLink
                    | SinkClass::OutsideLink
                    | SinkClass::Title
                    | SinkClass::BlobSource
            )
        })
}

/// Whether a child plan requires server-side projection rather than browser composition.
pub fn requires_server_projection(plan: &ExecutablePlan) -> bool {
    plan.reads_membership()
        || !plan.interface.opened_handlers.is_empty()
        || checked_destinations(plan)
        || plan.inputs.values().any(|input| {
            matches!(
                plan.types[input.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Verb { .. }
                }
            )
        })
}

/// Returns true when a static child plan owns its own state (for example
/// child-owned `PerUser`/`PerSession` relations or defaulted/scoped inputs)
/// and neither it nor any of its static descendants require server-side
/// projection (membership reads, opened handlers, checked display
/// destinations, verb inputs, wishes, member views, or dynamic reference
/// slots). Such children stay on the browser's local composition path even
/// when sibling or ancestor mounts are server-projected.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn local_child<'a>(
    hash: PlanHash,
    lookup: &dyn Fn(PlanHash) -> Option<&'a ExecutablePlan>,
) -> bool {
    let Some(root) = lookup(hash) else {
        return false;
    };
    let stateful = root.relations.values().any(|r| r.scope != Scope::PerSpace)
        || root.inputs.values().any(|i| {
            i.wish.is_none()
                && (i.default.is_some()
                    || matches!(i.scope, Some(Scope::PerUser | Scope::PerSession)))
        });
    if !stateful {
        return false;
    }
    let mut pending = vec![hash];
    let mut seen = PlanSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(plan) = lookup(id) else {
            return false;
        };
        if requires_server_projection(plan)
            || plan.inputs.values().any(|i| i.wish.is_some())
            || plan.templates.values().any(|t| {
                sites(&t.root)
                    .into_iter()
                    .any(|n| matches!(n, TemplateNode::MemberView { .. }))
            })
            || plan
                .sub_plans
                .values()
                .any(|s| matches!(s.target, SubPlanTarget::Reference { .. }))
        {
            return false;
        }
        for sub in plan.sub_plans.values() {
            if let SubPlanTarget::Plan { hash } = sub.target {
                pending.push(hash);
            }
        }
    }
    true
}

/// Returns true when `plan` directly references at least one static `local_child`.
pub fn has_local_child<'a>(
    plan: &ExecutablePlan,
    lookup: &dyn Fn(PlanHash) -> Option<&'a ExecutablePlan>,
) -> bool {
    plan.sub_plans.values().any(|sub| {
        matches!(
            sub.target,
            SubPlanTarget::Plan { hash } if local_child(hash, lookup)
        )
    })
}

#[cfg(not(target_arch = "wasm32"))]
/// Selects captures only in regions and lists actually mounted by the checked view.
pub fn owners(
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
) -> Result<Vec<(TemplateId, crate::eval::OutputRow)>, Refusal> {
    let delivered = views::restore(eval.plan(), image, labels)?;
    let sub = Subscription {
        plan: request.plan,
        instance: request.instance.clone(),
        view: request.view,
        parameters: request
            .params
            .iter()
            .map(|p| crate::eval::constant_datum(p, &labels.public()))
            .collect(),
        window: Default::default(),
        space: request.space.clone(),
        session: eval.session.clone(),
        display,
    };
    let evaluator = Evaluator {
        delivered: Some((&delivered, &sub.parameters)),
        ..*eval
    };
    let scene = crate::subs::compose(&evaluator, &sub, labels, &mut Default::default(), BUDGET)?;
    scene_owners(eval.plan(), scene)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn scene_owners(
    plan: &ExecutablePlan,
    scene: render::Scene,
) -> Result<Vec<(TemplateId, crate::eval::OutputRow)>, Refusal> {
    let mut result = vec![];
    scene.visit_owners(|template, row| {
        if !plan.interface.reviewed_writers.is_empty()
            || !sites(&plan.templates[&template].root).is_empty()
        {
            result.push((template, row));
        }
    });
    Ok(result)
}

/// The rows of the last delivery, by view query and row.
type Confirmed<'a> = PlanTable<(QueryId, Id), &'a crate::eval::OutputRow>;

// A filtered selector removes its region even though the delivery still
// contains the slots below it. Until the server evaluates a session edit, the
// delivery also contains the slots of the arm that the `confirmed` row
// selects. Regions inherit their row, while lists switch to the rows of their
// own delivered window.
fn hidden_region(
    eval: &Evaluator,
    confirmed: Option<&Confirmed>,
    template: TemplateId,
    row: &crate::eval::OutputRow,
    target: &views::Mount,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
) -> Result<bool, Refusal> {
    let plan = eval.plan();
    let (_, parameters) = eval.delivered.ok_or(Refusal::Missing)?;
    let query = plan.views[&plan.templates[&template].view].query;
    let confirmed = confirmed.and_then(|rows| rows.get(&(query, row.id)));
    let mut outside_window = false;
    let mut pending = vec![(template, row.id == target.row)];
    let mut seen = PlanKeys::new();
    while let Some((id, owns_row)) = pending.pop() {
        if !seen.insert((id, owns_row)) {
            continue;
        }
        let def = &plan.templates[&id];
        let mut nodes = vec![&def.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::Region {
                    selector,
                    arms,
                    default,
                } => {
                    let selected = |row: &crate::eval::OutputRow| {
                        let value = row.fields()?.get(&def.holes[selector].field.0);
                        Ok(value.map(|value| render::selected(value, arms, *default)))
                    };
                    let hidden: Vec<_> = if id != template {
                        arms.values().chain(default).copied().collect()
                    } else if let Some(shown) = selected(row)? {
                        let previous = confirmed.map(|row| selected(row)).transpose()?.flatten();
                        previous
                            .filter(|arm| *arm != shown)
                            .flatten()
                            .into_iter()
                            .collect()
                    } else {
                        arms.values().chain(default).copied().collect()
                    };
                    for arm in hidden {
                        if arm == target.template && owns_row {
                            return Ok(true);
                        }
                        pending.push((arm, owns_row));
                    }
                }
                TemplateNode::List {
                    view, window, item, ..
                } if id != template => {
                    let query = plan.views[view].query;
                    let args = if plan.queries[&query]
                        .parameters
                        .iter()
                        .any(|p| p.source == ParameterSource::Caller)
                    {
                        parameters
                    } else {
                        &[]
                    };
                    let base = eval.delivered_slot(query, 0, args)?;
                    let derived;
                    let output = match eval
                        .delivered_window(query, window, args, labels, BUDGET, counters)?
                    {
                        Some(output) => output,
                        None => {
                            let Some(source) = base else {
                                continue;
                            };
                            derived = eval.window_from_rows(
                                query, window, args, source, labels, BUDGET, counters,
                            )?;
                            &derived
                        }
                    };
                    let owns_row = output.rows.iter().any(|r| r.id == target.row);
                    if *item == target.template {
                        if owns_row {
                            return Ok(true);
                        }
                        outside_window |=
                            base.is_some_and(|b| b.rows.iter().any(|r| r.id == target.row));
                    }
                    if !output.rows.is_empty() {
                        pending.push((*item, owns_row));
                    }
                }
                _ => {}
            }
        }
    }
    if outside_window {
        return Err(Refusal::Refused);
    }
    Ok(false)
}

/// A server-projected mount that hosts at least one browser-composed local child.
pub(super) struct ProjectedHost {
    pub entry: u32,
    pub plan: PlanHash,
    pub instance: Id,
    pub view: ViewId,
    pub image: views::Image,
    pub delivered: views::Delivered,
    pub changes: Vec<Change>,
}

/// Shown where a member cannot be drawn.
const UNAVAILABLE: &str = "This item is not available.";

/// Derives a deterministic instance ID for a mounted sub-plan application
/// that agrees between server projection and browser composition.
pub fn projected_instance(
    root_instance: Id,
    parent_instance: &[u8],
    site: SiteId,
    owner: Option<Id>,
) -> Id {
    slots::application_id(root_instance, parent_instance, site, owner)
}

#[derive(Clone)]
struct Entry {
    id: u32,
    parent: SlotRef,
    instance: Id,
    host_instance: Id,
    plan: PlanHash,
    verbs: PlanTable<InputId, (Id, PlanHash, HandlerId)>,
    session_world: Option<World>,
    server_session_fields: PlanSet<FieldUse>,
}

#[derive(Clone, Default)]
pub(super) struct Windows {
    renderer: BrowserMounts,
    entries: Vec<Entry>,
    addresses: Vec<(u32, InstanceRef)>,
    next: u32,
    texts: Vec<SlotRef>,
}

impl Windows {
    pub(super) fn root(&self, entry: u32) -> Option<&render::Mounted> {
        self.renderer.root(entry)
    }

    pub(super) fn contains_entry(&self, entry: u32) -> bool {
        self.entries.iter().any(|e| e.id == entry)
    }

    pub(super) fn session_world(&self, plan: PlanHash, instance: &[u8]) -> Option<&World> {
        self.entries.iter().find_map(|entry| {
            (entry.plan == plan && entry.host_instance.as_bytes() == instance)
                .then_some(entry.session_world.as_ref())
                .flatten()
        })
    }

    pub(super) fn server_session_fields(
        &self,
        plan: PlanHash,
        instance: &[u8],
    ) -> Option<&PlanSet<FieldUse>> {
        self.entries.iter().find_map(|entry| {
            (entry.plan == plan && entry.host_instance.as_bytes() == instance)
                .then_some(&entry.server_session_fields)
        })
    }

    pub(super) fn session_entries(&self) -> Vec<(PlanHash, Id, World, PlanSet<FieldUse>)> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let world = entry.session_world.as_ref()?;
                (!entry.server_session_fields.is_empty()).then(|| {
                    (
                        entry.plan,
                        entry.host_instance,
                        world.clone(),
                        entry.server_session_fields.clone(),
                    )
                })
            })
            .collect()
    }

    pub(super) fn event(
        &self,
        gesture: &Gesture,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
        id: u32,
    ) -> Option<slots::EventSource> {
        let (key, node) = self.renderer.mounted(&gesture.instance)?;
        let entry = self.entries.iter().find(|e| e.id == key)?;
        let plan = plans.get(&entry.plan)?.verified();
        let def = &plan.templates[&node.template];
        let (name, binding) = render::event_binding(&def.root, &mut (gesture.binding as usize))?;
        if *name != gesture.event_type {
            return None;
        }
        let mut binding = binding.clone();
        let mut target = entry.plan;
        let verb_routed = if let EventBindingTarget::VerbRef {
            reference: Binding::Input { input },
        } = binding.target
        {
            let (_, host, handler) = *entry.verbs.get(&input)?;
            target = host;
            binding.target = EventBindingTarget::Handler { handler };
            true
        } else {
            false
        };
        if !verb_routed
            && let EventBindingTarget::Handler { handler } = binding.target
            && let Some(world) = &entry.session_world
            && (binding.prediction == Prediction::SessionLocal
                || session_only_handler(plan.executable(), handler, world))
        {
            binding.prediction = Prediction::SessionLocal;
            return Some(slots::EventSource {
                id,
                plan: entry.plan,
                instance: entry.host_instance.as_bytes().to_vec(),
                world: world.clone(),
                row: node.row.clone(),
                binding,
                projected: None,
                host_instance: None,
            });
        }
        Some(slots::EventSource {
            id,
            plan: entry.plan,
            instance: entry.instance.as_bytes().to_vec(),
            world: if !verb_routed {
                entry.session_world.clone().unwrap_or_default()
            } else {
                Default::default()
            },
            row: node.row.clone(),
            binding,
            projected: Some(target),
            host_instance: (!verb_routed).then_some(entry.host_instance),
        })
    }

    // Removing an ancestor disposes its entire subtree, including scalar slots.
    // Changing a region's arm does too, although the new arm has its address.
    fn retained(
        &self,
        slot: &SlotRef,
        subscriptions: &BrowserMounts,
        id: u32,
        regions: &crate::Seen<InstanceRef>,
    ) -> bool {
        if replaced(regions, &slot.instance) {
            return false;
        }
        let mut owner = slot.instance.clone();
        let n = slots::explicit(&mut owner);
        if *n & slots::CHILD != 0 {
            *n &= !slots::CHILD;
            subscriptions
                .mounted(&owner)
                .is_some_and(|(sub, _)| sub == id)
        } else {
            self.renderer
                .mounted(&owner)
                .is_some_and(|(sub, _)| self.entries.iter().any(|e| e.id == sub))
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        id: u32,
        subscriptions: &BrowserMounts,
        root: &Subscription,
        policy: &BrowserPolicy,
        classes: &PlanTable<u32, TimedLabel>,
        overlays: &[SessionOverlay],
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
        mounts: &[views::Mount],
        undrawn: &[views::Undrawn],
        confirmed: &views::Delivered,
        evaluator: &Evaluator,
        roots: &mut RenderBatch,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        ids: &mut PlanTable<u32, u32>,
    ) -> Result<(Vec<Command>, Vec<ProjectedHost>), Refusal> {
        let mut output = vec![];
        let mut hosts = vec![];
        let old_texts = std::mem::take(&mut self.texts);
        let mut old = std::mem::take(&mut self.entries);
        // Regions with a new arm, addressed as the owners in `Entry::parent`.
        let mut regions = crate::Seen::new();
        let nodes = subscriptions.nodes(id);
        self.addresses
            .retain(|(p, a)| *p != 0 || nodes.contains_key(a));
        for addr in roots.changes.iter().filter_map(address) {
            let mut local = addr.clone();
            let n = slots::explicit(&mut local);
            // The renderer's own IDs live below the high bit. Reserve the
            // upper half of the local map for subscription-owned parents.
            ids.insert(*n | slots::CHILD, *n);
            *n |= slots::CHILD;
            regions.insert(local);
            if !self.addresses.contains(&(0, addr.clone())) {
                self.addresses.push((0, addr));
            }
        }
        // Parent ordinals index the delivered mounts, including omitted subtrees
        // and scalar slots. Only rendered views have an entry for gesture routing.
        let mut owner_images = PlanTable::new();
        let confirmed_rows = OnceCell::new();
        let by_row = || {
            let mut rows = Confirmed::new();
            for ((query, _), output) in confirmed {
                rows.extend(output.rows.iter().map(|row| ((*query, row.id), row)));
            }
            rows
        };
        let mut rendered: Vec<Option<usize>> = vec![None; mounts.len()];
        let mut policies = PlanTable::new();
        'mount: for (index, m) in mounts.iter().enumerate() {
            let host_plan = if m.parent == 0 {
                root.plan
            } else {
                mounts[..index]
                    .get(m.parent as usize - 1)
                    .ok_or(Refusal::Missing)?
                    .plan
            };
            let host = plans.get(&host_plan).ok_or(Refusal::Missing)?.verified();
            let definition = host.templates.get(&m.template).ok_or(Refusal::Missing)?;
            let slots = sites(&definition.root);
            let site = slots.get(m.slot as usize).ok_or(Refusal::Missing)?;
            // Check the declared site even when its owner or an ancestor is hidden.
            let (interface, reference) = match site {
                TemplateNode::Application { sub_plan, .. } => match host.sub_plans[sub_plan].target
                {
                    SubPlanTarget::Reference { interface } => {
                        let Some(Binding::Column { field }) =
                            host.interface.ref_sites.get(sub_plan)
                        else {
                            return Err(Refusal::Refused);
                        };
                        (Some(interface), Some(*field))
                    }
                    SubPlanTarget::Plan { hash } if hash == m.plan => (None, None),
                    _ => return Err(Refusal::Refused),
                },
                TemplateNode::MemberView { interface, .. } => (Some(*interface), None),
                _ => return Err(Refusal::InvalidInput),
            };
            let child = plans.get(&m.plan).ok_or(Refusal::Missing)?.verified();
            if interface.is_some_and(|id| {
                if matches!(site, TemplateNode::MemberView { .. }) {
                    !host.accepts_mount(id, &child)
                } else {
                    !host.accepts_slot(id, &child)
                }
            }) {
                return Err(Refusal::Refused);
            }
            let scalar = if let TemplateNode::Application { sub_plan, .. } = site
                && host.interface.ref_outputs.contains_key(sub_plan)
            {
                let (view, field) = host
                    .slot_output(*sub_plan, &child)
                    .ok_or(Refusal::Missing)?;
                if view != m.view {
                    return Err(Refusal::InvalidInput);
                }
                Some(field)
            } else {
                None
            };
            let owner_entry = if m.parent == 0 {
                None
            } else {
                let Some(parent_index) = rendered[m.parent as usize - 1] else {
                    continue;
                };
                Some(&self.entries[parent_index])
            };
            let parent = owner_entry.map_or(0, |entry| entry.id);
            let (tree, owner_id) = if parent == 0 {
                (subscriptions, id)
            } else {
                (&self.renderer, parent)
            };
            let owners = self.addresses.iter().filter_map(|(p, addr)| {
                if *p != parent {
                    return None;
                }
                let (k, node) = if parent == 0 {
                    (id, *nodes.get(addr)?)
                } else {
                    tree.mounted(addr)?
                };
                let row = node.row.as_ref()?;
                (k == owner_id).then_some((addr, node, row))
            });
            let Some((owner, template, row)) = owners
                .clone()
                .find(|(_, node, row)| node.template == m.template && row.id == m.row)
            else {
                let world = World::default();
                let nested;
                let eval = if parent == 0 {
                    evaluator
                } else {
                    nested = Evaluator {
                        plan: &host,
                        world: &world,
                        delivered: Some((&owner_images[&m.parent], &[])),
                        // Query IDs and their room guards belong to one plan.
                        empty_rooms: None,
                        ..*evaluator
                    };
                    &nested
                };
                // A region keeps its row, so the row that the slot names comes first.
                let inside = owners.clone().filter(|(_, _, row)| row.id == m.row);
                let others = owners.filter(|(_, _, row)| row.id != m.row);
                for (_, node, row) in inside.chain(others) {
                    // Session edits change the root's own rows only.
                    let confirmed = (parent == 0).then(|| confirmed_rows.get_or_init(by_row));
                    if hidden_region(eval, confirmed, node.template, row, m, labels, counters)? {
                        continue 'mount;
                    }
                }
                return Err(Refusal::Missing);
            };
            let fields = row.fields()?;
            let mut parent_slot = SlotRef {
                instance: owner.clone(),
                slot: m.slot,
            };
            if parent == 0 {
                *slots::explicit(&mut parent_slot.instance) |= slots::CHILD;
            }
            let mut verbs = PlanTable::new();
            let mut captured = PlanTable::new();
            let mut captured_root_fields = PlanSet::new();
            let (key, host_instance) = match site {
                TemplateNode::Application { sub_plan, bindings } => {
                    let site = &host.sub_plans[sub_plan];
                    if let Some(field) = reference {
                        let Some(reference) = fields.get(&field.0) else {
                            continue;
                        };
                        let reference = match &*reference.value {
                            Value::Some(inner) => inner,
                            _ => reference,
                        };
                        match &*reference.value {
                            Value::Reference(crate::Reference::Pattern { .. }) => {}
                            Value::Undefined => continue,
                            _ => return Err(Refusal::InvalidInput),
                        }
                    }
                    let mut captures = site.bindings.clone();
                    captures.extend(bindings.clone());
                    for (input, binding) in captures {
                        let value = match (&binding, owner_entry) {
                            (Binding::Column { field }, owner) => {
                                if owner.is_none() {
                                    captured_root_fields.extend(views::session_fields(
                                        host.executable(),
                                        policy,
                                        [definition.view].into_iter(),
                                    ));
                                }
                                fields.get(&field.0).cloned()
                            }
                            (Binding::Constant { constant }, _) => {
                                match host.constants.get(constant.0 as usize) {
                                    Some(Constant::Value { value, .. }) => {
                                        Some(crate::eval::constant_datum(value, &labels.public()))
                                    }
                                    _ => None,
                                }
                            }
                            (Binding::Verb { handler, .. }, _) => Some(Datum::new(
                                Value::Reference(Reference::Handle(endpoint(
                                    m.row, *handler, input,
                                ))),
                                row.record.label.clone(),
                            )),
                            (Binding::Input { input: parent_in }, None) => {
                                if let Some(field_use) = policy.inputs.get(parent_in) {
                                    captured_root_fields.insert(field_use.clone());
                                }
                                evaluator.input(*parent_in, labels).ok().and_then(|value| {
                                    if let Value::Reference(Reference::Field {
                                        row: src_row,
                                        field: src_field,
                                        ..
                                    }) = &*value.value
                                    {
                                        captured_root_fields.insert(FieldUse {
                                            relation: src_row.relation,
                                            field: *src_field,
                                        });
                                        let mut datum = evaluator
                                            .world
                                            .rows
                                            .get(src_row)?
                                            .fields
                                            .get(src_field)?
                                            .clone();
                                        if let Some(declared) = evaluator
                                            .world
                                            .field_labels
                                            .get(&(src_row.relation, *src_field))
                                        {
                                            datum.label =
                                                crate::cfc::declare(labels, &datum.label, declared)
                                                    .ok()?;
                                        }
                                        datum.label =
                                            crate::cfc::observe(labels, &datum.label, &value.label)
                                                .ok()?;
                                        Some(datum)
                                    } else {
                                        Some(value)
                                    }
                                })
                            }
                            (Binding::Input { input: parent_in }, Some(entry)) => {
                                entry.verbs.get(parent_in).map(|(id, _, _)| {
                                    Datum::new(
                                        Value::Reference(Reference::Handle(*id)),
                                        row.record.label.clone(),
                                    )
                                })
                            }
                            _ => None,
                        };
                        if let Some(value) = value {
                            captured.insert(input, value);
                        }
                        let route = match (binding, owner_entry) {
                            (Binding::Verb { handler, .. }, _) => {
                                Some((endpoint(m.row, handler, input), template.plan, handler))
                            }
                            // A nested application may forward a verb through a
                            // query column. Only the immediate owner's verified
                            // endpoints can provide a destination for that handle.
                            (Binding::Column { field }, owner) => {
                                let Some(value) = fields.get(&field.0) else {
                                    continue 'mount;
                                };
                                member(value).and_then(|id| {
                                    owner?.verbs.values().find(|route| route.0 == id).copied()
                                })
                            }
                            (Binding::Input { input }, Some(entry)) => {
                                entry.verbs.get(&input).copied()
                            }
                            _ => None,
                        };
                        if let Some(route) = route {
                            verbs.insert(input, route);
                        }
                    }
                    let parent_instance = owner_entry
                        .map_or(root.instance.as_slice(), |e| e.host_instance.as_bytes());
                    let owner = matches!(site.mode, SubPlanMode::PerRow { .. }).then_some(m.row);
                    let root_id = root
                        .instance
                        .as_slice()
                        .try_into()
                        .map(Id::from_bytes)
                        .unwrap_or(m.instance);
                    let host_instance =
                        projected_instance(root_id, parent_instance, site.site, owner);
                    (
                        ChildKey::Application {
                            instance: parent_instance.to_vec(),
                            site: site.site,
                            owner,
                            target: SubPlanTarget::Plan { hash: m.plan },
                        },
                        host_instance,
                    )
                }
                TemplateNode::MemberView {
                    interface, member, ..
                } => {
                    let field = definition.holes[member].field;
                    let Some(value) = fields.get(&field.0) else {
                        continue;
                    };
                    if self::member(value) != Some(m.instance) {
                        return Err(Refusal::Refused);
                    }
                    (
                        ChildKey::Member {
                            interface: *interface,
                            instance: m.instance,
                        },
                        m.instance,
                    )
                }
                _ => return Err(Refusal::InvalidInput),
            };
            let mut image = views::Image::new();
            views::apply(&mut image, &m.changes)?;
            let mut delivered = views::restore(&child, &image, labels)?;
            // The delivery does not name the space of a member of another space.
            let own = policies
                .entry(m.plan)
                .or_insert_with(|| cfc::PartPolicies::new(&child, &root.session, None, labels));
            let session_world = matches!(site, TemplateNode::Application { .. })
                .then(|| {
                    child_session_world(
                        child.executable(),
                        evaluator.plan(),
                        policy,
                        &root.session,
                        classes,
                        overlays,
                        &captured,
                        &root.space,
                        m.plan,
                        host_instance,
                        labels,
                    )
                })
                .flatten();
            let has_session = session_world.is_some();
            let mut world = session_world.unwrap_or_default();
            own.enter(&mut world);
            let mut server_session_fields = PlanSet::new();
            if has_session {
                match refresh_session_views(
                    &child,
                    &mut world,
                    captured,
                    &captured_root_fields,
                    &mut delivered,
                    &mut server_session_fields,
                    policy,
                    overlays,
                    root,
                    m.plan,
                    host_instance,
                    evaluator.identity,
                    labels,
                    counters,
                ) {
                    Ok(()) => {}
                    Err(Refusal::Refused) => {
                        // Leave the previous entry in `old` for the removal pass.
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            }
            let bindings = Default::default();
            let authority = Default::default();
            let mut eval = Evaluator::new(
                &child,
                &world,
                &root.session,
                evaluator.identity,
                &bindings,
                &authority,
            );
            eval.delivered = Some((&delivered, &[]));
            if let Some(field) = scalar {
                let text = match slot_text(&eval, m.view, field, &root.display, labels, counters) {
                    Err(Refusal::Refused | Refusal::Missing) => continue,
                    result => result?,
                };
                self.texts.push(parent_slot.clone());
                output.push(Command::Minimum {
                    parent: parent_slot,
                    text: Some(text),
                });
                continue;
            }
            let sub = Subscription {
                plan: m.plan,
                instance: m.instance.as_bytes().to_vec(),
                view: m.view,
                parameters: vec![],
                window: Default::default(),
                ..root.clone()
            };
            let scene = match crate::subs::compose(&eval, &sub, labels, counters, BUDGET) {
                Err(Refusal::Refused) => {
                    // Leave the previous entry in `old` for the removal pass.
                    continue;
                }
                result => result?,
            };
            let local = if let Some(pos) = old.iter().position(|e| {
                e.parent == parent_slot
                    && e.instance == m.instance
                    && e.host_instance == host_instance
                    && e.plan == m.plan
            }) && !replaced(&regions, &parent_slot.instance)
            {
                old.swap_remove(pos).id
            } else {
                self.next = self.next.checked_add(1).ok_or(Refusal::Limit)?;
                self.next
            };
            let batch = self.renderer.browser_scene(local, Some(scene))?;
            roots.templates.extend(batch.templates);
            let track_local = has_local_child(child.executable(), &|h| {
                plans.get(&h).map(|p| p.verified().executable())
            });
            let host_changes = track_local.then(|| batch.changes.clone());
            for change in batch.changes {
                if let Some(addr) = address(&change) {
                    regions.insert(addr.clone());
                    if !self.addresses.contains(&(local, addr.clone())) {
                        self.addresses.push((local, addr));
                    }
                }
                output.push(match change {
                    Change::Mount {
                        instance,
                        plan,
                        template,
                        parent: Parent::Root,
                    } => Command::MountSlot {
                        instance,
                        plan,
                        template,
                        parent: parent_slot.clone(),
                        key: key.clone(),
                    },
                    other => Command::Render(other),
                });
            }
            if let Some(changes) = host_changes {
                hosts.push(ProjectedHost {
                    entry: local,
                    plan: m.plan,
                    instance: host_instance,
                    view: m.view,
                    image,
                    delivered: delivered.clone(),
                    changes,
                });
            }
            // Several hidden slots can share the same list window.
            owner_images.insert(index as u32 + 1, delivered);
            rendered[index] = Some(self.entries.len());
            self.entries.push(Entry {
                id: local,
                parent: parent_slot,
                instance: m.instance,
                host_instance,
                plan: m.plan,
                verbs,
                session_world: has_session.then_some(world),
                server_session_fields,
            });
        }
        for place in undrawn {
            // An ancestor of the place can be hidden, as for a window.
            let (parent, host) = if place.parent == 0 {
                (0, root.plan)
            } else {
                let index = place.parent as usize - 1;
                let Some(entry) = *rendered.get(index).ok_or(Refusal::Missing)? else {
                    continue;
                };
                (self.entries[entry].id, self.entries[entry].plan)
            };
            let host = plans.get(&host).ok_or(Refusal::Missing)?.verified();
            let definition = host
                .templates
                .get(&place.template)
                .ok_or(Refusal::Missing)?;
            let slots = sites(&definition.root);
            let Some(TemplateNode::MemberView { member: hole, .. }) =
                slots.get(place.slot as usize)
            else {
                return Err(Refusal::InvalidInput);
            };
            let field = definition.holes[hole].field;
            let owner = self.addresses.iter().find(|(p, addr)| {
                let node = if parent == 0 {
                    nodes.get(addr).copied()
                } else {
                    self.renderer
                        .mounted(addr)
                        .and_then(|(id, node)| (id == parent).then_some(node))
                };
                *p == parent
                    && node.is_some_and(|node| {
                        node.template == place.template
                            && node.row.as_ref().is_some_and(|row| {
                                // A pending gesture can have cleared the reference.
                                row.id == place.row
                                    && row.fields().is_ok_and(|fields| {
                                        fields.get(&field.0).and_then(member).is_some()
                                    })
                            })
                    })
            });
            let Some((_, owner)) = owner else {
                continue;
            };
            let mut slot = SlotRef {
                instance: owner.clone(),
                slot: place.slot,
            };
            if parent == 0 {
                *slots::explicit(&mut slot.instance) |= slots::CHILD;
            }
            if !old_texts.contains(&slot) || !self.retained(&slot, subscriptions, id, &regions) {
                output.push(Command::Minimum {
                    parent: slot.clone(),
                    text: Some(Datum::new(Value::Text(UNAVAILABLE.into()), labels.public())),
                });
            }
            self.texts.push(slot);
        }
        let mut removals = vec![];
        for parent in old_texts {
            if !self.texts.contains(&parent) && self.retained(&parent, subscriptions, id, &regions)
            {
                removals.push(Command::Minimum { parent, text: None });
            }
        }
        for entry in old {
            let mut changes = vec![];
            self.renderer.unsubscribe(entry.id, &mut changes);
            if self.retained(&entry.parent, subscriptions, id, &regions) {
                removals.extend(changes.into_iter().map(Command::Render));
            }
        }
        removals.append(&mut output);
        self.addresses
            .retain(|(p, a)| *p == 0 || self.renderer.contains(*p, a));
        Ok((removals, hosts))
    }
}

/// Returns true when a projected child handler writes only `PerSession`
/// relations, has no external/non-deterministic effects, and every read
/// dependency is locally available in `world` (matching compiler
/// `Prediction::SessionLocal` checks while allowing captured parent scalar
/// values already bound in `world.rows`).
fn session_only_handler(plan: &ExecutablePlan, handler: HandlerId, world: &World) -> bool {
    let Some(def) = plan.handlers.get(&handler) else {
        return false;
    };
    if plan.interface.owner_handlers.contains(&handler)
        || plan.interface.trusted_actions.contains_key(&handler)
        || plan.interface.event_floors.contains_key(&handler)
        || plan.interface.member_requirements.contains_key(&handler)
        || def.state.values().any(|id| {
            plan.inputs
                .get(id)
                .is_none_or(|i| i.wish.is_some() || i.requires_integrity.is_some())
        })
    {
        return false;
    }
    let effects = &def.effects;
    if !effects.sends.is_empty()
        || !effects.effects.is_empty()
        || !effects.creates_instances.is_empty()
        || effects.context.contains(&ContextValue::SessionKey)
        || effects.context.contains(&ContextValue::Time)
        || effects.context.contains(&ContextValue::Random)
    {
        return false;
    }
    let is_session_rel = |rel: &RelationId| {
        plan.relations
            .get(rel)
            .is_some_and(|r| r.session_local(&plan.policies))
    };
    let direct =
        !effects.writes.is_empty() || !effects.creates.is_empty() || !effects.removes.is_empty();
    let through = !effects.writes_through_parameters.is_empty();
    if !direct && !through {
        return false;
    }
    if !effects.writes.iter().all(|f| is_session_rel(&f.relation))
        || !effects.creates.iter().all(is_session_rel)
        || !effects.removes.iter().all(is_session_rel)
    {
        return false;
    }
    if !effects.writes_through_parameters.keys().all(|param| {
        def.state
            .get(param)
            .and_then(|input| world.inputs.get(input))
            .is_some_and(|(row, _)| is_session_rel(&row.relation))
    }) {
        return false;
    }
    if !effects
        .reads
        .queries
        .iter()
        .all(|q| plan.queries.get(q).is_some_and(QueryDef::reads_presence))
        || !effects.reads.relations.iter().all(is_session_rel)
        || !effects
            .reads
            .fields
            .iter()
            .all(|f| is_session_rel(&f.relation))
    {
        return false;
    }
    let local_input_available = |input: &InputId| -> bool {
        let Some(decl) = plan.inputs.get(input) else {
            return false;
        };
        if decl.wish.is_some()
            || matches!(
                plan.types.get(decl.ty.0 as usize),
                Some(TypeDef::Reference {
                    kind: RefKind::Collection { .. }
                        | RefKind::Query { .. }
                        | RefKind::Output { .. }
                        | RefKind::Instance { .. }
                        | RefKind::Verb { .. }
                        | RefKind::PatternRef { .. }
                })
            )
        {
            return false;
        }
        if let Some((row, field)) = world.inputs.get(input) {
            return is_session_rel(&row.relation)
                || world
                    .rows
                    .get(row)
                    .is_some_and(|r| r.fields.contains_key(field));
        }
        decl.default.is_some()
            && !matches!(
                plan.types.get(decl.ty.0 as usize),
                Some(TypeDef::Reference { .. })
            )
    };
    effects.reads.inputs.iter().all(local_input_available)
        && effects
            .reads
            .through_parameters
            .keys()
            .all(|param| def.state.get(param).is_some_and(local_input_available))
        && def.state.values().all(local_input_available)
}

/// Builds a browser-local world for a projected child mount's own `PerSession`
/// inputs (plus any parent-captured field values), applying active session
/// overlays keyed by `host_instance`.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn child_session_world(
    child: &ExecutablePlan,
    root_plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    session: &Session,
    classes: &PlanTable<u32, TimedLabel>,
    overlays: &[SessionOverlay],
    captured: &PlanTable<InputId, Datum>,
    space: &[u8],
    plan: PlanHash,
    host_instance: Id,
    labels: &mut LabelDictionary,
) -> Option<World> {
    let bindings = policy.children.get(&plan)?;
    let has_session = bindings.values().any(|field| {
        child
            .relations
            .get(&field.relation)
            .is_some_and(|r| r.scope == Scope::PerSession)
    });
    if !has_session {
        return None;
    }
    let mut world = World::default();
    let mut evidence = policy.clone();
    evidence
        .bindings
        .retain(|id, _| root_plan.policies.get(id) == child.policies.get(id));
    evidence.floors = session.floors(child).ok()?;
    crate::cfc::resolve(child, &evidence, classes, labels, &mut world).ok()?;
    let owner = slots::child_owner(policy, plan, host_instance);
    // Resolve any captured value for each child FieldUse (preferring the
    // direct binding, falling back to a paired view/state input sharing the
    // same FieldUse — e.g. a withheld PerSpace parent field whose projected
    // value arrived via Capture::Column).
    let bound_for = |input: InputId, field: &FieldUse| -> Option<&Datum> {
        captured.get(&input).or_else(|| {
            bindings.iter().find_map(|(&other, other_field)| {
                (other != input && other_field == field)
                    .then(|| captured.get(&other))
                    .flatten()
            })
        })
    };
    for (&input, field) in bindings {
        let Some(declared) = child.inputs.get(&input) else {
            continue;
        };
        let (target_rel, target_field) = match child.types.get(declared.ty.0 as usize) {
            Some(TypeDef::Reference {
                kind: RefKind::Writable { row_type, field: f },
            }) => {
                let Some(rel_id) =
                    slots::writable_relation(child, Some(field.relation), *row_type, *f)
                else {
                    continue;
                };
                (rel_id, *f)
            }
            _ => (field.relation, field.field),
        };
        let Some(def) = child.relations.get(&target_rel) else {
            continue;
        };
        let Some(column) = def.fields.get(&target_field) else {
            continue;
        };
        let bound = bound_for(input, field);
        if bound.is_none() && def.scope != Scope::PerSession {
            continue;
        }
        let row = session_key(owner, target_rel, policy.partition);
        if !world.rows.contains_key(&row) {
            let existence = world.existence.get(&target_rel)?.clone();
            world.rows.insert(
                row.clone(),
                Row {
                    existence,
                    fields: Default::default(),
                },
            );
        }
        let entry = world.rows.get_mut(&row)?;
        if let Some(value) = bound {
            entry.fields.insert(target_field, value.clone());
        } else if let Some(c) = column.default
            && let Some(Constant::Value { value, .. }) = child.constants.get(c.0 as usize)
            && let Some(label) = world.field_labels.get(&(target_rel, target_field))
        {
            entry
                .fields
                .insert(target_field, crate::eval::constant_datum(value, label));
        }
        world
            .partitions
            .insert(row.clone(), policy.partition.to_le_bytes().to_vec());
        world.inputs.insert(input, (row, target_field));
    }
    for (&input, value) in captured {
        if world.inputs.contains_key(&input) {
            continue;
        }
        let Some(declared) = child.inputs.get(&input) else {
            continue;
        };
        let Some(TypeDef::Reference {
            kind: RefKind::Writable { row_type, field: f },
        }) = child.types.get(declared.ty.0 as usize)
        else {
            continue;
        };
        let Some(target_rel) = slots::writable_relation(child, None, *row_type, *f) else {
            continue;
        };
        let row = session_key(owner, target_rel, policy.partition);
        if !world.rows.contains_key(&row) {
            let Some(existence) = world.existence.get(&target_rel).cloned() else {
                continue;
            };
            world.rows.insert(
                row.clone(),
                Row {
                    existence,
                    fields: Default::default(),
                },
            );
        }
        if let Some(entry) = world.rows.get_mut(&row) {
            entry.fields.insert(*f, value.clone());
            world
                .partitions
                .insert(row.clone(), policy.partition.to_le_bytes().to_vec());
            world.inputs.insert(input, (row, *f));
        }
    }
    apply_session(
        &mut world,
        overlays,
        space,
        host_instance.as_bytes(),
        plan,
        policy.partition,
    );
    Some(world)
}

/// Re-evaluates session-dependent views of a projected child against its local
/// `PerSession` world (and records any `PerSession` fields whose queries depend
/// on server-only relations so edits trigger a server `views::REFRESH`).
#[allow(clippy::too_many_arguments)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn refresh_session_views(
    child: &VerifiedPlan,
    world: &mut World,
    mut captured: PlanTable<InputId, Datum>,
    captured_root_fields: &PlanSet<FieldUse>,
    delivered: &mut views::Delivered,
    server_session_fields: &mut PlanSet<FieldUse>,
    policy: &BrowserPolicy,
    overlays: &[SessionOverlay],
    root: &Subscription,
    plan: PlanHash,
    host_instance: Id,
    identity: &SpaceIdentity,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
) -> Result<(), Refusal> {
    let executable = child.executable();
    for (&id, def) in &executable.inputs {
        if captured.contains_key(&id) || world.inputs.contains_key(&id) || def.wish.is_some() {
            continue;
        }
        if let Some(constant) = def.default
            && let Some(Constant::Value { value, .. }) =
                executable.constants.get(constant.0 as usize)
        {
            captured.insert(id, crate::eval::constant_datum(value, &labels.public()));
        }
    }
    for (id, value) in captured {
        let Some(def) = executable.inputs.get(&id) else {
            continue;
        };
        let value = crate::eval::with_presence(executable, def.ty, value);
        for (&q, query) in &executable.queries {
            for param in &query.parameters {
                if matches!(param.source, ParameterSource::Input { input } if input == id) {
                    world.query_parameters.insert((q, param.id), value.clone());
                }
            }
        }
    }
    let bindings = Default::default();
    let authority = Default::default();
    let local_eval = Evaluator::new(child, world, &root.session, identity, &bindings, &authority);
    let keys: Vec<_> = delivered
        .keys()
        .filter_map(|&(query_id, window)| (window == 0).then_some(query_id))
        .collect();
    let overlay_touches =
        |o: &SessionOverlay, fields: &PlanSet<FieldUse>, relations: &PlanSet<RelationId>| {
            o.edits.iter().any(|edit| match &edit.change {
                RowChange::Set(key, field, _) => fields.contains(&FieldUse {
                    relation: key.relation,
                    field: *field,
                }),
                RowChange::Create(key, _)
                | RowChange::Remove(key)
                | RowChange::MoveAfter(key, _) => relations.contains(&key.relation),
                _ => false,
            })
        };
    let captured_root_relations: PlanSet<RelationId> =
        captured_root_fields.iter().map(|f| f.relation).collect();
    let root_touched = !captured_root_fields.is_empty()
        && overlays.iter().any(|o| {
            o.space == root.space
                && o.instance == root.instance
                && o.plan == root.plan
                && overlay_touches(o, captured_root_fields, &captured_root_relations)
        });
    for query_id in keys {
        let Some(query) = executable.queries.get(&query_id) else {
            continue;
        };
        let mut session_used = PlanSet::new();
        let mut session_relations = PlanSet::new();
        for p in &query.parameters {
            if let ParameterSource::Input { input } = p.source
                && let Some((row, field)) = world.inputs.get(&input)
                && executable
                    .relations
                    .get(&row.relation)
                    .is_some_and(|r| r.scope == Scope::PerSession)
            {
                session_relations.insert(row.relation);
                session_used.insert(FieldUse {
                    relation: row.relation,
                    field: *field,
                });
            }
        }
        for n in &query.nodes {
            match n.operator {
                Operator::Scan { relation }
                    if executable
                        .relations
                        .get(&relation)
                        .is_some_and(|r| r.scope == Scope::PerSession) =>
                {
                    session_relations.insert(relation);
                    if let Some(fields) = executable.relations.get(&relation).map(|r| &r.fields) {
                        for &field in fields.keys() {
                            session_used.insert(FieldUse { relation, field });
                        }
                    }
                }
                Operator::Input { input, .. } => {
                    if let Some((row, field)) = world.inputs.get(&input)
                        && executable
                            .relations
                            .get(&row.relation)
                            .is_some_and(|r| r.scope == Scope::PerSession)
                    {
                        session_relations.insert(row.relation);
                        session_used.insert(FieldUse {
                            relation: row.relation,
                            field: *field,
                        });
                    }
                }
                _ => {}
            }
        }
        if session_used.is_empty() && session_relations.is_empty() {
            continue;
        }
        let params_ready = query.parameters.iter().all(|p| match p.source {
            ParameterSource::Input { input } => {
                world.inputs.contains_key(&input)
                    || world.query_parameters.contains_key(&(query_id, p.id))
            }
            ParameterSource::Viewer
            | ParameterSource::CurrentDate
            | ParameterSource::TimeBucket { .. } => true,
            _ => false,
        });
        let nodes_ready = query.nodes.iter().all(|n| match n.operator {
            Operator::Scan { relation } => executable
                .relations
                .get(&relation)
                .is_some_and(|r| r.scope == Scope::PerSession),
            Operator::Members { .. }
            | Operator::TextSearch { .. }
            | Operator::IndexedSearch { .. }
            | Operator::RecomputedSearch { .. }
            | Operator::PerRow { .. }
            | Operator::PerRowRef { .. }
            | Operator::Input { .. } => false,
            _ => true,
        });
        if params_ready && nodes_ready {
            let child_touched = overlays.iter().any(|o| {
                o.space == root.space
                    && o.instance == host_instance.as_bytes()
                    && o.plan == plan
                    && overlay_touches(o, &session_used, &session_relations)
            });
            if !child_touched && !root_touched {
                continue;
            }
            match local_eval
                .as_view()
                .query(query_id, &[], labels, BUDGET, counters)
            {
                Ok(mut live) => {
                    if let Some(prev) = delivered.get(&(query_id, 0))
                        && prev.rows.len() == 1
                        && live.rows.len() == 1
                    {
                        live.rows[0].id = prev.rows[0].id;
                    }
                    delivered.insert((query_id, 0), live);
                }
                Err(err) => {
                    delivered.remove(&(query_id, 0));
                    return Err(err);
                }
            }
        } else {
            server_session_fields.extend(session_used);
        }
    }
    if let Some(inputs) = policy.children.get(&plan) {
        let mut child_policy = policy.clone();
        child_policy.inputs = inputs.clone();
        let child_request = BrowserSubscription {
            id: 0,
            space: root.space.clone(),
            instance: host_instance.as_bytes().to_vec(),
            plan,
            view: root.view,
            params: vec![],
            window: Default::default(),
        };
        views::overlay(
            &local_eval,
            &child_policy,
            &child_request,
            overlays,
            delivered,
            labels,
        )?;
    }
    Ok(())
}
