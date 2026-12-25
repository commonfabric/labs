//! Resolves visible template slots against one authenticated snapshot.

use super::*;
use crate::{
    InstalledPlan, Reference, World, cfc,
    eval::{EvalCounters, Evaluator, QueryBindings},
    runtime::Limit,
    subs::{Subscription, compose},
};
use commonfabric_core_kernel::LabelDictionary;

/// The position of an application or member view in a mounted template.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SlotRef {
    pub instance: InstanceRef,
    pub slot: u32,
}

/// State belongs to an application site and its owner, or to a member instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChildKey {
    Application {
        instance: Vec<u8>,
        site: SiteId,
        owner: Option<Id>,
        target: SubPlanTarget,
    },
    Member {
        interface: InterfaceId,
        instance: Id,
    },
}

/// A host resolves the child state and query provider at the parent's position.
pub struct ChildSnapshot<'a> {
    pub installed: &'a InstalledPlan,
    pub instance: Vec<u8>,
    pub world: &'a World,
    pub provider: Option<&'a dyn QueryBindings>,
    pub view: ViewId,
}

/// Resolves instance identities and the reader's declared minimum text.
pub trait Snapshot {
    fn child(
        &self,
        key: &ChildKey,
        inputs: &PlanTable<InputId, Datum>,
    ) -> Result<ChildSnapshot<'_>, Refusal>;
    /// Resolve a contract input using the installed provider's local table.
    fn slot_input(&self, _hash: PlanHash, field: ExportFieldId) -> Option<InputId> {
        Some(InputId(field.0))
    }
    /// Resolves a host-owned query, collection, output, or verb reference.
    fn reference(
        &self,
        _parent: &Subscription,
        _row: Option<&OutputRow>,
        _binding: &Binding,
    ) -> Result<Datum, Refusal> {
        Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })
    }

    fn minimum(
        &self,
        interface: InterfaceId,
        instance: Id,
    ) -> Result<(ExportFieldId, Datum), Refusal>;
}

/// Slot mounts and ordinary edits share one ordered stream of instance IDs.
#[derive(Debug, Eq, PartialEq)]
pub enum Command {
    Render(Change),
    SlotError {
        parent: SlotRef,
    },
    MountSlot {
        instance: u32,
        plan: PlanHash,
        template: TemplateId,
        parent: SlotRef,
        key: ChildKey,
    },
    Minimum {
        parent: SlotRef,
        text: Option<Datum>,
    },
}

#[derive(Default)]
pub struct ComposedBatch {
    pub templates: Vec<Registration>,
    pub commands: Vec<Command>,
}

#[derive(Clone)]
struct Child {
    key: ChildKey,
    root: Option<Rc<Mounted>>,
    minimum: Option<Datum>,
}

/// Whether an instance lies in a region that has changed its arm. Region
/// addresses are implicit, so the new arm reuses them.
pub(crate) fn replaced(regions: &crate::Seen<InstanceRef>, mut instance: &InstanceRef) -> bool {
    while let InstanceRef::Region(parent, _) = instance {
        if regions.contains(instance) {
            return true;
        }
        instance = parent;
    }
    false
}

/// One composed subscription. A failed refresh publishes no partial hierarchy.
#[derive(Clone, Default)]
pub struct Composition {
    renderer: Renderer,
    root: Option<Rc<Mounted>>,
    children: PlanTable<SlotRef, Child>,
}

/// The subscription renderer owns the root and has already compared it.
pub(crate) struct MountedRoot<'a> {
    pub node: Option<&'a Mounted>,
    pub changes: &'a [Change],
    pub first_child: u32,
}

impl Composition {
    pub fn refresh(
        &mut self,
        evaluator: &Evaluator,
        request: &Subscription,
        snapshot: &dyn Snapshot,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        fuel: u64,
    ) -> Result<ComposedBatch, Refusal> {
        self.refresh_from(evaluator, request, snapshot, labels, counters, fuel, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn refresh_from(
        &mut self,
        evaluator: &Evaluator,
        request: &Subscription,
        snapshot: &dyn Snapshot,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        fuel: u64,
        mounted: Option<MountedRoot<'_>>,
    ) -> Result<ComposedBatch, Refusal> {
        let mut frame = Frame {
            snapshot,
            labels,
            counters,
            fuel,
            renderer: self.renderer.clone(),
            previous: &self.children,
            providers: PlanTable::new(),
            patterns: PlanTable::new(),
            replaced: crate::Seen::new(),
            children: Default::default(),
            output: ComposedBatch::default(),
        };
        let source = Source {
            evaluator,
            request,
            inputs: &PlanTable::new(),
        };
        let root = if let Some(mounted) = mounted {
            frame.renderer.reserve_below(mounted.first_child);
            for change in mounted.changes {
                frame.remember_region(change);
            }
            if let Some(node) = mounted.node {
                frame.visit(source, node, 0)?;
            }
            None
        } else {
            frame.paint(source, self.root.as_deref(), None, 0)?
        };
        self.renderer = frame.renderer;
        self.root = root;
        let output = frame.output;
        self.children = crate::table(frame.children);
        Ok(output)
    }

    /// Returns the current child event binding and its captured row.
    pub fn event<'a>(
        &self,
        plan: &'a crate::VerifiedPlan,
        gesture: &crate::client::Gesture,
    ) -> Result<(&ChildKey, &'a EventBinding, Option<&OutputRow>), Refusal> {
        let (key, mount) = 'find: {
            for child in self.children.values() {
                if let Some(root) = &child.root
                    && let Some(mount) = root.find(&gesture.instance)
                {
                    break 'find (&child.key, mount);
                }
            }
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            });
        };
        if mount.plan != plan.hash() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let def = &plan.executable().templates[&mount.template];
        let (name, binding) = event_binding(&def.root, &mut (gesture.binding as usize))
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
        if *name != gesture.event_type {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        Ok((key, binding, mount.row.as_ref()))
    }
}

/// Keep captured values available when an application forwards an input.
#[derive(Clone, Copy)]
struct Source<'a> {
    evaluator: &'a Evaluator<'a>,
    request: &'a Subscription,
    inputs: &'a PlanTable<InputId, Datum>,
}

struct Frame<'a> {
    snapshot: &'a dyn Snapshot,
    labels: &'a mut LabelDictionary,
    counters: &'a mut EvalCounters,
    fuel: u64,
    renderer: Renderer,
    previous: &'a PlanTable<SlotRef, Child>,
    replaced: crate::Seen<InstanceRef>,
    providers: PlanTable<(PlanHash, InterfaceId, ViewId, PlanHash), Option<ViewId>>,
    patterns: PlanTable<PlanHash, PlanTable<SubPlanUseId, FieldId>>,
    children: Vec<(SlotRef, Child)>,
    output: ComposedBatch,
}

impl Frame<'_> {
    fn paint(
        &mut self,
        source: Source<'_>,
        previous: Option<&Mounted>,
        parent: Option<(&SlotRef, &ChildKey)>,
        depth: usize,
    ) -> Result<Option<Rc<Mounted>>, Refusal> {
        let Source {
            evaluator, request, ..
        } = source;
        if depth >= 32 {
            return Err(Refusal::Limit);
        }
        let start = self.counters.fuel_used;
        let scene = compose(evaluator, request, self.labels, self.counters, self.fuel)?;
        self.charge(self.counters.fuel_used - start)?;
        let mut batch = RenderBatch::default();
        let root = self.renderer.render(previous, scene, &mut batch)?;
        self.output.templates.append(&mut batch.templates);
        for change in batch.changes {
            self.remember_region(&change);
            let command = match (parent, change) {
                (
                    Some((slot, key)),
                    Change::Mount {
                        instance,
                        plan,
                        template,
                        parent: Parent::Root,
                    },
                ) => Command::MountSlot {
                    instance,
                    plan,
                    template,
                    parent: slot.clone(),
                    key: key.clone(),
                },
                (_, change) => Command::Render(change),
            };
            self.output.commands.push(command);
        }
        if let Some(root) = &root {
            self.visit(source, root, depth)?;
        }
        Ok(root.map(Rc::new))
    }

    /// Spends fuel that the page has left, or records that it has too little.
    fn charge(&mut self, fuel: u64) -> Result<(), Refusal> {
        let Some(left) = self.fuel.checked_sub(fuel) else {
            self.counters.limit.get_or_insert((Limit::Fuel, self.fuel));
            return Err(Refusal::Limit);
        };
        self.fuel = left;
        Ok(())
    }

    fn remember_region(&mut self, change: &Change) {
        if let Change::SetRegion {
            instance, region, ..
        } = change
        {
            self.replaced
                .insert(InstanceRef::Region(Box::new(instance.clone()), *region));
        }
    }

    fn visit(&mut self, source: Source<'_>, root: &Mounted, depth: usize) -> Result<(), Refusal> {
        root.visit_slots(&mut |owner, slot, node| {
            let address = SlotRef {
                instance: owner.instance.clone(),
                slot,
            };
            self.slot(source, address, node, owner.row.as_ref(), depth + 1)
        })
    }

    fn slot(
        &mut self,
        source: Source<'_>,
        address: SlotRef,
        slot: &Slot,
        row: Option<&OutputRow>,
        depth: usize,
    ) -> Result<(), Refusal> {
        let Source {
            evaluator, request, ..
        } = source;
        self.charge(1)?;
        let old = self
            .previous
            .get(&address)
            .filter(|_| !replaced(&self.replaced, &address.instance));
        let mut inputs = PlanTable::new();
        let key = match slot {
            Slot::Member(_, _, None) => {
                self.clear(&address, old);
                return Ok(());
            }
            Slot::Member(interface, _, Some(instance)) => ChildKey::Member {
                interface: *interface,
                instance: *instance,
            },
            Slot::Application(id, bindings) => {
                let sub = &evaluator.plan().sub_plans[id];
                let owner = match sub.mode {
                    SubPlanMode::Once => None,
                    SubPlanMode::PerRow { .. } => Some(
                        row.ok_or_else(|| {
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::Missing
                        })?
                        .id,
                    ),
                };
                let mut target = sub.target.clone();
                if matches!(target, SubPlanTarget::Reference { .. }) {
                    let pattern = if let Some(Binding::Column { field }) =
                        evaluator.plan().interface.ref_sites.get(id)
                    {
                        Some(*field)
                    } else if let Some(fields) = self.patterns.get(&request.plan) {
                        fields.get(id).copied()
                    } else {
                        let mut fields = PlanTable::new();
                        for node in evaluator.plan().queries.values().flat_map(|q| &q.nodes) {
                            if let Operator::PerRowRef {
                                sub_plan, pattern, ..
                            } = node.operator
                                && fields
                                    .insert(sub_plan, pattern)
                                    .is_some_and(|old| old != pattern)
                            {
                                return Err({
                                    eprintln!("REF {}:{}", file!(), line!());
                                    Refusal::InvalidInput
                                });
                            }
                        }
                        let pattern = fields.get(id).copied();
                        self.patterns.insert(request.plan, fields);
                        pattern
                    };
                    if let Some(pattern) = pattern {
                        let reference = row
                            .ok_or_else(|| {
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::Missing
                            })?
                            .field(pattern)?;
                        if !cfc::readable(reference, evaluator.session.clearance(), self.labels)
                            .map_err(|_| {
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::Refused
                            })?
                        {
                            return Err({
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::Refused
                            });
                        }
                        if reference.reason().is_some() {
                            self.clear(&address, old);
                            return Ok(());
                        }
                        let reference = match &*reference.value {
                            Value::Some(inner) => inner,
                            Value::Undefined => {
                                self.clear(&address, old);
                                return Ok(());
                            }
                            _ => reference,
                        };
                        let Value::Reference(Reference::Pattern { use_id, bindings }) =
                            &*reference.value
                        else {
                            return Err({
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::InvalidInput
                            });
                        };
                        let Some(bound) = evaluator.plan().sub_plans.get(use_id) else {
                            self.slot_error(&address, old);
                            return Ok(());
                        };
                        target = bound.target.clone();
                        inputs = bindings.clone();
                    }
                }
                for (input, binding) in &sub.bindings {
                    if !bindings.contains_key(input) {
                        inputs.insert(*input, self.capture(source, row, binding)?);
                    }
                }
                for (input, binding) in bindings.iter() {
                    let mut value = self.capture(source, row, binding)?;
                    let mut input = *input;
                    if evaluator.plan().interface.ref_sites.contains_key(id) {
                        let SubPlanTarget::Plan { hash } = target else {
                            self.slot_error(&address, old);
                            return Ok(());
                        };
                        let Some(mapped) = self.snapshot.slot_input(hash, ExportFieldId(input.0))
                        else {
                            self.slot_error(&address, old);
                            return Ok(());
                        };
                        if let Value::Reference(Reference::Field { row, field, .. }) = &*value.value
                        {
                            let mut datum = evaluator
                                .world
                                .rows
                                .get(row)
                                .and_then(|r| r.fields.get(field))
                                .ok_or_else(|| {
                                    eprintln!("REF {}:{}", file!(), line!());
                                    Refusal::Missing
                                })?
                                .clone();
                            datum.label = cfc::observe(self.labels, &datum.label, &value.label)?;
                            value = datum;
                        }
                        input = mapped;
                        if inputs.contains_key(&input) {
                            self.slot_error(&address, old);
                            return Ok(());
                        }
                    }
                    inputs.insert(input, value);
                }
                ChildKey::Application {
                    instance: request.instance.clone(),
                    site: sub.site,
                    owner,
                    target,
                }
            }
        };
        let dynamic = matches!(slot,Slot::Application(id,_) if evaluator.plan().interface.ref_sites.contains_key(id));
        // A position whose child has a failed input shows nothing (LANG-92).
        // The child stays without an input that its viewer may not read.
        if inputs.values().any(Datum::empties_child) {
            self.clear(&address, old);
            return Ok(());
        }
        let child = match self.snapshot.child(&key, &inputs) {
            Err(Refusal::Missing | Refusal::Refused | Refusal::InvalidInput) if dynamic => {
                self.slot_error(&address, old);
                return Ok(());
            }
            result => result?,
        };
        let verified = child.installed.verified();
        let plan = verified.executable();
        // A value below what the child requires is a failed input (LABEL-92).
        if !cfc::meets_requirements(plan, &child.world.integrity, &inputs, self.labels) {
            self.clear(&address, old);
            return Ok(());
        }
        let mut scalar = None;
        let view = match slot {
            Slot::Member(interface, view, _) => {
                let pair = (request.plan, *interface, *view, verified.hash());
                if let Some(resolved) = self.providers.get(&pair) {
                    *resolved
                } else {
                    let resolved = evaluator
                        .plan()
                        .member_view(*interface, *view, &verified)
                        .map_err(|_| {
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::Refused
                        })?;
                    self.providers.insert(pair, resolved);
                    resolved
                }
            }
            Slot::Application(id, _) => {
                let ChildKey::Application { target, .. } = &key else {
                    unreachable!()
                };
                if let SubPlanTarget::Plan { hash } = target
                    && *hash != verified.hash()
                {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
                if let SubPlanTarget::Reference { interface } =
                    evaluator.plan().sub_plans[id].target
                    && if dynamic {
                        !evaluator.plan().accepts_slot(interface, &verified)
                    } else {
                        !plan.interface.provides.contains_key(&interface)
                    }
                {
                    if dynamic {
                        self.slot_error(&address, old);
                        return Ok(());
                    }
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
                if evaluator.plan().interface.ref_outputs.contains_key(id) {
                    let Some((view, field)) = evaluator.plan().slot_output(*id, &verified) else {
                        self.slot_error(&address, old);
                        return Ok(());
                    };
                    scalar = Some(field);
                    Some(view)
                } else {
                    Some(child.view)
                }
            }
        };
        let mut current = Child {
            key,
            root: None,
            minimum: None,
        };
        let same = old.filter(|old| old.key == current.key);
        if let ChildKey::Member {
            interface,
            instance,
        } = current.key
            && view.is_none()
        {
            let contract = evaluator
                .plan()
                .interface
                .requires
                .get(&interface)
                .or_else(|| evaluator.plan().interface.provides.get(&interface))
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?;
            let (field, text) = self.snapshot.minimum(interface, instance)?;
            let column = contract.outputs.get(&field).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let mut matches = plan.interface.provides[&interface]
                .outputs
                .values()
                .filter(|f| f.name.accepts(&column.name));
            let provided = matches.next().ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if matches.next().is_some()
                || plan.types[provided.ty.ty.0 as usize] != TypeDef::String
                || evaluator.plan().types[column.ty.ty.0 as usize] != TypeDef::String
                || !matches!(*text.value, Value::Text(_))
                || !cfc::readable(&text, evaluator.session.clearance(), self.labels)
                    .map_err(|_| Refusal::Refused)?
                || !cfc::sink_allowed(
                    &SinkClass::Text,
                    false,
                    &text,
                    evaluator.world,
                    &request.display,
                    self.labels,
                )?
            {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            if same.and_then(|old| old.minimum.as_ref()) != Some(&text) {
                self.clear(&address, old);
                self.output.commands.push(Command::Minimum {
                    parent: address.clone(),
                    text: Some(text.clone()),
                });
            }
            current.minimum = Some(text);
        } else {
            let previous = same.filter(|old| old.minimum.is_none());
            if previous.is_none() {
                self.clear(&address, old);
            }
            let sub = Subscription {
                plan: verified.hash(),
                view: view.ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?,
                instance: child.instance,
                parameters: vec![],
                window: Default::default(),
                space: request.space.clone(),
                session: request.session.clone(),
                display: request.display.clone(),
            };
            let mut world = std::borrow::Cow::Borrowed(child.world);
            for (id, datum) in inputs.iter_mut() {
                let input = plan.inputs.get(id).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?;
                *datum = crate::eval::with_presence(plan, input.ty, datum.clone());
                // The child goes on without what its viewer may not read, which can
                // be one field of a record.
                crate::eval::types::check_bound(plan, input.ty, datum, None, true).inspect_err(
                    |_| {
                        cfc::Cause::ChildInput.refused();
                    },
                )?;
                if world.inputs.contains_key(id) {
                    world.to_mut().inputs.remove(id);
                }
            }
            // Only a server can answer a wish. Where nothing binds the wish of a
            // child, each expression that uses it fails by itself (LANG-114).
            let unanswered = Datum::new(
                Value::Reason(UnavailableReason::Error),
                self.labels.public(),
            );
            for (query, def) in &plan.queries {
                for parameter in &def.parameters {
                    let ParameterSource::Input { input } = parameter.source else {
                        continue;
                    };
                    let value = match inputs.get(&input) {
                        Some(value) => value,
                        None if plan.inputs[&input].wish.is_some()
                            && !world.inputs.contains_key(&input) =>
                        {
                            &unanswered
                        }
                        None => continue,
                    };
                    world
                        .to_mut()
                        .query_parameters
                        .insert((*query, parameter.id), value.clone());
                }
            }
            let bindings = PlanTable::new();
            let authority = PlanTable::new();
            let mut eval = Evaluator::new(
                &verified,
                &world,
                evaluator.session,
                evaluator.identity,
                &bindings,
                &authority,
            );
            eval.query_bindings = child.provider;
            if let Some(field) = scalar {
                let text = crate::client::projected::slot_text(
                    &eval,
                    sub.view,
                    field,
                    &sub.display,
                    self.labels,
                    self.counters,
                )?;
                self.output.commands.push(Command::Minimum {
                    parent: address.clone(),
                    text: Some(text.clone()),
                });
                current.minimum = Some(text);
            } else {
                current.root = self.paint(
                    Source {
                        evaluator: &eval,
                        request: &sub,
                        inputs: &inputs,
                    },
                    previous.and_then(|old| old.root.as_deref()),
                    Some((&address, &current.key)),
                    depth,
                )?;
            }
        }
        self.children.push((address, current));
        Ok(())
    }

    fn slot_error(&mut self, address: &SlotRef, previous: Option<&Child>) {
        self.clear(address, previous);
        self.output.commands.push(Command::SlotError {
            parent: address.clone(),
        });
    }

    fn clear(&mut self, address: &SlotRef, previous: Option<&Child>) {
        if let Some(child) = previous {
            if let Some(root) = &child.root {
                self.output.commands.push(Command::Render(Change::Unmount {
                    instance: root.instance.clone(),
                }));
            } else if child.minimum.is_some() {
                self.output.commands.push(Command::Minimum {
                    parent: address.clone(),
                    text: None,
                });
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn capture(
        &mut self,
        source: Source<'_>,
        row: Option<&OutputRow>,
        binding: &Binding,
    ) -> Result<Datum, Refusal> {
        let Source {
            evaluator, request, ..
        } = source;
        let value = match *binding {
            Binding::Input { input } => match source.inputs.get(&input) {
                Some(value) => value.clone(),
                None => evaluator.passed_input(input, self.labels)?,
            },
            Binding::Column { field } => row
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?
                .field(field)?
                .clone(),
            Binding::Constant { constant } => evaluator.constant(constant, self.labels)?,
            Binding::Compute { function } => {
                let (value, used) =
                    evaluator.computed_capture(function, row, self.labels, self.fuel)?;
                self.fuel -= used;
                self.counters.fuel_used += used;
                return Ok(value);
            }
            Binding::FieldRef { row: column, field } => {
                let source = row
                    .ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Missing
                    })?
                    .field(column)?;
                match &*source.value {
                    Value::Reference(Reference::Row(key)) => Datum::new(
                        Value::Reference(Reference::Field {
                            row: key.clone(),
                            field,
                            writable: true,
                        }),
                        source.label.clone(),
                    ),
                    Value::Reason(_) => source.clone(),
                    _ => {
                        return Err({
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::InvalidInput
                        });
                    }
                }
            }
            _ => self.snapshot.reference(request, row, binding)?,
        };
        if !cfc::readable(&value, evaluator.session.clearance(), self.labels).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })? {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        Ok(value)
    }
}

impl Evaluator<'_> {
    /// Evaluate a computed application input identically for local rendering
    /// and for a host projecting the child's window (LANG-54, LANG-89).
    pub fn computed_capture(
        &self,
        function: FunctionId,
        row: Option<&OutputRow>,
        labels: &mut LabelDictionary,
        fuel: u64,
    ) -> Result<(Datum, u64), Refusal> {
        let mut args = Vec::new();
        if !self.plan().functions[function.0 as usize]
            .body
            .parameters
            .is_empty()
        {
            args.push(
                Self::capture_row(
                    labels,
                    self.plan(),
                    function,
                    row.ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Missing
                    })?,
                )
                .inspect_err(|_| {
                    cfc::Cause::ChildInput.refused();
                })?,
            );
        }
        let run = self
            .capture_function(function, args, labels, fuel)
            .inspect_err(|_| {
                cfc::Cause::ChildInput.refused();
            })?;
        cfc::event_admitted(&run, self.session.clearance(), labels)?;
        let value = run.result.map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        if !cfc::readable(&value, self.session.clearance(), labels).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })? {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        Ok((value, run.fuel_used))
    }
    /// A local projection can retain explicit presence wrappers that a
    /// delivered row flattens. Give computed bindings the same typed row
    /// and preserve the labels of both presence and payload.
    fn capture_row(
        labels: &mut LabelDictionary,
        plan: &ExecutablePlan,
        function: FunctionId,
        row: &OutputRow,
    ) -> Result<Datum, Refusal> {
        let ty = plan.functions[function.0 as usize].body.parameters[0];
        let TypeDef::Row { fields } = &plan.types[ty.0 as usize] else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let mut record = None;
        let columns = row.fields()?;
        for (&id, value) in columns {
            let Value::Some(inner) = &*value.value else {
                continue;
            };
            let field = fields.get(&FieldId(id)).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
            if field.optional
                && !matches!(plan.types[field.ty.0 as usize], TypeDef::Optional { .. })
            {
                if *inner.value == Value::Undefined {
                    return Err(Refusal::InvalidInput);
                }
                let values = record.get_or_insert_with(|| columns.clone());
                let label = cfc::join(labels, &value.label, &inner.label)?;
                let mut payload = inner.clone();
                payload.label = label;
                values.insert(id, payload);
            }
        }
        Ok(match record {
            Some(values) => Datum::new(Value::Record(values), row.record.label.clone()),
            None => row.record.clone(),
        })
    }
}
