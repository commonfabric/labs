//! Pages refused at a limit that their viewers were told (READ-20), until the
//! browser is asked to subscribe again (CLIENT-25).

use super::*;
use commonfabric_core_store::sequencer::RowKey;

/// The time after which the browser asks again, so that a page is evaluated at
/// most once in it however often its rows change.
pub(crate) const RETRY_AFTER_MS: u32 = 1_000;

/// A longer collection is not loaded for a refused page alone. A page can show
/// a few rows of such a collection without loading it.
pub(super) const MAX_LOADED_ROWS: usize = 10_000;

/// How many changed rows a commit reads from the store for all refused pages.
const MAX_READ_ROWS: usize = 1_000;

/// A `subscribe` that was refused at a limit.
pub(super) struct RefusedView {
    pub actor: ActingSession,
    pub request_id: u32,
    pub instance: [u8; 32],
    pub plan: PlanHash,
    /// The collections that the page reads.
    pub relations: BTreeSet<RelationId>,
}

impl BrowserBindings {
    /// Installs the image after a commit. A row that the commit removed is
    /// only in the image before it.
    pub(super) fn advance_root(&mut self, root: &image::Root) {
        let previous = self.root.replace(root.clone());
        self.previous = previous.filter(|_| !self.refused.is_empty());
    }

    /// Keeps a page refused at a limit, and loads the short collections that
    /// it reads. A commit cannot tell who could read a row that it removes from
    /// a collection that is not loaded.
    pub(super) fn keep_refused(
        &mut self,
        image: &mut MemoryImage,
        read: &CoreRead,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        let store = read.sequencer.store();
        let row = self.resolve_root(store, &request.instance)?;
        let (instance, hash) = (*row.id.as_bytes(), row.plan);
        let asset = self.assets.root(hash).ok_or("Unknown instance")?;
        let plan = asset.installed.verified().executable();
        let time = policy_time(read.sequencer)?;
        let policy = self.policy(instance, plan, read.labels, actor, time)?;
        let subscription = subscription(request, row)?;
        let mut demand = Demand::new(&self.assets, plan, subscription, &policy, false)?;
        let inputs = demand.mounted.iter().map(|id| &plan.views[id].inputs);
        let inputs = inputs.flat_map(|inputs| inputs.iter().cloned());
        let mut relations = demand::collections(plan, inputs);
        relations.append(&mut demand.relations);
        demand::include_targets(plan, &mut relations);
        relations.retain(|id| plan.relations[id].scope != Scope::PerSession);
        let short = loadable(image, store, plan, &relations)?;
        let dependencies = &self.publication.dependencies;
        world::promote(dependencies, image, store, plan, short)?;
        let view = RefusedView {
            actor,
            request_id: request.request_id,
            instance,
            plan: hash,
            relations,
        };
        self.refused.insert((actor.id, request.sub_id), view);
        Ok(())
    }

    pub(super) fn forget_refused(&mut self, id: SessionId, sub: u32) {
        self.refused.remove(&(id, sub));
    }

    /// The refused subscriptions of a session, in the order of their numbers.
    pub(super) fn refused_views(&self, id: SessionId) -> Vec<u32> {
        let session = self.refused.range((id, 0)..=(id, u32::MAX));
        session.map(|((_, sub), _)| *sub).collect()
    }

    /// Takes the refused pages that a commit can have made small enough. It
    /// names a page only for a changed row that its viewer may read completely,
    /// so the message tells nobody of a change that they may not see.
    pub(super) fn take_changed(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        changed: &[RowKey],
        time: i64,
    ) -> Vec<(SessionId, u32, u32)> {
        let previous = self.previous.take();
        let mut refused = std::mem::take(&mut self.refused);
        refused.retain(|_, view| self.roots.can_read(view.actor));
        if refused.is_empty() {
            return vec![];
        }
        let read: BTreeSet<_> = refused
            .values()
            .filter_map(|view| Some((view, self.assets.root(view.plan)?)))
            .flat_map(|(view, asset)| {
                let plan = asset.installed.verified().executable();
                view.relations.iter().map(|&id| key(plan, id))
            })
            .collect();
        let current = self.root.as_ref();
        let loaded = |key| current.is_some_and(|root| root.relation(key).is_some());
        let mut unloaded = changed
            .iter()
            .filter(|(key, _)| read.contains(key) && !loaded(*key))
            .take(MAX_READ_ROWS)
            .peekable();
        let stored = if unloaded.peek().is_none() {
            Ok(BTreeMap::new())
        } else {
            store.read_accounted(|snapshot| {
                let mut rows = BTreeMap::new();
                for &(key, id) in unloaded {
                    if let Some(row) = snapshot.get(key, &id)? {
                        rows.insert((key, id), image::Row::from(row));
                    }
                }
                Ok(rows)
            })
        };
        // The commit is durable, so a failed read must not fail its delivery.
        let stored = stored.unwrap_or_else(|error| {
            report(None, None, "delivery", "refused pages", &error);
            BTreeMap::new()
        });
        let rows = |changed: &RowKey| {
            let (key, id) = *changed;
            let loaded = [previous.as_ref(), current].into_iter().flatten();
            let loaded = loaded.filter_map(move |root| {
                let source = root.relation(key)?;
                source.row(source.slot(&id)?)
            });
            loaded.chain(stored.get(changed).cloned())
        };
        let ready = refused
            .extract_if(.., |_, view| {
                self.shows_change(view, labels, rows, changed, time)
                    .unwrap_or(false)
            })
            .map(|((session, sub), view)| (session, sub, view.request_id))
            .collect();
        self.refused = refused;
        ready
    }

    /// Whether the viewer may read a changed row that the page reads. `rows`
    /// finds what the server knows of it before and after the commit.
    fn shows_change<I: Iterator<Item = image::Row>>(
        &self,
        view: &RefusedView,
        labels: &LabelStore,
        rows: impl Fn(&RowKey) -> I,
        changed: &[RowKey],
        time: i64,
    ) -> HostResult<bool> {
        let asset = self.assets.root(view.plan).ok_or("Unknown instance")?;
        let verified = asset.installed.verified();
        let plan = verified.executable();
        let relations = view.relations.iter().map(|&id| (key(plan, id), id));
        let relations: BTreeMap<_, _> = relations.collect();
        let mut changed = changed
            .iter()
            .filter_map(|row| Some((*relations.get(&row.0)?, row)))
            .peekable();
        if changed.peek().is_none() {
            return Ok(false);
        }
        let policy = self.policy(view.instance, plan, labels, view.actor, time)?;
        let session = browser(&self.connections, view.actor);
        let release = Release {
            plan: &verified,
            policy: &policy,
            session: &session,
        };
        let (viewer, display) = checked(policy.session(&session, 0, labels.dictionary()))?;
        let class = |id| portable_class(labels, id).ok();
        let mut admission = checked(release.admission([viewer.clearance(), &display], class))?;
        let reader = self.reader(view.actor.principal, view.instance);
        Ok(changed.any(|(relation, changed)| {
            rows(changed).any(|row| {
                reader.visible(plan, relation, &row)
                    && admission.admits(&confirmed_row(relation, row))
            })
        }))
    }
}

/// Those of `relations` whose rows, together with the rows that they can
/// reference, are loaded or can be loaded for a refused page.
fn loadable(
    image: &MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    relations: &BTreeSet<RelationId>,
) -> HostResult<BTreeSet<RelationId>> {
    let long = store.read_accounted(|snapshot| {
        let mut long = BTreeSet::new();
        for &id in relations {
            let key = key(plan, id);
            if image.sequenced().relation(key).is_none()
                && snapshot.longer_than(key, MAX_LOADED_ROWS)?
            {
                long.insert(id);
            }
        }
        Ok(long)
    })?;
    let mut short = relations.clone();
    short.retain(|&id| {
        let mut needed = BTreeSet::from([id]);
        demand::include_targets(plan, &mut needed);
        needed.is_disjoint(&long)
    });
    Ok(short)
}
