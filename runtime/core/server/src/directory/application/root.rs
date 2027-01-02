//! The space's root as a program reads it.
//!
//! A page of a browser runs in the space's queue, which keeps a copy of the root
//! for each connected person. A program, and a page that takes a value from
//! another space, have no such copy. The root is read for them, at the same cut
//! as the instance whose wishes it answers.

use commonfabric_core_exec::{Refusal, World, cfc::Session, eval::member::SourcePlan, wish::Root};
use commonfabric_core_ir::{
    identity::SpaceIdentity,
    plan::{
        ExecutablePlan, HandlerDef, HandlerId, InputId, ParameterSource, PlanHash, QueryId, Text,
        VerbId, ViewId, ViewInput, WishSource,
    },
};
use commonfabric_core_kernel::{LabelDictionary, ReadLimit, TimedLabel};
use commonfabric_core_store::events::PrincipalId;
use commonfabric_core_verify::VerifiedPlan;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

use super::{
    Capture, InstancePlan, Live, Offer, Peer, Projection, ProviderExpiry, compose::Program, cursor,
};
use crate::{directory::SpaceId, exec_core::demand, lifecycle::now, protocol::ReasonClass};

type Names = BTreeSet<Text>;

/// The rows of a root, with labels of the dictionary of the read that uses it.
struct AttachedRoot {
    source: Rc<dyn SourcePlan>,
    identity: Arc<SpaceIdentity>,
    world: World,
}

impl Root for AttachedRoot {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.source.plan()
    }

    fn identity(&self) -> &SpaceIdentity {
        &self.identity
    }

    /// The read already fixed the time and the dictionary.
    fn materialize(&self, _: &Session, _: &mut LabelDictionary) -> Result<World, Refusal> {
        Ok(self.world.clone())
    }
}

/// What a peer finds at the root of a space.
#[derive(Clone, Default)]
enum Found {
    /// Nothing says what the root offers, so its wishes stay unavailable.
    #[default]
    Open,
    /// To this peer the space has no root.
    Nothing,
    Exports(Arc<AttachedRoot>),
    /// An event that needs the root cannot run now.
    Failed(ReasonClass),
}

/// One read of a root, and what changes its result.
#[derive(Clone, Default)]
pub(super) struct Reading {
    found: Found,
    dependencies: BTreeSet<[u8; 32]>,
    expiry: ProviderExpiry,
}

impl Reading {
    fn attach(&self, live: &Live, world: &mut World) {
        match &self.found {
            Found::Open | Found::Failed(_) => {}
            Found::Nothing => world.wishes.no_root(live.core.space_id()),
            Found::Exports(root) => world.wishes.designate(live.core.space_id(), root.clone()),
        }
    }

    /// Reports what a view that used this reading depends on.
    pub(super) fn track(self, dependencies: &mut BTreeSet<[u8; 32]>, expiry: &mut ProviderExpiry) {
        dependencies.extend(self.dependencies);
        expiry.include(self.expiry);
    }
}

/// The readings of a root for one page. All instances of a list that wish for
/// the same exports share one, as long as they share a dictionary of labels.
#[derive(Clone, Default)]
pub(super) struct Readings(Rc<RefCell<BTreeMap<Names, (TimedLabel, Reading)>>>);

impl Live {
    /// Lets a handler read the exports of the space's root that it wishes for.
    /// `written` is this instance if earlier events of the same batch wrote rows
    /// of it that no read finds yet.
    pub(super) fn attach_root(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        handler: HandlerId,
        written: Option<[u8; 32]>,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Result<(), ReasonClass> {
        let plan = &installed.plan;
        let Some(definition) = plan.handlers.get(&handler) else {
            return Ok(());
        };
        let names = names(installed.hash, plan, wished(plan, definition), world);
        if names.is_empty() || installed.branch.is_some() {
            return Ok(());
        }
        let reading = self.read_root(peer, &names, written, labels, None);
        reading.attach(self, world);
        match reading.found {
            Found::Failed(class) => Err(class),
            _ => Ok(()),
        }
    }

    /// Lets the views and rules of a projection read the exports of the space's
    /// root that their plan wishes for. A plan without such a wish reads nothing.
    /// `written` is as for a handler, and leaves the wishes without a value.
    pub(super) fn attach_exports(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        written: Option<[u8; 32]>,
        current: &mut Projection,
        readings: &Readings,
        limit: Option<&ReadLimit>,
    ) {
        if installed.branch.is_some() {
            return;
        }
        let plan = &installed.plan;
        let inputs = plan.inputs.keys().copied();
        let names = names(installed.hash, plan, inputs, &current.world);
        let labels = &mut current.labels;
        self.read_exports(
            peer,
            names,
            written,
            &mut current.world,
            labels,
            readings,
            limit,
        )
        .track(&mut current.dependencies, &mut current.provider_expiry);
    }

    /// Attaches the exports `names` of the space's root to the world of a read.
    /// A root that cannot be read leaves only the wishes for it without a value.
    /// All reads that share `readings` have the same `limit`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn read_exports(
        &self,
        peer: &Peer,
        names: Names,
        written: Option<[u8; 32]>,
        world: &mut World,
        labels: &mut LabelDictionary,
        readings: &Readings,
        limit: Option<&ReadLimit>,
    ) -> Reading {
        if names.is_empty() {
            return Reading::default();
        }
        let known = readings.0.borrow().get(&names).cloned();
        let reading = match known {
            Some((label, reading)) if labels.resolve(&label).is_ok() => reading,
            _ => {
                let reading = self.read_root(peer, &names, written, labels, limit);
                let entry = (labels.public(), reading.clone());
                readings.0.borrow_mut().insert(names, entry);
                reading
            }
        };
        reading.attach(self, world);
        reading
    }

    /// Reads the exports `names` of the space's root. They stay unavailable where
    /// the peer may not read the space. A root with an input that the peer may
    /// not read is no root for the peer, as on a page. An input that is linked to
    /// a field of another instance is withheld by itself.
    fn read_root(
        &self,
        peer: &Peer,
        names: &Names,
        written: Option<[u8; 32]>,
        labels: &mut LabelDictionary,
        limit: Option<&ReadLimit>,
    ) -> Reading {
        let mut reading = Reading::default();
        if !peer.read_access(self).is_some_and(|role| role.can_read()) {
            return reading;
        }
        let root = match self.reader.borrow_mut().read(|s| s.root_instance()) {
            Ok(root) => root,
            Err(_) => {
                reading.found = Found::Failed(ReasonClass::Unavailable);
                return reading;
            }
        };
        let id = root.map(|root| *root.id.as_bytes());
        reading.dependencies.extend(id);
        let provider = id
            .and_then(|id| self.instance_plan(peer, id, None))
            .filter(|provider| provider.existence == Default::default());
        let (Some(id), Some(provider)) = (id, provider) else {
            let mut reader = self.reader.borrow_mut();
            let offer = names
                .first()
                .and_then(|name| Offer::read(&mut reader, self, None, name));
            if let Some(Offer::NoRoot) = offer {
                reading.found = Found::Nothing;
                // No instance stands for a root to come, so the space itself does.
                reading.dependencies.insert(self.core.space_id());
            }
            return reading;
        };
        // No two exports of a plan share a name, so this loads one view for
        // each wish. A name that the root lacks needs no rows.
        let views = provider
            .plan
            .interface
            .outputs
            .iter()
            .filter(|(_, output)| names.contains(&output.name.current))
            .map(|(&view, _)| view)
            .collect::<Vec<_>>();
        if !views.is_empty() && written == Some(id) {
            // The rows that the root had before the batch are out of date. Only
            // a root with configured bindings gets here, when a person edits a
            // field and presses a reviewed button in one submission. Another
            // try would bring both again, so it could not succeed either.
            reading.found = Found::Failed(ReasonClass::Invalid);
            return reading;
        }
        let Some(program) = Program::load(self, &provider) else {
            return reading;
        };
        let read = |views: &[ViewId], labels: &mut LabelDictionary| {
            let mut execution = self.execution();
            execution.capture = Some(Capture::Root);
            execution.project_with(
                peer.session.principal,
                Some(peer),
                id,
                &provider,
                true,
                labels,
                cursor::exports(&provider.plan, views),
                limit,
            )
        };
        // A read without rows tells first whether the peer may read the root's
        // inputs.
        let earlier = self.notes.busy_sources.take();
        let readable = read(&[], &mut LabelDictionary::new()).is_some();
        let busy = self.notes.busy_sources.replace(earlier);
        if !busy.is_empty() {
            // The read runs again when the spaces that the root reads are free.
            reading.dependencies.extend(&busy);
            self.notes.busy_sources.borrow_mut().extend(busy);
            reading.found = Found::Failed(ReasonClass::Unavailable);
            return reading;
        }
        if !readable {
            reading.found = Found::Nothing;
            return reading;
        }
        let Some(current) = read(&views, labels) else {
            reading.found = Found::Failed(ReasonClass::Unavailable);
            return reading;
        };
        *labels = current.labels;
        reading.dependencies.extend(current.dependencies);
        reading.expiry = current.provider_expiry;
        let time = current.policy.time;
        reading
            .expiry
            .include(ProviderExpiry::views(&provider.plan, &views, time));
        // The evaluators of this read are the only users of the root.
        #[allow(clippy::arc_with_non_send_sync)]
        let root = Arc::new(AttachedRoot {
            source: program.query_plan(None),
            identity: self.application.identity.clone(),
            world: current.world,
        });
        reading.found = Found::Exports(root);
        reading
    }
}

impl Live {
    /// The Homes that work reads which runs as `actor` in the session of `peer`,
    /// if they cannot be read now, each with the time of the next attempt.
    /// Nobody may have loaded such a Home before, because the work needs no open
    /// page. A space that is still being opened can read no Home.
    pub(super) fn closed_homes(
        &self,
        actor: PrincipalId,
        peer: Option<&Peer>,
    ) -> BTreeMap<SpaceId, u64> {
        let person = peer.and_then(|peer| peer.verified.read_home());
        let homes = [Some(actor), person].into_iter().flatten();
        let homes = homes.filter(|home| home.0 != self.core.space_id());
        let directory = self.application.directory.upgrade();
        let closed = homes.filter_map(|home| {
            let wait = match &directory {
                Some(directory) => directory.home_wait(home.0)?,
                None => 0,
            };
            Some((home.0, now() + u64::from(wait)))
        });
        closed.collect()
    }
}

/// Whether an event for the handler `number`, or for the verb with this number
/// if `verb` is set, reads the person's Home.
pub(in crate::directory) fn event_reads_home(
    plan: &ExecutablePlan,
    number: u32,
    verb: bool,
) -> bool {
    let id = if verb {
        let verb = plan.interface.verbs.get(&VerbId(number));
        verb.map(|verb| verb.handler)
    } else {
        Some(HandlerId(number))
    };
    id.and_then(|id| plan.handlers.get(&id))
        .is_some_and(|handler| handler_reads_home(plan, handler))
}

/// Whether `handler` reads the Home of the principal that it runs as.
pub(super) fn handler_reads_home(plan: &ExecutablePlan, handler: &HandlerDef) -> bool {
    from_home(plan, wished(plan, handler))
}

/// Whether `query` reads the Home of the principal that it runs as.
pub(super) fn query_reads_home(plan: &ExecutablePlan, query: QueryId) -> bool {
    from_home(plan, queried(plan, query))
}

fn from_home(plan: &ExecutablePlan, mut inputs: impl Iterator<Item = InputId>) -> bool {
    inputs.any(|input| {
        let wish = plan.inputs[&input].wish.as_ref();
        wish.is_some_and(|wish| wish.source == WishSource::Home)
    })
}

/// The names under which `inputs` wish for exports of the space's root. A bound
/// input does not read its wish, and an optional one can be known to have no offer.
pub(super) fn names(
    hash: PlanHash,
    plan: &ExecutablePlan,
    inputs: impl IntoIterator<Item = InputId>,
    world: &World,
) -> Names {
    inputs
        .into_iter()
        .filter(|input| {
            !world.inputs.contains_key(input) && !world.wishes.lacks_export(hash, *input)
        })
        .filter_map(|input| plan.inputs[&input].wish.as_ref())
        .filter(|wish| wish.source == WishSource::Space)
        .map(|wish| wish.name.clone())
        .collect()
}

/// The inputs that a handler gets, and those that its queries read, directly or
/// through a view, or take as parameters.
fn wished<'a>(
    plan: &'a ExecutablePlan,
    handler: &'a HandlerDef,
) -> impl Iterator<Item = InputId> + 'a {
    let queries = handler.effects.reads.queries.iter();
    let queried = queries.flat_map(move |&id| queried(plan, id));
    handler.state.values().copied().chain(queried)
}

/// The inputs that `query` reads, directly or through a view, or takes as
/// parameters.
fn queried(plan: &ExecutablePlan, query: QueryId) -> impl Iterator<Item = InputId> + '_ {
    let query = &plan.queries[&query];
    let inputs = demand::dependencies(plan, query.inputs.iter().cloned());
    let read = inputs.into_iter().filter_map(|input| match input {
        ViewInput::Binding { input }
        | ViewInput::BindingRelation { input, .. }
        | ViewInput::MirrorPosition { input } => Some(input),
        _ => None,
    });
    let taken = query.parameters.iter().filter_map(|p| match p.source {
        ParameterSource::Input { input } => Some(input),
        _ => None,
    });
    read.chain(taken)
}
