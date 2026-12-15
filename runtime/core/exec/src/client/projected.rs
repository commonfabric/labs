//! Composes checked provider windows with the same renderer and gesture
//! bindings as a top-level subscription. Mount identity includes the parent
//! slot, so repeated occurrences of one instance keep separate DOM nodes.

use super::*;
use crate::render::{ChildKey, Command, Parent, SlotRef};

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
    let mut tree = BrowserMounts::default();
    let batch = tree.browser_scene(1, Some(scene))?;
    let mut result = vec![];
    for id in batch.changes.iter().filter_map(address) {
        if let Some((_, owner)) = tree.mounted(&id)
            && !sites(&eval.plan().templates[&owner.template].root).is_empty()
            && let Some(row) = &owner.row
        {
            result.push((owner.template, row.clone()));
        }
    }
    Ok(result)
}

#[derive(Clone)]
struct Entry {
    id: u32,
    parent: SlotRef,
    instance: Id,
    plan: PlanHash,
    verbs: PlanTable<InputId, (Id, PlanHash, HandlerId)>,
}

#[derive(Clone, Default)]
pub(super) struct Windows {
    renderer: BrowserMounts,
    entries: Vec<Entry>,
    addresses: Vec<(u32, InstanceRef)>,
    next: u32,
}

impl Windows {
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
        if let EventBindingTarget::VerbRef {
            reference: Binding::Input { input },
        } = binding.target
        {
            let (_, host, handler) = *entry.verbs.get(&input)?;
            target = host;
            binding.target = EventBindingTarget::Handler { handler };
        }
        Some(slots::EventSource {
            id,
            plan: entry.plan,
            instance: entry.instance.as_bytes().to_vec(),
            world: Default::default(),
            row: node.row.clone(),
            binding,
            projected: Some(target),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        id: u32,
        subscriptions: &BrowserMounts,
        root: &Subscription,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
        mounts: &[views::Mount],
        roots: &mut RenderBatch,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        identity: &SpaceIdentity,
        ids: &mut PlanTable<u32, u32>,
    ) -> Result<Vec<Command>, Refusal> {
        let mut output = vec![];
        let mut old = std::mem::take(&mut self.entries);
        self.addresses
            .retain(|(p, a)| *p != 0 || subscriptions.mounted(a).is_some_and(|(i, _)| i == id));
        for addr in roots.changes.iter().filter_map(address) {
            let mut local = addr.clone();
            let n = slots::explicit(&mut local);
            // The renderer's own IDs live below the high bit. Reserve the
            // upper half of the local map for subscription-owned parents.
            ids.insert(*n | slots::CHILD, *n);
            if !self.addresses.contains(&(0, addr.clone())) {
                self.addresses.push((0, addr));
            }
        }
        for m in mounts {
            let parent = if m.parent == 0 {
                0
            } else {
                self.entries
                    .get(m.parent as usize - 1)
                    .ok_or(Refusal::Missing)?
                    .id
            };
            let (owner, template) = self
                .addresses
                .iter()
                .find_map(|(p, addr)| {
                    if *p != parent {
                        return None;
                    }
                    let (k, node) = if *p == 0 {
                        subscriptions.mounted(addr)?
                    } else {
                        self.renderer.mounted(addr)?
                    };
                    (k == if *p == 0 { id } else { *p }
                        && node.template == m.template
                        && node.row.as_ref()?.id == m.row)
                        .then_some((addr.clone(), node))
                })
                .ok_or(Refusal::Missing)?;
            let host = plans[&template.plan].verified();
            let mut parent_slot = SlotRef {
                instance: owner,
                slot: m.slot,
            };
            if parent == 0 {
                *slots::explicit(&mut parent_slot.instance) |= slots::CHILD;
            }
            let mut verbs = PlanTable::new();
            let key = match sites(&host.templates[&m.template].root)
                .get(m.slot as usize)
                .ok_or(Refusal::Missing)?
            {
                TemplateNode::Application { sub_plan, bindings } => {
                    let site = &host.sub_plans[sub_plan];
                    if site.target != (SubPlanTarget::Plan { hash: m.plan }) {
                        return Err(Refusal::Refused);
                    }
                    let mut captures = site.bindings.clone();
                    captures.extend(bindings.clone());
                    for (input, binding) in captures {
                        let route = match binding {
                            Binding::Verb { handler, .. } => {
                                Some((endpoint(m.row, handler, input), template.plan, handler))
                            }
                            // A nested application may forward a verb through a
                            // query column. Only the immediate owner's verified
                            // endpoints can provide a destination for that handle.
                            Binding::Column { field } if m.parent != 0 => {
                                let value = template
                                    .row
                                    .as_ref()
                                    .ok_or(Refusal::Missing)?
                                    .field(field)?;
                                member(value).and_then(|id| {
                                    self.entries[m.parent as usize - 1]
                                        .verbs
                                        .values()
                                        .find(|route| route.0 == id)
                                        .copied()
                                })
                            }
                            Binding::Input { input } if m.parent != 0 => self.entries
                                [m.parent as usize - 1]
                                .verbs
                                .get(&input)
                                .copied(),
                            _ => None,
                        };
                        if let Some(route) = route {
                            verbs.insert(input, route);
                        }
                    }
                    ChildKey::Application {
                        instance: root.instance.clone(),
                        site: site.site,
                        owner: Some(m.row),
                        target: site.target.clone(),
                    }
                }
                TemplateNode::MemberView {
                    interface, member, ..
                } => {
                    let field = host.templates[&m.template].holes[member].field;
                    if self::member(
                        template
                            .row
                            .as_ref()
                            .ok_or(Refusal::Missing)?
                            .field(field)?,
                    ) != Some(m.instance)
                    {
                        return Err(Refusal::Refused);
                    }
                    ChildKey::Member {
                        interface: *interface,
                        instance: m.instance,
                    }
                }
                _ => return Err(Refusal::InvalidInput),
            };
            let child = plans.get(&m.plan).ok_or(Refusal::Missing)?.verified();
            let mut image = views::Image::new();
            views::apply(&mut image, &m.changes)?;
            let delivered = views::restore(&child, &image, labels)?;
            let world = World::default();
            let bindings = Default::default();
            let authority = Default::default();
            let mut eval = Evaluator::new(
                &child,
                &world,
                &root.session,
                identity,
                &bindings,
                &authority,
            );
            eval.delivered = Some((&delivered, &[]));
            let sub = Subscription {
                plan: m.plan,
                instance: m.instance.as_bytes().to_vec(),
                view: m.view,
                parameters: vec![],
                window: Default::default(),
                ..root.clone()
            };
            let scene = crate::subs::compose(&eval, &sub, labels, counters, BUDGET)?;
            let local = if let Some(pos) = old.iter().position(|e| {
                e.parent == parent_slot && e.instance == m.instance && e.plan == m.plan
            }) {
                old.swap_remove(pos).id
            } else {
                self.next = self.next.checked_add(1).ok_or(Refusal::Limit)?;
                self.next
            };
            let batch = self.renderer.browser_scene(local, Some(scene))?;
            roots.templates.extend(batch.templates);
            for change in batch.changes {
                if let Some(addr) = address(&change)
                    && !self.addresses.contains(&(local, addr.clone()))
                {
                    self.addresses.push((local, addr));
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
            self.entries.push(Entry {
                id: local,
                parent: parent_slot,
                instance: m.instance,
                plan: m.plan,
                verbs,
            });
        }
        let mut removals = vec![];
        for entry in old {
            let mut changes = vec![];
            self.renderer.unsubscribe(entry.id, &mut changes);
            let mut owner = entry.parent.instance.clone();
            let n = slots::explicit(&mut owner);
            let retained = if *n & slots::CHILD != 0 {
                *n &= !slots::CHILD;
                subscriptions
                    .mounted(&owner)
                    .is_some_and(|(sub, _)| sub == id)
            } else {
                self.renderer
                    .mounted(&owner)
                    .is_some_and(|(sub, _)| self.entries.iter().any(|e| e.id == sub))
            };
            if retained {
                removals.extend(changes.into_iter().map(Command::Render));
            }
        }
        removals.append(&mut output);
        self.addresses
            .retain(|(p, a)| *p == 0 || self.renderer.mounted(a).is_some_and(|(i, _)| i == *p));
        Ok(removals)
    }
}
