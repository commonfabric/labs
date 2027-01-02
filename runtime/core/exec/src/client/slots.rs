//! Joins composition-local mount IDs to the browser session's event namespace.

use super::*;
use crate::{
    Reference, Row,
    eval::{OutputRow, QueryBindings, QueryOutput},
    render::{ChildKey, ChildSnapshot, Command, Composition, Parent},
    runtime::QueryOrder,
};
use commonfabric_core_ir::identity::{Cause, Partition, mint};
use std::cell::{Cell, OnceCell};

/// Root edits precede their slot commands. Both use the same template registry.
#[derive(Default)]
pub struct BrowserBatch {
    pub roots: RenderBatch,
    pub children: Vec<Command>,
}

impl std::ops::Deref for BrowserBatch {
    type Target = RenderBatch;
    fn deref(&self) -> &Self::Target {
        &self.roots
    }
}

#[derive(Clone, Default)]
pub(super) struct Trees {
    trees: PlanTable<u32, Tree>,
    next: u32,
}

#[derive(Clone, Default)]
struct Tree {
    windows: Option<projected::Windows>,
    composition: Composition,
    ids: PlanTable<u32, u32>,
    active: Vec<Rc<Context>>,
}

pub(super) struct Context {
    pub(super) view: ViewId,
    key: ChildKey,
    hash: PlanHash,
    instance: Vec<u8>,
    world: World,
    visible: Option<World>,
    arrays: PlanTable<InputId, QueryOutput>,
    verbs: PlanTable<InputId, HandlerId>,
}

impl QueryBindings for Context {
    fn input(
        &self,
        id: InputId,
        args: &PlanTable<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal> {
        if !args.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        self.arrays.get(&id).cloned().ok_or(Refusal::Missing)
    }
    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Missing)
    }
    fn project(&self, _: &Operator, _: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Missing)
    }
}

/// Where a painted template is. A press on the template and a text editor in it
/// take the instance and the plan that they address from here.
pub(super) struct Occurrence<'a> {
    /// The subscription that shows it.
    pub subscription: u32,
    pub instance: &'a [u8],
    /// The nested patterns of the instance around it, from the outside.
    pub path: &'a [Step],
    pub plan: PlanHash,
    pub template: TemplateId,
    /// The list item that it shows.
    pub row: Option<&'a OutputRow>,
    pub arm: Option<&'a Rc<()>>,
    pub owner: Owner<'a>,
}

/// What has painted a template.
pub(super) enum Owner<'a> {
    /// The subscription, from its own plan.
    Page,
    /// The server, in a slot of the page.
    Window(&'a projected::Entry),
    /// The browser, in a slot of the page.
    Child(&'a Context),
}

impl Occurrence<'_> {
    /// Finds the event binding of a gesture on a template in a slot.
    pub fn event(
        &self,
        gesture: &Gesture,
        plans: &PlanMap<PlanHash, SharedPlan>,
    ) -> Option<EventSource> {
        let hash = self.plan;
        let plan = plans.get(&hash)?.verified();
        let def = &plan.templates[&self.template];
        let (_, binding) = render::event_binding(&def.root, &mut (gesture.binding as usize))
            .filter(|(name, _)| **name == gesture.event_type)?;
        let mut binding = binding.clone();
        let parent = match (&self.owner, &binding.target) {
            (
                Owner::Child(context),
                EventBindingTarget::VerbRef {
                    reference: Binding::Input { input },
                },
            ) => context.verbs.get(input).copied(),
            _ => None,
        };
        let (world, projected) = match self.owner {
            Owner::Page => return None,
            Owner::Child(context) => (context.world.clone(), None),
            Owner::Window(entry) => {
                let mut target = hash;
                if let EventBindingTarget::VerbRef {
                    reference: Binding::Input { input },
                } = binding.target
                {
                    let (host, handler) = entry.verb(input)?;
                    target = host;
                    binding.target = EventBindingTarget::Handler { handler };
                }
                (Default::default(), Some(target))
            }
        };
        Some(EventSource {
            plan: hash,
            instance: self.instance.to_vec(),
            world,
            row: self.row.cloned(),
            binding,
            projected,
            parent,
        })
    }
}

pub(super) struct EventSource {
    pub plan: PlanHash,
    pub instance: Vec<u8>,
    pub world: World,
    pub row: Option<OutputRow>,
    pub binding: EventBinding,
    pub projected: Option<PlanHash>,
    pub parent: Option<HandlerId>,
}

// An independently installed child sends its session inputs to the same
// durable instance that receives its events. Local mounts own their own rows.
pub(super) fn child_owner(policy: &BrowserPolicy, plan: PlanHash, mount: Id) -> [u8; 32] {
    *policy.targets.get(&plan).unwrap_or(&mount).as_bytes()
}

/// Retain only bound private slots after a commit. Server deltas update captured rows.
pub(super) fn bound_user_edit(
    plan: &crate::VerifiedPlan,
    policy: &BrowserPolicy,
    instance: &[u8],
    edit: &Staged,
) -> bool {
    let RowChange::Set(key, field, _) = &edit.change else {
        return false;
    };
    let Ok(owner) = instance.try_into() else {
        return false;
    };
    plan.relations[&key.relation].scope == Scope::PerUser
        && policy.children.get(&plan.hash()).is_some_and(|inputs| {
            inputs
                .values()
                .any(|slot| slot.relation == key.relation && slot.field == *field)
        })
        && *key
            == session_key(
                child_owner(policy, plan.hash(), Id::from_bytes(owner)),
                key.relation,
                policy.partition,
            )
}

pub(super) fn explicit(instance: &mut InstanceRef) -> &mut u32 {
    match instance {
        InstanceRef::Explicit(id) => id,
        InstanceRef::Region(parent, _) => explicit(parent),
    }
}

pub(super) const CHILD: u32 = 1 << 31;

impl Tree {
    /// The number that the renderer of a child gave to a painted template.
    fn local(&self, painted: &InstanceRef) -> Option<InstanceRef> {
        let mut painted = painted.clone();
        let target = explicit(&mut painted);
        *target = *self.ids.iter().find(|(_, global)| *global == target)?.0;
        Some(painted)
    }
}

#[cfg(test)]
impl Trees {
    pub fn windows_of(&self, id: u32) -> &projected::Windows {
        self.trees[&id].windows.as_ref().unwrap()
    }
}

impl Trees {
    /// Checks the rows of embedded controls and the verbs supplied by parents.
    pub fn changed(&self, id: u32, old: &Self) -> bool {
        let Some(old) = old.trees.get(&id) else {
            return self.trees.contains_key(&id);
        };
        let Some(tree) = self.trees.get(&id) else {
            return true;
        };
        match (&tree.windows, &old.windows) {
            (Some(new), Some(old)) => new.changed(old),
            (None, None) => {
                tree.active.len() != old.active.len()
                    || tree
                        .active
                        .iter()
                        .zip(&old.active)
                        .any(|(a, b)| a.key != b.key || a.hash != b.hash || a.verbs != b.verbs)
                    || tree
                        .composition
                        .children()
                        .map(|(slot, _)| slot)
                        .ne(old.composition.children().map(|(slot, _)| slot))
                    || tree
                        .composition
                        .children()
                        .zip(old.composition.children())
                        .any(|((_, a), (_, b))| a.changed(b))
            }
            _ => true,
        }
    }

    /// Whether the server draws the children of a subscription.
    pub fn server_draws(&self, id: u32) -> bool {
        self.trees
            .get(&id)
            .is_some_and(|tree| tree.windows.is_some())
    }

    /// Gives a row another identifier in the children that the browser draws.
    pub fn rekey(&mut self, id: u32, from: Id, to: Id, changes: &mut Vec<Change>) {
        let Some(tree) = self.trees.get_mut(&id) else {
            return;
        };
        let mut local = Vec::new();
        tree.composition.rekey(from, to, &mut local);
        for mut change in local {
            if let Change::Rekey { list, .. } = &mut change {
                let list = explicit(&mut list.instance);
                *list = tree.ids[list];
            }
            changes.push(change);
        }
    }

    /// Child plans needed to interpret gestures on this paint.
    pub(super) fn painted_plans(&self) -> impl Iterator<Item = PlanHash> + '_ {
        self.trees.values().flat_map(|tree| {
            let composed = tree.active.iter().map(|context| context.hash);
            let projected = tree
                .windows
                .iter()
                .flat_map(|windows| windows.parts().map(|part| part.root.plan));
            composed.chain(projected)
        })
    }

    /// Resolves a committed gesture against its originating child mount.
    pub(super) fn session_world(&self, event: &Pending) -> Option<&World> {
        self.trees
            .get(&event.subscription)?
            .active
            .iter()
            .find(|context| context.hash == event.plan && context.instance == event.instance)
            .map(|context| &context.world)
    }

    /// Returns the painted world of an instance that one of the subscriptions
    /// which `within` admits draws.
    pub(super) fn drawn(
        &self,
        plan: PlanHash,
        instance: &[u8],
        within: impl Fn(u32) -> bool,
    ) -> Option<&World> {
        self.trees
            .iter()
            .filter(|(id, _)| within(**id))
            .flat_map(|(_, tree)| &tree.active)
            .find(|context| context.hash == plan && context.instance == instance)
            .map(|context| &context.world)
    }

    /// The instances in the slots of the subscriptions that `within` admits, each
    /// with its plan. This browser or the server draws them.
    pub(super) fn instances(
        &self,
        within: impl Fn(u32) -> bool,
    ) -> impl Iterator<Item = (&[u8], PlanHash)> {
        let trees = self.trees.iter().filter(move |(id, _)| within(**id));
        trees.flat_map(|(_, tree)| {
            let active = tree.active.iter();
            let here = active.map(|context| (context.instance.as_slice(), context.hash));
            here.chain(tree.windows.iter().flat_map(projected::Windows::instances))
        })
    }

    /// Keeps what an earlier page showed in its parts, without the data behind it.
    /// A gesture on that page uses the data that the part has now.
    pub(super) fn painted(mut self) -> Self {
        for tree in self.trees.values_mut() {
            tree.windows
                .iter_mut()
                .for_each(projected::Windows::painted);
            for context in &mut tree.active {
                *context = Rc::new(Context {
                    view: context.view,
                    key: context.key.clone(),
                    hash: context.hash,
                    instance: context.instance.clone(),
                    world: Default::default(),
                    visible: None,
                    arrays: Default::default(),
                    verbs: context.verbs.clone(),
                });
            }
        }
        self
    }

    pub fn remove(&mut self, id: u32) {
        self.trees.remove(&id);
    }

    /// Moves the embedded views of one subscription out.
    pub fn take(&mut self, id: u32) -> Self {
        let taken = self.trees.remove(&id).map(|it| (id, it));
        Self {
            trees: taken.into_iter().collect(),
            next: 0,
        }
    }

    /// Everything that the page shows of a subscription. Also returns whether the
    /// view itself shows `painted`, and the number that its renderer gave it.
    pub fn shown<'a>(
        &'a self,
        subscription: u32,
        page: Option<&'a render::Mounted>,
        painted: &InstanceRef,
    ) -> Option<(provenance::Shown<'a>, bool, InstanceRef)> {
        let tree = self.trees.get(&subscription);
        let in_page = page.is_some_and(|page| page.find(painted).is_some());
        let instance = if in_page {
            painted.clone()
        } else {
            tree?.local(painted)?
        };
        let mut parts = Vec::new();
        if let Some(windows) = tree.and_then(|tree| tree.windows.as_ref()) {
            parts.extend(windows.parts());
        } else if let Some(tree) = tree {
            let children = tree.composition.children();
            parts.extend(children.map(|(slot, root)| provenance::Part {
                in_page: *explicit(&mut slot.instance.clone()) & CHILD == 0,
                slot: slot.clone(),
                root,
            }));
        }
        Some((provenance::Shown { page, parts }, in_page, instance))
    }

    /// Finds a painted template in an embedded view of a subscription.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn occurrence(&self, subscription: u32, painted: &InstanceRef) -> Option<Occurrence<'_>> {
        let tree = self.trees.get(&subscription)?;
        let painted = tree.local(painted)?;
        if let Some(windows) = &tree.windows {
            return windows.occurrence(&painted, subscription);
        }
        let (key, path, node) = tree.composition.mounted_path(&painted)?;
        let plan = node.plan;
        let context = (tree.active.iter()).find(|c| c.hash == plan && c.key == *key)?;
        Some(Occurrence {
            subscription,
            instance: &context.instance,
            path,
            plan,
            template: node.template,
            row: node.row.as_ref(),
            arm: node.arm.as_ref(),
            owner: Owner::Child(context),
        })
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn refresh(
        &mut self,
        source: Paint<'_>,
        roots: &mut RenderBatch,
        out: &mut Vec<Command>,
    ) -> Result<(), Refusal> {
        let Paint {
            id,
            sub,
            evaluator,
            library,
            root,
            typed,
            remaining,
            labels,
            counters,
        } = source;
        let tree = self.trees.entry(id).or_default();
        // Subscription mounts keep their browser IDs. Local child mounts use
        // the upper half so a nested slot cannot alias a subscription slot.
        for change in &roots.changes {
            if let Change::Mount { instance, .. } = change {
                if *instance >= CHILD {
                    return Err(Refusal::Limit);
                }
                tree.ids.insert(*instance, *instance);
            }
        }
        let batch = tree.composition.refresh_from(
            evaluator,
            sub,
            &library,
            labels,
            counters,
            remaining,
            Some(render::MountedRoot {
                node: root,
                changes: &roots.changes,
                first_child: CHILD,
                typed,
            }),
        )?;
        tree.active = library.into_contexts();
        for template in batch.templates {
            if template.plan != sub.plan {
                roots.templates.push(template);
            }
        }
        self.translate(id, batch.commands.into_iter(), out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn windows(
        &mut self,
        id: u32,
        subscriptions: &BrowserMounts,
        root: &Subscription,
        plans: &PlanMap<PlanHash, SharedPlan>,
        mounts: &[views::Mount],
        undrawn: &[views::Undrawn],
        confirmed: &views::Delivered,
        evidence: super::projected::Evidence,
        evaluator: &Evaluator,
        roots: &mut RenderBatch,
        out: &mut Vec<Command>,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
    ) -> Result<(), Refusal> {
        let tree = self.trees.entry(id).or_default();
        let commands = tree.windows.get_or_insert_default().paint(
            id,
            subscriptions,
            root,
            plans,
            mounts,
            undrawn,
            confirmed,
            evidence,
            evaluator,
            roots,
            labels,
            counters,
            &mut tree.ids,
        )?;
        self.translate(id, commands.into_iter(), out)
    }

    fn translate(
        &mut self,
        id: u32,
        commands: impl Iterator<Item = Command>,
        out: &mut Vec<Command>,
    ) -> Result<(), Refusal> {
        let tree = self.trees.get_mut(&id).ok_or(Refusal::Missing)?;
        for mut command in commands {
            let mount = match &command {
                Command::MountSlot { instance, .. }
                | Command::Render(Change::Mount { instance, .. }) => Some(*instance),
                _ => None,
            };
            if let Some(local) = mount {
                self.next = self
                    .next
                    .checked_add(1)
                    .filter(|id| *id < CHILD)
                    .ok_or(Refusal::Limit)?;
                tree.ids.insert(local, CHILD | self.next);
            }
            let id = |id: &mut u32| -> Result<(), Refusal> {
                *id = *tree.ids.get(id).ok_or(Refusal::Missing)?;
                Ok(())
            };
            match &mut command {
                Command::MountSlot {
                    instance, parent, ..
                } => {
                    id(instance)?;
                    id(explicit(&mut parent.instance))?;
                }
                Command::Minimum { parent, .. } => id(explicit(&mut parent.instance))?,
                Command::Render(change) => match change {
                    Change::Mount {
                        instance, parent, ..
                    } => {
                        id(instance)?;
                        let Parent::ListItem(list) = parent else {
                            return Err(Refusal::InvalidInput);
                        };
                        id(explicit(&mut list.instance))?;
                    }
                    Change::Unmount { instance }
                    | Change::SetHole { instance, .. }
                    | Change::SetRegion { instance, .. } => id(explicit(instance))?,
                    Change::ListInsert { list, item, .. } => {
                        id(item)?;
                        id(explicit(&mut list.instance))?;
                    }
                    Change::ListMove { list, .. }
                    | Change::ListRemove { list, .. }
                    | Change::ListReason { list, .. }
                    | Change::Rekey { list, .. } => id(explicit(&mut list.instance))?,
                    Change::Refused { .. }
                    | Change::Ended { .. }
                    | Change::Unreturned { .. }
                    | Change::Restated { .. }
                    | Change::ViewRefused { .. }
                    | Change::Baseline
                    | Change::TextLost
                    | Change::Outdated
                    | Change::Threw { .. } => {}
                },
            }
            out.push(command);
        }
        Ok(())
    }
}

pub(super) struct Paint<'a> {
    pub id: u32,
    pub sub: &'a Subscription,
    pub evaluator: &'a Evaluator<'a>,
    pub library: Library<'a>,
    pub root: Option<&'a render::Mounted>,
    pub typed: render::Typed,
    pub remaining: u64,
    pub labels: &'a mut LabelDictionary,
    pub counters: &'a mut EvalCounters,
}

// Snapshot returns references valid through recursive composition. Allocate
// contexts in stable pages and retain only the mounted ones after publication.
type Page = OnceCell<Vec<OnceCell<Rc<Context>>>>;
pub(super) struct Library<'a> {
    plans: &'a PlanMap<PlanHash, SharedPlan>,
    policy: &'a BrowserPolicy,
    request: &'a Subscription,
    identity: &'a SpaceIdentity,
    first_ids: &'a PlanMap<Id, Id>,
    state: &'a [SessionOverlay],
    pending: &'a [Pending],
    subscription: &'a BrowserSubscription,
    bases: PlanTable<PlanHash, Result<World, Refusal>>,
    support: crate::runtime::RowTable<Row>,
    members: crate::runtime::RowTable<Row>,
    minimum: PlanTable<(InterfaceId, Id), (ExportFieldId, Datum)>,
    pages: Vec<Page>,
    count: Cell<usize>,
    public: TimedLabel,
}

type MemberText = ((InterfaceId, Id), (ExportFieldId, Datum));

// A minimum value is a field of the reader's row. Keep the membership
// and handle labels even when the field itself has a public label.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn member_text(
    plan: &ExecutablePlan,
    labels: &mut LabelDictionary,
    minimum: &mut Vec<MemberText>,
    existence: &TimedLabel,
    ty: TypeId,
    value: &Datum,
    field: &dyn Fn(FieldId) -> Option<Datum>,
) -> Result<(), Refusal> {
    let (
        TypeDef::Reference {
            kind: RefKind::Instance { interface },
        },
        Value::Reference(Reference::Handle(id)),
    ) = (&plan.types[ty.0 as usize], &*value.value)
    else {
        return Ok(());
    };
    let Some(contract) = plan
        .interface
        .requires
        .get(interface)
        .or_else(|| plan.interface.provides.get(interface))
    else {
        return Ok(());
    };
    for (&export, column) in &contract.outputs {
        if plan.types[column.ty.ty.0 as usize] == TypeDef::String
            && let Some(mut text) = field(FieldId(export.0))
        {
            for source in [existence, &value.label] {
                text.label = crate::cfc::observe(labels, &text.label, source)?;
            }
            minimum.push(((*interface, *id), (export, text)));
            break;
        }
    }
    Ok(())
}

impl<'a> Library<'a> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn new(
        core: &'a BrowserCore,
        labels: &mut LabelDictionary,
        policy: &'a BrowserPolicy,
        request: &'a Subscription,
        evaluator: &Evaluator<'a>,
        snapshot: &'a super::Snapshot,
        references: &crate::runtime::RowTable<Row>,
    ) -> Result<Self, Refusal> {
        let image = &snapshot.views;
        let mut bases = PlanTable::new();
        let mut minimum = Vec::new();
        let mut pending = vec![request.plan];
        for &member in policy.members.values() {
            pending.push(member);
        }
        for &child in policy.children.keys() {
            pending.push(child);
        }
        let mut seen = PlanSet::new();
        while let Some(hash) = pending.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let Some(installed) = core.plans.get(&hash) else {
                continue;
            };
            let verified = installed.verified();
            let plan = verified.executable();
            for dependency in plan.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = dependency.target {
                    pending.push(hash);
                }
            }
            if hash == request.plan {
                continue;
            }
            // A member's finished view supplies no complete list.
            let mut world = World {
                prediction_lists: Some(Default::default()),
                ..World::default()
            };
            let mut evidence = policy.clone();
            evidence
                .bindings
                .retain(|id, _| evaluator.plan().policies.get(id) == plan.policies.get(id));
            // An unmounted creation site can require policies supplied only by
            // a future instance. Retain its exact refusal for any attempted
            // mount, including it in provider ambiguity checks in the meantime.
            let base = evaluator.session.floors(plan).and_then(|floors| {
                evidence.floors = floors;
                crate::cfc::resolve(plan, &evidence, &snapshot.classes, labels, &mut world)?;
                Ok(world)
            });
            bases.insert(hash, base);
        }
        let mut members = crate::runtime::RowTable::default();
        for (key, row) in image.values().flat_map(|o| &o.members) {
            let hash = policy.members.get(&key.id).ok_or(Refusal::Missing)?;
            let installed = core.plans.get(hash).ok_or(Refusal::Missing)?;
            let verified = installed.verified();
            members.insert(
                key.clone(),
                views::restore_row(verified.executable(), key, row, request, labels)?,
            );
        }
        let parent = evaluator.plan();
        let mut support = views::restore_support(parent, image, request, labels)?;
        // `references` has the rows that this page's rows refer to. The page
        // itself does not see them, so that they extend no list.
        for (key, row) in references {
            // The server's copy has the declared labels. It is never older, because
            // the tab changes only rows that the server never sends as references.
            if !support.contains_key(key) {
                support.insert(key.clone(), row.clone());
            }
        }
        for (key, row) in &evaluator.world.rows {
            if !evaluator.in_scope(key) {
                continue;
            }
            if !support.contains_key(key) {
                support.insert(key.clone(), row.clone());
            }
            if !row
                .fields
                .values()
                .any(|v| matches!(*v.value, Value::Reference(Reference::Handle(_))))
            {
                continue;
            }
            let membership = crate::cfc::row_membership(evaluator.world, key, labels)?;
            let existence = labels
                .join_ids(&membership, &row.existence)
                .map_err(|_| Refusal::Refused)?;
            let mut fields = PlanTable::new();
            for (&field, value) in &row.fields {
                let ty = &parent.relations[&key.relation].fields[&field].ty;
                fields.insert(
                    field,
                    crate::cfc::project_field(
                        evaluator.world,
                        (key.relation, field),
                        ty,
                        Some(value),
                        labels,
                    )?,
                );
            }
            for (field, value) in &fields {
                let ty = parent.relations[&key.relation].fields[field].ty.ty;
                member_text(parent, labels, &mut minimum, &existence, ty, value, &|id| {
                    fields.get(&id).cloned()
                })?;
            }
        }
        if let Some((delivered, _)) = evaluator.delivered {
            for &(view, slot) in image.keys() {
                let def = &parent.views[&view];
                let TypeDef::Row { fields } = &parent.types[def.row_type.0 as usize] else {
                    return Err(Refusal::InvalidInput);
                };
                let Some(Ok(output)) = delivered.get(&(def.query, slot)) else {
                    continue;
                };
                for row in &output.rows {
                    let label = labels
                        .join_ids(&output.existence, &row.record.label)
                        .map_err(|_| Refusal::Refused)?;
                    for (&id, value) in row.fields()? {
                        let ty = fields.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?.ty;
                        member_text(parent, labels, &mut minimum, &label, ty, value, &|id| {
                            row.field(id).ok().cloned()
                        })?;
                    }
                }
            }
        }
        Ok(Self {
            support,
            members,
            plans: &core.plans,
            policy,
            request,
            identity: evaluator.identity,
            first_ids: &core.first_ids,
            state: &core.session_local,
            pending: &core.pending,
            subscription: &snapshot.request,
            bases,
            minimum: crate::table(minimum),
            pages: crate::map_vec(0..256, |_| OnceCell::new()),
            count: Cell::new(0),
            public: labels.public(),
        })
    }
    fn into_contexts(self) -> Vec<Rc<Context>> {
        let mut contexts = Vec::with_capacity(self.count.get());
        for page in self.pages {
            if let Some(page) = page.into_inner() {
                for cell in page {
                    if let Some(context) = cell.into_inner() {
                        contexts.push(context);
                    }
                }
            }
        }
        contexts
    }
    fn provider(&self, interface: InterfaceId) -> Result<PlanHash, Refusal> {
        let mut matches = self.bases.keys().filter(|h| {
            self.plans[h]
                .verified()
                .executable()
                .interface
                .provides
                .contains_key(&interface)
        });
        let hash = *matches.next().ok_or(Refusal::Missing)?;
        if matches.next().is_some() {
            return Err(Refusal::Refused);
        }
        Ok(hash)
    }
}

impl render::Snapshot for Library<'_> {
    fn first_id(&self, row: Id) -> Id {
        self.first_ids.get(&row).copied().unwrap_or(row)
    }

    fn has_member(&self, instance: Id) -> bool {
        self.policy.members.contains_key(&instance)
    }

    fn slot_input(&self, hash: PlanHash, field: ExportFieldId) -> Option<InputId> {
        self.plans
            .get(&hash)?
            .verified()
            .interface
            .ref_inputs
            .get(&field)
            .copied()
    }
    fn minimum(
        &self,
        interface: InterfaceId,
        instance: Id,
    ) -> Result<(ExportFieldId, Datum), Refusal> {
        self.minimum
            .get(&(interface, instance))
            .cloned()
            .ok_or(Refusal::Missing)
    }
    fn reference(
        &self,
        parent: &Subscription,
        row: Option<&OutputRow>,
        input: InputId,
        binding: &Binding,
    ) -> Result<Datum, Refusal> {
        let Binding::Verb { handler, .. } = binding else {
            return Err(Refusal::Missing);
        };
        if parent.plan != self.request.plan {
            return Err(Refusal::Missing);
        }
        let row = row.ok_or(Refusal::Missing)?;
        let handle = projected::endpoint(row.id, *handler, input);
        Ok(Datum::new(
            Value::Reference(Reference::Handle(handle)),
            row.record.label.clone(),
        ))
    }

    fn child(
        &self,
        key: &ChildKey,
        inputs: &PlanTable<InputId, Datum>,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<ChildSnapshot<'_>, Refusal> {
        let (hash, instance) = match key {
            ChildKey::Member {
                instance,
                interface,
            } => {
                let hash = match self.policy.members.get(instance) {
                    Some(hash) => *hash,
                    None => self.provider(*interface)?,
                };
                (hash, *instance)
            }
            ChildKey::Application {
                instance,
                site,
                owner,
                target,
                ..
            } => {
                let hash = match target {
                    SubPlanTarget::Plan { hash } => *hash,
                    SubPlanTarget::Reference { interface } => self.provider(*interface)?,
                };
                let partition = crate::map_vec(instance, |&b| u16::from(b));
                let parent = mint(
                    self.identity,
                    &Cause::State {
                        owner: Id::from_bytes(self.policy.instance),
                        site: *site,
                        partition: Partition::Session(&partition),
                    },
                );
                let scope = mint(
                    self.identity,
                    &Cause::State {
                        owner: parent,
                        site: *site,
                        partition: Partition::Space,
                    },
                );
                let id = mint(
                    self.identity,
                    &Cause::State {
                        owner: scope,
                        site: SiteId(*owner.unwrap_or(scope).as_bytes()),
                        partition: Partition::Space,
                    },
                );
                (hash, id)
            }
        };
        let installed = self.plans.get(&hash).ok_or(Refusal::Missing)?;
        let verified = installed.verified();
        let plan = verified.executable();
        let view = plan
            .interface
            .web_presentation()
            .or_else(|| {
                plan.views.iter().find_map(|(&id, def)| {
                    (def.template.is_some() && !plan.interface.presentations.contains_key(&id))
                        .then_some(id)
                })
            })
            .unwrap_or(ViewId(0));
        let mut world = self.bases.get(&hash).ok_or(Refusal::Missing)?.clone()?;
        // Copy only reachable rows, never the whole parent window per mount.
        let mut pending = Vec::with_capacity(inputs.len());
        for value in inputs.values() {
            pending.push(value);
        }
        while let Some(value) = pending.pop() {
            if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
                &*value.value
                && !world.rows.contains_key(key)
                && let Some(row) = self.support.get(key)
                && let Some(relation) = plan.relations.get(&key.relation)
            {
                if relation.scope != Scope::PerSpace {
                    world
                        .partitions
                        .insert(key.clone(), self.policy.partition.to_le_bytes().to_vec());
                }
                for (&id, field) in &row.fields {
                    let ty = &relation.fields.get(&id).ok_or(Refusal::InvalidInput)?.ty;
                    // A value that the row lacks fails only where it is used.
                    if !field.failed() && !valid_input(plan, ty, field) {
                        return Err(Refusal::InvalidInput);
                    }
                }
                for value in row.fields.values() {
                    pending.push(value);
                }
                world.rows.insert(key.clone(), row.clone());
            }
            for child in value.children() {
                pending.push(child);
            }
        }
        let collection = instance;
        let instance = instance.as_bytes().to_vec();
        if let Some(bindings) = self.policy.children.get(&hash) {
            for (&input, field) in bindings {
                if inputs.contains_key(&input) {
                    continue;
                }
                let def = plan
                    .relations
                    .get(&field.relation)
                    .ok_or(Refusal::Missing)?;
                let column = def.fields.get(&field.field).ok_or(Refusal::Missing)?;
                let declared = plan.inputs.get(&input).ok_or(Refusal::Missing)?;
                // A read of an optional column gives a value that can be absent.
                let same = if column.ty.optional {
                    let read = &plan.types[declared.ty.0 as usize];
                    matches!(read, TypeDef::Optional { value } if *value == column.ty.ty)
                } else {
                    column.ty.ty == declared.ty
                };
                if !matches!(declared.kind, InputKind::Reference { .. }) && !same {
                    return Err(Refusal::InvalidInput);
                }
                let row = session_key(
                    child_owner(self.policy, hash, collection),
                    field.relation,
                    self.policy.partition,
                );
                let live =
                    if matches!(key, ChildKey::Member { .. }) && def.scope != Scope::PerSession {
                        self.members.get(&crate::RowKey {
                            relation: field.relation,
                            id: collection,
                        })
                    } else {
                        None
                    };
                if !world.rows.contains_key(&row) {
                    world.rows.insert(
                        row.clone(),
                        live.cloned().unwrap_or_else(|| Row {
                            existence: world.existence[&field.relation].clone(),
                            fields: Default::default(),
                        }),
                    );
                }
                let current = world.rows.get_mut(&row).ok_or(Refusal::Missing)?;
                if live.is_none()
                    && let Some(c) = column.default
                {
                    let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                        return Err(Refusal::InvalidInput);
                    };
                    let label = &world.field_labels[&(field.relation, field.field)];
                    current
                        .fields
                        .insert(field.field, crate::eval::constant_datum(value, label));
                }
                world
                    .partitions
                    .insert(row.clone(), self.policy.partition.to_le_bytes().to_vec());
                world.inputs.insert(input, (row, field.field));
            }
        }
        if let ChildKey::Application { named, .. } = key {
            world.own_created_instances(plan, collection, &self.public);
            let passed = |id: &InputId| inputs.contains_key(id) || world.inputs.contains_key(id);
            let left_out = crate::eval::left_out(plan, *named, passed).map(|id| (id, collection));
            world.left_out = left_out.collect();
        }
        apply_session(
            &mut world,
            self.state,
            &self.request.space,
            &instance,
            &verified,
            self.policy.partition,
        );
        let mut verbs = PlanTable::new();
        if let ChildKey::Application {
            site,
            instance: parent,
            ..
        } = key
            && parent == &self.request.instance
        {
            let root = self.plans[&self.request.plan].verified();
            for &input in inputs.keys() {
                let declared = plan.inputs.get(&input).ok_or(Refusal::InvalidInput)?;
                if matches!(
                    plan.types[declared.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Verb { .. }
                    }
                ) && let Some(routes) = projected::parent_verbs(&root, hash, input)
                    && let Some(handler) = routes.get(site)
                {
                    verbs.insert(input, *handler);
                }
            }
        }
        let mut arrays = PlanTable::new();
        for (&input, datum) in inputs {
            if let Value::Array(items) = &*datum.value {
                let rows = crate::map_vec(items.iter().enumerate(), |(i, item)| {
                    let ordinal = i as u64;
                    let id = match &*item.value {
                        Value::Reference(Reference::Row(key)) => key.id,
                        _ => mint(
                            self.identity,
                            &Cause::Occurrence {
                                collection,
                                ingress: input.0.into(),
                                ordinal,
                            },
                        ),
                    };
                    OutputRow {
                        id,
                        record: item.clone(),
                        order: Rc::new(QueryOrder::Ordinal(ordinal)),
                    }
                });
                arrays.insert(
                    input,
                    QueryOutput {
                        rows,
                        existence: datum.label.clone(),
                        cursors: Default::default(),
                    },
                );
            }
        }
        // The list of an absent instance has no rows.
        for (&list, member) in &plan.interface.member_inputs {
            if let Some(instance) = inputs.get(&member.instance)
                && matches!(*instance.value, Value::Undefined)
            {
                let nothing = QueryOutput {
                    rows: vec![],
                    existence: instance.label.clone(),
                    cursors: Default::default(),
                };
                arrays.insert(list, nothing);
            }
        }
        let n = self.count.get();
        let page = self
            .pages
            .get(n / 256)
            .ok_or(Refusal::Limit)?
            .get_or_init(|| crate::map_vec(0..256, |_| OnceCell::new()));
        self.count.set(n + 1);
        // A remote edit can change what an embedded handler read. Replay
        // from the current mount before drawing it, and keep the base for
        // a following gesture that needs to track its dependencies.
        let mut visible = None;
        let mut failed = PlanSet::new();
        // The server computes the views of a part that the page draws inside it.
        let computed = PlanKeys::new();
        let replay = Replay {
            through: u64::MAX,
            request: self.subscription,
            local: self.state,
            plan: &verified,
            computed: &computed,
            identity: self.identity,
            session: &self.request.session,
        };
        for event in self.pending.iter().filter(|event| {
            event.predict
                && event.space == self.request.space
                && event.plan == hash
                && event.instance == instance
        }) {
            event.replay(
                &replay,
                visible.get_or_insert_with(|| world.clone()),
                labels,
                None,
                &mut failed,
            );
        }
        let ctx = page[n % 256].get_or_init(|| {
            Rc::new(Context {
                visible,
                view,
                key: key.clone(),
                hash,
                instance: instance.clone(),
                world,
                arrays,
                verbs,
            })
        });
        Ok(ChildSnapshot {
            installed,
            instance,
            world: ctx.visible.as_ref().unwrap_or(&ctx.world),
            confirmed: ctx.visible.as_ref().map(|_| &ctx.world),
            provider: Some(ctx.as_ref()),
            view,
        })
    }
}
