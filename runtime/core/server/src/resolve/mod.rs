//! Authenticated resolution over a space's current store and membership.

pub(crate) mod lock;
mod session;
pub use session::SessionIds;
pub(crate) use session::{
    MountIdentity, RoutedSession, RoutedSessions, checked_event_arguments, take_called,
    valid_principals, valid_tab_values,
};

use crate::{
    HostResult,
    auth::{did, parse_did},
    directory::application::inputs,
    plans::verified::{SpacePlans, declared},
};
use commonfabric_core_abi::resolve::{ExportKind, Kind, Resolved};
use commonfabric_core_address::{Address, Authority, Entity, parse_strict};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    roles::{Role, SpaceRoles, role},
    space_instance::{SPACE_LINEAGE, reserved_instance},
};
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{Atom, Clearance, FactoredLabel, Label, ReadLimit, make_principal};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Row, Store},
    events::PrincipalId,
    instances::{Binding, Instance, mint_instance},
    labels::LabelStore,
    names::Change,
    schema::RelationKey,
};
use lock::Declarations;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub type Identifier = [u8; 32];

type Admits<'a> = Box<dyn Fn(&Label, &LabelStore) -> bool + 'a>;

/// The person for whom an [`ExportPath`] is followed, during one read of the
/// store.
pub(crate) struct PathReader<'a> {
    /// The DID that stands for the reader in a policy.
    name: String,
    admits: Admits<'a>,
    grant: Option<(String, Admits<'a>)>,
    /// The plans that the server keeps for the space.
    plans: Option<&'a SpacePlans>,
    /// The step from each wrapper that a path has left through its input.
    steps: std::cell::RefCell<BTreeMap<Identifier, Option<Step>>>,
}

impl<'a> PathReader<'a> {
    pub(crate) fn new(name: String, admits: Admits<'a>) -> Self {
        Self {
            name,
            admits,
            grant: None,
            plans: None,
            steps: Default::default(),
        }
    }

    /// A session with its own access can also read for another person.
    pub(crate) fn with_grant(mut self, name: String, admits: Admits<'a>) -> Self {
        self.grant = Some((name, admits));
        self
    }

    /// Uses the plans that are already checked instead of decoding them.
    pub(crate) fn with_plans(mut self, plans: &'a SpacePlans) -> Self {
        self.plans = Some(plans);
        self
    }

    /// The label of an input, if this person may read it: the audiences of its
    /// policies and the class of the stored reference. The flag tells whether to
    /// follow the reference. They may read nothing through one whose class they may
    /// not read, as if the input were empty.
    pub(crate) fn input_label(
        &self,
        policies: &[&PolicyDef],
        roles: &BTreeMap<InputId, Vec<String>>,
        class: LabelClassId,
        labels: &LabelStore,
    ) -> Option<(Label, bool)> {
        // A label that cannot leave its store does not go with the values.
        let stored = crate::exec_core::portable_class(labels, class).ok();
        let mut hidden = None;
        let own = std::iter::once((&self.name, &self.admits));
        let grant = self.grant.as_ref().map(|(name, admits)| (name, admits));
        // Bind CurrentPrincipal and check the whole input for the same reader.
        // A reference hidden from the session may still be visible to its grant.
        for (name, admits) in own.chain(grant) {
            let mut declared = Label::default();
            for policy in policies {
                let audience = crate::exec_core::audience(policy, name, roles).ok()?;
                declared.confidentiality.extend(audience.confidentiality);
            }
            let allows = |label: &Label| label.confidentiality.is_empty() || admits(label, labels);
            if let Some(mut label) = stored.clone() {
                label
                    .confidentiality
                    .extend(declared.confidentiality.iter().cloned());
                if allows(&label) {
                    return Some((label, true));
                }
            }
            if hidden.is_none() && allows(&declared) {
                hidden = Some((declared, false));
            }
        }
        hidden
    }
}

/// The label of a wrapper's input, the instance that the input names, and whether the
/// person may read the stored reference.
type Step = (Label, Option<Identifier>, bool);

/// A wrapper reads its input at the fork, under its version on the branch.
pub(crate) struct BranchInputs<'a> {
    pub bindings: BTreeMap<InputId, Binding>,
    pub lock: Option<&'a PlanLock>,
}

/// The instances that supply the exports which a wrapper does not declare.
/// Bounds a lookup to sixteen installed edges. A repeated instance, a missing
/// authenticated endpoint or an input that the reader may not read terminates
/// the path.
pub(crate) struct ExportPath<'a> {
    seen: std::collections::BTreeSet<Identifier>,
    reader: &'a PathReader<'a>,
    label: Label,
    /// Whether the reader may not read the input of the last wrapper, or the
    /// reference that is stored in it.
    hidden: bool,
}

/// What an [`ExportPath`] leads to, and the label of the inputs on it.
pub(crate) struct Passed<T> {
    pub owner: Option<T>,
    /// Belongs to everything that is read of the owner, because it tells which
    /// instance the inputs name. Without an owner it belongs to the reason.
    pub label: Label,
    /// The wrapper whose input the reader may not read, if the path ends there.
    /// Only `Live::member_owner` states it.
    pub hidden: Option<T>,
    /// The wrappers that the path goes through.
    pub path: std::collections::BTreeSet<Identifier>,
}

impl<'a> ExportPath<'a> {
    pub(crate) fn new(reader: &'a PathReader<'a>) -> Self {
        Self {
            seen: Default::default(),
            reader,
            label: Label::default(),
            hidden: false,
        }
    }

    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    pub(crate) fn visit(&mut self, id: Identifier) -> bool {
        self.seen.len() < 16 && self.seen.insert(id)
    }

    pub(crate) fn ends<T>(self, owner: Option<T>) -> Passed<T> {
        Passed {
            owner,
            label: self.label,
            hidden: None,
            path: self.seen,
        }
    }

    /// Goes through an input that has this label. The label belongs to all that
    /// the path finds from here on, also if the input is empty.
    pub(crate) fn enter(&mut self, label: Label) {
        self.label.confidentiality.extend(label.confidentiality);
    }

    /// Follows a wrapper that this event created. Its captured bindings
    /// have already passed the checks on the provider and the interface.
    pub(crate) fn created(
        &mut self,
        store: &Store,
        id: Identifier,
        hash: PlanHash,
        plan: &ExecutablePlan,
        bindings: &BTreeMap<InputId, Binding>,
        staged: &[FactoredLabel],
    ) -> HostResult<Option<Identifier>> {
        let Some(input) = plan.interface.delegate else {
            return Ok(None);
        };
        let Some(commonfabric_core_store::instances::Source::Instance(edge)) =
            bindings.get(&input).map(|binding| &binding.source)
        else {
            return Ok(None);
        };
        if !self.visit(id)
            || store
                .read(|s| s.instance_label(Id::from_bytes(edge.instance)))?
                .unwrap_or(0)
                != 0
        {
            return Ok(None);
        }
        let Some((label, follows)) = self.reader.delegate_label(
            store,
            (id, hash, None),
            plan,
            input,
            bindings,
            (edge.label, staged),
        )?
        else {
            self.hidden = true;
            return Ok(None);
        };
        self.enter(label);
        self.hidden = !follows;
        Ok(follows.then_some(edge.instance))
    }

    /// Goes on to the instance that the wrapper `id` names in the input whose
    /// fields it passes on.
    pub(crate) fn next(
        &mut self,
        store: &Store,
        id: Identifier,
        hash: PlanHash,
        plan: &ExecutablePlan,
    ) -> HostResult<Option<Identifier>> {
        self.next_at(store, id, hash, plan, None)
    }

    pub(crate) fn next_at(
        &mut self,
        store: &Store,
        id: Identifier,
        hash: PlanHash,
        plan: &ExecutablePlan,
        branch: Option<BranchInputs<'_>>,
    ) -> HostResult<Option<Identifier>> {
        if !self.visit(id) {
            return Ok(None);
        }
        let known = self.reader.steps.borrow().get(&id).cloned();
        let step = match known {
            Some(step) => step,
            None => {
                let step = self.reader.step(store, id, hash, plan, branch)?;
                self.reader.steps.borrow_mut().insert(id, step.clone());
                step
            }
        };
        let Some((label, next, readable)) = step else {
            self.hidden = true;
            return Ok(None);
        };
        self.hidden = !readable;
        self.enter(label);
        Ok(next.filter(|next| !self.seen.contains(next)))
    }
}

impl PathReader<'_> {
    /// Finds the input whose fields the wrapper `id` passes on, unless this
    /// person may not read it.
    fn step(
        &self,
        store: &Store,
        id: Identifier,
        hash: PlanHash,
        plan: &ExecutablePlan,
        branch: Option<BranchInputs<'_>>,
    ) -> HostResult<Option<Step>> {
        use commonfabric_core_store::instances::Source;
        let Some(input) = plan.interface.delegate else {
            return Ok(None);
        };
        let Some(TypeDef::Reference {
            kind: RefKind::Instance { interface },
        }) = plan
            .inputs
            .get(&input)
            .and_then(|def| plan.types.get(def.ty.0 as usize))
        else {
            return Ok(None);
        };
        let lock = branch.as_ref().and_then(|b| b.lock);
        if branch.is_some() && lock.is_none() && !plan.policies.is_empty() {
            // A protected input needs the declarations of the branch itself.
            return Ok(None);
        }
        let found = store.read(|s| {
            let bindings = if let Some(branch) = branch {
                branch.bindings
            } else {
                let Some(child) = s.instance(Id::from_bytes(id))? else {
                    return Ok(None);
                };
                if child.plan != hash || child.lineage != plan.header.lineage {
                    return Ok(None);
                }
                s.authenticated_bindings(child)?
            };
            let edge = match bindings.get(&input).map(|b| &b.source) {
                Some(Source::Instance(edge)) if edge.interface == interface.0 => {
                    let existence = s.instance_label(Id::from_bytes(edge.instance))?;
                    let known = existence.unwrap_or(0) == 0;
                    Some((edge.instance, edge.label, known))
                }
                _ => None,
            };
            Ok(Some((edge, bindings)))
        })?;
        let Some((edge, bindings)) = found else {
            return Ok(None);
        };
        let class = edge.map_or(0, |(_, class, _)| class);
        let label = self.delegate_label(
            store,
            (id, hash, lock),
            plan,
            input,
            &bindings,
            (class, &[]),
        )?;
        Ok(label.map(|(label, follows)| {
            let next = edge.filter(|(.., known)| *known && follows);
            (label, next.map(|(instance, ..)| instance), follows)
        }))
    }

    fn delegate_label(
        &self,
        store: &Store,
        (id, hash, lock): (Identifier, PlanHash, Option<&PlanLock>),
        plan: &ExecutablePlan,
        input: InputId,
        bindings: &BTreeMap<InputId, Binding>,
        (class, staged): (LabelClassId, &[FactoredLabel]),
    ) -> HostResult<Option<(Label, bool)>> {
        use crate::{directory::application::input_columns, exec_core::install::installed_lock};
        // Use the same lock for the protected column and the lists that name its
        // readers. A save and a release can have different locks for one plan.
        let installed;
        let (policies, lock) = if plan.policies.is_empty() {
            (vec![], None)
        } else {
            let lock = match lock {
                Some(lock) => lock,
                None => {
                    installed = installed_lock(store, hash)?;
                    let Some(lock) = installed.as_ref() else {
                        return Ok(None);
                    };
                    lock
                }
            };
            let columns = input_columns(plan, lock, bindings);
            let column = columns.as_ref().and_then(|columns| columns.get(&input));
            let Some(policies) = inputs::reader_rules(plan, column) else {
                return Ok(None);
            };
            (policies, Some(lock))
        };
        if class == 0 && policies.is_empty() {
            return Ok(Some((Label::default(), true)));
        }
        let mut labels = store.read(|s| Ok(LabelStore::load(s)))??;
        for label in staged {
            labels.stage_class(label)?;
        }
        let executable = plan;
        let roles = store.read(|s| {
            let plan = |hash| {
                let bytes = s.plan_bytes(hash)?;
                Ok(bytes.and_then(|bytes| match self.plans {
                    Some(plans) => plans.declared_in_snapshot(hash, &bytes),
                    None => declared(hash, &bytes),
                }))
            };
            let id = Id::from_bytes(id);
            let lenders = inputs::lenders(executable, bindings);
            let present = inputs::Present::stored(s, executable, lock, id, bindings, &lenders)?;
            inputs::policy_roles(s, &mut labels, &policies, bindings, &present, plan, |_| {})
        })?;
        Ok(self.input_label(&policies, &inputs::people(roles), class, &labels))
    }
}

/// The location and space ID are supplied by the deployment's routing table.
pub struct Resolver<'a> {
    pub authority: &'a Authority,
    pub space: Identifier,
    pub actor: PrincipalId,
    pub verified: Option<&'a crate::lifecycle::chain::Verified>,
    pub roles: &'a SpaceRoles,
}

enum Target {
    Instance(Instance),
    Row(RelationKey, Box<Row>, PlanHash),
    Space(Id),
}

impl Target {
    fn id(&self) -> Id {
        match self {
            Self::Row(_, r, _) => Id::from_bytes(r.id),
            Self::Instance(i) => i.id,
            Self::Space(id) => *id,
        }
    }
}

impl Resolver<'_> {
    /// The role a write is admitted under. A bound on reads does not limit
    /// it, since a write only moves data upward.
    pub(crate) fn writes_as(&self, store: &Store) -> Option<Role> {
        let role = role(
            self.actor,
            &self.roles.clone().with_members(store.members()),
        )?;
        Some(self.verified.map_or(role, |a| role.min(a.cap())))
    }

    /// The bound on the address and its owner belongs to the person as
    /// whom this resolver reads (IDENT-17, IDENT-24).
    pub(crate) fn read_limit(&self) -> Option<ReadLimit> {
        let verified = self.verified?;
        if self.actor == verified.access_principal() {
            verified.limit(self.space, self.roles)
        } else {
            verified
                .reading_as(self.actor, self.space, self.roles)
                .limit
        }
    }

    /// The role under which the session is sent what an address names. A bound
    /// below the space's readers leaves none (IDENT-17).
    pub(crate) fn access(&self, store: &Store) -> Option<Role> {
        let role = self.writes_as(store)?;
        let Some(verified) = self.verified else {
            return Some(role);
        };
        let members = self.roles.clone().with_members(store.members());
        // A resolver for the person a read delegation names uses its bound.
        let admitted = if self.actor == verified.access_principal() {
            verified.admits_space(&members)
        } else {
            verified.admits_read_space(&members)
        };
        admitted.then_some(role)
    }

    /// All absent and unreadable designations have
    /// one wire result. Storage failure asks the caller to retry.
    pub fn resolve(&self, store: &Store, text: &str) -> Resolved {
        let Ok(address) = parse_strict(text) else {
            return Resolved::NotFound;
        };
        match self.lookup(store, &address) {
            Ok(Some(result)) => result,
            Ok(None) => Resolved::NotFound,
            Err(_) => Resolved::Unavailable {
                retry_after_ms: 1000,
            },
        }
    }

    fn lookup(&self, store: &Store, address: &Address) -> HostResult<Option<Resolved>> {
        if address.authority() != self.authority
            || address.space().and_then(parse_did).map(|id| id.digest()) != Some(self.space)
        {
            return Ok(None);
        }
        let Some(access) = self.access(store) else {
            return Ok(None);
        };
        let space_id = space_instance(store)?;
        let Some(entity) = address.entity() else {
            return Ok(Some(Resolved::Found {
                kind: Kind::Space,
                space: self.space,
                entity: *space_id.as_bytes(),
                canonical: address.to_string(),
            }));
        };
        let id = match entity {
            Entity::Row(bytes) => Some(Id::from_bytes(*bytes)),
            Entity::Root => store.read(|s| s.root_instance())?.map(|i| i.id),
            Entity::SpaceInstance => Some(space_id),
            Entity::Name(name) => store.read(|s| s.resolve_name(access, name))?,
        };
        let Some(id) = id else { return Ok(None) };
        let Some(mut target) = self.target(store, id)? else {
            return Ok(None);
        };
        if access == Role::Sender && !matches!(target, Target::Row(..)) {
            return Ok(None);
        }
        let tokens = address.tokens();
        let (kind, names) = match (&target, tokens) {
            (Target::Space(_), []) => (
                Kind::Instance {
                    lineage: SPACE_LINEAGE,
                    plan: space_plan(),
                },
                vec![],
            ),
            (Target::Space(_), [name]) => {
                let (export, what) = match name.as_str() {
                    "names" => (NAMES, ExportKind::View),
                    "name" => (NAME, ExportKind::Verb),
                    "unname" => (UNNAME, ExportKind::Verb),
                    _ => return Ok(None),
                };
                (Kind::Export { export, what }, tokens.to_vec())
            }
            (Target::Instance(i), []) => (
                Kind::Instance {
                    lineage: i.lineage,
                    plan: i.plan,
                },
                vec![],
            ),
            (Target::Instance(_), [name]) => {
                if !self.active_owner(store, *id.as_bytes())? {
                    return Ok(None);
                }
                let reader = self.path_reader();
                let mut path = ExportPath::new(&reader);
                loop {
                    let Target::Instance(i) = &target else {
                        return Ok(None);
                    };
                    let declarations = Declarations::load(store, i.plan)?;
                    if let Some((kind, current)) = declarations.export(name)? {
                        break (kind, vec![current]);
                    }
                    let Some(next) =
                        path.next(store, *i.id.as_bytes(), i.plan, &declarations.plan)?
                    else {
                        return Ok(None);
                    };
                    if !self.active_owner(store, next)? {
                        return Ok(None);
                    }
                    let Some(provider) = self.target(store, Id::from_bytes(next))? else {
                        return Ok(None);
                    };
                    target = provider;
                }
            }
            (Target::Row(key, row, _), []) => {
                // Only a visible instance may be returned as a mount target.
                match self.holder(store, *key, row)? {
                    Some(instance) if self.active_owner(store, instance)? => {
                        (Kind::OwnedRow { instance }, vec![])
                    }
                    Some(_) => return Ok(None),
                    None => (Kind::Row, vec![]),
                }
            }
            (Target::Row(key, row, hash), _) => {
                let declarations = Declarations::load(store, *hash)?;
                let Some((path, names)) = declarations.fields(key.relation, row, tokens) else {
                    return Ok(None);
                };
                let holder = self.holder(store, *key, row)?.map(Id::from_bytes);
                for field in &path {
                    if !self.readable(
                        store,
                        (*key, holder),
                        row,
                        (*hash, &declarations.plan),
                        Some(*field),
                    )? {
                        return Ok(None);
                    }
                }
                (Kind::Field { path }, names)
            }
            _ => return Ok(None),
        };
        let entity = *target.id().as_bytes();
        let Ok(canonical) = Address::new(
            self.authority.clone(),
            Some(did(&self.space)),
            Some(Entity::Row(if matches!(target, Target::Instance(_)) {
                entity
            } else {
                *id.as_bytes()
            })),
            names,
        ) else {
            return Ok(None);
        };
        Ok(Some(Resolved::Found {
            kind,
            space: self.space,
            entity,
            canonical: canonical.to_string(),
        }))
    }

    pub(crate) fn path_reader(&self) -> PathReader<'_> {
        PathReader::new(
            did(&self.actor.0),
            Box::new(|label, labels| {
                FactoredLabel::try_from(label.clone())
                    .is_ok_and(|shape| self.clearance(labels).allows(&shape))
            }),
        )
    }

    fn clearance(&self, labels: &LabelStore) -> Clearance {
        let facts = [Atom::User(did(&self.actor.0))];
        Clearance::new(
            &make_principal(crate::lifecycle::now() / 1000, &facts),
            &[],
            labels.position(),
            self.read_limit().as_ref(),
        )
    }

    /// The instance that has a row. A configured installation stores the writer as the
    /// owner.
    fn holder(&self, store: &Store, key: RelationKey, row: &Row) -> HostResult<Option<Identifier>> {
        let owner = if row.partition == 0 {
            store
                .read(|s| s.instance(Id::from_bytes(row.owner)))?
                .filter(|i| i.lineage == key.lineage)
                .map(|i| *i.id.as_bytes())
        } else if row.owner == self.actor.0 {
            None
        } else {
            self.user_instance(store, key, row.owner)?
        };
        Ok(match owner {
            Some(id) => Some(id),
            None => {
                crate::exec_core::install::configured(store, key.lineage)?.map(|i| *i.id.as_bytes())
            }
        })
    }

    /// The instance that has a row, and the plan that declares the row there. Instances
    /// of a lineage can run different plans. The owner of a shared row is its instance.
    /// Any other row was found with some plan of the lineage, which `found` has.
    pub(crate) fn declared(
        &self,
        store: &Store,
        key: RelationKey,
        row: &Row,
        found: (PlanHash, ExecutablePlan),
    ) -> HostResult<Option<(Option<Id>, PlanHash, ExecutablePlan)>> {
        let holder = self.holder(store, key, row)?;
        let found = match holder {
            Some(holder) if holder != row.owner => store.read(|snapshot| {
                crate::exec_core::plan_for_row(snapshot, key, Id::from_bytes(holder))
            })?,
            _ => Some(found),
        };
        Ok(found.map(|(hash, plan)| (holder.map(Id::from_bytes), hash, plan)))
    }

    fn readable(
        &self,
        store: &Store,
        place: (RelationKey, Option<Id>),
        row: &Row,
        plan: (PlanHash, &ExecutablePlan),
        field: Option<FieldId>,
    ) -> HostResult<bool> {
        let Some(role) = self.access(store) else {
            return Ok(false);
        };
        let access = crate::exec_core::RowAccess {
            actor: self.actor,
            role,
            authority: self.verified,
        };
        let mut labels = LabelStore::open(store)?;
        Ok(store.read(|snapshot| {
            Ok(access
                .effective(snapshot, &mut labels, place, row, plan, field)
                .is_some())
        })?)
    }

    fn admits_instance(&self, store: &Store, class: LabelClassId) -> HostResult<bool> {
        let labels = LabelStore::open(store)?;
        let Some(label) = labels.label(class) else {
            return Ok(false);
        };
        let shape = labels.dictionary().resolve(label)?;
        Ok(shape.exchange_units().is_empty() && self.clearance(&labels).allows(shape))
    }

    pub(crate) fn active_owner(&self, store: &Store, owner: Identifier) -> HostResult<bool> {
        // RULING-PENDING(IDENT-26) Direct row addresses inherit the
        // containing instance's existence check.
        if let Some(class) = store.read(|s| s.instance_label(Id::from_bytes(owner)))?
            && !self.admits_instance(store, class)?
        {
            return Ok(false);
        }
        Ok(!store.admin_changes(0)?.iter().any(|(_,_,c)|matches!(c,commonfabric_core_store::space::AdminChange::Remove(id) if *id==owner)))
    }

    pub(crate) fn owns_user_row(
        &self,
        store: &Store,
        key: RelationKey,
        owner: Identifier,
    ) -> HostResult<bool> {
        Ok(owner == self.actor.0 || self.user_instance(store, key, owner)?.is_some())
    }

    fn user_instance(
        &self,
        store: &Store,
        key: RelationKey,
        owner: Identifier,
    ) -> HostResult<Option<Identifier>> {
        use commonfabric_core_ir::bundle::content_hash;
        use commonfabric_core_store::space::AdminChange;
        let matches = |instance| content_hash(&[instance, self.actor.0].concat()) == owner;
        let configured = *store.configured_instance(key.lineage)?.as_bytes();
        let mut active = matches(configured).then_some(configured);
        for (_, _, change) in store.admin_changes(0)? {
            match change {
                AdminChange::Instantiate { id, lineage, .. }
                    if lineage == key.lineage.0 && matches(id) =>
                {
                    active = Some(id)
                }
                AdminChange::Remove(id) if matches(id) => active = None,
                _ => {}
            }
        }
        Ok(active)
    }

    fn target(&self, store: &Store, id: Id) -> HostResult<Option<Target>> {
        if id == space_instance(store)? {
            return Ok(Some(Target::Space(id)));
        }
        if let Some(instance) = store.read(|s| s.instance(id))? {
            if let Some(class) = store.read(|s| s.instance_label(id))?
                && !self.admits_instance(store, class)?
            {
                return Ok(None);
            }
            return Ok(Some(Target::Instance(instance)));
        }
        let identity = store.space_identity()?;
        let user: Vec<_> = did(&self.actor.0).encode_utf16().collect();
        let row = store.read(|s| {
            for key in s.relations() {
                let mut row = s.get(key, id.as_bytes())?;
                if row.is_none() {
                    let owner = mint_instance(&identity, 0, SiteId(key.lineage.0), 0);
                    if id == state(&identity, owner, key, Partition::Space) {
                        let scoped = state(&identity, owner, key, Partition::User(&user));
                        row = s.get(key, scoped.as_bytes())?;
                    }
                }
                if let Some(row) = row
                    && let Some(plan) =
                        crate::exec_core::plan_for_row(s, key, Id::from_bytes(row.owner))?
                {
                    return Ok(Some((key, row, plan)));
                }
            }
            Ok(None)
        })?;
        let Some((key, row, found)) = row else {
            return Ok(None);
        };
        let Some((holder, hash, plan)) = self.declared(store, key, &row, found)? else {
            return Ok(None);
        };
        let Some(relation) = plan.relations.get(&key.relation) else {
            return Ok(None);
        };
        let visible = match relation.scope {
            Scope::PerSpace => {
                row.partition == 0
                    && row.id == *id.as_bytes()
                    && self.active_owner(store, row.owner)?
            }
            Scope::PerUser => {
                self.owns_user_row(store, key, row.owner)?
                    && row.partition == u32::from_le_bytes(self.actor.0[..4].try_into()?).max(1)
            }
            Scope::PerSession => false,
        };
        if !visible
            || executable_hash(&plan)? != hash
            || !self.readable(store, (key, holder), &row, (hash, &plan), None)?
        {
            return Ok(None);
        }
        Ok(Some(Target::Row(key, Box::new(row), hash)))
    }

    /// Checks the target on the same exclusive writer turn as the insert.
    pub fn bind_name(&self, store: &mut Store, name: &str, id: Identifier) -> HostResult<Change> {
        let Some(access) = self.access(store).filter(|r| r.can_write()) else {
            return Ok(Change::Denied);
        };
        if Address::new(
            self.authority.clone(),
            Some(did(&self.space)),
            Some(Entity::Name(name.into())),
            vec![],
        )
        .is_err()
        {
            return Ok(Change::Guard);
        }
        let target = self.target(store, Id::from_bytes(id))?.map(|t| t.id());
        Ok(store.write(|w| w.bind_name(self.actor, access, name, target))?)
    }

    pub fn release_name(&self, store: &mut Store, name: &str) -> HostResult<Change> {
        let Some(access) = self.access(store) else {
            return Ok(Change::Denied);
        };
        Ok(store.write(|w| w.release_name(self.actor, access, name))?)
    }
}

/// A configured state field has a partition-independent address. The
/// physical row uses the same state site with the authenticated user's DID.
fn state(identity: &SpaceIdentity, owner: Id, key: RelationKey, partition: Partition<'_>) -> Id {
    let mut site = key.lineage.0;
    site[..4].copy_from_slice(&key.relation.0.to_le_bytes());
    mint(
        identity,
        &Cause::State {
            owner,
            site: SiteId(site),
            partition,
        },
    )
}

pub const NAME: u32 = 17;
pub const UNNAME: u32 = 18;
pub const NAMES: u32 = 12;

fn space_plan() -> PlanHash {
    PlanHash(Sha256::digest(b"commonfabric-space:1=name,2=unname,3=names").into())
}

/// A genesis application site reserved for the fixed space interface.
pub fn space_instance(store: &Store) -> HostResult<Id> {
    Ok(reserved_instance(store)?)
}

pub(crate) fn instance_kind(
    plan: &ExecutablePlan,
    hash: PlanHash,
    tokens: &[String],
) -> Option<(Kind, Vec<String>)> {
    match tokens {
        [] => Some((
            Kind::Instance {
                lineage: plan.header.lineage,
                plan: hash,
            },
            vec![],
        )),
        [name] => lock::export(plan, &[], name)
            .ok()?
            .map(|(kind, current)| (kind, vec![current])),
        _ => None,
    }
}

#[test]
fn export_paths_stop_at_cycles_and_at_the_edge_limit() {
    let reader = PathReader::new(String::new(), Box::new(|_, _| false));
    let mut cycle = ExportPath::new(&reader);
    assert!(cycle.visit([1; 32]));
    assert!(cycle.visit([2; 32]));
    assert!(!cycle.visit([1; 32]));
    let mut deep = ExportPath::new(&reader);
    for i in 0..16 {
        assert!(deep.visit([i; 32]));
    }
    assert!(!deep.visit([16; 32]));
}
