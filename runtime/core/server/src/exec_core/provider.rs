//! Resolves verified application sites and durable member projections at the
//! same snapshot as their parent query.

use super::*;
use crate::{
    directory::application::{inputs, passed_on},
    resolve::Passed,
};
use commonfabric_core_exec::{
    Datum, Reference, Refusal, RowKey, VerifiedPlan, World,
    across::transfer,
    eval::{OutputRow, QueryBindings, QueryOutput},
    members::Member,
    runtime::QueryOrder,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use commonfabric_core_store::instances::{InterfaceCell, InterfaceRow};
use std::rc::Rc;

type MemberText<'a> =
    dyn FnMut(Member, InterfaceId, ExportFieldId, &mut LabelDictionary) -> Option<Datum> + 'a;

/// The instances that declare the members of one contract.
#[derive(Default)]
struct Owners<'a> {
    /// Each instance, the label of the path to it, and its members.
    found: BTreeMap<[u8; 32], Owner<'a>>,
    /// The fields that no instance supplies to this reader, each with the label
    /// of the path that should lead to it.
    missing: Vec<(ExportFieldId, Label)>,
    /// Queries with no provider and the labels of their paths.
    missing_queries: Vec<(ExportQueryId, Label)>,
}

type Owner<'a> = (
    &'a commonfabric_core_store::instances::InstanceSource,
    Label,
    composition::MemberSelection,
);

/// What one person can reach through the references of an image.
struct Reach<'a> {
    visible: &'a dyn Fn(Id) -> bool,
    /// Whether the existence of an instance has a label of its own. Every
    /// member of a wrapper asks this for the same instances.
    protected: Box<dyn Fn(Id) -> HostResult<bool> + 'a>,
    reader: crate::resolve::PathReader<'a>,
    labels: &'a LabelStore,
    time: u64,
}

pub(crate) struct Provider<'a> {
    plan: &'a ExecutablePlan,
    assets: &'a PlanAssets,
    identity: &'a SpaceIdentity,
    public: TimedLabel,
    inputs: BTreeMap<InputId, QueryOutput>,
    members: BTreeMap<(InterfaceId, Id, Id), Datum>,
    handles: BTreeSet<(InterfaceId, Id)>,
    mounted: BTreeMap<Id, (Id, PlanHash)>,
    deferred: Vec<(TypeId, Datum)>,
    /// Whether the viewer lacks an export of a member, for a view that asks.
    unavailable: BTreeMap<(Id, InterfaceId, Option<ExportFieldId>), Datum>,
}

impl projection::Read<'_> {
    // Interface rows bind the member, but their packed string may predate
    // the latest edit. Resolve only in that member's authenticated world.
    pub(super) fn member_text(
        &self,
        reader: &VerifiedPlan,
        member: Member,
        interface: InterfaceId,
        field: ExportFieldId,
        worlds: &mut Worlds,
        labels: &mut LabelDictionary,
    ) -> HostResult<Datum> {
        let asset = self
            .assets
            .installed_plan(member.plan)
            .ok_or("Unknown text provider")?;
        let provider = asset.installed.verified();
        let policy = self.host.policy(
            *member.instance.as_bytes(),
            provider.executable(),
            self.labels,
            self.actor,
            self.policy.time.saturating_mul(1000).try_into()?,
            self.policy.access.limit.as_ref(),
        )?;
        if policy.instance != *member.instance.as_bytes()
            || !self
                .roots
                .sees(self.actor, self.store, self.labels, member.instance)
        {
            return Err("Member unavailable".into());
        }
        let projection = &mut *worlds.project(
            &provider,
            self.host.viewer(
                self.actor,
                policy.instance,
                columns::Source::Store(self.store),
            ),
            &policy,
            self.labels,
            self.root,
            None,
        )?;
        self.roots
            .check_projection(self.actor, self.labels, projection)?;
        let world = &projection.world;
        let dictionary = &mut projection.dictionary;
        let address =
            checked(member.resolve_text(reader, &provider, world, interface, field, false))?;
        let (session, _) = checked(policy.session(self.session, 0, dictionary))?;
        let value =
            checked(world.project_text(dictionary, session.clearance(), &provider, address))?;
        checked(transfer(&value, dictionary, labels))
    }
}

impl<'a> Provider<'a> {
    fn new(evaluator: &Evaluator<'a>, assets: &'a PlanAssets, labels: &LabelDictionary) -> Self {
        Self {
            plan: evaluator.plan(),
            assets,
            identity: evaluator.identity,
            public: labels.public(),
            inputs: Default::default(),
            members: Default::default(),
            handles: Default::default(),
            mounted: Default::default(),
            deferred: Default::default(),
            unavailable: Default::default(),
        }
    }

    /// Returns a world that also has what the members withhold from the viewer,
    /// or `None` if `world` needs no addition.
    pub(crate) fn scope(&self, world: &World) -> Option<World> {
        if self.deferred.is_empty() && self.unavailable.is_empty() {
            return None;
        }
        let mut scoped = world.clone();
        scoped.deferred.extend_from_slice(&self.deferred);
        for (slot, status) in &self.unavailable {
            scoped.member_unavailable.insert(*slot, status.clone());
        }
        Some(scoped)
    }

    /// Provides the collections of an instance that has no members. Nothing
    /// can add a member to an instance that was made in the space.
    pub(crate) fn without_members(
        evaluator: &Evaluator<'a>,
        assets: &'a PlanAssets,
        labels: &LabelDictionary,
    ) -> Self {
        let mut provider = Self::new(evaluator, assets, labels);
        for (&input, def) in &provider.plan.inputs {
            if let TypeDef::Reference {
                kind: RefKind::Members { .. },
            } = provider.plan.types[def.ty.0 as usize]
            {
                provider.inputs.insert(
                    input,
                    QueryOutput {
                        rows: vec![],
                        existence: labels.public(),
                        cursors: Default::default(),
                    },
                );
            }
        }
        provider
    }

    /// Provides the lists that these views read from array fields.
    pub(crate) fn arrays<'v>(
        evaluator: &Evaluator<'a>,
        assets: &'a PlanAssets,
        collection: Id,
        labels: &mut LabelDictionary,
        views: impl Iterator<Item = &'v ViewDef>,
    ) -> HostResult<Self> {
        let mut provider = Self::new(evaluator, assets, labels);
        provider.add_arrays(evaluator, collection, labels, views)?;
        Ok(provider)
    }

    /// Builds array inputs from the authenticated singleton for these views.
    /// Empty arrays carry the same membership label as populated ones.
    pub(crate) fn add_arrays<'v>(
        &mut self,
        evaluator: &Evaluator,
        collection: Id,
        labels: &mut LabelDictionary,
        views: impl Iterator<Item = &'v ViewDef>,
    ) -> HostResult<()> {
        let plan = self.plan;
        for view in views {
            for binding in &view.inputs {
                if let ViewInput::Binding { input } = binding
                    && plan.is_list(plan.inputs[input].ty)
                    && !self.inputs.contains_key(input)
                    && plan.inputs[input].wish.is_none()
                {
                    self.array(evaluator, labels, *input, collection)?;
                }
            }
        }
        Ok(())
    }

    fn array(
        &mut self,
        evaluator: &Evaluator,
        labels: &mut LabelDictionary,
        input: InputId,
        collection: Id,
    ) -> HostResult<()> {
        // Projected member arrays remain with their checked occurrence.
        // The query resolves those inputs as it enters the corresponding node.
        // A withheld member has no value here, and only the query knows whether
        // a guard covers the read.
        if evaluator.world.member_arrays.contains_key(&input)
            || !evaluator.world.inputs.contains_key(&input)
                && evaluator.plan().inputs[&input].default.is_none()
        {
            return Ok(());
        }
        let array = checked(evaluator.list_input(input, labels))?;
        let output = QueryOutput::array_input(self.identity, collection, input, array)
            .ok_or("Expected collection input")?;
        self.inputs.insert(input, output);
        Ok(())
    }

    /// Resolve only the collections reachable from the requested windows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn configured(
        evaluator: &Evaluator<'a>,
        assets: &'a PlanAssets,
        classes: &LabelStore,
        views: &BTreeSet<ViewId>,
        labels: &mut LabelDictionary,
        seed: &Bootstrap,
        mut project: impl FnMut(
            Id,
            Option<FieldId>,
            &mut LabelDictionary,
        ) -> binding::Result<Vec<(Id, InterfaceRow)>>,
        check: impl Fn(&LabelStore, u32) -> HostResult<()>,
        text: &mut MemberText<'_>,
    ) -> HostResult<Self> {
        let plan = evaluator.plan();
        let mut provider = Self::new(evaluator, assets, labels);
        for dep in demand::dependencies(plan, views.iter().map(|&view| ViewInput::View { view })) {
            match dep {
                ViewInput::Binding { input }
                | ViewInput::Members {
                    collection: CollectionSource::Binding { input },
                    ..
                } => {
                    if let Some(binding) = seed.members.get(&input.0)
                        && !provider.inputs.contains_key(&input)
                    {
                        provider.load_members(
                            evaluator,
                            labels,
                            input,
                            binding,
                            classes,
                            &|id| check(classes, id),
                            &mut project,
                            text,
                            None,
                        )?;
                    }
                }
                _ => {}
            }
        }
        Ok(provider)
    }

    #[allow(clippy::too_many_arguments)]
    fn load_members(
        &mut self,
        evaluator: &Evaluator,
        labels: &mut LabelDictionary,
        input: InputId,
        binding: &MemberInput,
        classes: &LabelStore,
        check: &dyn Fn(u32) -> HostResult<()>,
        project: impl FnOnce(
            Id,
            Option<FieldId>,
            &mut LabelDictionary,
        ) -> binding::Result<Vec<(Id, InterfaceRow)>>,
        text: &mut MemberText<'_>,
        mounted: Option<&BTreeSet<InterfaceId>>,
    ) -> HostResult<()> {
        let plan = self.plan;
        let TypeDef::Reference {
            kind: RefKind::Members { interface },
        } = plan.types[plan.inputs[&input].ty.0 as usize]
        else {
            return Err("Expected member input".into());
        };
        let contract = plan
            .interface
            .requires
            .get(&interface)
            .or_else(|| plan.interface.provides.get(&interface))
            .ok_or("Unknown member contract")?;
        let mut existence = labels.public();
        let mut rows = Vec::new();
        let collection = Id::from_bytes(binding.collection);
        let order = FieldId(binding.order);
        let order_field = ExportFieldId(order.0);
        let live_order = plan
            .interface
            .text_contracts
            .get(&interface)
            .is_some_and(|fields| fields.contains_key(&order_field));
        let mut entries = project(collection, (!live_order).then_some(order), labels)?;
        for (_, row) in &entries {
            let Some(InterfaceCell::Value(field)) = row.fields.get(&order.0) else {
                return Err("Missing member order".into());
            };
            for class in [row.existence, field.label] {
                check(class)?;
                let mark = labels.intern(portable_class(classes, class)?)?;
                existence = labels.join_ids(&existence, &mark)?;
            }
        }
        if !labels.can_access_id(evaluator.session.clearance(), &existence)? {
            return Err("Member order unavailable".into());
        }
        // A live text contract replaces the packed key. Authorize the
        // complete order before constructing any observable ordinal.
        let mut live_keys = BTreeMap::new();
        if live_order {
            for (id, row) in &entries {
                let Some(InterfaceCell::Value(cell)) = row.fields.get(&order.0) else {
                    return Err("Missing member order".into());
                };
                check(cell.label)?;
                let class = labels.intern(portable_class(classes, cell.label)?)?;
                let mut value = text(
                    Member {
                        instance: Id::from_bytes(row.instance),
                        plan: PlanHash(row.plan),
                    },
                    interface,
                    order_field,
                    labels,
                )
                .ok_or("Member order unavailable")?;
                let by = labels.observed(&class)?;
                value.label = labels
                    .passed_on(&[&value.label], commonfabric_core_kernel::LedBy::Data(&by))?;
                existence = labels.join_ids(&existence, &value.label)?;
                if !labels.can_access_id(evaluator.session.clearance(), &existence)? {
                    return Err("Member order unavailable".into());
                }
                let Value::Text(key) = &*value.value else {
                    return Err("Invalid text order".into());
                };
                live_keys.insert(*id, (key.index_key().to_vec(), value));
            }
            entries.sort_unstable_by(|(a, _), (b, _)| {
                live_keys[a].0.cmp(&live_keys[b].0).then(a.cmp(b))
            });
        }
        let tested = plan.reads_member_exports();
        for (id, row) in entries {
            let hash = PlanHash(row.plan);
            if let Some(asset) = self.assets.entries.get(&hash) {
                if !asset
                    .installed
                    .verified()
                    .executable()
                    .interface
                    .provides
                    .contains_key(&interface)
                {
                    return Err("Incompatible member interface".into());
                }
                // View IDs are local. The compositor resolves the export
                // by name and uses the minimum when the view is absent.
                if mounted.is_some_and(|set| set.contains(&interface)) {
                    let binding = (Id::from_bytes(row.instance), hash);
                    if self
                        .mounted
                        .insert(id, binding)
                        .is_some_and(|old| old != binding)
                    {
                        return Err("Conflicting member occurrence".into());
                    }
                }
            }
            let instance = Id::from_bytes(row.instance);
            check(row.existence)?;
            let label = labels.intern(portable_class(classes, row.existence)?)?;
            let mut fields = BTreeMap::new();
            for (field, column) in &contract.outputs {
                if *field == order_field
                    && let Some((_, value)) = live_keys.remove(&id)
                {
                    fields.insert(field.0, value);
                    continue;
                }
                let mut withhold = || {
                    let leaf = Datum::new(Value::Reason(UnavailableReason::Refused), label.clone());
                    self.deferred.push((column.ty.ty, leaf.clone()));
                    fields.insert(field.0, leaf);
                };
                let Some(InterfaceCell::Value(cell)) = row.fields.get(&field.0) else {
                    withhold();
                    continue;
                };
                if check(cell.label).is_err() {
                    withhold();
                    continue;
                }
                let class = labels.intern(portable_class(classes, cell.label)?)?;
                if !labels.can_access_id(evaluator.session.clearance(), &class)? {
                    withhold();
                    continue;
                }
                if plan
                    .interface
                    .text_contracts
                    .get(&interface)
                    .is_some_and(|fields| fields.contains_key(field))
                {
                    let Some(mut value) = text(
                        Member {
                            instance,
                            plan: hash,
                        },
                        interface,
                        *field,
                        labels,
                    ) else {
                        withhold();
                        continue;
                    };
                    let by = labels.observed(&class)?;
                    value.label = labels
                        .passed_on(&[&value.label], commonfabric_core_kernel::LedBy::Data(&by))?;
                    fields.insert(field.0, value);
                    continue;
                }
                let packed = views::Field {
                    wrapped: false,
                    reason: None,
                    value: Some(cell.value.clone()),
                    labels: vec![portable_class(classes, cell.label)?],
                    references: Default::default(),
                };
                fields.insert(field.0, checked(packed.restore(plan, &column.ty, labels))?);
            }
            if tested {
                for (&field, value) in &fields {
                    let mut status = composition::unavailable(Some(value), &label, labels)?;
                    let slot = (instance, interface, Some(ExportFieldId(field)));
                    // The collection can hold one instance more than once.
                    if let Some(other) = self.unavailable.get(&slot) {
                        status.label = labels.join_ids(&status.label, &other.label)?;
                        if *other.value == Value::Bool(true) {
                            status.value = other.value.clone();
                        }
                    }
                    self.unavailable.insert(slot, status);
                }
            }
            self.handles.insert((interface, instance));
            self.members.insert(
                (interface, id, instance),
                Datum::new(Value::Record(fields), label.clone()),
            );
            rows.push(OutputRow {
                id,
                record: Datum::new(Value::Reference(Reference::Handle(instance)), label),
                order: Rc::new(QueryOrder::Ordinal(rows.len() as u64)),
            });
        }
        self.inputs.insert(
            input,
            QueryOutput {
                rows,
                existence,
                cursors: Default::default(),
            },
        );

        Ok(())
    }

    pub(super) fn load(
        read: &'a projection::Read,
        evaluator: &Evaluator<'a>,
        demand: &Demand,
        snapshot: &binding::Snapshot,
        labels: &mut LabelDictionary,
    ) -> HostResult<Self> {
        let plan = evaluator.plan();
        let mut provider = Self {
            plan,
            assets: read.assets,
            identity: read.identity,
            public: labels.public(),
            inputs: BTreeMap::new(),
            members: BTreeMap::new(),
            handles: BTreeSet::new(),
            mounted: Default::default(),
            deferred: Default::default(),
            unavailable: Default::default(),
        };
        let mut worlds = Worlds::default();
        let inputs = demand
            .mounted
            .iter()
            .flat_map(|view| &plan.views[view].inputs)
            .filter_map(|i| match i {
                ViewInput::Binding { input }
                | ViewInput::Members {
                    collection: CollectionSource::Binding { input },
                    ..
                } => Some(*input),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        for input in inputs {
            if let Some(binding) = read.host.installations[&read.policy.instance]
                .members
                .get(&input.0)
            {
                provider.load_members(
                    evaluator,
                    labels,
                    input,
                    binding,
                    read.labels,
                    &|id| {
                        read.roots
                            .check_local(read.actor, read.labels, std::iter::once(id))
                    },
                    |collection, order, dictionary| {
                        snapshot.projected_interfaces_where(
                            collection,
                            order,
                            None,
                            |instance| {
                                read.host
                                    .directory_instances
                                    .as_ref()
                                    .is_none_or(|live| live.contains(&Id::from_bytes(*instance)))
                            },
                            |source, row| {
                                commonfabric_core_exec::members::Projection::stored(
                                    evaluator,
                                    dictionary,
                                    read.labels,
                                    source,
                                    snapshot.get(source.key(), &source.row)?.as_ref(),
                                    row,
                                )
                            },
                            |_, _, _| Err(binding::Error::Format("Unexpected branch projection")),
                        )
                    },
                    &mut |member, interface, field, labels| {
                        read.member_text(
                            evaluator.plan(),
                            member,
                            interface,
                            field,
                            &mut worlds,
                            labels,
                        )
                        .ok()
                    },
                    Some(&demand.member_interfaces),
                )?;
            } else if matches!(
                plan.types[plan.inputs[&input].ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Members { .. }
                }
            ) && read.host.installations[&read.policy.instance]
                .selection
                .directory
                .is_some()
            {
                provider.inputs.insert(
                    input,
                    QueryOutput {
                        rows: vec![],
                        existence: labels.public(),
                        cursors: Default::default(),
                    },
                );
            } else if plan.is_list(plan.inputs[&input].ty) && plan.inputs[&input].wish.is_none() {
                // The evaluator resolves a collection wish when its branch
                // opens. Reading it here would bypass an isReady guard.
                let collection =
                    Id::from_bytes(demand.subscription.instance.as_slice().try_into()?);
                provider.array(evaluator, labels, input, collection)?;
            }
        }
        Ok(provider)
    }

    // A stored optional reference can outlive its collection entry. Keep
    // the field label but omit a handle with no provider the browser can mount.
    pub fn resolve_handles(&self, view: ViewId, output: &mut views::Output) {
        let plan = self.plan;
        let TypeDef::Row { fields } = &plan.types[plan.views[&view].row_type.0 as usize] else {
            return;
        };
        for (id, def) in fields {
            let ty = match plan.types[def.ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ if def.optional => def.ty,
                _ => continue,
            };
            let TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } = plan.types[ty.0 as usize]
            else {
                continue;
            };
            // An inside link can name a different space. The recipient's
            // link resolver checks it and replaces the handle with an
            // address or withholds the destination before delivery.
            if self.assets.provider(interface).is_some()
                || plan.templates.values().filter(|t| t.view == view).any(|t| {
                    t.holes
                        .values()
                        .any(|h| h.field == *id && h.sink == SinkClass::InsideLink)
                })
            {
                continue;
            }
            for row in &mut output.rows {
                if let Some(field) = row.fields.get_mut(&id.0)
                    && let Some(Stored::Ref(bytes)) = &field.value
                    && !self.handles.contains(&(interface, Id::from_bytes(*bytes)))
                {
                    field.value = None;
                    field.wrapped = false;
                    field.labels.truncate(1);
                }
            }
        }
    }

    // Only released occurrences can introduce provider identities. Repeated
    // occurrences share one binding even when their row IDs differ.
    pub fn dependencies(&self, image: &views::Image) -> Result<BTreeMap<Id, PlanHash>, Refusal> {
        let mut bindings = BTreeMap::new();
        for row in image.values().flat_map(|output| &output.rows) {
            if let Some(&(instance, hash)) = self.mounted.get(&row.id)
                && bindings
                    .insert(instance, hash)
                    .is_some_and(|old| old != hash)
            {
                return Err(Refusal::Refused);
            }
        }
        Ok(bindings)
    }

    fn target(&self, id: SubPlanUseId) -> Result<PlanHash, Refusal> {
        let sub = self.plan.sub_plans.get(&id).ok_or(Refusal::InvalidInput)?;
        let hash = match sub.target {
            SubPlanTarget::Plan { hash } => hash,
            SubPlanTarget::Reference { interface } => {
                self.assets.provider(interface).ok_or(Refusal::Refused)?
            }
        };
        self.assets.entries.get(&hash).ok_or(Refusal::Refused)?;
        Ok(hash)
    }

    fn apply(&self, operator: &Operator, row: &OutputRow) -> Result<Datum, Refusal> {
        let (site, hash, label) = match *operator {
            Operator::PerRow { sub_plan, .. } => {
                (sub_plan, self.target(sub_plan)?, &row.record.label)
            }
            Operator::PerRowRef {
                sub_plan, pattern, ..
            } => {
                let reference = row.field(pattern)?;
                let Value::Reference(Reference::Pattern { use_id, .. }) = &*reference.value else {
                    return Err(Refusal::InvalidInput);
                };
                let hash = self.target(*use_id)?;
                let SubPlanTarget::Reference { interface } = self.plan.sub_plans[&sub_plan].target
                else {
                    return Err(Refusal::InvalidInput);
                };
                if !self.assets.entries[&hash]
                    .installed
                    .verified()
                    .executable()
                    .interface
                    .provides
                    .contains_key(&interface)
                {
                    return Err(Refusal::Refused);
                }
                (sub_plan, hash, &reference.label)
            }
            Operator::Members { interface, .. } => {
                let Value::Reference(Reference::Handle(instance)) = &*row.record.value else {
                    return Err(Refusal::InvalidInput);
                };
                return self
                    .members
                    .get(&(interface, row.id, *instance))
                    .cloned()
                    .ok_or(Refusal::Refused);
            }
            _ => return Err(Refusal::InvalidInput),
        };
        let lineage = self.assets.entries[&hash]
            .installed
            .verified()
            .executable()
            .header
            .lineage;
        let owner = mint(
            self.identity,
            &Cause::State {
                owner: row.id,
                site: self.plan.sub_plans[&site].site,
                partition: Partition::Space,
            },
        );
        let id = mint(
            self.identity,
            &Cause::State {
                owner,
                site: SiteId(lineage.0),
                partition: Partition::Space,
            },
        );
        Ok(Datum::new(
            Value::Reference(Reference::Handle(id)),
            label.clone(),
        ))
    }
}

impl QueryBindings for Provider<'_> {
    fn identifies_instances(&self) -> bool {
        true
    }

    fn input(
        &self,
        input: InputId,
        params: &BTreeMap<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal> {
        if !params.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        self.inputs.get(&input).cloned().ok_or(Refusal::Refused)
    }
    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Refused)
    }
    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        let rows = rows
            .iter()
            .map(|row| {
                Ok(OutputRow {
                    record: self.apply(operator, row)?,
                    ..row.clone()
                })
            })
            .collect::<Result<_, Refusal>>()?;
        Ok(QueryOutput {
            rows,
            existence: self.public.clone(),
            cursors: Default::default(),
        })
    }
}

impl BrowserBindings {
    fn instance_inputs(
        &self,
        instance: [u8; 32],
    ) -> impl Iterator<Item = &commonfabric_core_store::instances::InstanceSource> {
        self.installations
            .get(&instance)
            .and_then(|state| state.selection.directory.as_ref())
            .into_iter()
            .flat_map(install::DirectoryInputs::instances)
    }

    pub(super) fn has_instances(&self, instance: [u8; 32]) -> bool {
        self.instance_inputs(instance).next().is_some()
    }

    /// Collection rows can carry instance handles without a declared input
    /// edge. Bind the local role only for live instances visible to this reader.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn bind_local_roles(
        &self,
        plan: &ExecutablePlan,
        access: Option<composition::SpaceAccess>,
        policy: &BrowserPolicy,
        reader: &BrowserSession,
        projection: &mut world::Projection,
        classes: &LabelStore,
        source: columns::Source,
        visible: impl Fn(Id) -> bool,
    ) -> HostResult<()> {
        let Some(live) = &self.directory_instances else {
            return Ok(());
        };
        let Some(access) = access else {
            return Ok(());
        };
        if !plan.reads_membership() || plan.interface.requires.is_empty() {
            return Ok(());
        }
        let mut handles = BTreeSet::new();
        let (session, _) = checked(policy.session(reader, 0, &projection.dictionary))?;
        let labels = &mut projection.dictionary;
        let world = &mut projection.world;
        for (key, row) in &world.rows {
            let Some(relation) = plan.relations.get(&key.relation) else {
                continue;
            };
            for (field, value) in &row.fields {
                let mut held = Vec::new();
                checked(commonfabric_core_exec::instances::visit_handles(
                    plan,
                    relation.fields[field].ty.ty,
                    value,
                    &mut |id, _| {
                        if live.contains(&id) && !world.instance_roles.contains_key(&id) {
                            held.push(id);
                        }
                    },
                ))?;
                if !held.is_empty()
                    && readable_field(world, key, *field, session.clearance(), labels)?
                {
                    handles.extend(held);
                }
            }
        }
        for id in handles.into_iter().filter(|&id| visible(id)) {
            let existence = instance_existence(source, classes, id, labels)?;
            world.instance_roles.insert(
                id,
                (reader.principal.as_str().into(), access.role(), existence),
            );
        }
        Ok(())
    }

    pub(super) fn promote_instances(
        &self,
        image: &mut MemoryImage,
        store: &Store,
        instance: [u8; 32],
    ) -> HostResult<()> {
        let mut pending = vec![instance];
        let mut visited = BTreeSet::new();
        while let Some(owner) = pending.pop() {
            for edge in self.instance_inputs(owner) {
                if !visited.insert(edge.instance) {
                    continue;
                }
                if self.installations.contains_key(&edge.instance)
                    && let Some(provider) = self.programs.get(PlanHash(edge.provider))
                {
                    self.promote_exports(
                        store,
                        image,
                        &provider.declaration().plan,
                        edge.instance,
                    )?;
                    pending.push(edge.instance);
                }
            }
        }
        Ok(())
    }

    /// Loads the state of this space's instances that references of a page can
    /// lead to, if the page shows a value of another instance.
    /// A projection reads an ordinary list from the store, but only the image
    /// completes inputs and personal or collaborative fields. An instance of any
    /// accepted pattern can be the next target, if its plan is the one that this
    /// engine holds for its lineage.
    pub(super) fn promote_neighbors(
        &self,
        image: &mut MemoryImage,
        store: &Store,
        demand: &Demand,
    ) -> HostResult<()> {
        let page = &demand.subscription;
        let mut pending = BTreeSet::from([page.plan]);
        if demand.reads_members {
            pending.extend(&demand.children);
        } else if !demand.shows_exports || !self.has_instances(page.instance.as_slice().try_into()?)
        {
            return Ok(());
        }
        let mut inputs = BTreeMap::<_, BTreeSet<_>>::new();
        for state in self.installations.values() {
            if let Some(directory) = &state.selection.directory {
                let relations = inputs.entry(directory.plan).or_default();
                relations.extend(state.inputs.values().map(|f| f.relation));
            }
        }
        // A page can show another instance of its own pattern, so its plan is
        // looked at as a reader and loaded as a provider.
        let mut readers = BTreeSet::new();
        let mut providers = BTreeSet::new();
        while let Some(hash) = pending.pop_first() {
            if !readers.insert(hash) {
                continue;
            }
            let reader = self.assets.entries[&hash].installed.verified();
            let slots = reader.interface.requires.keys();
            if slots.len() == 0 {
                continue;
            }
            for (&provider, inputs) in &inputs {
                let Some(asset) = self.assets.root(provider) else {
                    continue;
                };
                let plan = asset.installed.verified();
                if providers.contains(&provider)
                    || plan.interface.delegate.is_none()
                        && !slots.clone().any(|slot| {
                            let contract = &reader.interface.requires[slot];
                            contract
                                .outputs
                                .values()
                                .any(|field| reader.gives_field(field, &plan))
                                || contract
                                    .queries
                                    .values()
                                    .any(|query| reader.member_query(query, &plan).is_some())
                        })
                {
                    continue;
                }
                let exports = plan.interface.outputs.keys();
                let mut relations = exports
                    .flat_map(|&id| self.export_reads(&plan, id))
                    .collect::<BTreeSet<_>>();
                relations.extend(inputs);
                relations.retain(|&r| !loads_alone(&plan, r, inputs.contains(&r)));
                world::promote(
                    &self.publication.dependencies,
                    image,
                    store,
                    &plan,
                    relations,
                )?;
                providers.insert(provider);
                pending.insert(provider);
            }
        }
        Ok(())
    }

    /// Resolve a declared field against the authenticated input edges of
    /// this image. A lookup never changes the principal or the reader handle.
    /// An input that the reader may not read ends it. The label of the inputs
    /// that led to the provider belongs to everything that is read from it.
    fn field_provider<'a>(
        &'a self,
        mut edge: &'a commonfabric_core_store::instances::InstanceSource,
        token: &str,
        reach: &Reach,
    ) -> HostResult<Passed<&'a commonfabric_core_store::instances::InstanceSource>> {
        let mut path = crate::resolve::ExportPath::new(&reach.reader);
        let owner = loop {
            let id = Id::from_bytes(edge.instance);
            if !self
                .directory_instances
                .as_ref()
                .is_some_and(|live| live.contains(&id))
                || !(reach.visible)(id)
            {
                break None;
            }
            let (Some(state), Some(program)) = (
                self.installations.get(&edge.instance),
                self.programs.get(PlanHash(edge.provider)),
            ) else {
                break None;
            };
            let owner = program.declaration();
            let Some(input) = owner.plan.interface.delegate else {
                break Some(edge);
            };
            if crate::resolve::lock::owns_member(
                &owner.plan,
                std::slice::from_ref(owner.lock),
                token,
            )? {
                break Some(edge);
            }
            if !path.visit(edge.instance) {
                break None;
            }
            // An instance whose inputs cannot be read has no bound columns. Its
            // public input still passes on its fields.
            let column = state.inputs.get(&input).cloned().or_else(|| {
                let columns = crate::directory::application::input_columns(
                    &owner.plan,
                    owner.lock,
                    &Default::default(),
                );
                columns?.remove(&input)
            });
            let Some(policies) = inputs::policies(&owner.plan, column.as_ref()) else {
                break None;
            };
            let unassigned = Default::default();
            let roles = match &state.selection.directory {
                Some(directory) => directory.members(&policies, reach.time),
                None => Some(&unassigned),
            };
            let Some(roles) = roles else {
                break None;
            };
            let next = self
                .instance_inputs(edge.instance)
                .find(|e| e.input == input.0 && e.consumer == edge.provider);
            let class = next.map_or(0, |next| next.label);
            let label = reach
                .reader
                .input_label(&policies, roles, class, reach.labels);
            let Some((label, follows)) = label else {
                break None;
            };
            path.enter(label);
            match next {
                Some(next) if follows && !(reach.protected)(Id::from_bytes(next.instance))? => {
                    edge = next
                }
                _ => break None,
            }
        };
        Ok(path.ends(owner))
    }

    fn reach<'a, 'store: 'a>(
        &'a self,
        actor: ActingSession,
        time: u64,
        labels: &'a LabelStore,
        source: columns::Source<'a, 'store>,
        visible: &'a dyn Fn(Id) -> bool,
    ) -> Reach<'a> {
        let known = std::cell::RefCell::new(BTreeMap::new());
        let protected = move |id: Id| {
            if let Some(&known) = known.borrow().get(&id) {
                return Ok(known);
            }
            let class = existence_class(source, id)?;
            known.borrow_mut().insert(id, class != 0);
            Ok(class != 0)
        };
        Reach {
            visible,
            protected: Box::new(protected),
            reader: self.roots.path_reader(actor, time),
            labels,
            time,
        }
    }

    /// Supplies the lists that `parent` reads from instances that can be absent.
    /// A field with a handle gets its arguments in [`Self::compose_inputs`].
    fn optional_lists(
        &self,
        parent: &mut world::Projection,
        browser: &BrowserSession,
        policy: &BrowserPolicy,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let asset = parent
            .plan
            .and_then(|hash| self.assets.installed_plan(hash));
        let Some(plan) = asset.map(|asset| asset.installed.verified()) else {
            return Ok(BTreeMap::new());
        };
        if !composition::lists_absent(&plan) {
            return Ok(BTreeMap::new());
        }
        let (caller, _) = checked(policy.session(browser, 0, &parent.dictionary))?;
        let (labels, world) = (&mut parent.dictionary, &mut parent.world);
        let lists = composition::absent_lists(&plan, caller.clearance(), labels, world)?;
        // A nested query needs a reason even for an instance with no edge.
        // Only a successful projection below may supply its list arguments.
        composition::named_lists(&plan, caller.clearance(), labels, world)?;
        Ok(lists)
    }

    /// Groups the members of a contract by the instance that declares each of
    /// them.
    fn member_owners<'a>(
        &'a self,
        edge: &'a commonfabric_core_store::instances::InstanceSource,
        contract: &MinimumInterface,
        consumer: &ExecutablePlan,
        reach: &Reach,
    ) -> HostResult<Owners<'a>> {
        let mut owners = Owners::default();
        for (&field, required) in &contract.outputs {
            let name = String::from_utf16(&required.name.current.to_utf16())?;
            let passed = self.field_provider(edge, &name, reach)?;
            let Some(owner) = passed.owner else {
                owners.missing.push((field, passed.label));
                continue;
            };
            let found = owners.found.entry(owner.instance);
            let (_, _, members) =
                found.or_insert_with(|| (owner, passed.label, Default::default()));
            members.fields.insert(field);
        }
        for (&query, required) in &contract.queries {
            if matches!(
                consumer.types[required.row_type.0 as usize],
                TypeDef::Row { .. }
            ) {
                continue;
            }
            let name = String::from_utf16(&required.name.current.to_utf16())?;
            let passed = self.field_provider(edge, &name, reach)?;
            if let Some(owner) = passed.owner {
                let found = owners.found.entry(owner.instance);
                let (_, _, members) =
                    found.or_insert_with(|| (owner, passed.label, Default::default()));
                members.queries.insert(query);
            } else {
                owners.missing_queries.push((query, passed.label));
            }
        }
        Ok(owners)
    }

    /// Projects a provider, the last instance of `trail`, under its own policies,
    /// with the instances that it reads itself. Returns a reason if the actor may
    /// not read the provider, if one of its wishes is refused, or if the image lacks
    /// some of its state.
    ///
    /// The image holds the rows of every provider that a declared input names.
    /// `read` loads the rows of any other provider from the store.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn provider_frame<'w>(
        &self,
        plan: &VerifiedPlan<'w>,
        provider: Id,
        contract: &MinimumInterface,
        worlds: &'w mut Worlds,
        actor: ActingSession,
        browser: &BrowserSession,
        time: u64,
        labels: &LabelStore,
        source: columns::Source,
        visible: &dyn Fn(Id) -> bool,
        mut demand: Option<&mut Demand>,
        read: Option<&projection::Read>,
        trail: &Trail,
    ) -> HostResult<Result<(composition::Frame, world::Projected<'w>), UnavailableReason>> {
        let instance = *provider.as_bytes();
        let root = self.root.as_ref().ok_or("Missing image")?;
        let identity = self.identity.as_ref().ok_or("Missing identity")?;
        let limit = match read {
            Some(read) => read.policy.access.limit.clone(),
            None => self.roots.limit(actor),
        };
        let Some(policy) = self.reader_policy(
            instance,
            plan,
            labels,
            actor,
            time.saturating_mul(1000).try_into()?,
            limit.as_ref(),
        )?
        else {
            return Ok(Err(UnavailableReason::Refused));
        };
        let mut guard = worlds.project(
            plan,
            self.viewer(actor, instance, source),
            &policy,
            labels,
            root,
            source.overlay(),
        )?;
        let read = read.map(|read| projection::Read {
            policy: &policy,
            ..*read
        });
        let exports = || {
            plan.interface
                .outputs
                .iter()
                .filter(|(_, output)| {
                    let fields = contract.outputs.values().map(|f| &f.name);
                    let mut names = fields.chain(contract.queries.values().map(|q| &q.name));
                    names.any(|name| output.name.accepts(name))
                })
                .map(|(id, _)| id)
        };
        if let Some(read) = &read {
            let mut missing = self.export_relations(plan, instance, exports())?;
            demand::include_targets(plan, &mut missing);
            missing.retain(|r| !guard.loaded.contains(r) && !guard.activated.contains(r));
            if !missing.is_empty() {
                let inputs = &self.installations[&instance].inputs;
                let input = |r| inputs.values().any(|f| f.relation == r);
                if missing.iter().any(|&r| !loads_alone(plan, r, input(r))) {
                    let error = Box::<dyn std::error::Error + Send + Sync>::from;
                    diagnostics::provider(&*error("Missing provider state"));
                    return Ok(Err(UnavailableReason::Error));
                }
                guard.activate(read, missing)?;
            }
        }
        self.compose_inputs(
            &mut guard,
            actor,
            browser,
            &policy,
            labels,
            source,
            visible,
            demand.as_deref_mut(),
            read.as_ref(),
            trail,
        )?;
        let (source, worlds) = guard.split();
        self.roots.check_projection(actor, labels, source)?;
        let (session, _) = checked(policy.session(browser, 0, &source.dictionary))?;
        let mut world = source.world.clone();
        let homes = self.roots.attach(actor, plan, &mut world);
        if let Some(demand) = demand.as_deref_mut() {
            // An instance can pass its members on to this one.
            demand.targets_read.insert(Target::Handle(instance));
            demand
                .expiry
                .include(ProviderExpiry::plan(plan, policy.time));
            demand.expiry.include(source.next_expiry(policy.time));
            homes.track(&self.roots, actor, plan, &policy, demand, true);
        }
        let supplied =
            match homes.bind(plan, &mut world, &session, identity, &mut source.dictionary) {
                Ok(supplied) => supplied,
                // A refused wish withdraws this provider. The caller continues
                // with the others, so that the consumer can recover in any order.
                Err(error) if demand.is_some() && error.is::<roots::WishRefused>() => {
                    return Ok(Err(UnavailableReason::Refused));
                }
                Err(error) => return Err(error),
            };
        if let (Some(read), Some(demand)) = (&read, demand)
            && plan.shows_member_exports(exports().copied())
        {
            read.resolve_handles(
                plan,
                &supplied,
                &mut world,
                &session,
                &mut source.dictionary,
                worlds,
                demand,
                &|_| true,
                (trail, true),
            )?;
        }
        if composition::lists_absent(plan) {
            composition::named_lists(
                plan,
                session.clearance(),
                &mut source.dictionary,
                &mut world,
            )?;
        }
        let frame = composition::Frame::directory(
            plan.hash(),
            provider,
            browser.clone(),
            session,
            world,
            root.positions().space_position,
        );
        Ok(Ok((frame, guard)))
    }

    /// Follows the authenticated input edges of the last instance of `trail` in
    /// the reader's image. The provider gets its own policies and dictionary,
    /// including the accepted event prefix.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compose_inputs(
        &self,
        projection: &mut world::Projected,
        actor: ActingSession,
        browser: &BrowserSession,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        source: columns::Source,
        visible: &dyn Fn(Id) -> bool,
        mut demand: Option<&mut Demand>,
        read: Option<&projection::Read>,
        trail: &Trail,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let (parent, worlds) = projection.split();
        let mut arguments = self.optional_lists(parent, browser, policy)?;
        if !self.has_instances(policy.instance) {
            return Ok(arguments);
        }
        let identity = self.identity.as_ref().ok_or("Missing identity")?;
        let (caller, _) = checked(policy.session(browser, 0, &parent.dictionary))?;
        let reach = self.reach(actor, policy.time, labels, source, visible);
        for edge in self.instance_inputs(policy.instance) {
            let reader = self
                .programs
                .get(PlanHash(edge.consumer))
                .ok_or("Missing consumer declaration")?;
            let input = InputId(edge.input);
            let name = reader.input_name(input).ok_or("Missing instance input")?;
            let (key, field) = parent.world.inputs.get(&input).ok_or("Unbound instance")?;
            let row = parent.world.rows.get(key).ok_or("Missing input row")?;
            let interface = InterfaceId(edge.interface);
            let consumer = reader.declaration().plan;
            let slot = consumer
                .inputs
                .get(&input)
                .ok_or("Missing instance input")?;
            if commonfabric_core_exec::space_instance::instance_interface(&consumer, slot)
                != Some(interface)
            {
                return Err("Mismatched instance interface".into());
            }
            // A field that was emptied under a label keeps an `undefined` with it.
            let value = row.fields.get(field);
            let Some(datum) = value.filter(|datum| !matches!(*datum.value, Value::Undefined))
            else {
                if matches!(consumer.types[slot.ty.0 as usize], TypeDef::Optional { .. }) {
                    continue;
                }
                return Err("Missing handle".into());
            };
            let Value::Reference(Reference::Handle(id)) = *datum.value else {
                return Err("Mismatched instance binding".into());
            };
            let mark = checked(
                parent
                    .world
                    .stored_label(key, *field, &mut parent.dictionary),
            )?
            .ok_or("Unlabeled input")?;
            // Nothing on the page may tell where a reference leads that its reader
            // may not read. The page is as if the reference were empty.
            if !parent.dictionary.can_access_id(caller.clearance(), &mark)? {
                continue;
            }
            // The readers of the instance's space or the label of its existence,
            // once they are known.
            let mut audience = parent.dictionary.public();
            if let Some(demand) = demand.as_deref_mut() {
                demand.targets_read.insert(Target::Handle(*id.as_bytes()));
            }
            // Resolve the current column, which can have changed since
            // creation, before constructing any dependent provider frame.
            let target = match source {
                columns::Source::Store(store) => store.read(|s| s.external_instance(id))?,
                columns::Source::Overlay(view) => view.durable_snapshot().external_instance(id)?,
            };
            if let Some(target) = target {
                let resolved = if let Some(links) = self.directory_links.get(&actor.id) {
                    links.project_external(
                        &|_| Ok(Some(target)),
                        &self.roots.homes,
                        &consumer,
                        &mut parent.world,
                        &caller,
                        &mut parent.dictionary,
                        id,
                        interface,
                        &mut audience,
                        demand.is_some(),
                        trail,
                    )?
                } else {
                    Err(UnavailableReason::Refused)
                };
                match resolved {
                    Ok((_, expiry)) => {
                        if let Some(demand) = demand.as_deref_mut() {
                            demand.expiry.include(expiry);
                        }
                    }
                    Err(reason) => crate::directory::application::unavailable_instance(
                        &mut parent.world,
                        &consumer,
                        id,
                        interface,
                        audience,
                        reason,
                    ),
                }
                // Clear the previous query parameters on withdrawal, even
                // when the parent projection came from the same viewer's cache.
                let projected = reader.declaration().input_arguments(
                    name,
                    id,
                    interface,
                    &mark,
                    &mut parent.dictionary,
                    &mut parent.world,
                )?;
                if resolved.is_ok() {
                    arguments.extend(projected);
                }
                continue;
            }
            let replaced;
            let edge = if edge.instance == *id.as_bytes() {
                edge
            } else if let Some(directory) = self
                .installations
                .get(id.as_bytes())
                .and_then(|s| s.selection.directory.as_ref())
            {
                replaced = commonfabric_core_store::instances::InstanceSource {
                    instance: *id.as_bytes(),
                    provider: directory.plan.0,
                    ..edge.clone()
                };
                &replaced
            } else {
                crate::directory::application::unavailable_instance(
                    &mut parent.world,
                    &consumer,
                    id,
                    interface,
                    audience,
                    UnavailableReason::Refused,
                );
                reader.declaration().input_arguments(
                    name,
                    id,
                    interface,
                    &mark,
                    &mut parent.dictionary,
                    &mut parent.world,
                )?;
                continue;
            };
            if visible(id) {
                audience = instance_existence(source, labels, id, &mut parent.dictionary)?;
            }
            let contract = &consumer.interface.requires[&interface];
            let delegated = self
                .programs
                .get(PlanHash(edge.provider))
                .is_some_and(|p| p.declaration().plan.interface.delegate.is_some());
            let mut sources = BTreeMap::new();
            let unavailable_field = |parent: &mut world::Projection, field, path, reason| {
                let slot = (id, interface, Some(field));
                let audience = passed_on(&mut parent.dictionary, &audience, path)?;
                crate::directory::application::unavailable_member(
                    &mut parent.world,
                    slot,
                    audience,
                    reason,
                );
                HostResult::Ok(())
            };
            if delegated {
                parent.world.member_queries.remove(&(id, interface));
                let passed = self.field_provider(edge, "[UI]", &reach)?;
                let view = passed
                    .owner
                    .and_then(|owner| self.programs.get(PlanHash(owner.provider)))
                    .map(|p| crate::http::web_view(&p.declaration().plan).is_some());
                let known = passed_on(&mut parent.dictionary, &audience, passed.label)?;
                composition::Frame::project_view(&mut parent.world, id, interface, &known, view);
                let owners = self.member_owners(edge, contract, &consumer, &reach)?;
                for (field, path) in owners.missing {
                    unavailable_field(parent, field, path, UnavailableReason::Refused)?;
                }
                for (query, path) in owners.missing_queries {
                    let known = passed_on(&mut parent.dictionary, &audience, path)?;
                    crate::directory::application::unavailable_query(
                        &mut parent.world,
                        (id, interface),
                        query,
                        &known,
                        UnavailableReason::Refused,
                    );
                }
                for (instance, (owner, path, members)) in owners.found {
                    sources.insert(instance, (owner, path, Some(members)));
                }
            } else {
                sources.insert(edge.instance, (edge, Label::default(), None));
            }
            for (edge, path, selected) in sources.into_values() {
                let unavailable = |parent: &mut world::Projection, reason| {
                    if let Some(members) = &selected {
                        let known = passed_on(&mut parent.dictionary, &audience, path.clone())?;
                        crate::directory::application::unavailable_members(
                            &mut parent.world,
                            (id, interface),
                            members,
                            &known,
                            reason,
                        );
                    } else {
                        crate::directory::application::unavailable_instance(
                            &mut parent.world,
                            &consumer,
                            id,
                            interface,
                            audience.clone(),
                            reason,
                        );
                    }
                    HostResult::Ok(())
                };
                let provider_id = Id::from_bytes(edge.instance);
                let Some(provider) = self.programs.get(PlanHash(edge.provider)).filter(|_| {
                    self.directory_instances
                        .as_ref()
                        .is_some_and(|live| live.contains(&provider_id))
                        && self.installations.contains_key(&edge.instance)
                        && visible(provider_id)
                }) else {
                    unavailable(parent, UnavailableReason::Refused)?;
                    continue;
                };
                let Some(trail) = trail.enter(edge.instance) else {
                    unavailable(parent, UnavailableReason::Error)?;
                    continue;
                };
                let plan = provider.declaration().plan;
                let projected = self.provider_frame(
                    &plan,
                    provider_id,
                    contract,
                    worlds,
                    actor,
                    browser,
                    policy.time,
                    labels,
                    source,
                    visible,
                    demand.as_deref_mut(),
                    read,
                    &trail,
                )?;
                let (frame, mut guard) = match projected {
                    Ok(projected) => projected,
                    Err(reason) => {
                        unavailable(parent, reason)?;
                        continue;
                    }
                };
                let site = composition::ReferenceSite {
                    handle: id,
                    interface,
                    selected,
                    audience: audience.clone(),
                    path,
                    access: self.roots.access(actor).ok_or("Missing read access")?,
                };
                // A query may run after this projection returns. Its dictionary
                // must stay paired with the owned world until the final call.
                let mut owned;
                let dictionary = if site.asks(&consumer) {
                    owned = guard.into_parts().1;
                    &mut owned
                } else {
                    &mut guard.dictionary
                };
                arguments.extend(reader.project_input(
                    name,
                    &mark,
                    site,
                    provider,
                    &frame,
                    identity,
                    &mut parent.dictionary,
                    Some(dictionary),
                    &mut parent.world,
                    &caller,
                )?);
            }
            // Members withheld above still need their reasons.
            reader.declaration().input_arguments(
                name,
                id,
                interface,
                &mark,
                &mut parent.dictionary,
                &mut parent.world,
            )?;
        }
        Ok(arguments)
    }
}

/// The class of an instance's existence, 0 if everyone may know of the instance.
fn existence_class(source: columns::Source, id: Id) -> HostResult<u32> {
    let class = match source {
        columns::Source::Store(store) => store.read(|s| s.instance_label(id))?,
        columns::Source::Overlay(view) => view.durable_snapshot().instance_label(id)?,
    };
    Ok(class.unwrap_or(0))
}

/// The label of an instance's existence. The values of the instance carry it,
/// because a handle whose label does not tell of the instance can name it too.
fn instance_existence(
    source: columns::Source,
    classes: &LabelStore,
    id: Id,
    labels: &mut LabelDictionary,
) -> HostResult<TimedLabel> {
    let class = existence_class(source, id)?;
    Ok(labels.intern(portable_class(classes, class)?)?)
}

/// Whether a reader may read a stored field. A page does not follow a reference
/// in any other field.
pub(crate) fn readable_field(
    world: &World,
    key: &RowKey,
    field: FieldId,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> HostResult<bool> {
    let label = checked(world.stored_label(key, field, labels))?;
    Ok(match label {
        Some(label) => labels.can_access_id(clearance, &label)?,
        None => false,
    })
}

/// Whether a plan declares an input that names an instance. The answer does not
/// tell whether such an input is set.
pub(super) fn declares_instances(plan: &ExecutablePlan) -> bool {
    let instance = commonfabric_core_exec::space_instance::instance_interface;
    let mut slots = plan.inputs.values();
    slots.any(|slot| instance(plan, slot).is_some())
}

/// Whether a plan declares an instance input that this reader may not read. The
/// answer is the same while the input is empty.
pub(super) fn hides_instance_input(
    plan: &ExecutablePlan,
    world: &World,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> HostResult<bool> {
    for (id, slot) in &plan.inputs {
        if commonfabric_core_exec::space_instance::instance_interface(plan, slot).is_some()
            && let Some((key, field)) = world.inputs.get(id)
            && let Some(declared) = world.field_labels.get(&(key.relation, *field))
            && !labels.can_access_id(clearance, declared)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The contracts that a reader has for each instance.
pub(crate) type Handles = BTreeMap<Id, BTreeSet<InterfaceId>>;

/// Adds the instances that the `selected` wishes of a plan return. `supplied`
/// holds the wishes whose value does not come from the designated root.
pub(crate) fn wished_handles(
    eval: &Evaluator,
    supplied: &BTreeMap<InputId, Datum>,
    labels: &mut LabelDictionary,
    selected: impl Fn(&InputId) -> bool,
    handles: &mut Handles,
) -> Result<(), Refusal> {
    let plan = eval.plan().executable();
    for (&input, slot) in &plan.inputs {
        if slot.wish.is_none()
            || !selected(&input)
            || !commonfabric_core_exec::instances::contains_instance_handle(plan, slot.ty)
        {
            continue;
        }
        let read;
        let datum = match supplied.get(&input) {
            Some(datum) => datum,
            None => match eval.wish(input, labels) {
                Ok(datum) => {
                    read = datum;
                    &read
                }
                Err(_) => continue,
            },
        };
        commonfabric_core_exec::instances::visit_handles(
            plan,
            slot.ty,
            datum,
            &mut |id, interface| {
                handles.entry(id).or_default().insert(interface);
            },
        )?;
    }
    Ok(())
}

/// Whether a projection can read the rows of a relation from the store
/// without the image.
fn loads_alone(plan: &ExecutablePlan, relation: RelationId, input: bool) -> bool {
    !input
        // A list row can own the state of a call. An instance's collection
        // scan misses it, so the reader selects these states from the image.
        && calls::caller(plan, relation).is_none()
        && matches!(
            plan.relations[&relation].scope,
            Scope::PerSpace | Scope::PerUser
        )
        && plan.interface.field_scopes.is_empty()
        && !collaborative::enabled(plan)
}

impl projection::Read<'_> {
    /// Projects the exports of the instances whose handles the world holds, for
    /// the last instance of the trail. `nested` tells whether that instance is
    /// itself read for another one. Returns the instances of other spaces.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_handles(
        &self,
        verified: &VerifiedPlan,
        supplied: &BTreeMap<InputId, Datum>,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        demand: &mut Demand,
        is_read: &dyn Fn(InputId) -> bool,
        (trail, nested): (&Trail, bool),
    ) -> HostResult<Vec<commonfabric_core_store::instances::ExternalInstance>> {
        resolve_external_handles(
            verified,
            supplied,
            world,
            session,
            self.identity,
            dictionary,
            &self.roots.homes,
            self.host
                .directory_links
                .get(&self.actor.id)
                .map(Arc::as_ref),
            &|id| Ok(self.store.read(|s| s.external_instance(id))?),
            is_read,
            Some(Neighbors::new(self, worlds, demand, nested)),
            trail,
        )
    }
}

/// The declarations of the installed plans. A lock is parsed when a page first
/// reads an instance of its plan.
#[derive(Default)]
pub(super) struct Programs(BTreeMap<PlanHash, InstalledProgram>);

struct InstalledProgram {
    assets: Arc<PlanAssets>,
    lock: Arc<[u8]>,
    program: std::sync::OnceLock<Option<crate::directory::application::Program>>,
}

impl Programs {
    pub fn get(&self, hash: PlanHash) -> Option<&crate::directory::application::Program> {
        let declared = self.0.get(&hash)?;
        let parse = || {
            crate::directory::application::Program::installed(
                declared.assets.clone(),
                hash,
                &declared.lock,
            )
        };
        declared.program.get_or_init(parse).as_ref()
    }

    /// Takes the installed plans with their locks. A plan that stays with the
    /// same lock is not parsed again.
    pub fn replace(&mut self, assets: &Arc<PlanAssets>, current: BTreeMap<PlanHash, Arc<[u8]>>) {
        let mut before = std::mem::take(&mut self.0);
        self.0 = current
            .into_iter()
            .map(|(hash, lock)| {
                let kept = before
                    .remove(&hash)
                    .filter(|d| d.lock == lock && Arc::ptr_eq(&d.assets, assets));
                let declared = kept.unwrap_or_else(|| InstalledProgram {
                    assets: assets.clone(),
                    lock,
                    program: Default::default(),
                });
                (hash, declared)
            })
            .collect();
    }
}

/// Reads the instances of the reader's own space for one projection.
pub(super) struct Neighbors<'a, 'r> {
    read: &'a projection::Read<'r>,
    worlds: &'a mut Worlds,
    demand: &'a mut Demand,
    /// Whether the reader is itself read for another instance.
    nested: bool,
}

impl<'a, 'r> Neighbors<'a, 'r> {
    pub fn new(
        read: &'a projection::Read<'r>,
        worlds: &'a mut Worlds,
        demand: &'a mut Demand,
        nested: bool,
    ) -> Self {
        Self {
            read,
            worlds,
            demand,
            nested,
        }
    }

    /// Whether this projection reads an instance itself. It does not if the page
    /// shows no value of another instance or if this engine does not hold the
    /// instance: the space has none, or it runs another plan of its lineage, such
    /// as a pattern from the page's own source.
    fn holds(&self, id: Id) -> bool {
        let host = self.read.host;
        (self.nested || self.demand.reads_members)
            && host
                .directory_instances
                .as_ref()
                .is_some_and(|live| live.contains(&id))
            && host.installations.contains_key(id.as_bytes())
    }

    /// Projects an instance of this space for one contract by which the last
    /// instance of `trail` names it. It is unavailable where the trail ends
    /// (XSPACE-59), and if it fails.
    #[allow(clippy::too_many_arguments)]
    fn project(
        &mut self,
        reader: &VerifiedPlan,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        labels: &mut LabelDictionary,
        (id, interface): (Id, InterfaceId),
        trail: &Trail,
    ) {
        let read = self.read;
        let mut known = labels.public();
        let withheld = if !read.roots.sees(read.actor, read.store, read.labels, id) {
            Ok(Some(UnavailableReason::Refused))
        } else {
            let source = columns::Source::Store(read.store);
            instance_existence(source, read.labels, id, labels).and_then(|existence| {
                known = existence.clone();
                let Some(trail) = trail.enter(*id.as_bytes()) else {
                    return Ok(Some(UnavailableReason::Error));
                };
                let reference = (id, interface, existence);
                self.exports(reader, world, session, labels, reference, &trail)
            })
        };
        let withheld = withheld.unwrap_or_else(|error| {
            diagnostics::provider(&*error);
            Some(UnavailableReason::Error)
        });
        if let Some(reason) = withheld {
            crate::directory::application::unavailable_instance(
                world, reader, id, interface, known, reason,
            );
        }
    }

    /// Projects what the reader's contract asks of an instance that it may know of,
    /// the last one of `trail`.
    /// Returns a reason if the whole instance is unavailable.
    #[allow(clippy::too_many_arguments)]
    fn exports(
        &mut self,
        reader: &VerifiedPlan,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        labels: &mut LabelDictionary,
        (id, interface, existence): (Id, InterfaceId, TimedLabel),
        trail: &Trail,
    ) -> HostResult<Option<UnavailableReason>> {
        let Self {
            read,
            worlds,
            demand,
            ..
        } = self;
        let host = read.host;
        let visible = |id| read.roots.sees(read.actor, read.store, read.labels, id);
        let contract = &reader.interface.requires[&interface];
        let instance = *id.as_bytes();
        let Some(directory) = &host.installations[&instance].selection.directory else {
            return Ok(Some(UnavailableReason::Refused));
        };
        let hash = directory.plan;
        let source = columns::Source::Store(read.store);
        let reach = host.reach(read.actor, read.policy.time, read.labels, source, &visible);
        let edge = commonfabric_core_store::instances::InstanceSource {
            instance,
            provider: hash.0,
            consumer: reader.hash().0,
            input: 0,
            interface: interface.0,
            label: 0,
        };
        let program = host.programs.get(hash).ok_or("Missing provider")?;
        let plan = program.declaration().plan;
        world.member_queries.remove(&(id, interface));
        let owners = if contract.outputs.is_empty() && !contract.has_member_queries() {
            // The reader can still ask for the view.
            Vec::new()
        } else if plan.interface.delegate.is_some() {
            let owners = host.member_owners(&edge, contract, reader, &reach)?;
            for (field, path) in owners.missing {
                let known = passed_on(labels, &existence, path)?;
                let slot = (id, interface, Some(field));
                let reason = UnavailableReason::Refused;
                crate::directory::application::unavailable_member(world, slot, known, reason);
            }
            for (query, path) in owners.missing_queries {
                let known = passed_on(labels, &existence, path)?;
                crate::directory::application::unavailable_query(
                    world,
                    (id, interface),
                    query,
                    &known,
                    UnavailableReason::Refused,
                );
            }
            owners.found.into_values().collect()
        } else {
            let members = composition::MemberSelection {
                fields: contract.outputs.keys().copied().collect(),
                queries: contract.queries.keys().copied().collect(),
            };
            vec![(&edge, Label::default(), members)]
        };
        for (owner, path, members) in owners {
            let provider = host.programs.get(PlanHash(owner.provider));
            let provider = provider.ok_or("Missing provider")?;
            let declaration = provider.declaration();
            // The caller has entered the instance itself.
            let entered = if owner.instance == instance {
                Some(trail.clone())
            } else {
                trail.enter(owner.instance)
            };
            let projected = match entered {
                None => Err(UnavailableReason::Error),
                Some(trail) => host
                    .provider_frame(
                        &declaration.plan,
                        Id::from_bytes(owner.instance),
                        contract,
                        worlds,
                        read.actor,
                        read.session,
                        read.policy.time,
                        read.labels,
                        source,
                        &visible,
                        Some(demand),
                        Some(read),
                        &trail,
                    )
                    .unwrap_or_else(|error| {
                        diagnostics::provider(&*error);
                        Err(UnavailableReason::Error)
                    }),
            };
            // An ordinary page has the same reason for every provider that it cannot
            // compose, also for one that its reader may not read.
            let Ok((frame, mut guard)) = projected else {
                if plan.interface.delegate.is_none() {
                    return Ok(Some(UnavailableReason::Error));
                }
                let known = passed_on(labels, &existence, path)?;
                crate::directory::application::unavailable_members(
                    world,
                    (id, interface),
                    &members,
                    &known,
                    UnavailableReason::Error,
                );
                continue;
            };
            let site = composition::ReferenceSite {
                handle: id,
                interface,
                selected: Some(members),
                audience: existence.clone(),
                path: path.clone(),
                access: read.roots.access(read.actor).ok_or("Missing read access")?,
            };
            // A member query can run after this projection returns and needs
            // the labels then. Otherwise the next read can use the projection.
            let mut owned;
            let dictionary = if site.asks(reader) {
                owned = guard.into_parts().1;
                &mut owned
            } else {
                &mut guard.split().0.dictionary
            };
            let projected = frame.project_reference(
                reader,
                site,
                &declaration,
                || provider.query_plan(None),
                read.identity,
                labels,
                Some((dictionary, composition::RowOrigin::Here)),
                world,
                session,
            );
            if let Err(error) = projected {
                diagnostics::provider(&*error);
                // The other providers of a wrapper do not count then.
                let known = passed_on(labels, &existence, path)?;
                crate::directory::application::unavailable_instance(
                    world,
                    reader,
                    id,
                    interface,
                    known,
                    UnavailableReason::Error,
                );
                return Ok(None);
            }
        }
        let (known, shown) = if plan.interface.delegate.is_some() {
            let passed = host.field_provider(&edge, "[UI]", &reach)?;
            let owner = passed
                .owner
                .and_then(|owner| host.programs.get(PlanHash(owner.provider)));
            let shown = owner.map(|p| crate::http::web_view(&p.declaration().plan).is_some());
            (passed_on(labels, &existence, passed.label)?, shown)
        } else {
            let shown = crate::http::web_view(&plan).is_some();
            (existence, Some(shown))
        };
        composition::Frame::project_view(world, id, interface, &known, shown);
        Ok(None)
    }
}

/// Projects the `InstanceRef` handles stored in rows or returned by the wishes
/// for which `is_read` holds. Only a projection with `neighbors` reads the
/// instances of its own space.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_external_handles(
    verified: &VerifiedPlan,
    supplied: &BTreeMap<InputId, Datum>,
    world: &mut commonfabric_core_exec::World,
    session: &commonfabric_core_exec::cfc::Session,
    identity: &SpaceIdentity,
    labels: &mut LabelDictionary,
    homes: &roots::Homes,
    resolver: Option<&dyn DirectoryLinks>,
    external: &dyn Fn(
        Id,
    )
        -> HostResult<Option<commonfabric_core_store::instances::ExternalInstance>>,
    is_read: &dyn Fn(InputId) -> bool,
    neighbors: Option<Neighbors>,
    trail: &Trail,
) -> HostResult<Vec<commonfabric_core_store::instances::ExternalInstance>> {
    let plan = verified.executable();
    if plan.interface.requires.is_empty() {
        return Ok(Vec::new());
    }
    let mut handles = Handles::new();
    for (key, row) in &world.rows {
        let Some(relation) = plan.relations.get(&key.relation) else {
            continue;
        };
        for (field, value) in &row.fields {
            let mut held = Vec::new();
            checked(commonfabric_core_exec::instances::visit_handles(
                plan,
                relation.fields[field].ty.ty,
                value,
                &mut |id, interface| held.push((id, interface)),
            ))?;
            if held.is_empty() {
                continue;
            }
            if readable_field(world, key, *field, session.clearance(), labels)? {
                for (id, interface) in held {
                    handles.entry(id).or_default().insert(interface);
                }
            }
        }
    }
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let eval = Evaluator::new(verified, world, session, identity, &bindings, &authority);
    let selected = |id: &InputId| !world.inputs.contains_key(id) && is_read(*id);
    checked(wished_handles(
        &eval,
        supplied,
        labels,
        selected,
        &mut handles,
    ))?;
    project_handles(
        verified, world, session, labels, handles, homes, resolver, external, neighbors, trail,
    )
}

/// Whether the instance has already supplied each member this plan can read.
/// A page and a part can share the view of an instance but use different
/// members. A missing member with a reason has already been looked up.
pub(super) fn projected(
    plan: &ExecutablePlan,
    world: &World,
    id: Id,
    interface: InterfaceId,
) -> bool {
    use commonfabric_core_exec::eval::member::Member;
    let view = (id, interface, None);
    if world.withheld.source(&view).is_some() {
        return true;
    }
    // A spread can have a hidden view and readable fields or queries.
    if !world.member_unavailable.contains_key(&view) {
        return false;
    }
    let Some(asked) = plan.interface.requires.get(&interface) else {
        return false;
    };
    let sources = world.member_queries.get(&(id, interface));
    let has = |member| sources.is_some_and(|s| s.contains_key(&member));
    let fields = asked.outputs.keys().all(|&field| {
        let slot = (id, interface, Some(field));
        world.member_unavailable.contains_key(&slot)
            || world.withheld.source(&slot).is_some()
            || has(Member::Window(field)) && plan.window_only(interface, field)
    });
    fields
        && asked.queries.iter().all(|(&id, query)| {
            matches!(plan.types[query.row_type.0 as usize], TypeDef::Row { .. })
                || has(Member::Method(id))
        })
}

/// Projects the instances whose reader still needs members at the last level
/// of `trail`.
#[allow(clippy::too_many_arguments)]
pub(super) fn project_handles(
    verified: &VerifiedPlan,
    world: &mut commonfabric_core_exec::World,
    session: &commonfabric_core_exec::cfc::Session,
    labels: &mut LabelDictionary,
    handles: Handles,
    homes: &roots::Homes,
    resolver: Option<&dyn DirectoryLinks>,
    external: &dyn Fn(
        Id,
    )
        -> HostResult<Option<commonfabric_core_store::instances::ExternalInstance>>,
    mut neighbors: Option<Neighbors>,
    trail: &Trail,
) -> HostResult<Vec<commonfabric_core_store::instances::ExternalInstance>> {
    let plan = verified.executable();
    let mut resolved = Vec::new();
    for (id, contracts) in handles {
        let held = neighbors.as_ref().is_some_and(|n| n.holds(id));
        for interface in contracts {
            // The readers of the instance's space, once they are known.
            let mut audience = labels.public();
            if projected(plan, world, id, interface) {
                continue;
            }
            if let Some(neighbors) = &mut neighbors {
                neighbors
                    .demand
                    .targets_read
                    .insert(Target::Handle(*id.as_bytes()));
                if held {
                    neighbors.project(verified, world, session, labels, (id, interface), trail);
                    continue;
                }
            }
            let projected = match resolver {
                Some(links) => links.project_external(
                    external,
                    homes,
                    verified,
                    world,
                    session,
                    labels,
                    id,
                    interface,
                    &mut audience,
                    neighbors.is_some(),
                    trail,
                )?,
                None => Err(UnavailableReason::Refused),
            };
            match projected {
                Ok((target, current)) => {
                    if let Some(neighbors) = &mut neighbors {
                        neighbors.demand.expiry.include(current);
                    }
                    resolved.push(target);
                }
                Err(reason) => crate::directory::application::unavailable_instance(
                    world, plan, id, interface, audience, reason,
                ),
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec_core::fixture::*;

    #[test]
    fn a_provider_reads_the_calls_of_list_rows_from_the_image() {
        let compiled = super::super::tests::compile(
            r#"
import { handler, once, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { rooms: Default<{ name: string }[], []>; visits: Default<number, 0> }
const visit = handler<{ name: string }, State>(({ name }, s) => { s.visits += name.length; });
export default pattern((s: PatternState<State>) => {
  const visiting = visit(s);
  return { visiting, pending: s.rooms.map(room => once(visiting, { name: room.name }).pending) };
});
"#,
        );
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
        let rule = plan.rules.keys().next().unwrap();
        assert!(!loads_alone(&plan, RelationId(rule.0), false));
        assert!(
            plan.relations
                .keys()
                .any(|&id| loads_alone(&plan, id, false))
        );
    }

    #[test]
    fn a_view_and_a_field_leave_a_parts_query_to_be_projected() {
        use commonfabric_core_exec::eval::member::Member;
        let mut plan = fixture();
        let interface = InterfaceId(1);
        let field_id = ExportFieldId(0);
        let query_id = ExportQueryId(0);
        let name = |s: &str| ExportName {
            current: s.into(),
            former: Default::default(),
        };
        let output = ContractField {
            name: name("count"),
            ty: field(INT),
        };
        let query = ContractQuery {
            name: name("find"),
            parameters: vec![Parameter {
                id: ParameterId(0),
                source: ParameterSource::Caller,
                ty: INT,
            }],
            row_type: INT,
        };
        plan.interface.requires.insert(
            interface,
            MinimumInterface {
                inputs: Default::default(),
                outputs: [(field_id, output)].into(),
                queries: [(query_id, query)].into(),
                verbs: Default::default(),
                allow_skip: false,
            },
        );
        let id = Id::from_bytes([3; 32]);
        let mut world = World::default();
        let public = LabelDictionary::default().public();
        let present = Datum::new(Value::Bool(false), public.clone());
        let field = (id, interface, Some(field_id));
        world
            .member_unavailable
            .insert((id, interface, None), present.clone());
        world.member_unavailable.insert(field, present);
        world
            .member_values
            .insert(field, Datum::new(Value::Int(1), public.clone()));
        assert!(!projected(&plan, &world, id, interface));
        let hidden = Datum::new(Value::Bool(true), public.clone());
        world
            .member_unavailable
            .insert((id, interface, None), hidden);
        assert!(!projected(&plan, &world, id, interface));
        let missing = Datum::new(Value::Reason(UnavailableReason::Error), public);
        let sources = world.member_queries.entry((id, interface)).or_default();
        sources.insert(Member::Method(query_id), Err(missing));
        assert!(projected(&plan, &world, id, interface));
        world.member_unavailable.remove(&field);
        world.member_values.remove(&field);
        assert!(!projected(&plan, &world, id, interface));
    }

    #[test]
    fn static_and_reference_sites_project_stable_distinct_handles() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = fixture();
        let interface = InterfaceId(5);
        child.interface.provides.insert(
            interface,
            MinimumInterface {
                inputs: Default::default(),
                outputs: Default::default(),
                queries: Default::default(),
                verbs: Default::default(),
                allow_skip: false,
            },
        );
        let hash = executable_hash(&child).unwrap();
        let path = dir.path().join("library.plan");
        std::fs::write(&path, encode_executable(&child).unwrap()).unwrap();
        let assets = PlanAssets::with_libraries(&[], &[path]).unwrap();
        let mut plan = fixture();
        let fixed = SubPlanUseId(6);
        let dynamic = SubPlanUseId(7);
        for (id, target) in [
            (fixed, SubPlanTarget::Plan { hash }),
            (dynamic, SubPlanTarget::Reference { interface }),
        ] {
            plan.sub_plans.insert(
                id,
                SubPlanUse {
                    site: SiteId([id.0 as u8; 32]),
                    target,
                    mode: SubPlanMode::PerRow { query: QUERY },
                    bindings: Default::default(),
                },
            );
        }
        let identity = SpaceIdentity::new(&[7; 32]);
        let public = LabelDictionary::default().public();
        let provider = Provider {
            plan: &plan,
            assets: &assets,
            identity: &identity,
            public: public.clone(),
            inputs: Default::default(),
            members: Default::default(),
            handles: Default::default(),
            mounted: Default::default(),
            deferred: Default::default(),
            unavailable: Default::default(),
        };
        let reference = Datum::new(
            Value::Reference(Reference::Pattern {
                use_id: fixed,
                bindings: Default::default(),
            }),
            public.clone(),
        );
        let rows = [8, 3].map(|n| OutputRow {
            id: Id::from_bytes([n; 32]),
            order: Rc::new(QueryOrder::Ordinal(n.into())),
            record: Datum::new(
                Value::Record([(KEY.0, reference.clone())].into()),
                public.clone(),
            ),
        });
        let from = QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        };
        let project = |operator| {
            let output = provider.project(&operator, &rows).unwrap();
            assert_eq!(output.rows.len(), 2);
            output
                .rows
                .iter()
                .zip(&rows)
                .map(|(row, source)| {
                    assert_eq!(row.id, source.id);
                    let Value::Reference(Reference::Handle(handle)) = &*row.record.value else {
                        panic!("Missing instance")
                    };
                    *handle
                })
                .collect::<Vec<_>>()
        };
        let op = Operator::PerRow {
            sub_plan: fixed,
            from: from.clone(),
        };
        let handles = project(op.clone());
        assert_ne!(handles[0], handles[1]);
        assert_eq!(handles, project(op));
        assert_ne!(
            handles,
            project(Operator::PerRowRef {
                sub_plan: dynamic,
                pattern: KEY,
                from
            })
        );
    }
}
