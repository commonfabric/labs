//! Pages refused at a limit that their viewers were told (READ-20), until the
//! browser is asked to subscribe again (CLIENT-25).

use super::*;
use commonfabric_core_store::sequencer::RowKey;

/// The time after which the browser asks again, so that a page is evaluated at
/// most once in it however often its rows change.
pub(crate) const RETRY_AFTER_MS: u32 = 1_000;

/// A `subscribe` that was refused at a limit.
pub(super) struct RefusedView {
    pub actor: ActingSession,
    pub request_id: u32,
    pub instance: [u8; 32],
    pub plan: PlanHash,
}

impl BrowserBindings {
    /// Installs the image after a commit. A row that the commit removed is
    /// only in the image before it.
    pub(super) fn advance_root(&mut self, root: &image::Root) {
        let previous = self.root.replace(root.clone());
        self.previous = previous.filter(|_| !self.refused.is_empty());
    }

    /// Keeps a page refused at a limit, and loads the collections that it
    /// reads. Otherwise a commit could not tell which of their rows it removed.
    pub(super) fn keep_refused(
        &mut self,
        image: &mut MemoryImage,
        read: &CoreRead,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        let store = read.sequencer.store();
        let row = self.resolve_root(store, &request.instance)?;
        let view = RefusedView {
            actor,
            request_id: request.request_id,
            instance: *row.id.as_bytes(),
            plan: row.plan,
        };
        let asset = self.assets.root(view.plan).ok_or("Unknown instance")?;
        let plan = asset.installed.verified().executable();
        let time = policy_time(read.sequencer)?;
        let policy = self.policy(view.instance, plan, read.labels, actor, time)?;
        let subscription = subscription(request, row)?;
        let mut demand = Demand::new(&self.assets, plan, subscription, &policy, false)?;
        let inputs = demand.mounted.iter().map(|id| &plan.views[id].inputs);
        let inputs = inputs.flat_map(|inputs| inputs.iter().cloned());
        let mut relations = demand::collections(plan, inputs);
        relations.append(&mut demand.relations);
        relations.retain(|id| plan.relations[id].scope != Scope::PerSession);
        let dependencies = &self.publication.dependencies;
        world::promote(dependencies, image, store, plan, relations)?;
        self.refused.insert((actor.id, request.sub_id), view);
        Ok(())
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
        labels: &LabelStore,
        changed: &[RowKey],
        time: i64,
    ) -> Vec<(SessionId, u32, u32)> {
        let previous = self.previous.take();
        let mut refused = std::mem::take(&mut self.refused);
        refused.retain(|_, view| self.roots.can_read(view.actor));
        let roots = [previous.as_ref(), self.root.as_ref()];
        let ready = refused
            .extract_if(.., |_, view| {
                self.shows_change(view, labels, &roots, changed, time)
                    .unwrap_or(false)
            })
            .map(|((session, sub), view)| (session, sub, view.request_id))
            .collect();
        self.refused = refused;
        ready
    }

    fn shows_change(
        &self,
        view: &RefusedView,
        labels: &LabelStore,
        roots: &[Option<&image::Root>],
        changed: &[RowKey],
        time: i64,
    ) -> HostResult<bool> {
        let asset = self.assets.root(view.plan).ok_or("Unknown instance")?;
        let verified = asset.installed.verified();
        let plan = verified.executable();
        let lineage = plan.header.lineage;
        if changed.iter().all(|(key, _)| key.lineage != lineage) {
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
        Ok(changed
            .iter()
            .filter(|(key, _)| key.lineage == lineage)
            .any(|&(key, id)| {
                roots.iter().flatten().any(|root| {
                    let Some(source) = root.relation(key) else {
                        return false;
                    };
                    source
                        .slot(&id)
                        .and_then(|slot| source.row(slot))
                        .is_some_and(|row| {
                            reader.visible(plan, key.relation, &row)
                                && admission.admits(&confirmed_row(key.relation, row))
                        })
                })
            }))
    }
}
