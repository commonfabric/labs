//! Reads the outputs that a root passes on from another instance, for the
//! lookups of a person. The read follows the same edges as a reference to the
//! root. The evaluator reads every other output from the root's own rows.

use super::{
    Execution, InstancePlan, Live, Peer, Projection, ProviderExpiry, Ui,
    compose::{Program, SourceLoan, Trail, passed_on},
    exports::export_name,
};
use crate::exec_core::{
    composition::{Supplied, behind},
    passed_on::Found,
    roots::WishInputs,
};
use commonfabric_core_exec::{World, wish::Unavailable};
use commonfabric_core_ir::plan::{InputId, Text, WishSource, WishSpec};
use commonfabric_core_kernel::{Label, LabelDictionary};
use std::collections::{BTreeMap, BTreeSet};

type Space = [u8; 32];
/// The spaces that were read, by the session and the space of the root.
pub(in crate::directory) type Sources = BTreeMap<(Space, Space), BTreeSet<Space>>;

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
            &current.homes,
            &mut current.world.wishes,
            &mut current.labels,
            &mut current.dependencies,
            &trail.lookup(),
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
        homes: &WishInputs,
        wishes: &mut commonfabric_core_exec::wish::Sources,
        labels: &mut LabelDictionary,
        dependencies: &mut BTreeSet<Space>,
        trail: &Trail,
    ) -> Option<ProviderExpiry> {
        let mut expiry = None::<ProviderExpiry>;
        for wish in lookups {
            if wishes.passes_on(wish.source, &wish.name) {
                continue;
            }
            let found = match wish.source {
                WishSource::Space => self
                    .reads_root(peer)
                    .then(|| {
                        self.passed_output(peer, &wish.name, None, labels, dependencies, trail)
                    })
                    .flatten(),
                WishSource::Home => {
                    let home = homes.home_source(peer.session.principal, &wish.name);
                    home.1
                        .filter(|root| root.may_pass_on(&wish.name))
                        .and_then(|root| {
                            if home.0 == self.core.space_id() {
                                let name = &wish.name;
                                self.passed_output(peer, name, None, labels, dependencies, trail)
                            } else {
                                let root = (home.0, root.instance());
                                self.passed_elsewhere(peer, root, &wish.name, labels, trail)
                            }
                        })
                }
            };
            if let Some(found) = found {
                expiry.get_or_insert_default().include(found.expiry);
                wishes.pass_on(wish.source, wish.name.clone(), found.supplied);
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

    /// Reads the output `name` of this space's root, if the root passes it on.
    /// `readers` is the label of the people who may read this space, if the
    /// lookup comes from another space.
    pub(in crate::directory) fn passed_output(
        &self,
        peer: &Peer,
        name: &Text,
        readers: Option<Label>,
        labels: &mut LabelDictionary,
        dependencies: &mut BTreeSet<Space>,
        trail: &Trail,
    ) -> Option<Found> {
        let root = self.reader.borrow_mut().read(|s| s.root_instance());
        let root = *root.ok()??.id.as_bytes();
        // A later version of the root can pass the output on.
        dependencies.insert(root);
        let installed = self
            .instance_plan(peer, root, None)
            .filter(|installed| installed.existence == Default::default())?;
        let interface = &installed.plan.interface;
        if interface.delegate.is_none() && interface.requires.is_empty()
            || installed.ui.as_ref().is_some_and(Ui::configured)
            || !Program::load(self, &installed)?
                .declaration()
                .passes_on(name)
        {
            return None;
        }
        let mut expiry = ProviderExpiry::default();
        let supplied = self.read_passed(
            peer,
            (root, name),
            readers,
            labels,
            (dependencies, &mut expiry),
            trail,
        );
        Some(Found {
            supplied: supplied.unwrap_or(Err(Unavailable::Withheld)),
            root,
            expiry,
        })
    }

    /// Returns `None` if the reader gets no value, whatever the cause.
    fn read_passed(
        &self,
        peer: &Peer,
        (root, name): (Space, &Text),
        readers: Option<Label>,
        labels: &mut LabelDictionary,
        (dependencies, expiry): (&mut BTreeSet<Space>, &mut ProviderExpiry),
        trail: &Trail,
    ) -> Option<Supplied> {
        let away = readers.is_some();
        if away && !peer.access(self)?.can_read() {
            return None;
        }
        // An empty clause admits no one.
        let readers = readers.unwrap_or_default();
        if readers.confidentiality.iter().any(Vec::is_empty) {
            return None;
        }
        let audience = labels.intern(readers).ok()?;
        let token = String::from_utf16(&name.to_utf16()).ok()?;
        let person = self.path_reader(peer, None);
        let passed = self.member_owner(peer, &person, root, &export_name(&token));
        dependencies.extend(person.passed());
        let passed = passed.ok()?;
        let audience = passed_on(labels, &audience, passed.label.clone()).ok()?;
        let (owner, installed) = passed.owner?;
        if installed.existence != Default::default() {
            return None;
        }
        dependencies.insert(owner);
        let program = Program::load(self, &installed)?;
        let trail = if away {
            trail.leave(owner)?
        } else {
            trail.enter(owner)?
        };
        let mut execution = self.execution();
        execution.capture = away.then_some(super::Capture::Provider);
        let own = &mut LabelDictionary::new();
        let mut nested = execution.composed(peer, &installed, true, own, &trail)?;
        expiry.include(nested.provider_expiry);
        dependencies.append(&mut nested.dependencies);
        let frame = nested.frame(installed.hash)?;
        let identity = &self.application.identity;
        let supplied = frame.supply(
            &program.declaration(),
            program.query_plan(Some(identity)),
            identity,
            &mut nested.labels,
            name,
            labels,
            &audience,
        );
        Some(behind(&passed.label, supplied))
    }

    /// Reads the output `name` of the root of another space, if that root passes
    /// it on. The read borrows the turn of that space, as a read of a reference
    /// does.
    fn passed_elsewhere(
        &self,
        peer: &Peer,
        (space, root): (Space, Space),
        name: &Text,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<Found> {
        let worker = &self.application;
        let unread = |reason| {
            Some(Found {
                supplied: Err(reason),
                root,
                expiry: Default::default(),
            })
        };
        if !peer.verified.covers(&space) || !worker.follows(space) {
            return unread(Unavailable::Withheld);
        }
        let Some(source) = self.acquire_source(space) else {
            return unread(Unavailable::Syncing);
        };
        let live = source.slot.live.as_deref()?;
        let readers = super::super::views::members_label(live);
        // Keep what this read consults apart from the other space's own reads.
        let observed = live.application.observed.take();
        let cuts = live.application.cuts.take();
        let height = live.application.height.take();
        let (found, attempt, images) = {
            let loan = SourceLoan::new(worker, self.core.space_id(), &live.application);
            let found = live.passed_output(
                peer,
                name,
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
        let mut found = found?;
        worker.absorb_cuts(self.core.space_id(), cuts);
        worker.rise(height);
        let upstream = observed.keys().copied().chain(attempt.all()).chain(images);
        // A page can look up several names, each with its own sources.
        let mut passed = worker.passed.borrow_mut();
        let sources = passed.entry((peer.id, space)).or_default();
        sources.extend(upstream.filter(|id| *id != self.core.space_id()));
        drop(passed);
        let blocked = self.blocked_by(space, &attempt);
        let agreed = observed
            .into_values()
            .all(|observation| worker.record_observation(space, observation).is_some());
        // Loading a cold relation can republish the same batch.
        if blocked || !agreed || self.observe(space).is_none() {
            found.supplied = Err(Unavailable::Syncing);
        }
        Some(found)
    }
}

impl Execution<'_> {
    /// Supplies the lookups `inputs` of an event for which a root passes the
    /// output on. The event waits for a value that is still arriving, if it
    /// reads that value. Returns whether there are any, or `None` if an earlier
    /// event of the same batch changed what one of them reads, which no read
    /// finds yet.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn supply_event(
        &self,
        peer: &Peer,
        (instance, installed): (Space, &InstancePlan),
        inputs: &BTreeSet<InputId>,
        homes: &WishInputs,
        changed: bool,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<bool> {
        let Some(live) = self.live.filter(|_| installed.branch.is_none()) else {
            return Some(false);
        };
        let mut any = false;
        let mut dependencies = BTreeSet::new();
        let unbound = inputs.iter().filter(|id| !world.inputs.contains_key(id));
        let lookups = unbound.filter_map(|id| installed.plan.inputs[id].wish.as_ref());
        for wish in lookups.collect::<Vec<_>>() {
            let supplied = live.look_up(
                peer,
                std::iter::once(wish),
                homes,
                &mut world.wishes,
                labels,
                &mut dependencies,
                &Trail::outside(),
            );
            any |= supplied.is_some();
            let busy = live.application.busy_sources.borrow().first().copied();
            world.wishes.await_arrival(wish.source, &wish.name, busy);
        }
        let stale = any && changed && dependencies.contains(&instance);
        (!stale).then_some(any)
    }
}
