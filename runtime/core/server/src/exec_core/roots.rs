//! Publishes committed root images to readers of the same principal.

use super::*;
use commonfabric_core_exec::{Refusal, VerifiedPlan, World, wish};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::Instance;

use tokio::sync::watch;

pub(crate) type Homes = Arc<BTreeMap<[u8; 32], Home>>;

pub(crate) struct Home {
    pub owner: PrincipalId,
    pub updates: watch::Sender<Option<Arc<Snapshot>>>,
}

pub(crate) fn address(p: PrincipalId) -> [u8; 32] {
    wish::home_space(subject(p))
}

#[derive(Default)]
pub(super) struct Roots {
    pub space: [u8; 32],
    pub roles: SpaceRoles,
    pub homes: Homes,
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
    pub fn attach(&self, actor: ActingSession, world: &mut World) {
        world.wishes.reset(self.space);
        if let Some(root) = self.local.get(&actor.principal.0) {
            world.wishes.designate(self.space, root.clone());
        } else {
            world.wishes.no_root(self.space);
        }
        let home = address(actor.principal);
        if let Some(source) = self.homes.get(&home) {
            if let Some(root) = source.updates.borrow().clone() {
                world.wishes.designate(home, root);
            } else {
                world.wishes.no_root(home);
            }
        }
    }
}

impl BrowserBindings {
    pub(super) fn install_roots(&mut self, store: &mut Store) -> HostResult<()> {
        store.prepare_instances()?;
        let mut instances = Vec::new();
        for (&hash, asset) in self.assets.installed_plans() {
            let lineage = asset.installed.verified().header.lineage;
            instances.push(Instance {
                id: Id::from_bytes(self.installations[&lineage].owner),
                plan: hash,
                lineage,
                owner: None,
            });
        }
        self.roots.roles = self.roots.roles.clone().with_members(store.members());
        let owner = if let Some(founder) = self.roots.roles.founder() {
            Some(founder)
        } else if let Some(did) = &self.seed.root_owner {
            Some(PrincipalId(
                crate::auth::parse_did(did)
                    .ok_or("Invalid root owner")?
                    .to_bytes(),
            ))
        } else if let [only] = self.principals.as_slice() {
            Some(*only)
        } else {
            None
        };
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
            store.reader()?.read(|s| s.root_instance())?
        } else {
            let id = Id::from_bytes(bytes.try_into()?);
            store.reader()?.read(|s| s.instance(id))?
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
        self.roots.homes.contains_key(&self.roots.space)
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
        let home = self.roots.homes.get(&self.roots.space);
        let Some(instance) = store.reader()?.read(|s| s.root_instance())? else {
            if let Some(home) = home {
                home.updates.send_replace(None);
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
            if home.is_some() && role(principal, &self.roots.roles) == Some(Role::Owner) {
                published = Some(snapshot);
            }
        }
        if let Some(home) = home {
            home.updates.send_replace(published);
        }
        Ok(())
    }
}
