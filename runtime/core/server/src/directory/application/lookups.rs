//! Reads the outputs that a root passes on from another instance, for the
//! lookups of a person. The read follows the same edges as a reference to the
//! root. The evaluator reads every other output from the root's own rows.

use super::{
    Execution, InstancePlan, Live, Peer, Projection, ProviderExpiry, Ui,
    compose::{Program, SourceLoan, Trail, ViewRead, passed_on},
    exports::export_name,
};
use crate::exec_core::{
    composition::behind,
    passed_on::{Found, without},
    roots::WishInputs,
};
use crate::protocol::ReasonClass;
use commonfabric_core_exec::{
    World,
    wish::{Supplied, Unavailable},
};
use commonfabric_core_ir::plan::{InputId, Text, WishSource, WishSpec};
use commonfabric_core_kernel::{Label, LabelDictionary, TimedLabel};
use std::collections::{BTreeMap, BTreeSet};

type Space = [u8; 32];
/// The spaces that the last read of a lookup in another space needed, by the
/// session, the space of the root and the name.
pub(in crate::directory) type Sources = BTreeMap<(Space, Space, Text), BTreeSet<Space>>;

impl Live {
    /// Supplies the unbound lookups of `current` for which a root passes the
    /// output on.
    pub(super) fn supply(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        current: &mut Projection,
        trail: &Trail,
    ) -> Option<()> {
        if installed.branch.is_some() || current.page.is_some() {
            return Some(());
        }
        let expiry = self.look_up(
            peer,
            installed.plan.inputs.iter().filter_map(|(&id, def)| {
                let unbound = !current.world.inputs.contains_key(&id);
                def.wish.as_ref().filter(|_| unbound)
            }),
            &mut current.homes,
            &mut current.world.wishes,
            &mut current.labels,
            &mut current.dependencies,
            trail,
        );
        let Some(expiry) = expiry else {
            return Some(());
        };
        current.provider_expiry.include(expiry);
        if current.homes.needs_binding() {
            let (caller, _) = current
                .policy
                .session(&current.session, 0, &current.labels)
                .ok()?;
            current.home_inputs.extend(
                current
                    .homes
                    .bind(
                        &installed.plan.verified(),
                        &mut current.world,
                        &caller,
                        &self.application.identity,
                        &mut current.labels,
                    )
                    .ok()?,
            );
        }
        Some(())
    }

    /// Supplies those of `lookups` for which a root passes the output on.
    /// Returns how long they hold, or `None` if there are none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn look_up<'a>(
        &self,
        peer: &Peer,
        lookups: impl Iterator<Item = &'a WishSpec>,
        homes: &mut WishInputs,
        wishes: &mut commonfabric_core_exec::wish::Sources,
        labels: &mut LabelDictionary,
        dependencies: &mut BTreeSet<Space>,
        trail: &Trail,
    ) -> Option<ProviderExpiry> {
        let mut names = BTreeMap::<WishSource, BTreeSet<Text>>::new();
        for wish in lookups {
            if !wishes.passes_on(wish.source, &wish.name) {
                let names = names.entry(wish.source).or_default();
                names.insert(wish.name.clone());
            }
        }
        let mut expiry = None::<ProviderExpiry>;
        for (source, names) in names {
            let mut read = |found: Option<Found>| {
                let Some(found) = found else {
                    return Default::default();
                };
                expiry.get_or_insert_default().include(found.expiry);
                found.supplied
            };
            let supplied = match source {
                WishSource::Space if self.reads_root(peer) => {
                    read(self.passed_outputs(peer, &names, None, labels, dependencies, trail))
                }
                WishSource::Space => continue,
                WishSource::Home => {
                    homes.ask_homes(peer.session.principal, names, |space, _, names| {
                        read(if space == self.core.space_id() {
                            self.passed_outputs(peer, &names, None, labels, dependencies, trail)
                        } else {
                            self.passed_elsewhere(peer, space, &names, labels, trail)
                        })
                    })
                }
            };
            for (name, supplied) in supplied {
                wishes.pass_on(source, name, supplied);
            }
        }
        expiry
    }

    /// Whether the session may look things up in the root of this space.
    fn reads_root(&self, peer: &Peer) -> bool {
        peer.verified.unrestricted()
            && !peer.session.acts_for
            && peer.read_access(self).is_some_and(|role| role.can_read())
    }

    /// Reads those of the outputs `names` that this space's root passes on.
    /// `readers` is the label of the people who may read this space, if the
    /// lookups come from another space.
    pub(in crate::directory) fn passed_outputs(
        &self,
        peer: &Peer,
        names: &BTreeSet<Text>,
        readers: Option<Label>,
        labels: &mut LabelDictionary,
        dependencies: &mut BTreeSet<Space>,
        trail: &Trail,
    ) -> Option<Found> {
        let root = self.reader.borrow_mut().read(|s| s.root_instance());
        let root = *root.ok()??.id.as_bytes();
        // A later version of the root can pass the outputs on.
        dependencies.insert(root);
        let installed = self.instance_plan(peer, root, None)?;
        let interface = &installed.plan.interface;
        if interface.delegate.is_none() && interface.requires.is_empty()
            || installed.ui.as_ref().is_some_and(Ui::configured)
        {
            return None;
        }
        let program = Program::load(self, &installed)?;
        let declaration = program.declaration();
        let passed = names.iter().filter(|name| declaration.passes_on(name));
        let names = passed.cloned().collect::<BTreeSet<_>>();
        if names.is_empty() {
            return None;
        }
        let mut expiry = ProviderExpiry::default();
        let supplied = self.read_passed(
            peer,
            (root, &installed.existence, &names),
            readers,
            labels,
            (dependencies, &mut expiry),
            trail,
        );
        Some(Found { supplied, expiry })
    }

    /// Reads the outputs `names` of `root`, whose existence has the label
    /// `existence`. Outputs that come from the same instance are read together.
    fn read_passed(
        &self,
        peer: &Peer,
        (root, existence, names): (Space, &Label, &BTreeSet<Text>),
        readers: Option<Label>,
        labels: &mut LabelDictionary,
        (dependencies, expiry): (&mut BTreeSet<Space>, &mut ProviderExpiry),
        trail: &Trail,
    ) -> BTreeMap<Text, Supplied> {
        let away = readers.is_some();
        let public = labels.public();
        // The label of a protected root is this space's, and another space does
        // not take it over.
        let admitted = !away
            || *existence == Default::default()
                && peer.access(self).is_some_and(|role| role.can_read());
        let start = readers.unwrap_or_else(|| existence.clone());
        // An empty clause admits no one.
        let admitted = admitted && !start.confidentiality.iter().any(Vec::is_empty);
        let Some(start) = admitted.then(|| labels.intern(start).ok()).flatten() else {
            return without(names, Unavailable::Withheld, &public);
        };
        let mut supplied = BTreeMap::new();
        let mut owners = BTreeMap::new();
        let person = self.path_reader(peer, None);
        for name in names {
            let lacking = |reason, label: &TimedLabel| Supplied::without(reason, label.clone());
            let passed = match String::from_utf16(&name.to_utf16()) {
                Ok(token) => self.member_owner(peer, &person, root, &export_name(&token)),
                Err(_) => Err(ReasonClass::Invalid.into()),
            };
            let Ok(passed) = passed else {
                supplied.insert(name.clone(), lacking(Unavailable::Error, &start));
                continue;
            };
            let Ok(audience) = passed_on(labels, &start, passed.label.clone()) else {
                supplied.insert(name.clone(), lacking(Unavailable::Withheld, &public));
                continue;
            };
            // A reference to the root withholds a protected instance too.
            let readable = |(owner, installed): &(Space, InstancePlan)| {
                *owner == root || installed.existence == Default::default()
            };
            let Some((owner, installed)) = passed.owner.filter(readable) else {
                supplied.insert(name.clone(), lacking(Unavailable::Withheld, &audience));
                continue;
            };
            let (_, names) = owners.entry(owner).or_insert_with(|| (installed, vec![]));
            names.push((name, passed.label, audience));
        }
        dependencies.extend(person.passed());
        for (owner, (installed, names)) in owners {
            dependencies.insert(owner);
            let mut read = self.compose_owner(peer, owner, &installed, away, trail);
            if let Ok((_, nested)) = &mut read {
                expiry.include(nested.provider_expiry);
                dependencies.append(&mut nested.dependencies);
            }
            let mut framed = read.and_then(|(program, mut nested)| {
                let frame = nested.frame(installed.hash);
                Ok((program, frame.ok_or(Unavailable::Error)?, nested))
            });
            for (name, path, audience) in names {
                let output = match &mut framed {
                    Err(reason) => Supplied::without(*reason, audience),
                    Ok((program, frame, nested)) => {
                        let identity = &self.application.identity;
                        let output = frame.supply(
                            &program.declaration(),
                            program.query_plan(Some(identity)),
                            identity,
                            &mut nested.labels,
                            name,
                            labels,
                            &audience,
                        );
                        behind(&path, output)
                    }
                };
                supplied.insert(name.clone(), output);
            }
        }
        supplied
    }

    /// Composes the instance `owner`, which has the values that a root passes on.
    fn compose_owner(
        &self,
        peer: &Peer,
        owner: Space,
        installed: &InstancePlan,
        away: bool,
        trail: &Trail,
    ) -> Result<(Program, Projection), Unavailable> {
        let program = Program::load(self, installed).ok_or(Unavailable::Error)?;
        let trail = trail.look_up(owner, away).ok_or(Unavailable::Error)?;
        let mut execution = self.execution();
        execution.capture = away.then_some(super::Capture::Provider);
        let _read = ViewRead::new(&self.application);
        let labels = &mut LabelDictionary::new();
        match execution.composed(peer, installed, true, labels, &trail) {
            Some(nested) => Ok((program, nested)),
            None if self.application.busy_sources.borrow().is_empty() => Err(Unavailable::Error),
            None => Err(Unavailable::Syncing),
        }
    }

    /// Reads those of the outputs `names` that the root of another `space` passes
    /// on. The read borrows the turn of that space, as a read of a reference does.
    fn passed_elsewhere(
        &self,
        peer: &Peer,
        space: Space,
        names: &BTreeSet<Text>,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<Found> {
        let worker = &self.application;
        if !peer.verified.covers(&space) {
            return Some(Found::without(names, Unavailable::Withheld, labels));
        }
        if !worker.follows(space) {
            return Some(Found::without(names, Unavailable::Error, labels));
        }
        let Some(source) = self.acquire_source(space) else {
            return Some(Found::without(names, Unavailable::Syncing, labels));
        };
        let Some(live) = source.slot.live.as_deref() else {
            return Some(Found::without(names, Unavailable::Syncing, labels));
        };
        let readers = super::super::views::members_label(live);
        // Keep what this read consults apart from the other space's own reads.
        let observed = live.application.observed.take();
        let cuts = live.application.cuts.take();
        let height = live.application.height.take();
        let (found, attempt, images) = {
            let loan = SourceLoan::new(worker, self.core.space_id(), &live.application);
            let found = live.passed_outputs(
                peer,
                names,
                Some(readers),
                labels,
                &mut Default::default(),
                trail,
            );
            (found, loan.attempt(), loan.touched())
        };
        let observed = live.application.observed.replace(observed);
        let cuts = live.application.cuts.replace(cuts);
        let height = live.application.height.replace(height);
        worker.absorb_cuts(self.core.space_id(), cuts);
        worker.rise(height);
        let sources = observed.keys().copied().chain(attempt.all()).chain(images);
        let sources = sources.filter(|id| *id != self.core.space_id());
        let sources = sources.collect::<BTreeSet<_>>();
        let mut passed = worker.passed.borrow_mut();
        for name in names {
            passed.insert((peer.id, space, name.clone()), sources.clone());
        }
        drop(passed);
        let blocked = self.blocked_by(space, &attempt);
        let agreed = observed
            .into_values()
            .all(|observation| worker.record_observation(space, observation).is_some());
        let mut found = found?;
        // Loading a cold relation can republish the same batch.
        if blocked || !agreed || self.observe(space).is_none() {
            found.wait();
        }
        Some(found)
    }
}

impl Execution<'_> {
    /// Supplies the lookups `inputs` of an event for which a root passes the
    /// output on. The event waits for a space that is busy, if it reads a value
    /// from there. Returns whether there are any, or `None` if an earlier
    /// event of the same batch changed what one of them reads, which no read
    /// finds yet.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn supply_event(
        &self,
        peer: &Peer,
        (instance, installed): (Space, &InstancePlan),
        inputs: &BTreeSet<InputId>,
        homes: &mut WishInputs,
        changed: bool,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<bool> {
        let Some(live) = self.live.filter(|_| installed.branch.is_none()) else {
            return Some(false);
        };
        let mut any = false;
        let mut dependencies = BTreeSet::new();
        for source in [WishSource::Space, WishSource::Home] {
            let unbound = inputs.iter().filter(|id| !world.inputs.contains_key(id));
            let lookups = unbound.filter_map(|id| installed.plan.inputs[id].wish.as_ref());
            let lookups = lookups.filter(|wish| wish.source == source);
            // The event waits only for a space that these lookups need.
            let _read = ViewRead::new(&live.application);
            let supplied = live.look_up(
                peer,
                lookups.clone(),
                homes,
                &mut world.wishes,
                labels,
                &mut dependencies,
                &Trail::outside(),
            );
            any |= supplied.is_some();
            let busy = live.application.busy_sources.borrow().first().copied();
            if let Some(busy) = busy {
                for wish in lookups {
                    world.wishes.await_arrival(source, &wish.name, busy);
                }
            }
        }
        let stale = any && changed && dependencies.contains(&instance);
        (!stale).then_some(any)
    }
}
