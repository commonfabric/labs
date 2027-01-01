//! Resolves the authenticated inputs and row ownership of each installation.

use super::*;
use crate::directory::application::inputs;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_store::instances::{Binding, Instance, Source};
use serde::Serialize;

#[derive(Serialize, Deserialize, PartialEq)]
struct Installation {
    owner: [u8; 32],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    imports: Vec<Vec<u8>>,
    bindings: BTreeSet<[u32; 3]>,
    #[serde(default, serialize_with = "seed_rows")]
    rows: Vec<SeedRow>,
    #[serde(default)]
    members: BTreeMap<u32, MemberInput>,
    relations: BTreeMap<u32, (u8, Option<u32>, Option<u32>)>,
}

// SeedRow's installer contract reads field IDs as strings. Keep that shape
// for the authored values while encoding all binary fields independently.
fn seed_rows<S: serde::Serializer>(rows: &[SeedRow], serializer: S) -> Result<S::Ok, S::Error> {
    serde_json::to_value(rows)
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}

pub(crate) fn imports(bytes: &[u8]) -> HostResult<Vec<Vec<u8>>> {
    Ok(crate::persistence::decode::<Installation>(bytes)?.imports)
}

/// A configured installation can share its lineage with directory instances.
/// Their rows must stay out of the configured collection, including on refresh.
#[derive(Clone, Default)]
pub(super) struct Selection {
    pub directory: Option<DirectoryInputs>,
    pub installed_part_lock: Option<Arc<PlanLock>>,
    pub excluded: BTreeSet<[u8; 32]>,
}

impl Selection {
    /// A configured page and its saved parts share one lock, including
    /// when the page itself has no column bindings.
    pub fn part_lock(&self) -> Option<PlanLock> {
        if let Some(lock) = &self.installed_part_lock {
            return Some((**lock).clone());
        }
        let bytes = self.directory.as_ref()?.lock.as_deref()?;
        PlanLock::parse(std::str::from_utf8(bytes).ok()?).ok()
    }

    pub fn scoped(&self) -> bool {
        self.directory.is_some() || !self.excluded.is_empty()
    }

    /// The sole owner whose rows the selection can include. A configured
    /// collection can contain shared rows from many owners.
    pub(super) fn owner(
        &self,
        relation: RelationId,
        scope: Scope,
        actor: PrincipalId,
    ) -> Option<[u8; 32]> {
        if let Some(inputs) = &self.directory {
            Some(inputs.collection_scope(relation, scope, actor).owner)
        } else {
            (scope == Scope::PerUser).then_some(actor.0)
        }
    }

    pub fn visible(
        &self,
        relation: RelationId,
        scope: Scope,
        part: u32,
        owner: [u8; 32],
        actor: PrincipalId,
    ) -> bool {
        if self.directory.is_some() {
            scope != Scope::PerSession
                && part
                    == if scope == Scope::PerSpace {
                        0
                    } else {
                        partition(actor)
                    }
                && Some(owner) == self.owner(relation, scope, actor)
        } else {
            !self.excluded.contains(&owner) && visible_to(scope, part, owner, actor)
        }
    }
}

#[derive(Clone)]
pub(super) struct DirectoryInputs {
    pub creator: PrincipalId,
    pub instance: [u8; 32],
    bindings: Option<BTreeMap<InputId, Binding>>,
    pub(super) plan: PlanHash,
    references: Option<inputs::References>,

    /// What the stored rows now say about the people of its roles.
    present: inputs::Present,

    /// The instances of the same pattern that lend this one a collection.
    lenders: BTreeSet<Id>,
    pub borrowed: BTreeMap<RelationId, [u8; 32]>,
    pub lock: Option<Arc<[u8]>>,
    pub roles: BTreeMap<InputId, Vec<String>>,
}

/// Reads a plan for its declarations, from the loaded plans if it is one of them.
fn declared_plan(
    assets: &PlanAssets,
    snapshot: &binding::Snapshot<'_>,
    hash: PlanHash,
) -> binding::Result<Option<Declared>> {
    Ok(match assets.installed_plan(hash) {
        Some(asset) => Some(Declared::Verified(asset.clone())),
        None => {
            commonfabric_core_exec::space_instance::following::executable_bytes(snapshot, hash)?
                .and_then(|bytes| declared(hash, &bytes))
        }
    })
}

impl DirectoryInputs {
    #[cfg(test)]
    pub(super) fn unbound(instance: [u8; 32], creator: PrincipalId, plan: PlanHash) -> Self {
        Self {
            instance,
            creator,
            plan,
            bindings: Some(Default::default()),
            borrowed: Default::default(),
            lock: None,
            references: Some(Default::default()),
            present: Default::default(),
            lenders: Default::default(),
            roles: Default::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn invalidate_inputs(&mut self) {
        self.references = None;
    }

    /// Whether a singleton can be reconstructed from stored values and
    /// plan defaults alone. A supplied or linked input needs the server.
    pub(super) fn unbound_fields(&self) -> bool {
        self.bindings.as_ref().is_some_and(BTreeMap::is_empty)
            && self.references.as_ref().is_some_and(|refs| refs.is_empty())
    }

    /// Whether the server can hand out the row of a singleton after it filled
    /// in what the instance was given. A linked value and a reference stay with
    /// the server, which checks them again for each read.
    pub(super) fn gives_values(
        &self,
        relation: RelationId,
        columns: &BTreeMap<InputId, FieldUse>,
    ) -> bool {
        self.bindings.as_ref().is_some_and(|bindings| {
            bindings.iter().all(|(input, binding)| {
                let elsewhere = columns
                    .get(input)
                    .is_none_or(|column| column.relation != relation);
                elsewhere
                    || matches!(&binding.source, Source::Value(given)
                        if !inputs::has_reference(&given.value))
            })
        })
    }

    /// Directory rows are keyed by the supplying instance. Configured rows
    /// have no DirectoryInputs and use the actor directly in Selection::owner.
    pub(super) fn collection_scope(
        &self,
        relation: RelationId,
        scope: Scope,
        actor: PrincipalId,
    ) -> commonfabric_core_store::binding::RowScope {
        crate::directory::application::row_scope(self.collection_instance(relation), actor, scope)
    }

    /// A borrowed collection belongs to the supplying instance.
    pub(super) fn collection_instance(&self, relation: RelationId) -> [u8; 32] {
        self.borrowed
            .get(&relation)
            .copied()
            .unwrap_or(self.instance)
    }

    pub(super) fn instances(
        &self,
    ) -> impl Iterator<Item = &commonfabric_core_store::instances::InstanceSource> {
        self.bindings
            .iter()
            .flat_map(|b| b.values())
            .filter_map(|b| match &b.source {
                Source::Instance(edge) => Some(edge),
                _ => None,
            })
    }

    fn external(&self) -> impl Iterator<Item = (&InputId, &Binding)> {
        self.bindings
            .iter()
            .flat_map(|b| b.iter())
            .filter(|(_, b)| matches!(b.source, Source::Reference(_)))
    }

    /// The labels of the linked values for one reader.
    pub fn reference_labels(&self, reader: PrincipalId) -> Vec<Option<FactoredLabel>> {
        let reader = subject(reader);
        let references = self.references.iter().flat_map(|refs| refs.values());
        references.map(|r| r.label(&reader)).collect()
    }

    pub fn available(&self) -> bool {
        self.references.is_some()
    }

    /// The members of the roles that `policies` use, unless a role has expired. They
    /// are empty while the references of this instance cannot be resolved.
    pub(super) fn members(
        &self,
        policies: &[&PolicyDef],
        time: u64,
    ) -> Option<&BTreeMap<InputId, Vec<String>>> {
        self.references
            .iter()
            .all(|references| inputs::current(policies, references, time))
            .then_some(&self.roles)
    }

    /// Whether the reader can use these inputs. A wish checks each linked
    /// field later, with the session that reads the export.
    pub fn readable(
        &self,
        reader: &str,
        admits: impl Fn(&FactoredLabel) -> bool,
        labels: &LabelStore,
        time: u64,
        root_read: bool,
        keeps_readers: impl Fn(&InputId) -> bool,
    ) -> bool {
        let (Some(bindings), Some(references)) = (&self.bindings, &self.references) else {
            return false;
        };
        bindings.iter().all(|(id, b)| match &b.source {
            Source::Reference(_) => references
                .get(id)
                .is_some_and(|r| root_read || r.readable(reader, &admits, time)),
            _ => inputs::readable(b, labels, &admits, || keeps_readers(id)).is_some(),
        })
    }

    /// A wish reads one export. Keep the other exports when a linked value
    /// is withheld. An expired role cannot authorize any read through it.
    pub(super) fn for_wishes(
        &self,
        plan: &ExecutablePlan,
        reader: PrincipalId,
        time: u64,
        admits: impl Fn(&FactoredLabel) -> bool,
    ) -> HostResult<std::borrow::Cow<'_, Self>> {
        let references = self
            .references
            .as_ref()
            .ok_or("Instance input unavailable")?;
        if references.is_empty() {
            return Ok(std::borrow::Cow::Borrowed(self));
        }
        let policies = plan.policies.values().collect::<Vec<_>>();
        if !inputs::current(&policies, references, time) {
            return Err("Expired role input".into());
        }
        let reader = subject(reader);
        let mut selected = std::borrow::Cow::Borrowed(self);
        for (input, reference) in references {
            if !reference.readable(&reader, &admits, time) {
                let link = selected
                    .to_mut()
                    .references
                    .as_mut()
                    .and_then(|links| links.get_mut(input))
                    .ok_or("Missing reference input")?;
                link.withhold().ok_or("Invalid reference label")?;
                // The replacement carries no readable value and remains withheld.
                link.expiry = None;
            }
        }
        Ok(selected)
    }

    pub(super) fn reference_expiry(&self, time: u64) -> ProviderExpiry {
        self.references
            .as_ref()
            .map_or_else(ProviderExpiry::default, |links| {
                inputs::reference_expiry(links, time)
            })
    }

    /// The last second at which a linked value became unavailable.
    pub(super) fn reference_clock(&self, time: u64) -> u64 {
        self.references
            .iter()
            .flat_map(|links| links.values())
            .filter_map(|link| u64::try_from(link.expiry?).ok())
            .filter(|end| *end < time)
            .max()
            .map_or(0, |end| end + 1)
    }

    fn resolve(
        &self,
        snapshot: &binding::Snapshot<'_>,
        labels: &mut LabelStore,
        assets: &PlanAssets,
        live: impl Fn(Id) -> bool,
    ) -> binding::Result<Option<inputs::References>> {
        let plan = |hash| declared_plan(assets, snapshot, hash);
        let mut references = inputs::References::new();
        for (&input, binding) in self.external() {
            let Some(reference) = inputs::reference(snapshot, labels, binding, plan, &live)? else {
                return Ok(None);
            };
            references.insert(input, reference);
        }
        Ok(Some(references))
    }

    /// Reads who has the roles of the instance now.
    fn people(
        &self,
        snapshot: &binding::Snapshot<'_>,
        plan: &ExecutablePlan,
    ) -> binding::Result<inputs::Present> {
        let Some(bindings) = &self.bindings else {
            return Ok(Default::default());
        };
        let instance = Id::from_bytes(self.instance);
        let lock = inputs::role_lock(plan, self.lock.as_deref());
        inputs::Present::stored(
            snapshot,
            plan,
            lock.as_ref(),
            instance,
            bindings,
            &self.lenders,
        )
    }

    /// The addresses of the rows that hold the linked values.
    fn linked_rows(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        self.external().filter_map(|(_, b)| match &b.source {
            Source::Reference(edge) => Some(edge.row),
            _ => None,
        })
    }

    /// The addresses of the rows that this instance has to be bound again for: the
    /// linked ones, and the ones that say who has a role here, in an instance that
    /// lends a collection, or in one that a linked value comes from.
    fn consumed_rows(&self, plan: &ExecutablePlan, identity: &SpaceIdentity) -> BTreeSet<[u8; 32]> {
        let mut consumed: BTreeSet<_> = self.linked_rows().collect();
        let references = self.references.iter().flat_map(|refs| refs.values());
        consumed.extend(references.flat_map(|r| r.role_rows.iter().copied()));
        if let Some(bindings) = &self.bindings {
            let lock = inputs::role_lock(plan, self.lock.as_deref());
            for (instance, bindings) in self.present.sources(self.instance, bindings) {
                let rows = inputs::role_rows(plan, lock.as_ref(), bindings, instance, identity);
                consumed.extend(rows.into_iter().map(|(_, id)| id));
            }
        }
        consumed
    }

    /// The fields that say who has a role in this instance.
    fn role_fields(&self, plan: &ExecutablePlan) -> Vec<([u8; 32], FieldUse)> {
        let Some(bindings) = &self.bindings else {
            return vec![];
        };
        let lock = inputs::role_lock(plan, self.lock.as_deref());
        self.present
            .sources(self.instance, bindings)
            .flat_map(|(id, bindings)| inputs::role_fields(plan, lock.as_ref(), bindings, id))
            .collect()
    }

    /// Whether the roles would have the same people with these references and
    /// stored rows.
    fn same_people(
        &self,
        plan: &ExecutablePlan,
        present: &inputs::Present,
        references: Option<&inputs::References>,
        labels: &LabelStore,
    ) -> bool {
        let (Some(bindings), Some(before), Some(now)) =
            (&self.bindings, &self.references, references)
        else {
            return false;
        };
        let roles = |references: &inputs::References| {
            let roles = references.values().map(|r| r.roles.clone());
            roles.collect::<Vec<_>>()
        };
        roles(before) == roles(now)
            && self.roles
                == inputs::roles_with_references(plan, bindings, present, now, Some(labels))
    }

    /// Validates a complete snapshot before exposing its roles and input addresses.
    fn configure(
        &mut self,
        plan: &ExecutablePlan,
        labels: Option<&LabelStore>,
    ) -> BTreeMap<InputId, FieldUse> {
        let mut policy = BrowserPolicy {
            instance: self.instance,
            ..Default::default()
        };
        if let (Some(bindings), Some(references)) = (&self.bindings, &self.references)
            && crate::directory::application::bind_resolved_inputs(
                plan,
                self.lock.as_deref(),
                &mut policy,
                bindings,
                references,
                &mut Vec::new(),
                &commonfabric_core_kernel::LabelDictionary::new().public(),
            )
            .is_some()
        {
            self.roles =
                inputs::roles_with_references(plan, bindings, &self.present, references, labels);
            policy.inputs
        } else {
            self.references = None;
            self.roles.clear();
            BTreeMap::new()
        }
    }

    pub fn bind(
        &self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        rows: &mut Vec<ConfirmedRow>,
    ) -> HostResult<()> {
        let references = self
            .references
            .as_ref()
            .ok_or("Instance input unavailable")?;
        if references
            .values()
            .any(|r| r.expiry.is_some_and(|t| t < policy.time as i64))
        {
            return Err("Expired reference input".into());
        }
        let bindings = self.bindings.as_ref().ok_or("Instance input unavailable")?;
        crate::directory::application::bind_resolved_inputs(
            plan,
            self.lock.as_deref(),
            &mut policy.clone(),
            bindings,
            references,
            rows,
            &commonfabric_core_kernel::LabelDictionary::new().public(),
        )
        .ok_or("Invalid directory inputs")?;
        Ok(())
    }

    pub fn apply_references(
        &self,
        plan: &ExecutablePlan,
        reader: PrincipalId,
        world: &mut commonfabric_core_exec::World,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> HostResult<()> {
        let references = self
            .references
            .as_ref()
            .ok_or("Instance input unavailable")?;
        inputs::apply_references(plan, references, &subject(reader), world, labels)
            .ok_or("Invalid reference input")?;
        Ok(())
    }
}

pub(super) struct State {
    pub lineage: LineageId,
    /// Who made the instance, if the space lists it.
    pub creator: Option<PrincipalId>,
    pub selection: Arc<Selection>,
    pub members: BTreeMap<u32, MemberInput>,
    pub owner: [u8; 32],
    pub descriptor: Vec<u8>,
    pub inputs: BTreeMap<InputId, FieldUse>,
    pub rows: Vec<SeedRow>,
    pub bound: seed::Bound,
    /// The last batch that bound an input again.
    pub rebound: Option<u64>,
}

impl State {
    pub fn external(&self, relation: RelationId, field: FieldId) -> bool {
        self.selection.directory.as_ref().is_some_and(|directory| {
            directory
                .external()
                .any(|(id, _)| self.inputs.get(id) == Some(&FieldUse { relation, field }))
        })
    }
}

/// Reads the configured application alongside the plan currently installed on it.
pub(crate) fn configured(
    store: &Store,
    lineage: LineageId,
) -> HostResult<Option<commonfabric_core_store::instances::Instance>> {
    let Some(descriptor) = store.installation(lineage)? else {
        return Ok(None);
    };
    configured_root(store, &crate::persistence::decode(&descriptor)?)
}

fn configured_root(
    store: &Store,
    state: &Installation,
) -> HostResult<Option<commonfabric_core_store::instances::Instance>> {
    Ok(store.read(|s| s.instance(Id::from_bytes(state.owner)))?)
}

/// Whether an instance is the configured application of its lineage.
pub(crate) fn is_configured(
    store: &Store,
    lineage: LineageId,
    instance: [u8; 32],
) -> HostResult<bool> {
    Ok(configured(store, lineage)?.is_some_and(|root| root.id.as_bytes() == &instance))
}

/// Reads the configured application of a lineage unless it was removed from
/// the space. The store keeps the record and the descriptor of a removed root.
pub(crate) fn installed(
    space: &commonfabric_core_exec::space_instance::SpaceInstance,
    lineage: LineageId,
) -> HostResult<Option<commonfabric_core_store::instances::Instance>> {
    let row = configured(space.store(), lineage)?;
    Ok(row.filter(|row| !space.removed_instance(row.id)))
}

/// Reads the lock that the installed plan runs under. A release and a save
/// can install one plan. The locks of a lineage extend each other (LIFE-2),
/// so the later one is the one that extends the other.
pub(crate) fn installed_lock(store: &Store, plan: PlanHash) -> HostResult<Option<PlanLock>> {
    let parse = |bytes: &[u8]| -> HostResult<PlanLock> {
        PlanLock::parse(std::str::from_utf8(bytes)?).map_err(|_| "Invalid installed lock".into())
    };
    let released = commonfabric_core_exec::space_instance::following::release_lock(store, plan)?;
    let saved = store.source_lock(plan)?;
    let (lock, other) = match (&saved, &released) {
        (Some(saved), Some(released)) if saved != released => (saved, Some(released)),
        (Some(lock), _) | (None, Some(lock)) => (lock, None),
        (None, None) => return Ok(None),
    };
    let lock = parse(lock)?;
    if let Some(other) = other {
        let other = parse(other)?;
        if lock.check_extends(&other).is_err() {
            return Ok(Some(other));
        }
    }
    Ok(Some(lock))
}

/// Reads what a lineage's installation is under `plan`, and the relations
/// that the plan's lock retired. The stored descriptor describes the first
/// plan. A root that `instantiate` made keeps the owner, the imports and the
/// seed in it, while its columns, collections and relations follow the plan
/// that is installed (LIFE-11). The installer of a configured application
/// supplies its columns on every start, and its descriptor stays what they
/// have to match.
fn installation(
    store: &Store,
    mut state: Installation,
    plan: &ExecutablePlan,
    hash: PlanHash,
) -> HostResult<(Installation, Vec<u32>)> {
    let owner = Id::from_bytes(state.owner);
    let (root, bindings) = store.read(|s| Ok((s.instance(owner)?, s.bindings(owner)?)))?;
    let Some(root) = root.filter(|root| root.lineage == plan.header.lineage) else {
        return Ok((state, vec![]));
    };
    let configured = owner == store.configured_instance(root.lineage)?;
    if hash != root.plan
        || (configured && bindings.is_empty())
        || store.active_plan(root.lineage)? != Some(root.plan)
    {
        return Ok((state, vec![]));
    }
    let Some(lock) = installed_lock(store, root.plan)? else {
        return Ok((state, vec![]));
    };
    state.relations = shape(plan);
    let inputs = crate::directory::application::input_columns(plan, &lock, &bindings)
        .ok_or("Invalid installed root columns")?;
    let identity = store.space_identity()?;
    state.members = member_collections(plan, &inputs, &identity, owner, &state.members)?;
    // A plan's default stands for a column that nothing supplied or wrote.
    let written = !bindings.is_empty()
        || crate::directory::application::writes_inputs(plan)
        || holds_rows(store, plan, &identity, owner, &inputs)?;
    state.bindings = if written {
        columns(&inputs, &state.members).collect()
    } else {
        Default::default()
    };
    state.rows.retain_mut(|row| {
        let Some(relation) = plan.relations.get(&RelationId(row.relation)) else {
            return false;
        };
        let kept = |field: &u32| relation.fields.contains_key(&FieldId(*field));
        row.fields.retain(|field, _| kept(field));
        row.attest.retain(kept);
        true
    });
    Ok((state, lock.relations.retired))
}

/// Whether the root has a stored row for one of the singletons it reads.
fn holds_rows(
    store: &Store,
    plan: &ExecutablePlan,
    identity: &SpaceIdentity,
    owner: Id,
    inputs: &BTreeMap<InputId, FieldUse>,
) -> HostResult<bool> {
    let relations: BTreeSet<_> = inputs.values().map(|field| field.relation).collect();
    Ok(store.read(|s| {
        for relation in relations {
            let key = key(plan, relation);
            let stored = match plan.relations[&relation].scope {
                Scope::PerSpace => {
                    let id = space_state(identity, owner, plan.header.lineage, relation);
                    s.get(key, id.as_bytes())?.is_some()
                }
                Scope::PerUser => !s.live_classes(key, Index::Owner, i64::MIN)?.is_empty(),
                Scope::PerSession => false,
            };
            if stored {
                return Ok(true);
            }
        }
        Ok(false)
    })?)
}

/// Why a root cannot have a collection of instances.
enum Unsupported {
    /// The space does not share the field.
    Scope,

    /// The state that declares the field declares another collection too.
    Several,
}

/// Checks the collection of instances that an input names. The relation that
/// declares the input identifies the collection, so a relation has one.
/// Returns `None` for an input of another type.
fn unsupported_collection(
    plan: &ExecutablePlan,
    inputs: &BTreeMap<InputId, FieldUse>,
    id: InputId,
) -> Option<Unsupported> {
    member_interface(plan, id)?;
    let relation = inputs[&id].relation;
    if plan.relations[&relation].scope != Scope::PerSpace {
        return Some(Unsupported::Scope);
    }
    inputs
        .iter()
        .any(|(&other, field)| {
            other != id && field.relation == relation && member_interface(plan, other).is_some()
        })
        .then_some(Unsupported::Several)
}

/// The interface of the instances that an input collects.
fn member_interface(plan: &ExecutablePlan, id: InputId) -> Option<InterfaceId> {
    match plan.types[plan.inputs[&id].ty.0 as usize] {
        TypeDef::Reference {
            kind: RefKind::Members { interface },
        } => Some(interface),
        _ => None,
    }
}

/// Says why the root of a new home cannot have one of the collections of
/// instances in `plan`, and names the field. Returns `None` if it can have
/// them all. `cf home setup` asks before it makes the home, because the server
/// answers with a reason class alone. A root with a directory collection does
/// not come here (`Inputs::directory_members`).
pub fn collection_refusal(plan: &ExecutablePlan, lock: &PlanLock) -> Option<String> {
    let inputs = crate::directory::application::input_columns(plan, lock, &Default::default())?;
    inputs.keys().find_map(|&id| {
        let reason = match unsupported_collection(plan, &inputs, id)? {
            Unsupported::Scope => "the space does not share it, and a root's collection is shared",
            Unsupported::Several => {
                "the same state has another collection of instances, and a root can have one"
            }
        };
        let name =
            lock.exports.active.iter().find_map(|(path, &number)| {
                path.strip_prefix("input:").filter(|_| number == id.0)
            })?;
        Some(format!(
            "The root cannot have the collection of instances {name}: {reason}."
        ))
    })
}

/// Finds the inputs that a root binds to a private member collection. Of
/// several in one relation, only one that is `known` is bound.
fn member_collections(
    plan: &ExecutablePlan,
    inputs: &BTreeMap<InputId, FieldUse>,
    identity: &SpaceIdentity,
    owner: Id,
    known: &BTreeMap<u32, MemberInput>,
) -> HostResult<BTreeMap<u32, MemberInput>> {
    let mut members = BTreeMap::new();
    for (&id, field) in inputs {
        let Some(required) = member_interface(plan, id) else {
            continue;
        };
        match unsupported_collection(plan, inputs, id) {
            None => {}
            Some(Unsupported::Several) if known.contains_key(&id.0) => {}
            Some(_) => continue,
        }
        let contract = plan
            .interface
            .requires
            .get(&required)
            .ok_or("Missing member interface")?;
        let (&order, _) = contract
            .outputs
            .first_key_value()
            .ok_or("Missing member order")?;
        let collection = space_state(identity, owner, plan.header.lineage, field.relation);
        members.insert(
            id.0,
            MemberInput {
                collection: *collection.as_bytes(),
                order: order.0,
            },
        );
    }
    Ok(members)
}

/// Lists each input with the relation and the field it reads. A member
/// collection lives in the interface index. Its input and writable slot
/// share a state site, with no scalar row to seed.
fn columns(
    inputs: &BTreeMap<InputId, FieldUse>,
    members: &BTreeMap<u32, MemberInput>,
) -> impl Iterator<Item = [u32; 3]> {
    let sites: Vec<_> = members
        .keys()
        .filter_map(|&id| inputs.get(&InputId(id)))
        .collect();
    inputs
        .iter()
        .filter(move |(_, field)| !sites.contains(field))
        .map(|(input, field)| [input.0, field.relation.0, field.field.0])
}

/// Checks the root and resolves its input columns from one installation
/// descriptor. The live instance and its bindings still come from the store.
pub(crate) fn ui_inputs(
    store: &Store,
    descriptor: &[u8],
    plan: &ExecutablePlan,
    hash: PlanHash,
    instance: [u8; 32],
) -> HostResult<Option<Vec<[u32; 3]>>> {
    let state = crate::persistence::decode(descriptor)?;
    if configured_root(store, &state)?.is_none_or(|root| root.id.as_bytes() != &instance) {
        return Ok(None);
    }
    if plan.inputs.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let state = installation(store, state, plan, hash)?.0;
    Ok(Some(state.bindings.into_iter().collect()))
}

/// Reads the installation for one configured view under the live writer.
pub(crate) fn local_bindings(
    store: &Store,
    plan: &ExecutablePlan,
    hash: PlanHash,
) -> HostResult<Bootstrap> {
    let Some(bytes) = store.installation(plan.header.lineage)? else {
        return Ok(Bootstrap::default());
    };
    let state = installation(store, crate::persistence::decode(&bytes)?, plan, hash)?.0;
    Ok(Bootstrap {
        inputs: state.bindings.into_iter().collect(),
        members: state.members,
        rows: state.rows,
        ..Default::default()
    })
}

/// The columns that the inputs of the configured instance `owner` read under a
/// plan that is not the installed one. `lock` and `bindings` are those of the
/// branch that has the plan.
pub(crate) fn branch_columns(
    store: &Store,
    plan: &ExecutablePlan,
    lock: &PlanLock,
    owner: Id,
    bindings: &BTreeMap<InputId, Binding>,
) -> HostResult<Vec<[u32; 3]>> {
    let known = match store.installation(plan.header.lineage)? {
        Some(bytes) => crate::persistence::decode::<Installation>(&bytes)?.members,
        None => Default::default(),
    };
    let inputs = crate::directory::application::input_columns(plan, lock, bindings)
        .ok_or("Invalid root columns on a branch")?;
    let members = member_collections(plan, &inputs, &store.space_identity()?, owner, &known)?;
    Ok(columns(&inputs, &members).collect())
}

/// Recovers the root bindings from the same durable installation as the plan.
pub(crate) fn bindings(
    store: &Store,
    plan: &ExecutablePlan,
    hash: PlanHash,
) -> HostResult<Bootstrap> {
    let lineage = plan.header.lineage;
    let mut seed = Bootstrap::default();
    for (current, bytes) in store.installation_descriptors(lineage)? {
        let state = crate::persistence::decode(&bytes)?;
        let Installation {
            bindings,
            rows,
            members,
            ..
        } = if current {
            installation(store, state, plan, hash)?.0
        } else {
            state
        };
        seed.inputs.extend(bindings);
        seed.members.extend(members);
        if current {
            seed.rows = rows;
        }
    }
    Ok(seed)
}

/// A queue installs one schema per lineage. Additional declarations
/// keep their own bindings in live directory windows.
pub(crate) fn primary(
    space: &commonfabric_core_exec::space_instance::SpaceInstance,
    lineage: LineageId,
    hash: PlanHash,
) -> bool {
    space
        .running(lineage)
        .is_none_or(|head| head.plan_hash == hash)
}

impl BrowserBindings {
    pub(super) fn directory_states(
        &mut self,
        space: &commonfabric_core_exec::space_instance::SpaceInstance,
    ) -> HostResult<()> {
        let store = space.store();
        let mut labels = None;
        self.installations
            .retain(|_, state| state.selection.directory.is_none());
        // A bind writes the root's shared row. A person's row can still be
        // missing, and it is made with the values that are bound now.
        for state in self.installations.values_mut() {
            let owner = Id::from_bytes(state.owner);
            let bindings = store.read(|s| {
                let root = s.instance(owner)?.filter(|i| i.lineage == state.lineage);
                root.map(|root| s.bindings(root.id)).transpose()
            })?;
            state.bound = seed::bound_columns(&state.inputs, &bindings.unwrap_or_default());
            state.creator = space.instance_creator(owner);
            state.rebound = space.last_rebinding(owner);
        }
        self.reference_consumers.clear();
        let mut role_fields = BTreeSet::new();
        let identity = store.space_identity()?;
        let mut locks = BTreeMap::new();
        for view in space.rule_instances().filter(|v| v.owning_row.is_none()) {
            let Some(instance) = store.read(|s| s.instance(view.instance_id))? else {
                continue;
            };
            let lineage = instance.lineage;
            if !primary(space, lineage, instance.plan)
                || configured(store, lineage)?.is_some_and(|row| row.id == instance.id)
            {
                continue;
            }
            if self.assets.refused.contains_key(&instance.plan) {
                continue;
            }
            let plan = self
                .assets
                .root(instance.plan)
                .ok_or("Missing directory asset")?
                .installed
                .verified();
            if plan.header.lineage != lineage {
                return Err("Directory plan lineage mismatch".into());
            }
            let owner = *instance.id.as_bytes();
            if labels.is_none() && inputs::uses_roles(&plan) {
                labels = Some(LabelStore::open(store)?);
            }
            let resolved = store.read(|snapshot| {
                let mut bindings = snapshot.authenticated_bindings(instance)?;
                let lenders = inputs::lenders(&plan, &bindings);
                let mut borrowed = BTreeMap::new();
                for &relation in plan.relations.keys() {
                    if let Some(lender) = inputs::collection_owner(
                        snapshot,
                        (instance.id, instance.plan, &plan, &lenders),
                        relation,
                        &mut bindings,
                        labels.as_ref(),
                        |hash| {
                            // Only the directory applies OwnerReaders to an unreadable
                            // declaration. The engine would load the supplier's rows.
                            let plan = declared_plan(&self.assets, snapshot, hash)?;
                            plan.map(Some)
                                .ok_or(binding::Error::Format("the list owner cannot run"))
                        },
                        |id| space.live_instance(id),
                    )? {
                        borrowed.insert(relation, lender.instance);
                    }
                }
                Ok((bindings, borrowed, lenders))
            });
            // Keep the owner registered even if a provider disappeared. Dropping
            // its state could make preflight treat the lineage as configured.
            let (bindings, borrowed, lenders) = match resolved {
                Ok((bindings, borrowed, lenders)) => (Some(bindings), borrowed, lenders),
                Err(binding::Error::Format(_)) => Default::default(),
                Err(e) => return Err(e.into()),
            };
            let lock = match locks.entry(instance.plan) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(space.lineage_lock(lineage)?.map(Arc::<[u8]>::from))
                }
            };
            let mut directory = DirectoryInputs {
                roles: Default::default(),
                instance: owner,
                creator: view.created_by,
                bindings,
                borrowed,
                lock: lock.clone(),
                plan: instance.plan,
                references: Some(Default::default()),
                present: Default::default(),
                lenders,
            };
            directory.present = store.read(|s| directory.people(s, &plan))?;
            if directory.external().next().is_some() {
                let labels = match &mut labels {
                    Some(labels) => labels,
                    None => labels.insert(LabelStore::open(store)?),
                };
                directory.references = store.read(|s| {
                    directory.resolve(s, labels, &self.assets, |id| space.live_instance(id))
                })?;
            }
            for row in directory.consumed_rows(&plan, &identity) {
                self.reference_consumers
                    .entry(row)
                    .or_default()
                    .insert(owner);
            }
            role_fields.extend(directory.role_fields(&plan));
            let inputs = directory.configure(&plan, labels.as_ref());
            self.installations.insert(
                owner,
                State {
                    lineage,
                    creator: Some(view.created_by),
                    owner,
                    inputs,
                    selection: Arc::new(Selection {
                        installed_part_lock: if directory.lock.is_none()
                            && !plan.sub_plans.is_empty()
                        {
                            installed_lock(store, instance.plan)?.map(Arc::new)
                        } else {
                            None
                        },
                        directory: Some(directory),
                        ..Default::default()
                    }),
                    members: Default::default(),
                    descriptor: vec![],
                    rows: vec![],
                    bound: Default::default(),
                    rebound: space.last_rebinding(instance.id),
                },
            );
        }
        *self.role_fields.write().map_err(|_| "Role lock poisoned")? = role_fields;
        let plans = self
            .installations
            .values()
            .filter_map(|s| s.selection.directory.as_ref())
            .flat_map(|d| {
                let bound = d.instances();
                bound
                    .flat_map(|e| [PlanHash(e.consumer), PlanHash(e.provider)])
                    .chain([d.plan])
            })
            .collect::<BTreeSet<_>>();
        let mut current = BTreeMap::new();
        for hash in plans {
            let Some(asset) = self.assets.root(hash) else {
                continue;
            };
            let lineage = asset.installed.verified().header.lineage;
            // A lineage without a running version has no lock of its own, but its
            // plan can have one.
            let lock = match locks.get(&hash).cloned().flatten() {
                Some(lock) => Some(lock),
                None => space.instance_lock(lineage, hash)?.map(Into::into),
            };
            if let Some(lock) = lock {
                current.insert(hash, lock);
            }
        }
        self.programs.replace(&self.assets, current);
        Ok(())
    }

    /// Rebind only consumers of changed rows. Published snapshots keep their
    /// previous selection until the new head is ready for all readers. Returns
    /// the consumers whose roles have other people now.
    pub(super) fn refresh_references(
        &mut self,
        store: &Store,
        labels: &mut LabelStore,
        worlds: &mut Worlds,
        report: &BatchReport,
    ) -> HostResult<BTreeSet<[u8; 32]>> {
        if self.reference_consumers.is_empty() {
            return Ok(BTreeSet::new());
        }
        let owners = report
            .changed
            .iter()
            .filter_map(|(_, row)| self.reference_consumers.get(row))
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        if owners.is_empty() {
            return Ok(BTreeSet::new());
        }
        let identity = store.space_identity()?;
        let rows: BTreeSet<_> = report.changed.iter().map(|(_, row)| *row).collect();
        let mut changed = BTreeSet::new();
        for owner in owners {
            let state = self
                .installations
                .get_mut(&owner)
                .ok_or("Missing reference consumer")?;
            let directory = state.selection.directory.as_ref();
            let directory = directory.ok_or("Missing directory inputs")?;
            let references = store.read(|s| {
                directory.resolve(s, labels, &self.assets, |id| {
                    self.directory_instances
                        .as_ref()
                        .is_some_and(|live| live.contains(&id))
                })
            })?;
            let plan = self
                .assets
                .root(directory.plan)
                .ok_or("Missing directory asset")?
                .installed
                .verified();
            let present = store.read(|s| directory.people(s, &plan))?;
            // A row that says who has a role can also hold other values.
            if directory.linked_rows().all(|row| !rows.contains(&row))
                && directory.same_people(&plan, &present, references.as_ref(), labels)
            {
                continue;
            }
            let directory = Arc::make_mut(&mut state.selection)
                .directory
                .as_mut()
                .ok_or("Missing directory inputs")?;
            directory.references = references;
            directory.present = present;
            for row in directory.consumed_rows(&plan, &identity) {
                self.reference_consumers
                    .entry(row)
                    .or_default()
                    .insert(owner);
            }
            let people = directory.roles.clone();
            let inputs = directory.configure(&plan, Some(labels));
            if directory.roles != people {
                worlds.roles_changed();
                changed.insert(owner);
            }
            for (input, _) in directory.external() {
                if let Some(field) = inputs.get(input).or_else(|| state.inputs.get(input)) {
                    let relation = RelationKey {
                        lineage: state.lineage,
                        relation: field.relation,
                    };
                    self.revisions.insert(relation, report.durable.batch);
                    self.reshaped.insert(relation, report.durable.batch);
                }
            }
            state.inputs = inputs;
            worlds.invalidate_instance(owner);
        }
        Ok(changed)
    }

    /// Registers the labels that open pages need after a role edit. The root
    /// also publishes for people who have no page open.
    pub(super) fn register_roles(
        &mut self,
        sequencer: &mut Sequencer<'_>,
        labels: &mut LabelStore,
        instances: &BTreeSet<[u8; 32]>,
        batch: u64,
    ) -> HostResult<()> {
        if instances.is_empty() {
            return Ok(());
        }
        let root = if self.root_required() {
            self.published_root(sequencer.store())?
                .map(|root| *root.id.as_bytes())
        } else {
            None
        };
        let open = self.peers.values().filter(|peer| !peer.demand.is_empty());
        let viewers: BTreeSet<_> = open.map(|peer| peer.actor.principal).collect();
        let mut missing = vec![];
        for instance in instances {
            let Some(directory) = &self.installations[instance].selection.directory else {
                continue;
            };
            let asset = self.assets.root(directory.plan);
            let plan = asset.ok_or("Missing directory asset")?.installed.verified();
            let mut everyone;
            let readers = if Some(*instance) == root {
                // An export can depend on a role through its policy alone.
                // Its value need not read the relation holding the people.
                for output in plan.interface.outputs.values() {
                    self.publication
                        .export_revision(&output.name.current, batch)?;
                }
                everyone = viewers.clone();
                everyone.extend(self.principals.iter().copied());
                &everyone
            } else {
                &viewers
            };
            for def in plan.policies.values() {
                // A policy that does not name the reader has one label for all.
                let names_reader = inputs::names_reader(def);
                let count = if names_reader { readers.len() } else { 1 };
                for &principal in readers.iter().take(count) {
                    // The step that binds the policies refuses one without readers.
                    let Ok(label) = audience(def, &subject(principal), &directory.roles) else {
                        continue;
                    };
                    let shape = FactoredLabel::new(label.clone(), vec![])?;
                    if labels.find_class(&shape).is_none() {
                        missing.push(label);
                    }
                }
            }
        }
        if !missing.is_empty() {
            sequencer.write_labels(labels, |tx| {
                missing
                    .into_iter()
                    .try_for_each(|label| tx.intern_class(label).map(drop))
            })?;
        }
        Ok(())
    }

    /// Reads the descriptor of a configured installation, unless the directory
    /// removed that installation. The store keeps the descriptor of a removed
    /// root, and a later version of its pattern can have other state bindings.
    fn descriptor(&self, store: &Store, lineage: LineageId) -> HostResult<Option<Vec<u8>>> {
        let Some(bytes) = store.installation(lineage)? else {
            return Ok(None);
        };
        let state: Installation = crate::persistence::decode(&bytes)?;
        let removed = self
            .removed_instances
            .contains(&Id::from_bytes(state.owner));
        Ok((!removed).then_some(bytes))
    }

    /// Prepares every installation and checks that none is missing.
    pub(super) fn preflight(&mut self, store: &Store) -> HostResult<()> {
        let installations = self.prepare(store)?;
        let omitted = store
            .read(|s| Ok(s.relations()))?
            .into_iter()
            .map(|r| r.lineage)
            .filter(|lineage| !installations.values().any(|s| s.lineage == *lineage))
            .filter(|lineage| !self.assets.refused.values().any(|l| l == lineage))
            .collect::<BTreeSet<_>>();
        for lineage in omitted {
            // A configured installation always needs its own descriptor in the
            // root graph. All other rows in a directory belong to an instance.
            // Rows of a lineage without an instance do not keep the space from
            // opening (LIFE-72).
            if self.descriptor(store, lineage)?.is_some()
                || self.directory_instances.is_none()
                    && has_rows(store, lineage)?
                    && !store
                        .active_plan(lineage)?
                        .is_some_and(crate::directory::system::standalone)
            {
                return Err("Missing installed lineage".into());
            }
        }
        self.installations = installations;
        Ok(())
    }

    /// Resolves the state of each installed plan. It does not look at lineages
    /// without a plan among the assets, which [`Self::preflight`] checks.
    fn prepare(&mut self, store: &Store) -> HostResult<BTreeMap<[u8; 32], State>> {
        let existing = store.read(|s| Ok(s.relations()))?;
        let mut pending = std::mem::take(&mut self.installations);
        pending.retain(|_, state| state.selection.directory.is_some());
        for row in &self.seed.rows {
            if !self.assets.roots().any(|(_, asset)| {
                asset
                    .installed
                    .verified()
                    .executable()
                    .relations
                    .contains_key(&RelationId(row.relation))
            }) {
                return Err("Unknown seed relation".into());
            }
        }
        let mut schemas = BTreeSet::new();
        for (hash, asset) in self.assets.installed_plans() {
            let plan = asset.installed.verified().executable();
            let lineage = plan.header.lineage;
            if !schemas.insert(lineage) {
                return Err("Conflicting instance lineages".into());
            }
            let descriptor = self.descriptor(store, lineage)?;
            if descriptor.is_none()
                && pending
                    .values()
                    .any(|s| s.lineage == lineage && s.selection.directory.is_some())
            {
                continue;
            }
            let (previous, retired) = descriptor
                .as_deref()
                .map(|bytes| installation(store, crate::persistence::decode(bytes)?, plan, *hash))
                .transpose()?
                .unzip();
            if previous.is_some() || existing.iter().any(|r| r.lineage == lineage) {
                // The instances this plan creates from its own source keep
                // their rows under the same lineage.
                let imported = self
                    .assets
                    .entries
                    .values()
                    .map(|asset| asset.installed.verified().executable())
                    .filter(|import| import.header.lineage == lineage)
                    .flat_map(|import| import.relations.keys().map(|r| r.0));
                let other = retired
                    .iter()
                    .flatten()
                    .copied()
                    .chain(imported)
                    .collect::<Vec<_>>();
                store.check_layout_with_retired(plan, &other)?;
                if previous.is_none() && has_rows(store, lineage)? {
                    let mut old = store
                        .retained_plans()?
                        .into_iter()
                        .filter(|p| p.header.lineage == lineage);
                    let prior = old.next().ok_or("Missing installed plan")?;
                    if old.next().is_some() || shape(&prior) != shape(plan) {
                        return Err("Ambiguous or incompatible prior installation".into());
                    }
                }
            }
            let owner = match &previous {
                Some(prior) => prior.owner,
                None => match store.read(|s| s.root_instance())? {
                    Some(root) if root.lineage == lineage => *root.id.as_bytes(),
                    _ => *store.configured_instance(lineage)?.as_bytes(),
                },
            };
            let excluded = if self.directory_instances.is_some() {
                store.read(|s| s.other_instance_owners(lineage, owner))?
            } else {
                BTreeSet::new()
            };
            let local;
            let seed = if self.directory_instances.is_some() {
                local = local_bindings(store, plan, *hash)?;
                &local
            } else {
                &self.seed
            };
            let root = self.assets.root(*hash).is_some();
            // Same-lineage declarations are executable dependencies, not
            // independent relation schemas. Keep their bytes with the bindings.
            let imports = if let Some(prior) = &previous {
                prior.imports.clone()
            } else if root {
                self.assets
                    .entries
                    .iter()
                    .filter(|(hash, _)| self.assets.installed_plan(**hash).is_none())
                    .map(|(_, asset)| encode_executable(asset.installed.verified().executable()))
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                vec![]
            };
            let mut current = Installation {
                imports,
                owner,
                bindings: seed
                    .inputs
                    .iter()
                    .copied()
                    .filter(|[i, _, _]| plan.inputs.contains_key(&InputId(*i)))
                    .collect(),
                rows: seed
                    .rows
                    .iter()
                    .filter(|s| root && plan.relations.contains_key(&RelationId(s.relation)))
                    .cloned()
                    .collect(),
                members: seed
                    .members
                    .iter()
                    .filter(|(i, _)| plan.inputs.contains_key(&InputId(**i)))
                    .map(|(&i, m)| (i, m.clone()))
                    .collect(),
                relations: shape(plan),
            };
            for (&id, member) in &current.members {
                let ty = plan.inputs[&InputId(id)].ty;
                let TypeDef::Reference {
                    kind: RefKind::Members { interface },
                } = plan.types[ty.0 as usize]
                else {
                    return Err("Invalid member input".into());
                };
                if !plan
                    .interface
                    .requires
                    .get(&interface)
                    .or_else(|| plan.interface.provides.get(&interface))
                    .ok_or("Unknown member interface")?
                    .outputs
                    .contains_key(&ExportFieldId(member.order))
                {
                    return Err("Invalid member order".into());
                }
            }
            let mut inputs = BTreeMap::new();
            for &[input, relation, field] in &current.bindings {
                let binding = FieldUse {
                    relation: RelationId(relation),
                    field: FieldId(field),
                };
                let def = plan
                    .relations
                    .get(&binding.relation)
                    .filter(|r| r.fields.contains_key(&binding.field))
                    .ok_or("Invalid state binding")?;
                // Parent-supplied arguments have no durable initial value.
                // A library cannot borrow a root seed with the same relation ID.
                if !root
                    && def.scope != Scope::PerSession
                    && def.fields.values().any(|column| {
                        column.nested_path.is_none()
                            && column.default.is_none()
                            && seed::required(plan, &column.ty)
                    })
                {
                    continue;
                }
                if inputs.insert(InputId(input), binding).is_some() {
                    return Err("Ambiguous state binding".into());
                }
            }
            // A same-lineage child has no installation of its own. Retain
            // its input addresses for bind_slots after a restart, without
            // adding its columns to the root instance's state.
            if root && !current.imports.is_empty() {
                for child in self.assets.delivery_hashes([*hash])? {
                    if self.assets.installed_plan(child).is_some() {
                        continue;
                    }
                    let verified = self.assets.entries[&child].installed.verified();
                    let child = verified.executable();
                    if child.header.lineage != lineage {
                        continue;
                    }
                    for &[i, r, f] in &seed.inputs {
                        let input = InputId(i);
                        if !plan.inputs.contains_key(&input)
                            && child.inputs.contains_key(&input)
                            && child
                                .relations
                                .get(&RelationId(r))
                                .is_some_and(|relation| relation.fields.contains_key(&FieldId(f)))
                        {
                            current.bindings.insert([i, r, f]);
                        }
                    }
                }
            }
            // `installation` derives both sides from the plan for a root that
            // `instantiate` made. `check_layout_with_retired` compares that
            // root's plan with the stored relations.
            if previous.as_ref().is_some_and(|old| old != &current) {
                return Err("Incompatible installed state bindings".into());
            }
            // The instance holds the values bound to its inputs. A plan without
            // an input's column does not use the value.
            let mut bound = seed::Bound::new();
            if root
                && let Some(instance) = store.read(|s| s.instance(Id::from_bytes(owner)))?
                && instance.plan == *hash
                && let bindings = store.read(|s| s.bindings(instance.id))?
                && !bindings.is_empty()
            {
                if bindings.values().any(|b| seed::bound_value(b).is_none()) {
                    return Err("Invalid root bindings".into());
                }
                bound = seed::bound_columns(&inputs, &bindings);
            }
            if pending
                .insert(
                    owner,
                    State {
                        lineage,
                        creator: None,
                        members: current.members.clone(),
                        selection: Arc::new(Selection {
                            directory: None,
                            installed_part_lock: if plan.sub_plans.is_empty() {
                                None
                            } else {
                                installed_lock(store, *hash)?.map(Arc::new)
                            },
                            excluded,
                        }),
                        owner,
                        descriptor: descriptor.unwrap_or(crate::persistence::encode(&current)?),
                        inputs,
                        rows: current.rows,
                        bound,
                        rebound: None,
                    },
                )
                .is_some()
            {
                return Err("Duplicate instance owner".into());
            }
        }
        Ok(pending)
    }
}

/// Tells whether a lineage has stored rows. A saved plan can have a schema
/// before it has an instance, so a schema alone requires no bindings.
fn has_rows(store: &Store, lineage: LineageId) -> HostResult<bool> {
    Ok(store.read(|s| {
        for key in s.relations().iter().filter(|r| r.lineage == lineage) {
            if !s.live_classes(*key, Index::Owner, i64::MIN)?.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    })?)
}

fn shape(plan: &ExecutablePlan) -> BTreeMap<u32, (u8, Option<u32>, Option<u32>)> {
    plan.relations
        .iter()
        .map(|(id, r)| {
            let subject = match r.kind {
                RowKind::Record => None,
                RowKind::Statement { subject } => Some(subject.0),
            };
            (id.0, (r.scope as u8, subject, r.owner_column.map(|f| f.0)))
        })
        .collect()
}

/// Trusted ownership at the event's durable prefix. The installation's
/// singleton identity is independent of this principal.
#[derive(Clone)]
pub struct PatternSpace {
    pub id: crate::directory::SpaceId,
    pub roles: SpaceRoles,
}

/// The basis for admitting a save or a lineage upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeAuthority {
    Owner,
    SuccessorVersion {
        follow_id: [u8; 32],
        release: [u8; 32],
    },
}

use commonfabric_core_exec::upgrade::follow::Admission;

/// Only the host submits a verified release. Ordinary offers use the
/// session principal and can never acquire authority from a plan hash.
pub enum Offer<'a> {
    Direct(Option<PlanHash>),
    Follow(&'a Admission),
}

impl From<Option<PlanHash>> for Offer<'_> {
    fn from(hash: Option<PlanHash>) -> Self {
        Self::Direct(hash)
    }
}

impl From<PlanHash> for Offer<'_> {
    fn from(hash: PlanHash) -> Self {
        Self::Direct(Some(hash))
    }
}

/// LIFE-60 decides both cases at the current writer prefix.
pub fn authorize_pattern_upgrade(
    actor: PrincipalId,
    space: &PatternSpace,
    lineage: impl Into<Option<LineageId>>,
    offered: Offer<'_>,
) -> Result<UpgradeAuthority, RefusalReason> {
    match offered {
        Offer::Direct(_) if role(actor, &space.roles) == Some(Role::Owner) => {
            Ok(UpgradeAuthority::Owner)
        }
        Offer::Follow(proof)
            if proof.automatic()
                && proof.actor() == actor
                && proof.space() == space.id
                && lineage.into() == Some(LineageId(proof.follow().target.lineage)) =>
        {
            Ok(UpgradeAuthority::SuccessorVersion {
                follow_id: proof.follow().follow_id,
                release: proof.digest(),
            })
        }
        _ => Err(RefusalReason::class(ReasonClass::Policy)),
    }
}

impl PatternSpace {
    /// Preflights a request before compilation and checks the concrete offer
    /// again at the writer's durable prefix.
    pub(crate) fn authorize(
        &self,
        actor: PrincipalId,
        offer: Option<(LineageId, PlanHash)>,
    ) -> Result<UpgradeAuthority, RefusalReason> {
        let (lineage, hash) = offer.unzip();
        self.decide(actor, lineage, Offer::Direct(hash))
    }

    pub(crate) fn decide(
        &self,
        actor: PrincipalId,
        lineage: Option<LineageId>,
        offer: Offer<'_>,
    ) -> Result<UpgradeAuthority, RefusalReason> {
        authorize_pattern_upgrade(actor, self, lineage, offer)
    }

    /// Stages a save or upgrade in the event's overlay only after admission.
    /// An instance made from a reference uses its own write (DATA-72).
    pub fn stage_upgrade(
        &self,
        event: &QueuedEvent,
        offered: &commonfabric_core_verify::InstalledPlan,
        stage: impl FnOnce(
            UpgradeAuthority,
            &commonfabric_core_verify::InstalledPlan,
        ) -> binding::Result<EventOverlay>,
    ) -> binding::Result<EventOverlay> {
        let plan = offered.verified();
        match self.authorize(
            PrincipalId(event.principal),
            Some((plan.executable().header.lineage, plan.hash())),
        ) {
            Ok(authority) => stage(authority, offered),
            Err(reason) => Ok(EventOverlay::new(EventOutcome::Refused(reason))),
        }
    }
}

/// Matches the value and writable slots to columns in the saved plan lock.
fn resolve_inputs(
    lock: &PlanLock,
    plan: &ExecutablePlan,
    instance: Instance,
    bindings: &BTreeMap<InputId, Binding>,
) -> HostResult<BrowserPolicy> {
    let mut policy = BrowserPolicy {
        instance: *instance.id.as_bytes(),
        ..Default::default()
    };
    if bindings.is_empty() && !crate::directory::application::writes_inputs(plan) {
        return Ok(policy);
    }
    crate::directory::application::bind_locked_inputs(
        plan,
        lock,
        &mut policy,
        bindings,
        &mut Vec::new(),
        &commonfabric_core_kernel::LabelDictionary::new().public(),
    )
    .ok_or("Invalid root bindings")?;
    Ok(policy)
}

/// Mints the shared state site for a singleton or member collection.
pub(crate) fn space_state(
    identity: &SpaceIdentity,
    owner: Id,
    lineage: LineageId,
    relation: RelationId,
) -> Id {
    let mut site = lineage.0;
    site[..4].copy_from_slice(&relation.0.to_le_bytes());
    mint(
        identity,
        &Cause::State {
            owner,
            site: SiteId(site),
            partition: Partition::Space,
        },
    )
}

/// Prepares a root from its saved lock and any authorized initial text rows.
/// The writer derives the principal, column map, IDs and labels.
pub(crate) fn initial_state(
    store: &mut Store,
    instance: Instance,
    actor: PrincipalId,
    bindings: &BTreeMap<InputId, Binding>,
    lock: &[u8],
    bytes: Option<&[u8]>,
) -> HostResult<commonfabric_core_exec::space_instance::InitialState> {
    use commonfabric_core_store::instances::Source;

    let assets = PlanAssets::from_store(store, instance.plan)?;
    let plan = assets
        .root(instance.plan)
        .ok_or("Missing root")?
        .installed
        .verified()
        .executable();
    let lock = PlanLock::parse(std::str::from_utf8(lock)?).map_err(|_| "Invalid installed lock")?;
    if let Some(reason) = collection_refusal(plan, &lock) {
        return Err(reason.into());
    }
    let policy = resolve_inputs(&lock, plan, instance, bindings)?;
    let mut seed = Bootstrap::default();
    let identity = store.space_identity()?;
    seed.members = member_collections(
        plan,
        &policy.inputs,
        &identity,
        instance.id,
        &Default::default(),
    )?;
    seed.inputs = columns(&policy.inputs, &seed.members).collect();
    let name = subject(actor);
    let mut scalar_rows: BTreeMap<u32, (bool, BTreeMap<u32, serde_json::Value>)> = BTreeMap::new();
    for (id, binding) in bindings {
        let field = policy.inputs.get(id).ok_or("Unknown input")?;
        let Source::Value(value) = &binding.source else {
            return Err("Expected scalar input".into());
        };
        let ty = &plan.types[plan.inputs[id].ty.0 as usize];
        let (is_principal, encoded) = match ty {
            TypeDef::Principal => {
                if value.value != Stored::text(&Text::from(name.as_str())) {
                    return Err("Expected authenticated principal".into());
                }
                (true, serde_json::json!({"context":"principal"}))
            }
            TypeDef::String => {
                let Stored::Text(bytes) = &value.value else {
                    return Err("Expected text root binding".into());
                };
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| "Invalid text root binding")?
                    .to_owned();
                (false, serde_json::Value::String(text))
            }
            _ => return Err("Unsupported root binding".into()),
        };
        let entry = scalar_rows.entry(field.relation.0).or_default();
        entry.0 |= is_principal;
        entry.1.insert(field.field.0, encoded);
    }
    for (relation, (has_principal, fields)) in scalar_rows {
        seed.rows.push(SeedRow {
            relation,
            subject: has_principal.then(|| name.clone()),
            fields,
            each_principal: false,
            attest: Default::default(),
        });
    }
    let text: Vec<(u32, u32, String)> = bytes
        .map(serde_json::from_slice)
        .transpose()?
        .unwrap_or_default();
    let mut collections = BTreeMap::new();
    for (relation, field, value) in text {
        let def = plan
            .relations
            .get(&RelationId(relation))
            .ok_or("Unknown relation")?;
        if def.scope != Scope::PerSpace
            || !matches!(def.kind, RowKind::Record)
            || def.owner_column.is_some()
            || policy.inputs.values().any(|f| f.relation.0 == relation)
        {
            return Err("Expected a space collection".into());
        }
        collections.insert(RelationId(relation), FieldId(field));
        seed.rows.push(SeedRow {
            relation,
            subject: None,
            fields: [(field, value.into())].into(),
            each_principal: false,
            attest: Default::default(),
        });
    }
    let mut host = BrowserBindings::new(assets.clone(), vec![actor], seed);
    host.installations = host.prepare(store)?;
    host.identity = Some(identity);
    let mut labels = host.prepare_labels(store)?;
    let mut state = std::mem::take(&mut host.installations)
        .into_values()
        .find(|s| s.lineage == instance.lineage)
        .ok_or("Missing root state")?;
    state.owner = *instance.id.as_bytes();
    let mut descriptor: Installation = crate::persistence::decode(&state.descriptor)?;
    descriptor.owner = state.owner;
    for &relation in plan.relations.keys() {
        let key = key(plan, relation);
        host.indexes.insert(key, store.indexes(key)?);
    }
    let mut rows = host.initial_rows(plan, &state, &labels)?;
    for (id, binding) in bindings {
        let (Some(place), Source::Value(value)) = (policy.inputs.get(id), &binding.source) else {
            continue;
        };
        let mut rows = rows.iter_mut();
        if value.label != 0
            && let Some((_, row)) = rows.find(|((key, _), _)| key.relation == place.relation)
        {
            row.field_labels.insert(place.field.0, value.label);
            index_classes(row, &plan.relations[&place.relation], &labels, |shape| {
                labels.find_class(shape)
            })?;
        }
    }
    // The actor also stores the text rows. Only the key of the space may give
    // some, so it names the space here.
    let mut stored = |labels: &mut LabelStore, relation, field| -> HostResult<Option<u32>> {
        let roles = || Ok(inputs::roles(plan, bindings, Some(&*labels)));
        let readers = inputs::stored_readers(plan, Some(actor.0), relation, field, actor, roles)
            .map_err(|_| "Unbound readers of a text row")?;
        if readers.confidentiality.is_empty() {
            return Ok(None);
        }
        Ok(Some(labels.write(store, |tx| tx.intern_class(readers))?))
    };
    for ((key, _), row) in &mut rows {
        // seed_rows accepts one text row per relation. The installer gives
        // one field. A default beside it has only the readers of the row.
        let Some(&given) = collections.get(&key.relation) else {
            continue;
        };
        if let Some(class) = stored(&mut labels, key.relation, None)? {
            row.labels.existence = class;
            for &field in row.fields.keys() {
                row.field_labels.insert(field, class);
            }
        }
        if let Some(class) = stored(&mut labels, key.relation, Some(given))? {
            row.field_labels.insert(given.0, class);
        }
        index_classes(row, &plan.relations[&key.relation], &labels, |shape| {
            labels.find_class(shape)
        })?;
    }
    Ok(commonfabric_core_exec::space_instance::InitialState {
        external: Vec::new(),
        members: descriptor.members.keys().copied().map(InputId).collect(),
        descriptor: Some(crate::persistence::encode(&descriptor)?),
        rows: rows.into_iter().map(|((key, _), row)| (key, row)).collect(),
    })
}

#[cfg(test)]
mod storage_tests {
    use super::*;
    use crate::persistence::{decode, encode};

    #[test]
    fn imports_notice_new_providers_at_the_same_batch() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("providers")).unwrap();
        store.prepare_instances().unwrap();
        let root = fixture::fixture();
        let mut provider = root.clone();
        provider.header.lineage = LineageId([42; 32]);
        let hash = executable_hash(&root).unwrap();
        let plan = executable_hash(&provider).unwrap();
        let lineage = provider.header.lineage;
        store.install_plan(&root).unwrap();
        store.install_plan(&provider).unwrap();
        let plans = SpacePlans::default();
        let first = plans.imports(&store, hash).unwrap();
        assert!(first.registered.is_empty());
        store.take_work();
        assert!(plans.imports(&store, hash).unwrap().registered.is_empty());
        assert_eq!(store.take_work().rows_read, 0);
        let position = store.plan_cache_position().unwrap();
        let record = Installation {
            owner: [41; 32],
            imports: vec![],
            bindings: Default::default(),
            rows: vec![],
            members: Default::default(),
            relations: Default::default(),
        };
        store
            .record_installation(lineage, &encode(&record).unwrap())
            .unwrap();
        store
            .write(|w| {
                w.install_root_candidate(Instance {
                    id: Id::from_bytes(record.owner),
                    plan,
                    lineage,
                    owner: None,
                })
            })
            .unwrap();
        assert_eq!(store.plan_cache_position().unwrap(), position);
        assert!(
            plans
                .imports(&store, hash)
                .unwrap()
                .registered
                .contains(&plan)
        );
    }

    #[test]
    fn installation_round_trip() {
        let plan = vec![255; 3309];
        let record = Installation {
            owner: [254; 32],
            imports: vec![plan.clone(), vec![]],
            bindings: [[1, 2, 3]].into(),
            rows: vec![SeedRow {
                relation: 1,
                each_principal: true,
                subject: Some("owner".into()),
                fields: [(2, serde_json::json!({"context":"principal"}))].into(),
                attest: [3].into(),
            }],
            members: [(
                5,
                MemberInput {
                    collection: [250; 32],
                    order: 7,
                },
            )]
            .into(),
            relations: [(1, (4, Some(2), None))].into(),
        };
        let bytes = encode(&record).unwrap();
        assert!(bytes.windows(plan.len()).any(|w| w == plan));
        assert!(bytes.windows(32).any(|w| w == record.owner));
        assert!(decode::<Installation>(&bytes).unwrap() == record);
        assert!(decode::<Installation>(&bytes[..bytes.len() - 1]).is_err());
    }
}

#[cfg(test)]
mod given_tests {
    use super::*;
    use commonfabric_core_store::instances::{Labeled, Link};

    const SHARED: RelationId = RelationId(1);
    const OWN: RelationId = RelationId(2);

    /// Whether the server can hand out the shared row and the row of a person
    /// if the first input, which is in the shared row, comes from `source`.
    fn gives(source: Source) -> [bool; 2] {
        let binding = |source| Binding {
            source,
            fields: Default::default(),
            allow_skip: false,
        };
        let text = Stored::text(&"given".into());
        let mut directory =
            DirectoryInputs::unbound([3; 32], PrincipalId([4; 32]), PlanHash([5; 32]));
        directory.bindings = Some(
            [
                (InputId(1), binding(source)),
                (InputId(2), binding(value(text))),
                // A collection has no column, and its rows are checked apart.
                (InputId(3), binding(link())),
            ]
            .into(),
        );
        let column = |relation| FieldUse {
            relation,
            field: FieldId(1),
        };
        let columns = [(InputId(1), column(SHARED)), (InputId(2), column(OWN))];
        [SHARED, OWN].map(|relation| directory.gives_values(relation, &columns.clone().into()))
    }

    fn value(value: Stored) -> Source {
        Source::Value(Labeled { value, label: 0 })
    }

    fn link() -> Source {
        Source::Reference(Link {
            instance: [6; 32],
            relation: 1,
            row: [7; 32],
            field: 1,
            label: 0,
            supplier: 0,
            writable: false,
        })
    }

    #[test]
    fn only_a_row_whose_inputs_are_plain_values_is_handed_out() {
        assert_eq!(gives(value(Stored::number(1.))), [true, true]);
        let reference = Stored::Ref([8; 32]);
        let record = Stored::Record([(1, reference.clone())].into());
        for source in [link(), value(reference), value(record)] {
            assert_eq!(gives(source.clone()), [false, true], "{source:?}");
        }
    }
}
