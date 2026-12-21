//! Reserves ingress identifiers before the sequencer can hand them out.

use std::num::NonZeroU64;

use rusqlite::types::ValueRef;

use crate::binding::{Error, Result, Store};

use super::IngressId;

/// Reserves blocks against a single space's durable database and journal.
pub struct IngressReservations<'a> {
    cursor: IngressId,
    bound: IngressId,
    block_size: NonZeroU64,
    append_to_journal: Box<dyn FnMut(IngressId) -> Result<()> + Send + 'a>,
    indeterminate: bool,
}

/// Ingress identifiers reserved durably for one admission queue.
/// The default block is empty, so a reader can look up retries before
/// the writer reserves the first identifier.
#[derive(Default)]
pub struct IngressBlock {
    cursor: IngressId,
    bound: IngressId,
}

impl IngressBlock {
    pub(super) fn remaining(&self) -> IngressId {
        self.bound - self.cursor
    }

    pub(super) fn is_empty(&self) -> bool {
        self.cursor == self.bound
    }

    pub(super) fn allocate(&mut self) -> Option<IngressId> {
        if self.is_empty() {
            return None;
        }
        self.cursor += 1;
        Some(self.cursor)
    }

    pub(super) fn bound(&self) -> IngressId {
        self.bound
    }
}

/// Reads the upper bound of the last block reserved in the space, or zero
/// when none has been.
pub fn reserved_bound(store: &Store) -> Result<IngressId> {
    let mut bound = 0;
    store
        .db()
        .scan("SELECT v FROM meta WHERE k = 'ingress_bound'", [], |row| {
            let ValueRef::Blob(bytes) = row.get_ref(0)? else {
                return Err(Error::BlobDecode {
                    offset: 0,
                    check: "The ingress bound must be a BLOB",
                });
            };
            let bytes = bytes.try_into().map_err(|_| Error::BlobDecode {
                offset: bytes.len().min(8),
                check: "The ingress bound must contain eight bytes",
            })?;
            bound = u64::from_le_bytes(bytes);
            Ok(false)
        })?;
    Ok(bound)
}

impl<'a> IngressReservations<'a> {
    /// Reconciles the file with the journal before opening admission.
    pub fn open(
        store: &mut Store,
        block_size: NonZeroU64,
        journal_bound: IngressId,
        mut append_to_journal: impl FnMut(IngressId) -> Result<()> + Send + 'a,
    ) -> Result<Self> {
        let mut bound = reserved_bound(store)?;
        if journal_bound > bound {
            #[cfg(all(test, unix))]
            crate::park::fault::wake("restore database reconciliation")?;
            persist_bound(store, journal_bound)?;
            bound = journal_bound;
        } else if bound > journal_bound {
            #[cfg(all(test, unix))]
            crate::park::fault::wake("restore journal reconciliation")?;
            append_to_journal(bound)?;
        }
        Ok(Self {
            cursor: bound,
            bound,
            block_size,
            append_to_journal: Box::new(append_to_journal),
            indeterminate: false,
        })
    }

    /// Transfers the remaining identifiers after syncing any new bound. The
    /// same writer must be used for every reservation.
    pub fn take_block(&mut self, store: &mut Store) -> Result<IngressBlock> {
        self.reserve_if_empty(store)?;
        let cursor = std::mem::replace(&mut self.cursor, self.bound);
        Ok(IngressBlock {
            cursor,
            bound: self.bound,
        })
    }

    /// Advances in memory until the space needs another synced reservation.
    pub(super) fn allocate(&mut self, store: &mut Store) -> Result<IngressId> {
        self.reserve_if_empty(store)?;
        self.cursor += 1;
        Ok(self.cursor)
    }

    /// Ensures that the next allocation can use an already durable block.
    pub(super) fn reserve_if_empty(&mut self, store: &mut Store) -> Result<()> {
        if self.indeterminate {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        if self.cursor == self.bound {
            self.reserve(store)?;
        }
        Ok(())
    }

    /// Reserves a block in the space, then syncs its bound to the journal.
    fn reserve(&mut self, store: &mut Store) -> Result<()> {
        let previous = self.bound;
        if previous == IngressId::MAX {
            return Err(Error::Format("Ingress identifiers are exhausted"));
        }
        let bound = previous.saturating_add(self.block_size.get());
        if let Err(error) = persist_bound(store, bound) {
            self.indeterminate = matches!(error, Error::CommitOutcomeIndeterminate);
            return Err(error);
        }

        #[cfg(all(test, unix))]
        crate::park::fault::crash("after reservation sync");

        // Burn the block unless the journal confirms its bound is durable.
        self.bound = bound;
        self.cursor = bound;
        (self.append_to_journal)(bound)?;
        #[cfg(all(test, unix))]
        crate::park::fault::crash("after journal sync");
        self.cursor = previous;
        Ok(())
    }
}

/// Reserves and syncs the one identifier after the space's bound, for a
/// host operation that holds the store with no admission open. A restore
/// journal learns the new bound as admission next opens
/// ([`IngressReservations::open`]), unless the host records it first.
pub(crate) fn reserve_one(store: &mut Store) -> Result<IngressId> {
    let next = reserved_bound(store)?
        .checked_add(1)
        .ok_or(Error::Format("Ingress identifiers are exhausted"))?;
    persist_bound(store, next)?;
    Ok(next)
}

/// Writes the reservation with the binding's durable commit protocol.
fn persist_bound(store: &mut Store, bound: IngressId) -> Result<()> {
    store.write(|writer| {
        #[cfg(all(test, unix))]
        crate::park::fault::reservation();
        writer.write_op(|db| {
            db.execute(
                "INSERT INTO meta (k, v) VALUES ('ingress_bound', ?1)
                 ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                [bound.to_le_bytes()],
            )?;
            Ok(())
        })
    })
}
