//! Supplies the lookups of an output that a root passes on from another
//! instance. The engine reads such an output as it reads a member of the root
//! through a reference. An output that the root computes from its own rows
//! needs none of this, because the evaluator reads it from the root's snapshot.

use super::*;
use crate::directory::application::passed_on;
use commonfabric_core_exec::{
    World,
    wish::{Root as _, Supplied, Unavailable},
};
use commonfabric_core_kernel::{Label, LabelDictionary, TimedLabel};
use commonfabric_core_store::instances::InstanceSource;
use composition::behind;

/// The most instances from which the lookups of one read take outputs. Without
/// it, a few instances that all look up each other have many paths.
const MAX_SUPPLIED: usize = 16_384;

/// The most references and lookups that lead from a page to an output.
const MAX_DEPTH: usize = 12;

/// The instances whose outputs the current lookup is reading. A lookup that
/// comes back to one of them is unavailable.
#[derive(Default)]
pub(super) struct Path {
    instances: Vec<[u8; 32]>,
    /// How many instances the current read or event has entered.
    count: usize,
}

impl Path {
    /// Starts the count of another read or event.
    pub fn begin(&mut self) {
        self.count = 0;
    }

    fn enter(&mut self, instance: [u8; 32], depth: usize) -> bool {
        if self.instances.contains(&instance) {
            return false;
        }
        if depth >= MAX_DEPTH {
            diagnostics::lookup_limit("depth", MAX_DEPTH);
            return false;
        }
        if self.count >= MAX_SUPPLIED {
            diagnostics::lookup_limit("instances", MAX_SUPPLIED);
            return false;
        }
        self.count += 1;
        self.instances.push(instance);
        true
    }

    fn leave(&mut self) {
        self.instances.pop();
    }
}

/// What the root of another space gives to lookups. A name that is not there is
/// an output that the root computes from its own rows, or does not have.
pub(crate) struct Found {
    pub supplied: BTreeMap<Text, Supplied>,
    pub expiry: ProviderExpiry,
}

impl Found {
    /// Gives no value for `names`, before anything with a label was read.
    pub fn without(names: &BTreeSet<Text>, reason: Unavailable, labels: &LabelDictionary) -> Self {
        Self {
            supplied: without(names, reason, &labels.public()),
            expiry: Default::default(),
        }
    }

    /// Withdraws the values until the spaces that they came from can be read.
    pub fn wait(&mut self) {
        for supplied in self.supplied.values_mut() {
            supplied.output = Err(Unavailable::Syncing);
        }
    }
}

pub(crate) fn without(
    names: &BTreeSet<Text>,
    reason: Unavailable,
    label: &TimedLabel,
) -> BTreeMap<Text, Supplied> {
    let supplied = |name: &Text| (name.clone(), Supplied::without(reason, label.clone()));
    names.iter().map(supplied).collect()
}

/// Identifies the lookups of `names` in the root of `space` among the targets of
/// a reader. Lookups of other names can need other spaces.
pub(crate) fn target(space: [u8; 32], names: &BTreeSet<Text>) -> [u8; 32] {
    let mut key = b"lookup".to_vec();
    key.extend(space);
    for name in names {
        let name = name.to_utf16();
        key.extend((name.len() as u64).to_le_bytes());
        key.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
    }
    commonfabric_core_ir::bundle::content_hash(&key)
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
        homes: &mut roots::WishInputs,
        plan: &ExecutablePlan,
        selected: impl Fn(&InputId) -> bool,
        world: &mut World,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) {
        let mut names = BTreeMap::<WishSource, BTreeSet<Text>>::new();
        for (input, def) in &plan.inputs {
            if let Some(wish) = &def.wish
                && selected(input)
                && !world.inputs.contains_key(input)
                && !world.wishes.passes_on(wish.source, &wish.name)
            {
                let names = names.entry(wish.source).or_default();
                names.insert(wish.name.clone());
            }
        }
        for (source, names) in names {
            // An event has no demand. It is declined if it reads a value that is
            // still arriving.
            let event = demand.is_none();
            let mut awaited = BTreeMap::new();
            let mut read = |space: [u8; 32], root: &roots::Snapshot, names: BTreeSet<Text>| {
                let demand = demand.as_deref_mut();
                let supplied = if space == self.host.roots.space {
                    self.here(root, names, dictionary, worlds, demand)
                } else {
                    self.elsewhere(space, &names, dictionary, demand)
                };
                awaited.extend(supplied.keys().map(|name| (name.clone(), space)));
                supplied
            };
            let supplied = match source {
                WishSource::Space => {
                    let roots = &self.host.roots;
                    let Some(root) = roots.local.get(&self.actor.principal.0) else {
                        continue;
                    };
                    roots::ask(roots.space, root, &names, &mut read)
                }
                WishSource::Home => homes.ask_homes(self.actor.principal, names, read),
            };
            for (name, supplied) in supplied {
                let space = awaited.get(&name).copied().filter(|_| event);
                world.wishes.pass_on(source, name.clone(), supplied);
                if let Some(space) = space {
                    world.wishes.await_arrival(source, &name, space);
                }
            }
        }
    }

    /// Leaves out the names of the outputs that the root computes from its own
    /// rows.
    fn here(
        self,
        root: &roots::Snapshot,
        mut names: BTreeSet<Text>,
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) -> BTreeMap<Text, Supplied> {
        let host = self.host;
        let instance = root.instance();
        let Some(program) = host.programs.get(&root.plan().hash()) else {
            return Default::default();
        };
        let declaration = program.declaration();
        names.retain(|name| host.has_instances(instance) && declaration.passes_on(name));
        if names.is_empty() {
            return Default::default();
        }
        if let Some(demand) = demand.as_deref_mut() {
            demand.targets_read.insert(Target::Handle(instance));
            // The revision of the root's export does not tell of a change in
            // another instance.
            demand.cache.park();
        }
        let public = dictionary.public();
        let id = Id::from_bytes(instance);
        if !(self.visible)(id) {
            return without(&names, Unavailable::Withheld, &public);
        }
        let start = provider::instance_existence(self.source, self.labels, id, dictionary);
        let start = match start {
            Ok(start) => start,
            Err(error) => {
                diagnostics::provider(&*error);
                return without(&names, Unavailable::Withheld, &public);
            }
        };
        let mut supplied = BTreeMap::new();
        let mut owners = BTreeMap::new();
        for name in names {
            let (path, audience, owner) = match self.owner(root, &name, dictionary, &start) {
                Ok(found) => found,
                Err(error) => {
                    diagnostics::provider(&*error);
                    supplied.insert(name, Supplied::without(Unavailable::Error, start.clone()));
                    continue;
                }
            };
            let Some(owner) = owner else {
                supplied.insert(name, Supplied::without(Unavailable::Withheld, audience));
                continue;
            };
            let owner = owners.entry((owner.instance, owner.provider));
            owner.or_insert_with(Vec::new).push((name, path, audience));
        }
        for ((owner, provider), names) in owners {
            let demand = demand.as_deref_mut();
            let read = self.read(
                (owner, PlanHash(provider)),
                &names,
                dictionary,
                worlds,
                demand,
            );
            let reason = match read {
                Ok(Ok(read)) => {
                    supplied.extend(read);
                    continue;
                }
                Ok(Err(reason)) => reason,
                Err(error) => {
                    diagnostics::provider(&*error);
                    Unavailable::Error
                }
            };
            supplied.extend(
                names
                    .into_iter()
                    .map(|(name, _, audience)| (name, Supplied::without(reason, audience))),
            );
        }
        supplied
    }

    /// Finds the instance that has the output `name` of `root`, with the label of
    /// the path to it and the label of everything that led there from `start`.
    #[allow(clippy::type_complexity)]
    fn owner(
        self,
        root: &roots::Snapshot,
        name: &Text,
        dictionary: &mut LabelDictionary,
        start: &TimedLabel,
    ) -> HostResult<(Label, TimedLabel, Option<InstanceSource>)> {
        // The path starts at the root, as it does for a reference to the root.
        // The declaring plan alone decides the type, so no interface applies.
        let edge = InstanceSource {
            instance: root.instance(),
            provider: root.plan().hash().0,
            consumer: Default::default(),
            input: 0,
            interface: 0,
            label: 0,
        };
        let reach = self.host.reach(
            self.actor,
            self.time,
            self.labels,
            self.source,
            self.visible,
        );
        let token = String::from_utf16(&name.to_utf16())?;
        let passed = self.host.field_provider(&edge, &token, &reach)?;
        let owner = passed.owner.cloned();
        let audience = passed_on(dictionary, start, passed.label.clone())?;
        Ok((passed.label, audience, owner))
    }

    /// Reads outputs of one instance, each with the labels that [`Self::owner`]
    /// gives.
    #[allow(clippy::type_complexity)]
    fn read(
        self,
        (owner, provider): ([u8; 32], PlanHash),
        names: &[(Text, Label, TimedLabel)],
        dictionary: &mut LabelDictionary,
        worlds: &mut Worlds,
        mut demand: Option<&mut Demand>,
    ) -> HostResult<Result<Vec<(Text, Supplied)>, Unavailable>> {
        let host = self.host;
        if let Some(demand) = demand.as_deref_mut() {
            demand.targets_read.insert(Target::Handle(owner));
        }
        let program = host.programs.get(&provider).ok_or("Missing provider")?;
        if !worlds.supplying.enter(owner, self.depth) {
            return Ok(Err(Unavailable::Error));
        }
        let read = (|| -> HostResult<Result<Vec<(Text, Supplied)>, Unavailable>> {
            let provider = program.declaration();
            let framed = host.provider_frame(
                &provider.plan,
                Id::from_bytes(owner),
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
            let (frame, mut guard, role) = match framed {
                Ok(framed) => framed,
                Err(UnavailableReason::Syncing | UnavailableReason::Pending) => {
                    return Ok(Err(Unavailable::Syncing));
                }
                Err(UnavailableReason::Error) => return Ok(Err(Unavailable::Error)),
                Err(_) => return Ok(Err(Unavailable::Withheld)),
            };
            if !role.can_read() {
                return Ok(Err(Unavailable::Withheld));
            }
            let identity = host.identity.as_ref().ok_or("Missing identity")?;
            let supplied = names.iter().map(|(name, path, audience)| {
                let supplied = frame.supply(
                    &provider,
                    program.query_plan(None),
                    identity,
                    &mut guard.dictionary,
                    name,
                    dictionary,
                    audience,
                );
                (name.clone(), behind(path, supplied))
            });
            Ok(Ok(supplied.collect()))
        })();
        worlds.supplying.leave();
        read
    }

    /// The directory reads the root of another space, which this queue has no
    /// image of.
    fn elsewhere(
        self,
        space: [u8; 32],
        names: &BTreeSet<Text>,
        dictionary: &mut LabelDictionary,
        demand: Option<&mut Demand>,
    ) -> BTreeMap<Text, Supplied> {
        let links = self.host.directory_links.get(&self.actor.id);
        let shown = demand.is_some();
        let found = links.and_then(|links| links.look_up(space, names, dictionary, shown));
        if let Some(demand) = demand {
            // The root can start to pass these outputs on.
            demand
                .targets_read
                .insert(Target::Handle(target(space, names)));
            if let Some(found) = &found {
                demand.expiry.include(found.expiry);
                demand.cache.park();
            }
        }
        found.map(|found| found.supplied).unwrap_or_default()
    }
}

#[test]
fn a_lookup_ends_where_it_comes_back_and_at_its_limits() {
    let mut path = Path::default();
    assert!(path.enter([1; 32], 0));
    assert!(path.enter([2; 32], 1));
    assert!(!path.enter([1; 32], 2));
    path.leave();
    assert!(path.enter([2; 32], MAX_DEPTH - 1));
    assert!(!path.enter([3; 32], MAX_DEPTH));
    path.leave();
    path.leave();

    // The count belongs to the whole read, and not to one lookup of it.
    path.count = MAX_SUPPLIED;
    assert!(!path.enter([3; 32], 0));
    path.begin();
    assert!(path.enter([3; 32], 0));
}

#[test]
fn lookups_of_other_names_or_spaces_have_another_target() {
    let names = |names: &[&str]| names.iter().map(|&name| name.into()).collect();
    let both = target([1; 32], &names(&["ab", "c"]));
    assert_eq!(both, target([1; 32], &names(&["c", "ab"])));
    assert_ne!(both, target([1; 32], &names(&["a", "bc"])));
    assert_ne!(both, target([1; 32], &names(&["ab"])));
    assert_ne!(both, target([2; 32], &names(&["ab", "c"])));
}
