//! Encodes event rows and reads the durable retry index and internal queue.

use rusqlite::{Row, params, types::ValueRef};

use crate::binding::{Error, ReadOnlyDb, Result, Snapshot, Writer};

use super::{
    AdmittedEvent, BatchId, EventTarget, IngressId, InternalEvent, PendingInternal, PrincipalId,
};

const RETRY_LOOKUP: &str = "SELECT ingress, batch, outcome FROM events INDEXED BY events_retry
     WHERE principal = ?1 AND target = ?2 AND retry_key = ?3";

const EVENT_BATCH: &str = "SELECT batch FROM events
     WHERE ingress = ? AND principal = ? AND outcome IS NOT NULL";

impl Snapshot<'_> {
    /// The outcomes of the principal's client events with this identifier in an
    /// instance. Two of them make the identifier ambiguous, so more are not read.
    pub fn client_outcomes(
        &self,
        principal: &[u8; 32],
        instance: &[u8; 32],
        id: &[u8],
    ) -> Result<Vec<crate::log::EventOutcome>> {
        self.db()
            .query(
                "SELECT outcome FROM events WHERE principal = ?1 AND retry_key = ?2
                    AND substr(target,1,32) = ?3 AND outcome IS NOT NULL LIMIT 2",
                params![principal, id, instance],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .iter()
            .map(|bytes| Ok(crate::log::EventOutcome::decode(bytes)?))
            .collect()
    }

    /// Both accepted and refused events satisfy ordering at this invocation site.
    pub fn predecessor_settled(
        &self,
        principal: PrincipalId,
        target: EventTarget,
        prior: &[u8],
    ) -> Result<bool> {
        Ok(!self.db().query(
            "SELECT 1 FROM events WHERE principal=? AND target=? AND retry_key=? AND outcome IS NOT NULL",
            params![principal.0, target.encode(), prior],
            |_| Ok(()),
        )?.is_empty())
    }

    /// Returns the batch that recorded the outcome of this principal's event.
    /// The event stays here at least as long as its batch stays in the log,
    /// so a caller can locate a retained event without decoding a batch.
    pub fn event_batch(
        &self,
        ingress: IngressId,
        principal: PrincipalId,
    ) -> Result<Option<BatchId>> {
        let event = (sql_integer(ingress), principal.0);
        let batches = self
            .db()
            .query(EVENT_BATCH, event, |row| Ok(decode_batch(row, 0)))?;
        Ok(batches.into_iter().next().transpose()?.flatten())
    }
}

/// Looks up one exact retry scope using the partial unique index.
pub(crate) fn find_retry(
    db: ReadOnlyDb<'_>,
    principal: PrincipalId,
    target: EventTarget,
    retry_key: &[u8],
) -> Result<Option<(IngressId, Vec<u8>)>> {
    let mut recorded = None;
    db.scan(
        RETRY_LOOKUP,
        params![principal.0, target.encode(), retry_key],
        |row| {
            let ingress = decode_ingress(row)?;
            if decode_batch(row, 1)?.is_none() {
                return Err(Error::Format("A committed retry must have a batch"));
            }
            let outcome = match row.get_ref(2)? {
                ValueRef::Blob(bytes) => bytes.to_vec(),
                ValueRef::Null => {
                    return Err(Error::Format("A committed retry must have an outcome"));
                }
                _ => {
                    return Err(Error::BlobDecode {
                        offset: 0,
                        check: "The event outcome must be a BLOB",
                    });
                }
            };
            recorded = Some((ingress, outcome));
            Ok(false)
        },
    )?;
    Ok(recorded)
}

/// Records an external outcome in the transaction managed by `write_batch`.
pub(super) fn record_committed(
    writer: &Writer<'_>,
    event: &AdmittedEvent,
    batch: BatchId,
    outcome: &[u8],
) -> Result<()> {
    writer.write_op(|db| {
        db.execute(
            "INSERT INTO events (ingress, principal, target, retry_key, batch, outcome)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                sql_integer(event.ingress),
                event.principal.0,
                event.target.encode(),
                event.retry_key.as_deref(),
                sql_integer(batch),
                outcome,
            ],
        )?;
        Ok(())
    })
}

/// Enqueues an internal event within its causing transaction.
pub fn enqueue_internal(
    writer: &Writer<'_>,
    event: &InternalEvent,
    causing_batch: Option<BatchId>,
) -> Result<()> {
    writer.write_op(|db| {
        db.execute(
            "INSERT INTO events (ingress, principal, target, retry_key, batch, outcome)
             VALUES (?1, ?2, ?3, NULL, ?4, NULL)",
            params![
                sql_integer(event.ingress),
                event.principal.0,
                event.target.encode(),
                causing_batch.map(sql_integer),
            ],
        )?;
        writer.enqueued_internal.borrow_mut().insert(event.ingress);
        Ok(())
    })
}

const PENDING: &str = "SELECT ingress, principal, target, batch, retry_key FROM events
         WHERE outcome IS NULL";

/// Recovers unexecuted internal events in ingress order from a durable snapshot.
pub fn pending_internal(snapshot: &Snapshot<'_>) -> Result<Vec<PendingInternal>> {
    let mut pending = Vec::new();
    snapshot.db().scan(PENDING, [], |row| {
        if row.get_ref(4)? != ValueRef::Null {
            return Err(Error::Format(
                "A pending internal event must have a NULL retry key",
            ));
        }
        let event = InternalEvent {
            ingress: decode_ingress(row)?,
            principal: decode_principal(row)?,
            target: EventTarget::decode(row.get_ref(2)?)?,
        };
        pending.push(PendingInternal {
            event,
            causing_batch: decode_batch(row, 3)?,
        });
        Ok(true)
    })?;
    pending.sort_unstable_by_key(|pending| pending.event.ingress);
    Ok(pending)
}

/// Records the outcome of an internal event made durable by an earlier batch.
pub fn complete_internal(
    writer: &Writer<'_>,
    ingress: IngressId,
    batch: BatchId,
    outcome: &[u8],
) -> Result<()> {
    writer.write_op(|db| {
        if writer.enqueued_internal.borrow().contains(&ingress) {
            return Err(Error::Format(
                "An internal event can only run after its enqueue commits",
            ));
        }
        let updated = db.execute(
            "UPDATE events SET batch = ?2, outcome = ?3
             WHERE ingress = ?1 AND outcome IS NULL AND retry_key IS NULL",
            params![sql_integer(ingress), sql_integer(batch), outcome],
        )?;
        if updated != 1 {
            return Err(Error::Format(
                "No pending internal event has this ingress identifier",
            ));
        }
        Ok(())
    })
}

impl EventTarget {
    /// Recovers an invocation site from either canonical target length.
    pub fn decode(value: ValueRef<'_>) -> Result<Self> {
        let ValueRef::Blob(bytes) = value else {
            return Err(Error::BlobDecode {
                offset: 0,
                check: "The event target must be a BLOB",
            });
        };
        let Some((instance, rest)) = bytes.split_first_chunk::<32>() else {
            return Err(Error::BlobDecode {
                offset: bytes.len(),
                check: "The target instance must contain 32 bytes",
            });
        };
        let Some((handler, rest)) = rest.split_first_chunk::<4>() else {
            return Err(Error::BlobDecode {
                offset: bytes.len(),
                check: "The target handler must contain four bytes",
            });
        };
        let owning_row = match rest {
            [] => None,
            owner => Some(owner.try_into().map_err(|_| Error::BlobDecode {
                offset: bytes.len().min(68),
                check: "The target owning row must contain 32 bytes",
            })?),
        };
        Ok(Self {
            instance: *instance,
            handler: u32::from_le_bytes(*handler),
            owning_row,
        })
    }
}

/// Reinterprets the identifier's bits for SQLite's signed INTEGER columns.
fn sql_integer(id: u64) -> i64 {
    i64::from_ne_bytes(id.to_ne_bytes())
}

/// Reads all 64 bits of an ingress identifier and rejects the reserved zero.
fn decode_ingress(row: &Row<'_>) -> Result<IngressId> {
    match row.get_ref(0)? {
        ValueRef::Integer(0) => Err(Error::Format(
            "The event ingress identifier must be nonzero",
        )),
        ValueRef::Integer(ingress) => Ok(u64::from_ne_bytes(ingress.to_ne_bytes())),
        _ => Err(Error::Format(
            "The event ingress identifier must be an INTEGER",
        )),
    }
}

/// Recovers a batch identifier, with NULL reserved for pending internal events.
fn decode_batch(row: &Row<'_>, index: usize) -> Result<Option<BatchId>> {
    match row.get_ref(index)? {
        ValueRef::Null => Ok(None),
        ValueRef::Integer(batch) => Ok(Some(u64::from_ne_bytes(batch.to_ne_bytes()))),
        _ => Err(Error::Format("The event batch must be an INTEGER or NULL")),
    }
}

/// Recovers the principal from its opaque 32-byte identifier.
fn decode_principal(row: &Row<'_>) -> Result<PrincipalId> {
    let ValueRef::Blob(bytes) = row.get_ref(1)? else {
        return Err(Error::BlobDecode {
            offset: 0,
            check: "The event principal must be a BLOB",
        });
    };
    let bytes = bytes.try_into().map_err(|_| Error::BlobDecode {
        offset: bytes.len().min(32),
        check: "The event principal must contain 32 bytes",
    })?;
    Ok(PrincipalId(bytes))
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, Params, params};

    use super::{PENDING, RETRY_LOOKUP};
    use crate::schema::METADATA;

    fn query_plan(sql: &str, arguments: impl Params) -> Vec<String> {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(METADATA).unwrap();
        let sql = format!("EXPLAIN QUERY PLAN {sql}");
        let mut statement = connection.prepare(&sql).unwrap();
        let steps = statement.query_map(arguments, |row| row.get(3)).unwrap();
        steps.collect::<rusqlite::Result<_>>().unwrap()
    }

    /// The events with an outcome grow with the age of the space.
    #[test]
    fn pending_events_are_read_without_the_events_that_have_an_outcome() {
        assert_eq!(
            query_plan(PENDING, []),
            ["SCAN events USING INDEX waiting_batch"]
        );
    }

    #[test]
    fn retry_lookup_seeks_all_three_columns_of_the_partial_index() {
        let plan = query_plan(RETRY_LOOKUP, params![&[0u8; 32], &[0u8; 36], &[0u8; 1]]);
        assert_eq!(plan.len(), 1, "{plan:?}");
        assert!(
            plan[0].contains(
                "SEARCH events USING INDEX events_retry (principal=? AND target=? AND retry_key=?)"
            ),
            "{plan:?}"
        );
    }
}
