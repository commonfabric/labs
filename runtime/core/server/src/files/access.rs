//! Checks the live peer and reads its file in one directory writer turn.

use commonfabric_core_ir::plan::{PlanHash, ViewId};

use super::{
    Peer,
    create::{Live, Shared, Turn},
    views::Demand,
};
use crate::{
    lifecycle::now,
    protocol::{Dictionaries, ReadOptions, SubscribeMessage},
};

impl Shared {
    pub(crate) fn plan_file(
        &self,
        turn: Turn,
        peer: &Peer,
        hash: PlanHash,
        specifier: &str,
    ) -> Option<Vec<u8>> {
        // A parked space cannot have a live subscription.
        let live = turn.slot.live.as_ref()?;
        peer.verified.live(now()).ok()?;
        if peer.closed.is_cancelled() || !may_fetch_source(live, peer, hash) {
            return None;
        }
        let record = live.core.installed_source(hash).ok()??;
        if let Some(mut files) = record.files {
            return files.modules.remove(specifier);
        }
        crate::source::decode_bundle(&record)
            .ok()?
            .modules
            .remove(specifier)
            .and_then(|text| commonfabric_core_ir::bundle::source_bytes(specifier, &text).ok())
    }
}

/// Whether the session may fetch the source of a plan now: it is a page of a
/// person who may read the space, not narrowed by a delegation, and it receives
/// the plan (LABEL-96).
pub(super) fn may_fetch_source(live: &Live, peer: &Peer, hash: PlanHash) -> bool {
    peer.engine
        && peer.read_access(live).is_some_and(|role| role.can_read())
        && peer.verified.unrestricted()
        && !peer.session.acts_for
        && (live
            .engine
            .as_ref()
            .is_some_and(|engine| engine.delivered(peer, hash.0))
            || current_delivery(live, peer, hash))
}

/// Directory-rendered UI subscriptions can mount dynamic providers. Ask
/// for the current release with an empty plan cache so a client-supplied
/// held hash can neither grant nor suppress access (LABEL-96).
fn current_delivery(live: &Live, peer: &Peer, hash: PlanHash) -> bool {
    let Some(watcher) = live.subscribers.get(&peer.id) else {
        return false;
    };
    watcher.demands.iter().any(|(&sub, demand)| {
        let Some(read) = &demand.application else {
            return false;
        };
        let Some(current) = read.current(live, peer, demand.branch) else {
            return false;
        };
        // Row-only releases carry no executable dictionary.
        if !crate::http::presentation(&current.plan, ViewId(demand.view)) {
            return false;
        }
        let request = SubscribeMessage {
            sub_id: sub,
            request_id: demand.request,
            space: live.core.space_id().to_vec(),
            instance: read.instance().to_vec(),
            view: demand.view,
            parameters: demand.parameters.clone(),
            window: demand.window.clone(),
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let mut tables = Dictionaries::default();
        let released = Demand::new(
            live,
            peer,
            &request,
            &ReadOptions::default(),
            demand.branch,
            None,
        )
        .and_then(|mut fresh| fresh.release(live, peer, sub, &mut tables, false))
        .is_some();
        let mut delivered = false;
        released
            && crate::http::check_plans(&tables.plans, |candidate, _| {
                delivered |= candidate == hash;
                true
            })
            && delivered
    })
}
