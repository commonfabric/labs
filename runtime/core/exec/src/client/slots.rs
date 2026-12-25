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
struct LocalTree {
    composition: Composition,
    ids: PlanTable<u32, u32>,
    active: Vec<Rc<Context>>,
}

impl LocalTree {
    fn event(
        &self,
        id: u32,
        gesture: &mut Gesture,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
    ) -> Option<Result<EventSource, Refusal>> {
        let target = explicit(&mut gesture.instance);
        let (&local, _) = self
            .ids
            .iter()
            .find(|(local, global)| **local >= CHILD && **global == *target)?;
        *target = local;
        for hash in self.active.iter().map(|c| c.hash).collect::<PlanSet<_>>() {
            let plan = plans[&hash].verified();
            if let Ok((key, binding, row)) = self.composition.event(&plan, gesture) {
                let Some(context) = self.active.iter().find(|c| c.hash == hash && &c.key == key)
                else {
                    return Some(Err(Refusal::Missing));
                };
                return Some(Ok(EventSource {
                    id,
                    plan: hash,
                    instance: context.instance.clone(),
                    world: context.world.clone(),
                    row: row.cloned(),
                    binding: binding.clone(),
                    projected: None,
                    host_instance: None,
                }));
            }
        }
        Some(Err(Refusal::Refused))
    }
}

#[derive(Clone, Default)]
struct Tree {
    windows: Option<projected::Windows>,
    window_ids: PlanTable<u32, u32>,
    local: LocalTree,
    projected_locals: PlanTable<u32, LocalTree>,
}

struct Context {
    key: ChildKey,
    hash: PlanHash,
    instance: Vec<u8>,
    world: World,
    arrays: PlanTable<InputId, QueryOutput>,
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

pub(super) struct EventSource {
    pub id: u32,
    pub plan: PlanHash,
    pub instance: Vec<u8>,
    pub world: World,
    pub row: Option<OutputRow>,
    pub binding: EventBinding,
    pub projected: Option<PlanHash>,
    pub host_instance: Option<Id>,
}

// An independently installed child sends its session inputs to the same
// durable instance that receives its events. Local mounts own their own rows.
/// Derives a stable, deterministic instance ID for a mounted sub-plan
/// application from its root instance, immediate parent instance, call site,
/// and per-row owner (when mapped). Uses the root instance as the minting
/// identity so server projection, browser projected mounts, and browser local
/// composition all derive identical IDs across sessions and reconnects.
pub(super) fn application_id(
    root_instance: Id,
    parent_instance: &[u8],
    site: SiteId,
    owner: Option<Id>,
) -> Id {
    let identity = SpaceIdentity::new(root_instance.as_bytes());
    let partition = crate::map_vec(parent_instance, |&b| u16::from(b));
    let parent = mint(
        &identity,
        &Cause::State {
            owner: root_instance,
            site,
            partition: Partition::Session(&partition),
        },
    );
    let scope = mint(
        &identity,
        &Cause::State {
            owner: parent,
            site,
            partition: Partition::Space,
        },
    );
    mint(
        &identity,
        &Cause::State {
            owner: scope,
            site: SiteId(*owner.unwrap_or(scope).as_bytes()),
            partition: Partition::Space,
        },
    )
}

/// Resolves the unique relation matching a writable reference's `(row_type, field)`,
/// preferring `hint` from binding metadata when it matches and rejecting ambiguous
/// matches when multiple relations share the same shape.
pub(super) fn writable_relation(
    plan: &ExecutablePlan,
    hint: Option<RelationId>,
    row_type: TypeId,
    field: FieldId,
) -> Option<RelationId> {
    if let Some(rel_id) = hint
        && plan
            .relations
            .get(&rel_id)
            .is_some_and(|r| r.row_type == row_type && r.fields.contains_key(&field))
    {
        return Some(rel_id);
    }
    let mut matches = plan
        .relations
        .iter()
        .filter(|(_, r)| r.row_type == row_type && r.fields.contains_key(&field));
    let (&rel_id, _) = matches.next()?;
    matches.next().is_none().then_some(rel_id)
}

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

impl Trees {
    pub fn contains(&self, id: u32) -> bool {
        self.trees.contains_key(&id)
    }

    /// Resolves a committed gesture against its originating child mount.
    pub(super) fn session_world(&self, event: &Pending) -> Option<&World> {
        let tree = self.trees.get(&event.subscription)?;
        tree.windows
            .as_ref()
            .and_then(|windows| windows.session_world(event.plan, &event.instance))
            .or_else(|| {
                tree.local
                    .active
                    .iter()
                    .chain(tree.projected_locals.values().flat_map(|l| &l.active))
                    .find(|context| {
                        context.hash == event.plan && context.instance == event.instance
                    })
                    .map(|context| &context.world)
            })
    }

    pub(super) fn server_session_fields(
        &self,
        id: u32,
        plan: PlanHash,
        instance: &[u8],
    ) -> Option<&PlanSet<FieldUse>> {
        self.trees
            .get(&id)?
            .windows
            .as_ref()?
            .server_session_fields(plan, instance)
    }

    pub(super) fn projected_sessions(
        &self,
        id: u32,
    ) -> Vec<(PlanHash, Id, World, PlanSet<FieldUse>)> {
        self.trees
            .get(&id)
            .and_then(|tree| tree.windows.as_ref())
            .map_or_else(Vec::new, |windows| windows.session_entries())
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

    /// Finds the event binding of a gesture in an embedded view of a
    /// subscription. Returns nothing if none shows its element any more.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn event(
        &self,
        id: u32,
        gesture: &mut Gesture,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
    ) -> Option<EventSource> {
        let tree = self.trees.get(&id)?;
        let target = *explicit(&mut gesture.instance);
        if let Some(windows) = &tree.windows
            && let Some((&local, _)) = tree
                .window_ids
                .iter()
                .find(|(_, global)| **global == target)
        {
            *explicit(&mut gesture.instance) = local;
            return windows.event(gesture, plans, id);
        }
        if let Some(result) = tree.local.event(id, gesture, plans) {
            return result.ok();
        }
        for local in tree.projected_locals.values() {
            if let Some(result) = local.event(id, gesture, plans) {
                return result.ok();
            }
        }
        None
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
            remaining,
            only_local,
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
                tree.local.ids.insert(*instance, *instance);
            }
        }
        let batch = tree.local.composition.refresh_from(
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
                only_local,
            }),
        )?;
        tree.local.active = library.into_contexts();
        for template in batch.templates {
            if template.plan != sub.plan {
                roots.templates.push(template);
            }
        }
        self.translate_ids(id, TargetIds::Local, batch.commands.into_iter(), out)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn refresh_projected(
        &mut self,
        entry: u32,
        changes: &[Change],
        source: Paint<'_>,
        roots: &mut RenderBatch,
        out: &mut Vec<Command>,
    ) -> Result<(), Refusal> {
        let Paint {
            id,
            sub,
            evaluator,
            library,
            remaining,
            labels,
            counters,
            ..
        } = source;
        let tree = self.trees.get_mut(&id).ok_or(Refusal::Missing)?;
        let root = tree.windows.as_ref().and_then(|w| w.root(entry)).cloned();
        let local = tree.projected_locals.entry(entry).or_default();
        for change in changes {
            if let Change::Mount { instance, .. } = change {
                if *instance >= CHILD {
                    return Err(Refusal::Limit);
                }
                let global = *tree.window_ids.get(instance).ok_or(Refusal::Missing)?;
                local.ids.insert(*instance, global);
            }
        }
        let batch = local.composition.refresh_from(
            evaluator,
            sub,
            &library,
            labels,
            counters,
            remaining,
            Some(render::MountedRoot {
                node: root.as_ref(),
                changes,
                first_child: CHILD,
                only_local: true,
            }),
        )?;
        local.active = library.into_contexts();
        for template in batch.templates {
            if template.plan != sub.plan {
                roots.templates.push(template);
            }
        }
        self.translate_ids(
            id,
            TargetIds::ProjectedLocal(entry),
            batch.commands.into_iter(),
            out,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn windows(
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
        out: &mut Vec<Command>,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
    ) -> Result<Vec<projected::ProjectedHost>, Refusal> {
        let tree = self.trees.entry(id).or_default();
        let windows = tree.windows.get_or_insert_default();
        let (commands, hosts) = windows.paint(
            id,
            subscriptions,
            root,
            policy,
            classes,
            overlays,
            plans,
            mounts,
            undrawn,
            confirmed,
            evaluator,
            roots,
            labels,
            counters,
            &mut tree.window_ids,
        )?;
        tree.projected_locals
            .retain(|entry, _| windows.contains_entry(*entry));
        self.translate_ids(id, TargetIds::Windows, commands.into_iter(), out)?;
        Ok(hosts)
    }

    fn translate_ids(
        &mut self,
        id: u32,
        target: TargetIds,
        commands: impl Iterator<Item = Command>,
        out: &mut Vec<Command>,
    ) -> Result<(), Refusal> {
        let tree = self.trees.get_mut(&id).ok_or(Refusal::Missing)?;
        let ids = match target {
            TargetIds::Windows => &mut tree.window_ids,
            TargetIds::Local => &mut tree.local.ids,
            TargetIds::ProjectedLocal(entry) => {
                &mut tree
                    .projected_locals
                    .get_mut(&entry)
                    .ok_or(Refusal::Missing)?
                    .ids
            }
        };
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
                ids.insert(local, CHILD | self.next);
            }
            let id = |id: &mut u32| -> Result<(), Refusal> {
                *id = *ids.get(id).ok_or(Refusal::Missing)?;
                Ok(())
            };
            match &mut command {
                Command::MountSlot {
                    instance, parent, ..
                } => {
                    id(instance)?;
                    id(explicit(&mut parent.instance))?;
                }
                Command::Minimum { parent, .. } | Command::SlotError { parent } => {
                    id(explicit(&mut parent.instance))?
                }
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
                    | Change::Rekey { list, .. } => id(explicit(&mut list.instance))?,
                    Change::Refused { .. }
                    | Change::Baseline
                    | Change::Outdated
                    | Change::Threw { .. } => {}
                },
            }
            out.push(command);
        }
        Ok(())
    }
}

enum TargetIds {
    Windows,
    Local,
    ProjectedLocal(u32),
}

pub(super) struct Paint<'a> {
    pub id: u32,
    pub sub: &'a Subscription,
    pub evaluator: &'a Evaluator<'a>,
    pub library: Library<'a>,
    pub root: Option<&'a render::Mounted>,
    pub remaining: u64,
    pub only_local: bool,
    pub labels: &'a mut LabelDictionary,
    pub counters: &'a mut EvalCounters,
}

// Snapshot returns references valid through recursive composition. Allocate
// contexts in stable pages and retain only the mounted ones after publication.
type Page = OnceCell<Vec<OnceCell<Rc<Context>>>>;
pub(super) struct Library<'a> {
    plans: &'a PlanMap<PlanHash, Rc<InstalledPlan>>,
    policy: &'a BrowserPolicy,
    request: &'a Subscription,
    identity: &'a SpaceIdentity,
    state: &'a [SessionOverlay],
    bases: PlanTable<PlanHash, Result<World, Refusal>>,
    support: crate::runtime::RowTable<Row>,
    members: crate::runtime::RowTable<Row>,
    minimum: PlanTable<(InterfaceId, Id), (ExportFieldId, Datum)>,
    pages: Vec<Page>,
    count: Cell<usize>,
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
                text.label = labels
                    .join_ids(source, &text.label)
                    .map_err(|_| Refusal::Refused)?;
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
        image: &views::Image,
        classes: &PlanTable<u32, TimedLabel>,
    ) -> Result<Self, Refusal> {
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
            let mut world = World::default();
            let mut evidence = policy.clone();
            evidence
                .bindings
                .retain(|id, _| evaluator.plan().policies.get(id) == plan.policies.get(id));
            evidence
                .floors
                .retain(|id, _| evaluator.plan().policies.get(id) == plan.policies.get(id));
            // An unmounted creation site can require policies supplied only by
            // a future instance. Retain its exact refusal for any attempted
            // mount, including it in provider ambiguity checks in the meantime.
            let base =
                crate::cfc::resolve(plan, &evidence, classes, labels, &mut world).map(|_| world);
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
        for (key, row) in &evaluator.world.rows {
            if !evaluator.in_scope(key) {
                continue;
            }
            if parent.relations[&key.relation].scope == Scope::PerSpace
                && !support.contains_key(key)
            {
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
                let Some(output) = delivered.get(&(def.query, slot)) else {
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
            state: &core.session_local,
            bases,
            minimum: crate::table(minimum),
            pages: crate::map_vec(0..256, |_| OnceCell::new()),
            count: Cell::new(0),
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
    fn slot_input(&self, hash: PlanHash, field: ExportFieldId) -> Option<InputId> {
        self.plans
            .get(&hash)?
            .verified()
            .interface
            .ref_inputs
            .get(&field)
            .copied()
    }
    fn is_local_child(&self, hash: PlanHash) -> bool {
        projected::local_child(hash, &|h| {
            self.plans.get(&h).map(|plan| plan.verified().executable())
        })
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
    fn child(
        &self,
        key: &ChildKey,
        inputs: &PlanTable<InputId, Datum>,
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
            } => {
                let hash = match target {
                    SubPlanTarget::Plan { hash } => *hash,
                    SubPlanTarget::Reference { interface } => self.provider(*interface)?,
                };
                let id = application_id(
                    Id::from_bytes(self.policy.instance),
                    instance,
                    *site,
                    *owner,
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
                && relation.scope == Scope::PerSpace
            {
                for (&id, field) in &row.fields {
                    let ty = &relation.fields.get(&id).ok_or(Refusal::InvalidInput)?.ty;
                    if !valid_input(plan, ty, field) {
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
                let declared = plan.inputs.get(&input).ok_or(Refusal::Missing)?;
                let bound_ref = if inputs.contains_key(&input) {
                    if !matches!(declared.kind, InputKind::Reference { .. }) {
                        continue;
                    }
                    let paired = bindings.iter().find_map(|(&other, other_field)| {
                        (other != input && other_field == field)
                            .then(|| inputs.get(&other))
                            .flatten()
                    });
                    let Some(paired) = paired else {
                        continue;
                    };
                    Some(paired)
                } else {
                    None
                };
                let (target_rel, target_field) = match plan.types.get(declared.ty.0 as usize) {
                    Some(TypeDef::Reference {
                        kind: RefKind::Writable { row_type, field: f },
                    }) => {
                        let Some(rel_id) =
                            writable_relation(plan, Some(field.relation), *row_type, *f)
                        else {
                            continue;
                        };
                        (rel_id, *f)
                    }
                    _ => (field.relation, field.field),
                };
                let def = plan.relations.get(&target_rel).ok_or(Refusal::Missing)?;
                let column = def.fields.get(&target_field).ok_or(Refusal::Missing)?;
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
                    target_rel,
                    self.policy.partition,
                );
                let live =
                    if matches!(key, ChildKey::Member { .. }) && def.scope != Scope::PerSession {
                        self.members.get(&crate::RowKey {
                            relation: target_rel,
                            id: collection,
                        })
                    } else {
                        None
                    };
                if !world.rows.contains_key(&row) {
                    world.rows.insert(
                        row.clone(),
                        live.cloned().unwrap_or_else(|| Row {
                            existence: world.existence[&target_rel].clone(),
                            fields: Default::default(),
                        }),
                    );
                }
                let current = world.rows.get_mut(&row).ok_or(Refusal::Missing)?;
                if let Some(value) = bound_ref {
                    current.fields.insert(target_field, value.clone());
                } else if live.is_none()
                    && let Some(c) = column.default
                {
                    let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                        return Err(Refusal::InvalidInput);
                    };
                    let label = &world.field_labels[&(target_rel, target_field)];
                    current
                        .fields
                        .insert(target_field, crate::eval::constant_datum(value, label));
                }
                world
                    .partitions
                    .insert(row.clone(), self.policy.partition.to_le_bytes().to_vec());
                world.inputs.insert(input, (row, target_field));
            }
        }
        apply_session(
            &mut world,
            self.state,
            &self.request.space,
            &instance,
            hash,
            self.policy.partition,
        );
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
        let n = self.count.get();
        let page = self
            .pages
            .get(n / 256)
            .ok_or(Refusal::Limit)?
            .get_or_init(|| crate::map_vec(0..256, |_| OnceCell::new()));
        self.count.set(n + 1);
        let ctx = page[n % 256].get_or_init(|| {
            Rc::new(Context {
                key: key.clone(),
                hash,
                instance: instance.clone(),
                world,
                arrays,
            })
        });
        Ok(ChildSnapshot {
            installed,
            instance,
            world: &ctx.world,
            provider: Some(ctx.as_ref()),
            view,
        })
    }
}
