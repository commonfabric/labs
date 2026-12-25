//! The space's root as the handler of a program's event reads it.
//!
//! A browser's event runs in the page's queue, which keeps a copy of the root
//! for each connected person. An event of a program has no such copy, so the
//! root is read for the event, at the same cut as the handler's instance.

use commonfabric_core_exec::{Refusal, World, eval::member::SourcePlan, wish::Root};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::{
        ExecutablePlan, HandlerDef, HandlerId, InputId, ParameterSource, QueryId, ViewId,
        ViewInput, WishSource,
    },
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_verify::VerifiedPlan;
use std::{rc::Rc, sync::Arc};

use super::{Execution, InstancePlan, Offer, Peer, compose::Program, cursor};
use crate::{exec_core::demand, protocol::ReasonClass};

/// The rows of a root, with labels of the dictionary of the event that reads
/// it.
struct EventRoot {
    source: Rc<dyn SourcePlan>,
    identity: Arc<SpaceIdentity>,
    world: World,
}

impl Root for EventRoot {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.source.plan()
    }

    fn identity(&self) -> &SpaceIdentity {
        &self.identity
    }

    /// The event already fixed the time and the dictionary.
    fn materialize(&self, _: u64, _: &mut LabelDictionary) -> Result<World, Refusal> {
        Ok(self.world.clone())
    }
}

impl Execution<'_> {
    /// Lets a handler read the exports of the space's root that it wishes for.
    /// The wishes stay unavailable where the peer may not read the space. A
    /// root with a value that the peer may not read is no root for the peer, as
    /// on a page. `changed` says that earlier events of the same batch wrote
    /// rows of `instance` that no read finds yet.
    pub(super) fn attach_root(
        &self,
        peer: &Peer,
        (instance, installed): ([u8; 32], &InstancePlan),
        handler: HandlerId,
        changed: bool,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Result<(), ReasonClass> {
        let plan = &installed.plan;
        let Some(definition) = plan.handlers.get(&handler) else {
            return Ok(());
        };
        let names = wished(plan, definition)
            .filter(|input| !world.inputs.contains_key(input))
            .filter_map(|input| plan.inputs[&input].wish.as_ref())
            .filter(|wish| {
                wish.source == WishSource::Space && !world.wishes.passes_on(wish.source, &wish.name)
            })
            .map(|wish| &wish.name)
            .collect::<Vec<_>>();
        if names.is_empty() || installed.branch.is_some() {
            return Ok(());
        }
        let Some(live) = self.live.filter(|live| {
            peer.verified.unrestricted()
                && !peer.session.acts_for
                && peer.read_access(live).is_some_and(|role| role.can_read())
        }) else {
            return Ok(());
        };
        let root = live
            .reader
            .borrow_mut()
            .read(|s| s.root_instance())
            .map_err(|_| ReasonClass::Unavailable)?;
        let Some(root) = root else {
            return Ok(());
        };
        let Some(provider) = live
            .instance_plan(peer, *root.id.as_bytes(), None)
            .filter(|provider| provider.existence == Default::default())
        else {
            let mut reader = live.reader.borrow_mut();
            if let Some(Offer::NoRoot) = Offer::read(&mut reader, live, None, names[0]) {
                world.wishes.no_root(live.core.space_id());
            }
            return Ok(());
        };
        // No two exports of a plan share a name, so this loads one view for
        // each wish. A name that the root lacks needs no rows.
        let views = provider
            .plan
            .interface
            .outputs
            .iter()
            .filter(|(_, output)| names.iter().any(|name| output.name.answers(name)))
            .map(|(&view, _)| view)
            .collect::<Vec<_>>();
        if !views.is_empty() && changed && root.id == Id::from_bytes(instance) {
            // The rows that the root had before the batch are out of date. Only
            // a root with configured bindings gets here, when a person edits a
            // field and presses a reviewed button in one submission. Another
            // try would bring both again, so it could not succeed either.
            return Err(ReasonClass::Invalid);
        }
        let Some(source) = Program::load(live, &provider) else {
            return Ok(());
        };
        let read = |views: &[ViewId], labels: &mut LabelDictionary| {
            live.execution().project_with(
                peer.session.principal,
                Some(peer),
                *root.id.as_bytes(),
                &provider,
                true,
                labels,
                cursor::exports(&provider.plan, views),
            )
        };
        // A read without rows tells first whether the peer may read the root's
        // inputs.
        let earlier = live.application.busy_sources.take();
        let readable = read(&[], &mut LabelDictionary::new()).is_some();
        let busy = live.application.busy_sources.replace(earlier);
        if !busy.is_empty() {
            // The event runs again when the spaces that the root reads are free.
            live.application.busy_sources.borrow_mut().extend(busy);
            return Err(ReasonClass::Policy);
        }
        if !readable {
            world.wishes.no_root(live.core.space_id());
            return Ok(());
        }
        let current = read(&views, labels).ok_or(ReasonClass::Policy)?;
        *labels = current.labels;
        let identity = live.application.identity.clone();
        // The evaluator of this event is the only user of the root.
        #[allow(clippy::arc_with_non_send_sync)]
        let root = Arc::new(EventRoot {
            source: source.query_plan(None),
            identity,
            world: current.world,
        });
        world.wishes.designate(live.core.space_id(), root);
        Ok(())
    }
}

/// The inputs that a handler gets, and those that its queries read, directly or
/// through a view, or take as parameters.
pub(crate) fn wished<'a>(
    plan: &'a ExecutablePlan,
    handler: &'a HandlerDef,
) -> impl Iterator<Item = InputId> + 'a {
    let queries = handler.effects.reads.queries.iter();
    let queried = queries.flat_map(move |&id| queried(plan, id));
    handler.state.values().copied().chain(queried)
}

/// The inputs that a query reads, directly or through a view, or takes as
/// parameters.
pub(crate) fn queried(plan: &ExecutablePlan, query: QueryId) -> impl Iterator<Item = InputId> + '_ {
    let query = &plan.queries[&query];
    let inputs = demand::dependencies(plan, query.inputs.iter().cloned());
    let read = inputs.into_iter().filter_map(|input| match input {
        ViewInput::Binding { input } => Some(input),
        _ => None,
    });
    let taken = query.parameters.iter().filter_map(|p| match p.source {
        ParameterSource::Input { input } => Some(input),
        _ => None,
    });
    read.chain(taken)
}
