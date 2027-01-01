//! Knows which homes have all their revocations in the catalog.

use std::{collections::BTreeSet, sync::Mutex};

use commonfabric_core_abi::space::read_arguments;
use commonfabric_core_exec::space_instance::SpaceVerbId;
use commonfabric_core_identity::{Delegation, Revocation, did_from_public_key};

use super::{Peer, Shared, SpaceId, views};
use crate::{
    HostResult,
    protocol::{EventMessage, call::Value},
};

/// The homes whose revocations are all on record in the catalog. While a home
/// is here, a revocation that the catalog does not hold does not exist.
#[derive(Default)]
pub(super) struct Known(Mutex<Homes>);

#[derive(Default)]
struct Homes {
    known: BTreeSet<SpaceId>,

    /// How often a home was removed.
    removals: u64,
}

/// What [`Known`] held for one home at one moment.
#[derive(Clone, Copy)]
pub(super) struct State {
    pub known: bool,
    removals: u64,
}

impl Known {
    pub fn state(&self, id: SpaceId) -> State {
        let homes = self.0.lock().unwrap();
        State {
            known: homes.known.contains(&id),
            removals: homes.removals,
        }
    }

    pub fn insert(&self, id: SpaceId) {
        self.0.lock().unwrap().known.insert(id);
    }

    /// Adds a home whose files were read after `state`. If a home was removed
    /// since, the files can hold more than was read, and the next check reads
    /// them again before answering.
    pub fn insert_since(&self, id: SpaceId, state: State) -> bool {
        let mut homes = self.0.lock().unwrap();
        if homes.removals != state.removals {
            return false;
        }
        homes.known.insert(id);
        true
    }

    pub fn forget(&self, id: SpaceId) {
        let mut homes = self.0.lock().unwrap();
        homes.known.remove(&id);
        homes.removals += 1;
    }

    /// Guards the commit of a revocation in a home, until it is on record.
    pub fn recording(&self, id: SpaceId) -> Recording<'_> {
        Recording { known: self, id }
    }
}

/// Forgets the home when it drops, unless [`Self::done`] was called. The commit
/// of a revocation can fail with an unknown outcome, and then only the home's
/// files tell whether it was stored.
pub(super) struct Recording<'a> {
    known: &'a Known,
    id: SpaceId,
}

impl Recording<'_> {
    /// Every revocation that the home holds is on record.
    pub fn done(self) {
        std::mem::forget(self);
    }
}

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        self.known.forget(self.id);
    }
}

impl Peer {
    /// The issuer can sign a revocation for a device or agent to deliver.
    /// Only a device signature needs the session's representing chain.
    pub(super) fn revocation_chain(&self, proof: &Revocation) -> &[Delegation] {
        if did_from_public_key(&proof.key) == proof.issuer {
            &[]
        } else {
            self.verified.chain()
        }
    }
}

impl Shared {
    /// Orders a withdrawal with every use of the authority it can end.
    pub(super) fn begin_withdrawal(&self) -> std::sync::RwLockWriteGuard<'_, u64> {
        let _turn = self.withdrawal.lock().expect("withdrawal order");
        let mut epoch = self.authority.write().expect("revocation turn");
        *epoch += 1;
        epoch
    }

    /// Puts the revocation of `event` on record while its home `id` is fenced
    /// and cannot store it. The sessions that use the revoked delegation end
    /// at once. The client gets `busy`, and repeats the event until the home
    /// has stored it. Other events change nothing.
    pub(crate) fn hold_revocation(
        &self,
        peer: &Peer,
        id: SpaceId,
        event: &EventMessage,
    ) -> HostResult<()> {
        if event.handler != SpaceVerbId::RevokeDelegation as u32
            || !super::receipts::valid_space_event(event)
            || peer.session.principal.0 != id
            || (peer.session.acts_for && event.evidence.is_some())
            || peer.verified.write_bound().is_some()
            || !peer.verified.covers(&id)
            || peer.verified.cap() < views::required_role(SpaceVerbId::RevokeDelegation)
            || !peer.permits(SpaceVerbId::RevokeDelegation)
            || !peer.active()
        {
            return Ok(());
        }
        let Some(arguments) = read_arguments(&event.arguments) else {
            return Ok(());
        };
        let Some(Value::Bytes(bytes)) = arguments.get(&1).filter(|_| arguments.len() == 1) else {
            return Ok(());
        };
        let Ok(statement) = Revocation::decode(bytes) else {
            return Ok(());
        };
        let chain = peer.revocation_chain(&statement);
        let now = crate::lifecycle::now();
        if statement.issuer.digest() != id
            || statement
                .verify(chain, now, |link| peer.verified.revoked(link))
                .is_err()
        {
            return Ok(());
        }
        // As for a commit, no use of the delegation can overlap this.
        let _exclusive = self.begin_withdrawal();
        if !peer.active()
            || !matches!(
                super::create::read_registration(&self.space_root(id), id)?,
                super::create::Registration::Active { owner, instance, .. }
                    if owner == id && instance.as_slice() == event.instance
            )
        {
            return Ok(());
        }
        self.catalog
            .recover_revocations(id, std::slice::from_ref(bytes))
    }
}
