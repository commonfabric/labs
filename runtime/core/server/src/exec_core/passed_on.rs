//! Supplies the lookups of an output that a root passes on from another
//! instance. The engine reads such an output as it reads a member of the root
//! through a reference. An output that the root computes from its own rows
//! needs none of this, because the evaluator reads it from the root's snapshot.

use super::*;
use crate::directory::application::passed_on;
use commonfabric_core_exec::{
    VerifiedPlan, World,
    wish::{Root as _, Unavailable},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::InstanceSource;
use composition::{Supplied, behind};

/// The most outputs that the lookups of one read take from other instances.
/// Without it, a few instances that all look up each other have many paths.
const MAX_SUPPLIED: usize = 16_384;

/// The instances whose outputs the current lookup is reading. A lookup that
/// comes back to one of them is unavailable.
#[derive(Default)]
pub(super) struct Path {
    instances: Vec<[u8; 32]>,
    count: usize,
}

impl Path {
    fn enter(&mut self, instance: [u8; 32]) -> bool {
        if self.instances.is_empty() {
            self.count = 0;
        }
        self.count += 1;
        if self.count > MAX_SUPPLIED || self.instances.contains(&instance) {
            return false;
        }
        self.instances.push(instance);
        true
    }

    fn leave(&mut self) {
        self.instances.pop();
    }
}

/// What the root of another space gives to a lookup.
pub(crate) struct Found {
    pub supplied: Supplied,
    /// The root, whose dependencies the directory records.
    pub root: [u8; 32],
    pub expiry: ProviderExpiry,
}

/// The person and the snapshot that a read of this space evaluates for.
#[derive(Clone, Copy)]
pub(super) struct Lookups<'a, 'store> {
    pub host: &'a BrowserBindings,
    pub actor: ActingSession,
    pub browser: &'a BrowserSession,
    pub labels: &'a LabelStore,
    pub source: columns::Source<'a, 'store>,
    pub visible: &'a dyn Fn(Id) -> bool,
    /// In seconds.
    pub time: u64,
    /// How many references and lookups led here.
    pub depth: usize,
}

impl Lookups<'_, '_> {
    /// Supplies the `selected` lookups of `plan` for which `homes` designates a
    /// root that passes the output on. A lookup that fails has no value. It
    /// never fails the read, so the rest of the page stays as it is.
    #[allow(clippy::too_many_arguments)]
    pub fn supply(
        self,
        homes: &roots::WishInputs,
        plan: &ExecutablePlan,
        selected: impl Fn(&InputId) -> bool,
        world: &mut World,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) {
        for (input, def) in &plan.inputs {
            let Some(wish) = &def.wish else { continue };
            if !selected(input)
                || world.inputs.contains_key(input)
                || world.wishes.passes_on(wish.source, &wish.name)
            {
                continue;
            }
            let (space, Some(root)) = homes.source(&self.host.roots, self.actor, wish) else {
                continue;
            };
            if !root.may_pass_on(&wish.name) {
                continue;
            }
            let demanded = demand.is_some();
            let demand = demand.as_deref_mut();
            let found = if space == self.host.roots.space {
                self.here(root, &wish.name, dictionary, worlds, demand)
            } else {
                self.elsewhere((space, root.instance()), &wish.name, dictionary, demand)
            };
            if let Some(found) = found {
                world.wishes.pass_on(wish.source, wish.name.clone(), found);
                if !demanded {
                    world
                        .wishes
                        .await_arrival(wish.source, &wish.name, Some(space));
                }
            }
        }
    }

    /// Returns `None` if the root computes the output from its own rows.
    fn here(
        self,
        root: &roots::Snapshot,
        name: &Text,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) -> Option<Supplied> {
        let host = self.host;
        let instance = root.instance();
        let program = host.programs.get(&root.plan().hash())?;
        if !host.has_instances(instance) || !program.declaration().passes_on(name) {
            return None;
        }
        if let Some(demand) = demand.as_deref_mut() {
            demand.targets_read.insert(Target::Handle(instance));
            // The revision of the root's export does not tell of a change in
            // another instance.
            demand.cache.park();
        }
        let read = self.read(root, name, dictionary, worlds, demand);
        Some(read.unwrap_or_else(|error| {
            diagnostics::provider(&*error);
            Err(Unavailable::Withheld)
        }))
    }

    fn read(
        self,
        root: &roots::Snapshot,
        name: &Text,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) -> HostResult<Supplied> {
        let host = self.host;
        // The path starts at the root, as it does for a reference to the root.
        // The declaring plan alone decides the type, so no interface applies.
        let start = InstanceSource {
            instance: root.instance(),
            provider: root.plan().hash().0,
            consumer: Default::default(),
            input: 0,
            interface: 0,
            label: 0,
        };
        let reach = host.reach(
            self.actor,
            self.time,
            self.labels,
            self.source,
            self.visible,
        );
        let token = String::from_utf16(&name.to_utf16())?;
        let passed = host.field_provider(&start, &token, &reach)?;
        let Some(owner) = passed.owner else {
            return Ok(Err(Unavailable::Withheld));
        };
        if let Some(demand) = demand.as_deref_mut() {
            demand.targets_read.insert(Target::Handle(owner.instance));
        }
        let Some(program) = host.programs.get(&PlanHash(owner.provider)) else {
            return Ok(Err(Unavailable::Withheld));
        };
        if self.depth >= 12 || !worlds.supplying.enter(owner.instance) {
            return Ok(Err(Unavailable::Withheld));
        }
        let supplied = (|| -> HostResult<Supplied> {
            let provider = program.declaration();
            let framed = host.provider_frame(
                &provider.plan,
                Id::from_bytes(owner.instance),
                worlds,
                self.actor,
                self.browser,
                self.time,
                self.labels,
                self.source,
                self.visible,
                demand,
                self.depth,
            )?;
            let Ok((frame, mut guard, role)) = framed else {
                return Ok(Err(Unavailable::Withheld));
            };
            if !role.can_read() {
                return Ok(Err(Unavailable::Withheld));
            }
            let id = Id::from_bytes(start.instance);
            let existence = provider::instance_existence(self.source, self.labels, id, dictionary)?;
            let audience = passed_on(dictionary, &existence, passed.label.clone())?;
            let supplied = frame.supply(
                &provider,
                program.query_plan(None),
                host.identity.as_ref().ok_or("Missing identity")?,
                &mut guard.dictionary,
                name,
                dictionary,
                &audience,
            );
            Ok(behind(&passed.label, supplied))
        })();
        worlds.supplying.leave();
        supplied
    }

    /// The directory reads the root of another space, which this queue has no
    /// image of. Returns `None` if that root computes the output from its own
    /// rows.
    fn elsewhere(
        self,
        root: ([u8; 32], [u8; 32]),
        name: &Text,
        dictionary: &mut LabelDictionary,
        demand: Option<&mut Demand>,
    ) -> Option<Supplied> {
        let links = self.host.directory_links.get(&self.actor.id)?;
        let found = links.look_up(root, name, dictionary, demand.is_some())?;
        if let Some(demand) = demand {
            demand.targets_read.insert(Target::Handle(found.root));
            demand.expiry.include(found.expiry);
            demand.cache.park();
        }
        Some(found.supplied)
    }
}

#[test]
fn a_lookup_ends_where_it_comes_back_and_at_its_count() {
    let mut path = Path::default();
    assert!(path.enter([1; 32]));
    assert!(path.enter([2; 32]));
    assert!(!path.enter([1; 32]));
    path.leave();
    assert!(path.enter([2; 32]));
    path.count = MAX_SUPPLIED;
    assert!(!path.enter([3; 32]));
    path.leave();
    path.leave();
    assert!(path.enter([3; 32]));
}
