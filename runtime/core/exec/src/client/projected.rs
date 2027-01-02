//! Composes checked provider windows with the same renderer and gesture
//! bindings as a top-level subscription. Mount identity includes the parent
//! slot, so repeated occurrences of one instance keep separate DOM nodes.

use std::{cell::OnceCell, sync::Arc};

use super::*;
use crate::{
    cfc,
    render::{ChildKey, Command, Parent, SlotRef, UNAVAILABLE, replaced},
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

/// Whether a value refers to an instance or to a pattern.
fn refers(value: &Datum) -> bool {
    let value = match &*value.value {
        Value::Some(inner) => inner,
        _ => value,
    };
    matches!(*value.value, Value::Reference(_))
}

/// Read the selected export under the same display ceiling as a text hole.
pub(crate) fn slot_text(
    eval: &Evaluator,
    view: ViewId,
    field: FieldId,
    display: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
    fuel: u64,
) -> Result<Datum, Refusal> {
    let def = &eval.plan().views[&view];
    let output = eval
        .as_view()
        .query(def.query, &[], labels, fuel, counters)?;
    let [row] = output.rows.as_slice() else {
        return Err(Refusal::Missing);
    };
    let mut text = row.field(field)?.clone();
    for value in [&output.existence, &row.record.label] {
        text.label = crate::cfc::observe(labels, &text.label, value)?;
    }
    if !matches!(*text.value, Value::Text(_))
        || !crate::cfc::readable(&text, eval.session.clearance(), labels)?
        || !crate::cfc::sink_allowed(&SinkClass::Text, false, &text, eval.world, display, labels)?
    {
        return Err(Refusal::Unavailable);
    }
    Ok(text)
}

/// Local verb identity shared by the capture projector and its renderer.
pub fn endpoint(owner: Id, handler: HandlerId, input: InputId) -> Id {
    session_key(*owner.as_bytes(), RelationId(handler.0), input.0).id
}

/// Slots in template order, excluding nested templates, which own their slots.
pub fn sites(root: &TemplateNode) -> Vec<&TemplateNode> {
    root.sites()
}

/// The holes of `template` that name an instance to show.
pub fn member_holes(template: &TemplateDef) -> impl Iterator<Item = HoleId> {
    sites(&template.root)
        .into_iter()
        .filter_map(|site| match site {
            TemplateNode::MemberView { member, .. } => Some(*member),
            _ => None,
        })
}

/// A template that the page shows, with the row that fills its holes.
#[cfg(not(target_arch = "wasm32"))]
pub struct Owner {
    pub template: TemplateId,
    pub row: crate::eval::OutputRow,
    /// The labels of what selected the template: the rows around it, and the
    /// selector of each region that it is in.
    pub selected_by: Vec<commonfabric_core_kernel::TimedLabel>,
}

#[cfg(not(target_arch = "wasm32"))]
/// Selects captures only in regions and lists actually mounted by the checked view.
pub fn owners(
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
) -> Result<Vec<Owner>, Refusal> {
    let scene = owner_scene(eval, request, display, image, labels)?;
    scene_owners(eval.plan(), scene)
}

/// Selects one visible control in the same scene as the application sites.
/// A static control without an output row can take constants and payloads.
#[cfg(not(target_arch = "wasm32"))]
pub fn control_row(
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    template: TemplateId,
    row: Option<[u8; 32]>,
) -> Result<Option<crate::eval::OutputRow>, Refusal> {
    let mut selected = Err(Refusal::Missing);
    let mut found = false;
    owner_scene(eval, request, display, image, labels)?.visit_templates(
        eval.plan(),
        |id, owner, _| {
            // The application step identifies the root. Its local
            // singleton row can have a browser-generated identifier.
            if id == template
                && (eval.plan().templates[&id].view == request.view
                    || row == owner.as_ref().map(|row| *row.id.as_bytes()))
            {
                selected = if found {
                    Err(Refusal::Missing)
                } else {
                    Ok(owner)
                };
                found = true;
            }
        },
    );
    selected
}

#[cfg(not(target_arch = "wasm32"))]
fn owner_scene(
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
) -> Result<render::Scene, Refusal> {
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
    crate::subs::compose(&evaluator, &sub, labels, &mut Default::default(), BUDGET)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn scene_owners(
    plan: &ExecutablePlan,
    scene: render::Scene,
) -> Result<Vec<Owner>, Refusal> {
    let mut result = vec![];
    scene.visit_templates(plan, |template, row, selected_by| {
        let Some(row) = row else { return };
        if !plan.interface.reviewed_writers.is_empty()
            || !sites(&plan.templates[&template].root).is_empty()
        {
            result.push(Owner {
                template,
                row,
                selected_by: selected_by.to_vec(),
            });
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
                        Ok::<_, Refusal>(value.map(|value| render::selected(value, arms, *default)))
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
                    let base = eval
                        .delivered_slot(query, 0, args)?
                        .and_then(|output| output.as_ref().ok());
                    let mut derived = None;
                    // Only a failure of this list may leave it out below.
                    counters.unavailable = None;
                    let output = match eval
                        .delivered_window(query, window, args, labels, BUDGET, counters)
                    {
                        Ok(Some(output)) => Ok(output),
                        Err(error) => Err(error),
                        Ok(None) => {
                            let Some(source) = base else {
                                continue;
                            };
                            eval.window_from_rows(
                                query, window, args, source, labels, BUDGET, counters,
                            )
                            .map(|rows| &*derived.insert(rows))
                        }
                    };
                    let output = match output {
                        // A list that could not be computed has no rows.
                        Err(_) if counters.unavailable.is_some() => continue,
                        output => output?,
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
        return Err(Refusal::Unavailable);
    }
    Ok(false)
}

#[derive(Clone)]
pub(super) struct Entry {
    id: u32,
    parent: SlotRef,
    instance: Id,
    /// The nested patterns of `instance` down to this one.
    path: Vec<Step>,
    plan: PlanHash,
    verbs: PlanTable<InputId, (Id, PlanHash, HandlerId)>,
    pub(super) view: ViewId,
    changes: Arc<views::Changes>,
    delivered: Rc<views::Delivered>,
}

/// What a paint of a part depends on, besides the part's own delivery and its
/// place. The plans are immutable.
pub(super) struct Basis {
    pub session: BrowserSession,
    pub policy: BrowserPolicy,
}

impl PartialEq for Basis {
    /// Leaves out the parts themselves and the time, which [`Evidence`]
    /// compares. The position counts: it moves when a policy or a grant does.
    fn eq(&self, other: &Self) -> bool {
        // Each field has its name here, so that a new one does not compile
        // until it is compared or left out.
        let Self { session, policy } = self;
        let BrowserPolicy {
            space_members,
            viewer_role,
            policy_space,
            mounts: _,
            undrawn: _,
            removed,
            instance,
            targets,
            inputs,
            children,
            members,
            position,
            time: _,
            partition,
            access,
            bindings,
            floors,
        } = policy;
        let new = &other.policy;
        *session == other.session
            && *position == new.position
            && *partition == new.partition
            && *instance == new.instance
            && *policy_space == new.policy_space
            && *viewer_role == new.viewer_role
            && *space_members == new.space_members
            && *access == new.access
            && *bindings == new.bindings
            && *floors == new.floors
            && *targets == new.targets
            && *removed == new.removed
            && *inputs == new.inputs
            && *children == new.children
            && *members == new.members
    }
}

/// The basis of the current paint and its second.
pub(super) struct Evidence<'a> {
    pub basis: Basis,
    pub time: i64,
    /// Whether a label or a period ended since the given second.
    pub ended_since: &'a dyn Fn(i64) -> bool,
}

#[cfg(test)]
impl Windows {
    /// The data that each shown part was last computed from. A part that a
    /// paint keeps has the same allocation as before.
    pub fn drawn(&self) -> impl Iterator<Item = &Rc<views::Delivered>> {
        self.entries.iter().map(|entry| &entry.delivered)
    }
}

impl Entry {
    /// The plan and the handler of a verb that the page passes in.
    pub fn verb(&self, input: InputId) -> Option<(PlanHash, HandlerId)> {
        let (_, plan, handler) = *self.verbs.get(&input)?;
        Some((plan, handler))
    }
}

#[derive(Clone, Default)]
pub(super) struct Windows {
    /// The evidence of the last paint, and its second.
    painted: Option<(Rc<Basis>, i64)>,
    renderer: BrowserMounts,
    entries: Vec<Entry>,
    addresses: Vec<(u32, InstanceRef)>,
    next: u32,
    texts: Vec<SlotRef>,
}

impl Windows {
    pub(super) fn changed(&self, old: &Self) -> bool {
        self.entries.len() != old.entries.len()
            || self.entries.iter().zip(&old.entries).any(|(a, b)| {
                a.id != b.id
                    || a.verbs != b.verbs
                    || a.instance != b.instance
                    || a.path != b.path
                    || crate::render::Mounted::root_changed(
                        self.renderer.root(a.id),
                        old.renderer.root(b.id),
                    )
            })
    }

    /// Forgets what only the next paint would need.
    pub(super) fn painted(&mut self) {
        self.painted = None;
        for entry in &mut self.entries {
            entry.changes = Default::default();
            entry.delivered = Default::default();
        }
    }

    /// The children that are drawn, each with the slot that shows it.
    pub(super) fn parts(&self) -> impl Iterator<Item = provenance::Part<'_>> {
        self.entries.iter().filter_map(|entry| {
            let mut slot = entry.parent.clone();
            let owner = slots::explicit(&mut slot.instance);
            let in_page = *owner & slots::CHILD != 0;
            *owner &= !slots::CHILD;
            Some(provenance::Part {
                in_page,
                slot,
                root: self.renderer.root(entry.id)?,
            })
        })
    }

    /// The instances that the server draws, each with its plan. A nested pattern
    /// belongs to the instance around it.
    pub(super) fn instances(&self) -> impl Iterator<Item = (&[u8], PlanHash)> {
        let whole = self.entries.iter().filter(|entry| entry.path.is_empty());
        whole.map(|entry| (entry.instance.as_bytes().as_slice(), entry.plan))
    }

    pub(super) fn occurrence(
        &self,
        painted: &InstanceRef,
        subscription: u32,
    ) -> Option<slots::Occurrence<'_>> {
        let (key, node) = self.renderer.mounted(painted)?;
        let entry = self.entries.iter().find(|e| e.id == key)?;
        Some(slots::Occurrence {
            subscription,
            instance: entry.instance.as_bytes(),
            path: &entry.path,
            plan: node.plan,
            template: node.template,
            row: node.row.as_ref(),
            arm: node.arm.as_ref(),
            owner: slots::Owner::Window(entry),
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
        plans: &PlanMap<PlanHash, SharedPlan>,
        mounts: &[views::Mount],
        undrawn: &[views::Undrawn],
        confirmed: &views::Delivered,
        evidence: Evidence,
        evaluator: &Evaluator,
        roots: &mut RenderBatch,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        ids: &mut PlanTable<u32, u32>,
    ) -> Result<Vec<Command>, Refusal> {
        self.renderer.share_typed(subscriptions);
        let Evidence {
            basis,
            time,
            ended_since,
        } = evidence;
        let reuse = self
            .painted
            .as_ref()
            .is_some_and(|(painted, at)| **painted == basis && *at <= time && !ended_since(*at));
        self.painted = Some((Rc::new(basis), time));
        let mut output = vec![];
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
        // and scalar slots. Only rendered views have an entry in `rendered`.
        let confirmed_rows = OnceCell::new();
        let by_row = || {
            let mut rows = Confirmed::new();
            for ((query, _), output) in confirmed {
                let shown = output.iter().flat_map(|o| &o.rows);
                rows.extend(shown.map(|row| ((*query, row.id), row)));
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
            let (contract, reference) = match site {
                TemplateNode::Application { sub_plan, .. } => match host.sub_plans[sub_plan].target
                {
                    SubPlanTarget::Reference { interface } => {
                        let Some(Binding::Column { field }) =
                            host.interface.ref_sites.get(sub_plan)
                        else {
                            return Err(Refusal::Unavailable);
                        };
                        (Some(interface), Some(*field))
                    }
                    SubPlanTarget::Plan { hash } if hash == m.plan => (None, None),
                    _ => return Err(Refusal::Unavailable),
                },
                // The view of an instance reads nothing through the host's contract.
                TemplateNode::MemberView { .. } => (None, None),
                _ => return Err(Refusal::InvalidInput),
            };
            let child = plans.get(&m.plan).ok_or(Refusal::Missing)?.verified();
            if contract.is_some_and(|id| !host.accepts_slot(id, &child)) {
                return Err(Refusal::Unavailable);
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
                let eval = if let Some(entry) = owner_entry {
                    nested = Evaluator {
                        plan: &host,
                        world: &world,
                        delivered: Some((&*entry.delivered, &[])),
                        // Query IDs and their room guards belong to one plan.
                        empty_rooms: None,
                        ..*evaluator
                    };
                    &nested
                } else {
                    evaluator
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
            let key = match site {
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
                    ChildKey::Application {
                        instance: root.instance.clone(),
                        site: site.site,
                        named: matches!(site.target, SubPlanTarget::Plan { .. }),
                        owner: matches!(site.mode, SubPlanMode::PerRow { .. }).then_some(m.row),
                        target: SubPlanTarget::Plan { hash: m.plan },
                    }
                }
                TemplateNode::MemberView {
                    interface, member, ..
                } => {
                    let field = definition.holes[member].field;
                    let Some(value) = fields.get(&field.0) else {
                        continue;
                    };
                    if self::member(value) != Some(m.instance) {
                        return Err(Refusal::Unavailable);
                    }
                    ChildKey::Member {
                        interface: *interface,
                        instance: m.instance,
                    }
                }
                _ => return Err(Refusal::InvalidInput),
            };
            let mut path = Vec::new();
            if let TemplateNode::Application { .. } = site {
                path.extend(owner_entry.into_iter().flat_map(|entry| &entry.path));
                path.push(Step {
                    template: m.template,
                    row: m.row,
                    slot: m.slot,
                });
            }
            // A new arm of a region has no element for the old drawing.
            let old_entry = (!replaced(&regions, &parent_slot.instance))
                .then(|| {
                    old.iter().position(|e| {
                        e.parent == parent_slot
                            && e.instance == m.instance
                            && e.plan == m.plan
                            && e.path == path
                    })
                })
                .flatten();
            if reuse
                && scalar.is_none()
                && let Some(pos) = old_entry
                && old[pos].view == m.view
                && Arc::ptr_eq(&old[pos].changes, &m.changes)
            {
                let entry = old.swap_remove(pos);
                rendered[index] = Some(self.entries.len());
                self.entries.push(Entry {
                    verbs,
                    path,
                    ..entry
                });
                continue;
            }
            let mut image = views::Image::new();
            views::apply(&mut image, &m.changes)?;
            let delivered = Rc::new(views::restore(&child, &image, labels)?);
            // The delivery does not name the space of a member of another space.
            let own = policies
                .entry(m.plan)
                .or_insert_with(|| cfc::PartPolicies::new(&child, &root.session, None, labels));
            let mut world = World::default();
            own.enter(&mut world);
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
                let text = match slot_text(
                    &eval,
                    m.view,
                    field,
                    &root.display,
                    labels,
                    counters,
                    BUDGET,
                ) {
                    Err(
                        Refusal::Unavailable
                        | Refusal::Missing
                        | Refusal::Denied(_)
                        | Refusal::Evidence
                        | Refusal::Handler,
                    ) => continue,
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
                Err(
                    Refusal::Unavailable
                    | Refusal::Denied(_)
                    | Refusal::Evidence
                    | Refusal::Handler,
                ) => {
                    // Leave the previous entry in `old` for the removal pass.
                    continue;
                }
                result => result?,
            };
            let local = if let Some(pos) = old_entry {
                old.swap_remove(pos).id
            } else {
                self.next = self.next.checked_add(1).ok_or(Refusal::Limit)?;
                self.next
            };
            let batch = self.renderer.browser_scene(local, Some(scene))?;
            roots.templates.extend(batch.templates);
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
                        parent: Parent::Root(_),
                    } => Command::MountSlot {
                        instance,
                        plan,
                        template,
                        parent: parent_slot.clone(),
                        step: path.last().copied(),
                        key: key.clone(),
                    },
                    other => Command::Render(other),
                });
            }
            rendered[index] = Some(self.entries.len());
            self.entries.push(Entry {
                id: local,
                parent: parent_slot,
                instance: m.instance,
                path,
                plan: m.plan,
                verbs,
                view: m.view,
                changes: m.changes.clone(),
                delivered,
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
            // The reference that chooses what the place shows, if a row has one.
            let field = match slots.get(place.slot as usize) {
                Some(TemplateNode::MemberView { member, .. }) => {
                    Some(definition.holes[member].field)
                }
                Some(TemplateNode::Application { sub_plan, .. }) => {
                    match host.interface.ref_sites.get(sub_plan) {
                        Some(Binding::Column { field }) => Some(*field),
                        _ => None,
                    }
                }
                _ => return Err(Refusal::InvalidInput),
            };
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
                                    && field.is_none_or(|field| {
                                        row.fields().is_ok_and(|fields| {
                                            fields.get(&field.0).is_some_and(refers)
                                        })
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
        Ok(removals)
    }
}

/// Finds the local handlers that a page binds to a child's verb input. A
/// forwarded handle or a capture from another instance needs the server.
pub fn parent_verbs(
    parent: &ExecutablePlan,
    child: PlanHash,
    input: InputId,
) -> Option<PlanTable<SiteId, HandlerId>> {
    let mut handlers = PlanTable::new();
    for template in parent.templates.values() {
        for node in sites(&template.root) {
            let TemplateNode::Application { sub_plan, bindings } = node else {
                continue;
            };
            let site = &parent.sub_plans[sub_plan];
            if site.target != (SubPlanTarget::Plan { hash: child }) {
                continue;
            }
            let Binding::Verb { handler, state } =
                bindings.get(&input).or_else(|| site.bindings.get(&input))?
            else {
                return None;
            };
            let bound = &parent.handlers[handler].state;
            if !state.iter().all(|(at, capture)| matches!(capture, Binding::Input { input } if bound.get(at) == Some(input)))
                || !commonfabric_core_verify::predictable(parent, *handler, |_| true)
                || handlers.insert(site.site, *handler).is_some_and(|old| old != *handler)
            {
                return None;
            }
        }
    }
    (!handlers.is_empty()).then_some(handlers)
}
