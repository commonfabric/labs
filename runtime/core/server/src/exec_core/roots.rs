//! Publishes committed root images to readers of the same principal.

use super::*;
use commonfabric_core_exec::{Datum, Refusal, VerifiedPlan, World, wish};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::Instance;

use crate::lifecycle::chain::Verified;
use std::sync::RwLock;

enum Home {
    Unregistered,
    Ready(Arc<Snapshot>),
}

#[derive(Clone, Default)]
pub(crate) struct Homes(Arc<RwLock<BTreeMap<[u8; 32], Home>>>);

impl Homes {
    pub fn get(&self, id: [u8; 32]) -> Option<Arc<Snapshot>> {
        match self.0.read().expect("home snapshots").get(&id) {
            Some(Home::Ready(snapshot)) => Some(snapshot.clone()),
            _ => None,
        }
    }

    pub(crate) fn unregistered(&self, id: [u8; 32]) {
        self.0
            .write()
            .expect("home snapshots")
            .insert(id, Home::Unregistered);
    }

    /// Retains only roots with a resident writer or an active consumer.
    pub(crate) fn retain(&self, keep: impl Fn(&[u8; 32]) -> bool) {
        self.0
            .write()
            .expect("home snapshots")
            .retain(|id, _| keep(id));
    }

    pub fn remove(&self, id: [u8; 32]) {
        self.0.write().expect("home snapshots").remove(&id);
    }

    /// Reconstruct a parked home from its durable instance and label table.
    pub fn load(
        &self,
        core: &commonfabric_core_exec::space_instance::SpaceInstance,
        id: [u8; 32],
    ) -> HostResult<()> {
        let store = core.store();
        let Some(root) = store.read(|s| s.root_instance())? else {
            self.remove(id);
            return Ok(());
        };
        let assets = match PlanAssets::from_store(store, root.plan) {
            Ok(assets) => assets,
            Err(error) => {
                self.remove(id);
                use commonfabric_core_verify::PlanRejection;
                match error.downcast_ref::<PlanRejection>() {
                    None | Some(PlanRejection::Encoding(_) | PlanRejection::HashMismatch) => {
                        return Err(error);
                    }
                    Some(reason) => {
                        eprintln!(
                            "Home plan {} unavailable: {reason}",
                            crate::auth::hex(&root.plan.0)
                        );
                        return Ok(());
                    }
                }
            }
        };
        if store.installation(root.lineage)?.is_none() {
            // Directory-created instances bind inputs from the saved lock
            // and the instance table, including values supplied at creation.
            let labels = LabelStore::open(store)?;
            let plan = assets.entries[&root.plan].installed.verified().executable();
            let actor = PrincipalId(id);
            let mut policy = BrowserPolicy {
                instance: *root.id.as_bytes(),
                position: labels.position(),
                partition: partition(actor),
                ..Default::default()
            };
            let lock = core.lineage_lock(root.lineage)?;
            let (bindings, mut rows) = store.read(|s| {
                let mut rows = Vec::new();
                for (&relation, def) in &plan.relations {
                    if def.scope == Scope::PerSession {
                        continue;
                    }
                    let owner =
                        crate::directory::application::owner(policy.instance, id, def.scope);
                    let partition = if def.scope == Scope::PerSpace {
                        0
                    } else {
                        policy.partition
                    };
                    for row in s.scan_relation(key(plan, relation))? {
                        if row.owner == owner && row.partition == partition {
                            rows.push(confirmed_row(relation, row.into()));
                        }
                    }
                }
                Ok((s.bindings(root.id)?, rows))
            })?;
            if crate::directory::application::bind_inputs(
                plan,
                lock.as_deref(),
                &mut policy,
                &bindings,
                &mut rows,
                &labels.dictionary().public(),
            )
            .is_none()
                || !role(actor, &SpaceRoles::new(store.members())).is_some_and(Role::can_read)
            {
                self.remove(id);
                return Ok(());
            }
            let snapshot = Snapshot {
                assets,
                hash: root.plan,
                identity: store.space_identity()?,
                classes: table(&labels, &policy, &rows)?,
                policy,
                rows,
            };
            self.0
                .write()
                .expect("home snapshots")
                .insert(id, Home::Ready(Arc::new(snapshot)));
            return Ok(());
        }
        let seed = install::bindings(
            store,
            assets.entries[&root.plan].installed.verified().executable(),
        )?;
        let mut host = BrowserBindings::new(assets, vec![PrincipalId(id)], seed);
        host.roots.space = id;
        host.roots.roles = SpaceRoles::new(store.members());
        host.roots.homes = self.clone();
        host.preflight(store)?;
        host.load(store)?;
        Ok(())
    }

    pub fn prepare_labels(
        &self,
        actor: PrincipalId,
        auth: &Verified,
        plan: &ExecutablePlan,
        store: &mut Store,
    ) -> HostResult<()> {
        if !plan.inputs.values().any(|i| {
            i.wish
                .as_ref()
                .is_some_and(|w| w.source == WishSource::Home)
        }) {
            return Ok(());
        }
        let mut labels = LabelStore::open(store)?;
        let mut missing = Vec::new();
        for principal in [Some(actor), auth.read_home()].into_iter().flatten() {
            if let Some(home) = self.get(principal.0) {
                for label in home.classes.values() {
                    if (principal == actor || auth.admits_read_label(label))
                        && class(&labels, label.clone()).is_err()
                    {
                        missing.push(label.clone());
                    }
                }
            }
        }
        if !missing.is_empty() {
            labels.write(store, |tx| {
                for label in missing {
                    tx.intern_class(label)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn fallback(
        &self,
        own: Option<&Snapshot>,
        auth: &Verified,
        plan: &ExecutablePlan,
    ) -> Option<(PrincipalId, Arc<Snapshot>)> {
        let person = auth.read_home()?;
        let fallback = plan
            .inputs
            .values()
            .filter_map(|i| i.wish.as_ref())
            .filter(|w| w.source == WishSource::Home)
            .any(|w| own.is_none_or(|s| !s.exports(&w.name)));
        let root = self.get(person.0)?;
        (fallback && root.classes.values().all(|l| auth.admits_read_label(l)))
            .then_some((person, root))
    }

    pub fn attach(
        &self,
        actor: PrincipalId,
        verified: Option<&Verified>,
        plan: &ExecutablePlan,
        world: &mut World,
    ) -> WishInputs {
        let address = address(actor);
        // Only a directory lookup can establish that this principal has no
        // home yet. A missing snapshot or a refused export stays unavailable.
        if verified.is_some_and(|auth| auth.unrestricted() && !auth.has_read_grant())
            && plan.inputs.values().any(|def| optional_home(plan, def))
            && matches!(
                self.0.read().expect("home snapshots").get(&actor.0),
                Some(Home::Unregistered)
            )
        {
            world.wishes.no_root(address);
            return WishInputs {
                empty_home: true,
                ..Default::default()
            };
        }
        let own = self
            .get(actor.0)
            .filter(|_| verified.is_none_or(|v| v.covers(&actor.0)));
        if let Some((person, root)) =
            verified.and_then(|auth| self.fallback(own.as_deref(), auth, plan))
        {
            world.wishes.designate(address, root);
            return WishInputs {
                empty_home: false,
                person: Some(person),
                profile: own.map(|root| (address, root)),
            };
        }
        if let Some(root) = own
            && verified.is_none_or(|v| root.classes.values().all(|label| v.admits_label(label)))
        {
            world.wishes.designate(address, root)
        } else {
            world.wishes.no_root(address)
        }
        WishInputs::default()
    }
}

/// An evaluator has one root per address. Where a pattern needs both homes,
/// resolve the profile's names as labeled query parameters and handler
/// arguments. Only absent names reach the person's root.
#[derive(Default)]
pub(crate) struct WishInputs {
    empty_home: bool,
    pub person: Option<PrincipalId>,
    profile: Option<([u8; 32], Arc<Snapshot>)>,
}

fn optional_home(plan: &ExecutablePlan, def: &InputDef) -> bool {
    def.wish
        .as_ref()
        .is_some_and(|w| w.source == WishSource::Home)
        && matches!(plan.types[def.ty.0 as usize], TypeDef::Optional { .. })
}

impl WishInputs {
    pub(crate) fn needs_binding(&self) -> bool {
        self.empty_home || self.profile.is_some()
    }

    pub fn bind(
        &self,
        plan: &VerifiedPlan,
        world: &mut World,
        caller: &commonfabric_core_exec::cfc::Session,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let mut values = BTreeMap::new();
        if self.empty_home {
            for (&input, def) in &plan.inputs {
                if optional_home(plan.executable(), def) && !world.inputs.contains_key(&input) {
                    values.insert(input, Datum::new(Value::Undefined, labels.public()));
                }
            }
        } else if let Some((address, profile)) = &self.profile {
            let mut source = world.clone();
            source.wishes.designate(*address, profile.clone());
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let eval = Evaluator::new(plan, &source, caller, identity, &bindings, &authority);
            for (&input, def) in &plan.inputs {
                if let Some(wish) = &def.wish
                    && wish.source == WishSource::Home
                    && !world.inputs.contains_key(&input)
                    && profile.exports(&wish.name)
                {
                    values.insert(
                        input,
                        eval.wish(input, labels)
                            .map_err(|_| "Unavailable profile export")?,
                    );
                }
            }
        } else {
            return Ok(values);
        }
        for (&id, query) in &plan.queries {
            for p in &query.parameters {
                if let ParameterSource::Input { input } = p.source
                    && let Some(value) = values.get(&input)
                {
                    world.query_parameters.insert((id, p.id), value.clone());
                }
            }
        }
        Ok(values)
    }
}

pub(crate) fn address(p: PrincipalId) -> [u8; 32] {
    wish::home_space(subject(p))
}

#[derive(Default)]
pub(super) struct Roots {
    pub space: [u8; 32],
    pub roles: SpaceRoles,
    pub homes: Homes,
    pub sessions: BTreeMap<SessionId, Verified>,
    pub standalone_redaction: Option<[u8; 32]>,
    pub(super) local: BTreeMap<[u8; 32], Arc<Snapshot>>,
}

pub(crate) struct Snapshot {
    assets: Arc<PlanAssets>,
    hash: PlanHash,
    identity: SpaceIdentity,
    policy: BrowserPolicy,
    classes: BTreeMap<u32, Label>,
    rows: Vec<ConfirmedRow>,
}

impl Snapshot {
    pub(crate) fn exports(&self, name: &Text) -> bool {
        wish::Root::plan(self)
            .interface
            .outputs
            .values()
            .any(|o| &o.name.current == name)
    }
}

impl wish::Root for Snapshot {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.assets.entries[&self.hash].installed.verified()
    }
    fn identity(&self) -> &SpaceIdentity {
        &self.identity
    }
    fn materialize(&self, time: u64, labels: &mut LabelDictionary) -> Result<World, Refusal> {
        let mut classes = BTreeMap::from([(0, labels.public())]);
        for (&id, label) in &self.classes {
            classes.insert(
                id,
                labels.intern(label.clone()).map_err(|_| Refusal::Refused)?,
            );
        }
        let mut policy = self.policy.clone();
        policy.time = time;
        client::materialize(
            &policy,
            &self.plan(),
            self.rows.iter().cloned(),
            labels,
            &classes,
        )
    }
}

impl Roots {
    /// RULING-PENDING(CLIENT-89) A routed delivery requires its verified session.
    pub(super) fn projection<'a>(
        &'a self,
        actor: ActingSession,
        viewer: &'a str,
    ) -> HostResult<impl Fn(&Label) -> Label + 'a> {
        let authority = self.sessions.get(&actor.id);
        let secret = self.standalone_redaction.as_ref();
        if authority.is_none() && secret.is_none() {
            return Err("Missing delivery authority".into());
        }
        Ok(move |label: &Label| match authority {
            Some(auth) => auth.redact(label.clone()),
            None => crate::lifecycle::chain::redact_for_viewer(
                label.clone(),
                viewer,
                None,
                secret.expect("standalone deployment"),
            ),
        })
    }

    fn reader(&self, actor: ActingSession) -> Option<PrincipalId> {
        let person = self.sessions.get(&actor.id)?.reader(&self.space)?;
        role(person, &self.roles)?.can_read().then_some(person)
    }

    pub(super) fn can_read(&self, actor: ActingSession) -> bool {
        self.sessions
            .get(&actor.id)
            .is_none_or(|auth| auth.live(crate::lifecycle::now()).is_ok())
            && (role(actor.principal, &self.roles).is_some_and(Role::can_read)
                || self.reader(actor).is_some())
    }

    pub(super) fn read_facts(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        policy: &mut BrowserPolicy,
    ) {
        let Some(auth) = self.sessions.get(&actor.id) else {
            return;
        };
        if plan.reads_space_members()
            && auth.cap().can_read()
            && auth.live(crate::lifecycle::now()).is_ok()
        {
            policy.space_members = self.roles.participants(actor.principal).unwrap_or_default();
        }
        if let Some(person) = self.reader(actor).or_else(|| {
            self.homes
                .fallback(self.homes.get(actor.principal.0).as_deref(), auth, plan)
                .map(|(p, _)| p)
        }) {
            let fact = Atom::User(subject(person));
            policy.access.facts.push(fact.clone());
            policy.access.display.push(fact);
        }
    }

    // A grant for the home must never enlarge access to the consumer's
    // local rows. Check those labels before adding the home fact to a query.
    pub(super) fn check_local(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        classes: impl Iterator<Item = u32>,
    ) -> HostResult<()> {
        let Some(auth) = self.sessions.get(&actor.id).filter(|v| v.has_read_grant()) else {
            return Ok(());
        };
        let direct = crate::describe::clearance(actor.principal, labels);
        let delegated = self
            .reader(actor)
            .map(|p| crate::describe::clearance(p, labels));
        for id in classes.filter(|&id| id != 0) {
            let shape = labels.class_shape(id).ok_or("Missing label class")?;
            if !direct.allows(shape)
                && (!delegated.as_ref().is_some_and(|c| c.allows(shape))
                    || !auth.admits_read_label(&portable_class(labels, id)?))
            {
                return Err("Read outside delegation scope".into());
            }
        }
        Ok(())
    }

    pub fn attach(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        world: &mut World,
    ) -> WishInputs {
        // A cached projection can be reused by a session with a different
        // read grant. Discard only previously supplied home parameters.
        world.query_parameters.retain(|(id, param), _| {
            !plan.queries[id].parameters.iter().any(|p| {
                let ParameterSource::Input { input } = p.source else {
                    return false;
                };
                p.id == *param
                    && plan.inputs[&input]
                        .wish
                        .as_ref()
                        .is_some_and(|w| w.source == WishSource::Home)
            })
        });
        world.wishes.reset(self.space);
        if let Some(root) = self.local.get(&actor.principal.0) {
            world.wishes.designate(self.space, root.clone());
        } else {
            world.wishes.no_root(self.space);
        }
        self.homes
            .attach(actor.principal, self.sessions.get(&actor.id), plan, world)
    }
}

impl BrowserBindings {
    pub(super) fn install_roots(&mut self, store: &mut Store) -> HostResult<()> {
        store.prepare_instances()?;
        let mut instances = Vec::new();
        for (&hash, asset) in self.assets.installed_plans() {
            let lineage = asset.installed.verified().header.lineage;
            let state = &self.installations[&lineage];
            state.apply_bindings(
                store,
                lineage,
                self.identity.as_ref().ok_or("Missing mint")?,
            )?;
            instances.push(Instance {
                id: Id::from_bytes(state.owner),
                plan: hash,
                lineage,
                owner: None,
            });
        }
        self.roots.roles = self.roots.roles.clone().with_members(store.members());
        let owner = store.root_founder()?;
        let roots = instances
            .iter()
            .filter(|row| self.assets.root(row.plan).is_some())
            .collect::<Vec<_>>();
        store.write(|w| {
            let new = w.initialize_root(owner)?;
            for instance in &instances {
                w.install_root_candidate(*instance)?;
            }
            if new
                && owner.is_some()
                && let [root] = roots.as_slice()
            {
                w.set_root(Some(root.id))?
            }
            Ok(())
        })?;
        Ok(())
    }

    pub(super) fn resolve_root(&self, store: &Store, bytes: &[u8]) -> HostResult<Instance> {
        let row = if bytes.is_empty() {
            store.read(|s| s.root_instance())?
        } else {
            let id = Id::from_bytes(bytes.try_into()?);
            store.read(|s| s.instance(id))?
        };
        row.filter(|row| {
            row.owner.is_none()
                && self.assets.root(row.plan).is_some()
                && self
                    .installations
                    .get(&row.lineage)
                    .is_some_and(|state| &state.owner == row.id.as_bytes())
        })
        .ok_or_else(|| "Unknown instance".into())
    }

    pub(super) fn root_required(&self) -> bool {
        self.principals.contains(&PrincipalId(self.roots.space))
            || self.assets.installed_plans().any(|(_, asset)| {
                asset.installed.verified().inputs.values().any(|i| {
                    i.wish
                        .as_ref()
                        .is_some_and(|w| w.source == WishSource::Space)
                })
            })
    }

    pub(super) fn publish_roots(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        image: &image::Root,
    ) -> HostResult<()> {
        if !self.root_required() {
            return Ok(());
        }
        self.roots.local.clear();
        let home = self.principals.contains(&PrincipalId(self.roots.space));
        let Some(instance) = store.read(|s| s.root_instance())? else {
            if home {
                self.roots.homes.remove(self.roots.space);
            }
            return Ok(());
        };
        let hash = instance.plan;
        let verified = self
            .assets
            .root(hash)
            .ok_or("Unknown root")?
            .installed
            .verified();
        let plan = verified.executable();
        let mut published = None;
        for &principal in &self.principals {
            if !role(principal, &self.roots.roles).is_some_and(Role::can_read) {
                continue;
            }
            let policy = self.policy(
                plan,
                labels,
                ActingSession {
                    id: SessionId(0),
                    principal,
                },
                0,
            )?;
            let rows = world::rows(image, plan, principal, plan.relations.keys().copied())?;
            let snapshot = Arc::new(Snapshot {
                assets: self.assets.clone(),
                hash,
                identity: store.space_identity()?,
                classes: table(labels, &policy, &rows)?,
                policy,
                rows,
            });
            self.roots.local.insert(principal.0, snapshot.clone());
            if principal.0 == self.roots.space
                && role(principal, &self.roots.roles) == Some(Role::Owner)
            {
                published = Some(snapshot);
            }
        }
        if let Some(root) = published {
            self.roots
                .homes
                .0
                .write()
                .expect("home snapshots")
                .insert(self.roots.space, Home::Ready(root));
        } else if home {
            self.roots.homes.remove(self.roots.space);
        }
        Ok(())
    }
}
