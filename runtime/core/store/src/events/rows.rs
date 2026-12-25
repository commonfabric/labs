//! Encodes event rows and reads the durable retry index and internal queue.

use rusqlite::{Row, params, types::ValueRef};

use crate::{
    binding::{Database, Error, ReadOnlyDb, Result, Snapshot, Writer},
    log::EventOutcome,
};

use super::{
    AdmittedEvent, BatchId, EventTarget, IngressId, InternalEvent, PendingInternal, PrincipalId,
};

const RETRY_LOOKUP: &str = "SELECT ingress, batch, outcome FROM events INDEXED BY events_retry
     WHERE principal = ?1 AND target = ?2 AND retry_key = ?3";

/// Finds the events that a client gave one identifier at one instance. The
/// index leaves only the events that have it.
const NAMED: &str = "SELECT target, outcome FROM events INDEXED BY events_dependency
     WHERE principal = ?1 AND retry_key = ?2 AND substr(target,1,32) = ?3 LIMIT 2";

/// The outcomes of the events that `NAMED` finds, of which two are enough to
/// see that the identifier is ambiguous.
pub(crate) fn named(
    db: &Database,
    principal: &[u8; 32],
    instance: &[u8; 32],
    event: &[u8],
) -> Result<Vec<(Vec<u8>, EventOutcome)>> {
    let rows = db.query(NAMED, params![principal, event, instance], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    rows.into_iter()
        .map(|(target, outcome)| Ok((target, EventOutcome::decode(&outcome)?)))
        .collect()
}

impl Snapshot<'_> {
    /// The target and the outcome of the event of `principal` at `instance`
    /// that its client named `event`, or `None` if no event or more than one
    /// has this name.
    pub fn named_event(
        &self,
        principal: PrincipalId,
        instance: &[u8; 32],
        event: &[u8],
    ) -> Result<Option<(Vec<u8>, EventOutcome)>> {
        let mut found = named(self.db(), &principal.0, instance, event)?;
        Ok(if found.len() == 1 { found.pop() } else { None })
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
    pub(super) fn decode(value: ValueRef<'_>) -> Result<Self> {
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

    use super::{NAMED, PENDING, RETRY_LOOKUP};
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

    /// A person's events grow with the age of the space.
    #[test]
    fn an_event_is_found_by_its_name_without_the_other_events_of_the_person() {
        let plan = query_plan(NAMED, params![&[0u8; 32], &[0u8; 1], &[0u8; 32]]);
        assert_eq!(
            plan,
            ["SEARCH events USING INDEX events_dependency (principal=? AND retry_key=?)"]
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
