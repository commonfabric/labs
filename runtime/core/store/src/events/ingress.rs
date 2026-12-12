//! Reserves ingress identifiers before the sequencer can hand them out.

use std::num::NonZeroU64;

use rusqlite::types::ValueRef;

use crate::binding::{Error, Result, Store};

use super::IngressId;

pub(super) struct Ingress<'a> {
    cursor: IngressId,
    bound: IngressId,
    block_size: NonZeroU64,
    append_to_journal: Box<dyn FnMut(IngressId) -> Result<()> + 'a>,
    indeterminate: bool,
}

impl<'a> Ingress<'a> {
    /// Reconciles the file with the journal before opening admission.
    pub(super) fn load(
        store: &mut Store,
        block_size: NonZeroU64,
        journal_bound: IngressId,
        mut append_to_journal: impl FnMut(IngressId) -> Result<()> + 'a,
    ) -> Result<Self> {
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

    /// Advances in memory until the space needs another synced reservation.
    pub(super) fn allocate(&mut self, store: &mut Store) -> Result<IngressId> {
        if self.indeterminate {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        if self.cursor == self.bound {
            self.reserve(store)?;
        }
        self.cursor += 1;
        Ok(self.cursor)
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
