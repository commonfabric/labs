//! Applies one sequenced batch in the binding's durable write transaction.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use commonfabric_core_ir::plan::{
    ExecutablePlan, Operator, PlanHash, QueryId, RelationId, decode_executable,
};
use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::{
    binding::{Database, Error, Result, Store, Writer},
    log::{
        BatchRecord, Header, LoggedEvent, PlaneRecord, RemoteBasisEntry, capture, head_batch, meta,
        read_batch_header, sql_position,
    },
    schema::{RelationKey, Schema},
};

use super::{
    BatchMode, BatchReport, OutboxEntry, PlaneWriter, RuleFiring, SpacePositions, change_index,
    overlay::{BatchRows, RowChange},
};

#[derive(Default)]
pub(super) struct PreparedBatch {
    pub(super) text: Vec<super::text::Operation>,
    pub(super) rows: BatchRows,
    pub(super) classes: Vec<(crate::LabelClassId, commonfabric_core_kernel::FactoredLabel)>,
    pub(super) externals: Vec<crate::instances::ExternalInstance>,
    pub(super) part_text: Vec<super::PartEdit>,
    pub(super) owned: Vec<([u8; 32], super::OwnedWrite)>,
    pub(super) remove_owned: Vec<commonfabric_core_ir::identity::Id>,
    pub(super) handler_row_writes: usize,
    pub(super) derived_row_writes: usize,
    pub(super) positions: SpacePositions,
    pub(super) events: Vec<(LoggedEvent, Option<Vec<u8>>)>,
    pub(super) coarse_time_ms: i64,
    pub(super) remote_basis: Vec<RemoteBasisEntry>,
    pub(super) partition_principals: BTreeMap<u32, [u8; 32]>,
    pub(super) space_record: Option<PlaneRecord>,
    pub(super) plane_records: Vec<PlaneRecord>,
    pub(super) outbox: Vec<OutboxEntry>,
    pub(super) rule_firings: Vec<RuleFiring>,
}

pub(super) enum PlaneApplication<'a, 'slot> {
    None,
    All(&'slot mut Option<PlaneWriter<'a>>),
    Replay(PlaneWriter<'a>, Vec<PlaneRecord>),
}

impl PreparedBatch {
    const LARGE: usize = 16 * 1024 * 1024;

    fn changed_fields(&self) -> impl Iterator<Item = &crate::schema::Value> {
        self.rows
            .changes
            .values()
            .flat_map(|row| row.before.iter().chain(&row.after))
            .flat_map(|row| row.fields.values())
    }

    fn large(&self) -> bool {
        self.changed_fields()
            .map(crate::schema::Value::decoded_bytes)
            .fold(0usize, usize::saturating_add)
            >= Self::LARGE
    }

    pub(super) fn prepare_counts(
        &self,
        store: &mut Store,
        epoch: u64,
        head: &SpacePositions,
    ) -> Result<()> {
        if self.large() {
            store.widen_counts(self.changed_fields(), |db| verify_head(db, epoch, head))?;
        }
        Ok(())
    }

    pub(super) fn text_records(&self) -> Result<Vec<PlaneRecord>> {
        self.text
            .iter()
            .map(|op| {
                Ok(PlaneRecord::Text {
                    record: op.encode()?,
                })
            })
            .collect()
    }

    /// Requires a transactional writer for authority changes that must apply.
    pub(super) fn plane_application<'a, 'slot>(
        &self,
        mode: BatchMode<'_>,
        writer: &'slot mut Option<PlaneWriter<'a>>,
    ) -> Result<PlaneApplication<'a, 'slot>> {
        let missing_writer = Error::Format("Batch plane records require an atomic plane writer");
        match mode {
            BatchMode::Live => match writer {
                Some(_) => Ok(PlaneApplication::All(writer)),
                None if self.plane_records.is_empty() => Ok(PlaneApplication::None),
                None => Err(missing_writer),
            },
            BatchMode::Replay(..) => {
                let records: Vec<_> = self
                    .plane_records
                    .iter()
                    .filter(|record| !matches!(record, PlaneRecord::ConsumedClaim { .. }))
                    .cloned()
                    .collect();
                if records.is_empty() && !(writer.is_some() && self.space_record.is_some()) {
                    Ok(PlaneApplication::None)
                } else {
                    Ok(PlaneApplication::Replay(
                        writer.take().ok_or(missing_writer)?,
                        records,
                    ))
                }
            }
        }
    }

    /// Writes the data, history, and release records together (STORE-26).
    pub(super) fn commit(
        &mut self,
        writer: &Writer<'_>,
        epoch: u64,
        plane: PlaneApplication<'_, '_>,
        derive: &mut Option<&mut dyn super::DeriveHook>,
    ) -> Result<BatchReport> {
        // Only the settlement's direct writes need a second journal. The
        // sequencer already captures the row overlay and its prior images.
        let settlement = writer.space_changes.take();
        let batch = sql_position(self.positions.batch)?;
        // New pages alone can prove that a batch cannot fit. Check before
        // consuming a one-shot plane hook that the accepted prefix needs.
        let pages = || {
            writer
                .db()
                .run(|db| Ok(db.pragma_query_value(None, "page_count", |r| r.get::<_, i64>(0))?))
        };
        let initial = (self.events.len() > 1 && matches!(plane, PlaneApplication::All(_)))
            .then(pages)
            .transpose()?;
        self.write_partitions(writer)?;
        let mut partition_positions = self.positions.partition_positions.clone();
        partition_positions.insert(0, self.positions.space_position);
        // Only row writes change search postings. Personal columns follow
        // them in the publication list.
        let row_count = self.rows.changes.len();
        let mut report = BatchReport {
            events_processed: self.events.len(),
            parts: self.rows.parts.clone(),
            changed: self
                .rows
                .changes
                .keys()
                .chain(self.rows.personal_columns.iter().filter(|key| {
                    !self.rows.changes.contains_key(*key)
                        && !self.rows.transient_deletes.contains(*key)
                }))
                .copied()
                .collect(),
            reshaped: self
                .rows
                .changes
                .iter()
                .filter(|(_, change)| change.reshapes())
                .map(|((relation, _), _)| *relation)
                .collect(),
            removed: self
                .rows
                .changes
                .iter()
                .filter_map(|((_, id), change)| change.after.is_none().then_some(*id))
                .chain(
                    self.rows
                        .transient_deletes
                        .iter()
                        .filter(|key| !self.rows.changes.contains_key(key))
                        .map(|(_, id)| *id),
                )
                .collect(),
            handler_row_writes: self.handler_row_writes,
            physical_row_writes: self.rows.changes.len() - self.derived_row_writes,
            derived_row_writes: self.derived_row_writes,
            ..BatchReport::default()
        };
        let text_records = self.text_records()?;
        for op in &self.text {
            writer.write_op(|db| super::text::write(db, batch, op))?;
        }
        if self.rows.changes.len() > 1 && self.rows.changes.values().all(|r| r.before.is_none()) {
            writer.text_appends.replace(Some(BTreeMap::new()));
        }
        let mut inserts = BTreeMap::new();
        let read = change_index::NamedIndexes::load(writer.db())?;
        let large = derive.is_some() && self.large();
        let mut prior_rows = Vec::with_capacity(self.rows.changes.len());
        for ((relation, id), RowChange { before, after }) in std::mem::take(&mut self.rows.changes)
        {
            let checked = before
                .as_ref()
                .map(|row| writer.check_row(relation, &id, row))
                .transpose()?;
            let schema = match self.rows.schemas.entry(relation) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(load_schema(writer.db(), relation)?),
            };
            let old_keys = change_index::keys(relation, schema, before.as_ref(), &read)?;
            let new_keys = change_index::keys(relation, schema, after.as_ref(), &read)?;
            let new = before.is_none();
            let mut prior = capture(writer, relation, id, before, after.as_ref())?;
            prior.sender = crate::binding::sender::transition(
                writer.db(),
                (relation, id),
                schema,
                new,
                after.as_ref(),
                &self.rows.sender_origins,
            )?;
            prior_rows.push(prior);
            if let Some(checked) = checked {
                checked.apply(after.as_ref())?;
            } else if let Some(row) = after {
                writer.insert_new(relation, &row, inserts.entry(relation).or_default())?;
            } else {
                writer.delete(relation, &id)?;
            }
            report.change_index_writes +=
                change_index::write(writer, relation, &id, &old_keys, &new_keys, &self.positions)?;
        }

        for (event, retry_key) in &self.events {
            write_event(writer, batch, event, retry_key.as_deref())?;
            if event.outcome.applied() {
                report.accepted += 1;
            } else {
                report.refused += 1;
            }
        }
        for super::PartEdit {
            field,
            instance,
            principal,
            write,
        } in &self.part_text
        {
            let key = crate::instances::StateKey {
                lineage: write.lineage,
                site: write.site,
                partition: principal.as_ref().map_or(&[0][..], |id| &id[..]),
            };
            writer.handle_state(key, write.owner, &write.value, |_, _| {
                Ok(write.value.clone())
            })?;
            writer.record_part(
                write.owner,
                write.site,
                write.lineage,
                *instance,
                field.relation.lineage,
            )?;
            writer.own_text(write.owner, *field)?;
        }
        for (principal, write) in &self.owned {
            let key = crate::instances::StateKey {
                lineage: write.lineage,
                site: write.site,
                partition: principal,
            };
            writer.handle_state(key, write.owner, &write.value, |_, _| {
                Ok(write.value.clone())
            })?;
        }
        for &id in &self.remove_owned {
            writer.remove_owned(id)?;
        }
        write_firings(writer, batch, &self.rule_firings)?;
        write_outbox(writer, batch, &self.outbox)?;

        if let Some(before) = initial
            && pages()? - before > i64::from(crate::binding::COMMIT_PAGES)
        {
            return Err(Error::WalBudgetExceeded);
        }
        if let Some(derive) = derive {
            // The WAL guard runs after a one-shot plane hook. Leave room
            // for it even when many search sites index the same text.
            // Distinct short words have both a posting and a statistics
            // record each, so their projection gets a smaller budget.
            const PROJECTED: usize = 4 * 1024 * 1024;
            writer
                .posting_budget
                .set(Some(if large { 0 } else { PROJECTED }));
            derive.write_indexes(writer)?;
            writer.posting_budget.set(None);
        } else {
            // No hook wrote the postings of the changed rows.
            unpublish_searches(
                writer,
                report.changed[..row_count].iter().map(|&(key, _)| key),
            )?;
        }
        writer.space_changes.replace(settlement);
        write_without_postings(writer, || match plane {
            PlaneApplication::None => Ok(()),
            PlaneApplication::All(slot) => {
                let write = slot.take().expect("plane writer checked at preparation");
                write(writer, &self.plane_records)
            }
            PlaneApplication::Replay(write, records) => write(writer, &records),
        })?;

        if !self.classes.is_empty() {
            crate::labels::LabelStore::commit_classes(writer, &self.classes)
                .map_err(|_| Error::Format("Cannot commit event label classes"))?;
        }
        let mut external_records = Vec::new();
        let mut seen_externals = BTreeSet::new();
        for &target in &self.externals {
            let key = (target.space, *target.instance.as_bytes());
            if seen_externals.insert(key) {
                writer.bind_external_instance(target)?;
                external_records.push(PlaneRecord::ExternalInstance {
                    space: target.space,
                    instance: *target.instance.as_bytes(),
                });
            }
        }
        self.plane_records.extend(external_records);
        self.plane_records.extend(text_records);
        let (mut events, retry_keys): (Vec<_>, Vec<_>) = self.events.drain(..).unzip();
        // The report keeps the class that the sender is told.
        let told: Vec<_> = events
            .iter_mut()
            .enumerate()
            .filter_map(|(index, event)| {
                let recorded = event.outcome.recorded()?;
                Some((index, std::mem::replace(&mut event.outcome, recorded)))
            })
            .collect();
        let mut record = BatchRecord {
            header: Header {
                batch: self.positions.batch,
                generation: self.positions.generation,
                space_position: self.positions.space_position,
                partition_positions,
                coarse_time_ms: self.coarse_time_ms,
            },
            remote_basis: std::mem::take(&mut self.remote_basis),
            events,
            prior_rows,
            plane_records: std::mem::take(&mut self.plane_records),
        };
        if let Some(changes) = writer.space_changes.take() {
            changes.seal(writer, &mut record, &self.rule_firings, &self.outbox)?;
        }
        if let Some(space) = self.space_record.take() {
            record.plane_records.push(space);
            crate::space::replay::verify(&record)?;
        }
        let bytes = writer.write_op(|db| crate::log::arguments::store(db, &mut record))?;
        writer.write_op(|db| {
            db.execute("INSERT INTO batch_log VALUES (?, ?)", params![batch, bytes])?;
            set_meta(db, "complete_log_positions", self.positions.batch)?;
            set_meta(db, "batch", self.positions.batch)?;
            set_meta(db, "generation", self.positions.generation)?;
            set_meta(db, "space_position", self.positions.space_position)?;
            set_meta(db, "writer_epoch", epoch)
        })?;

        report.log_record_bytes = bytes.len();
        for (index, outcome) in told {
            record.events[index].outcome = outcome;
        }
        // SQLite checks the frame count at COMMIT. Keep the admitted inputs
        // available until that check has succeeded.
        self.events
            .extend(record.events.into_iter().zip(retry_keys));
        self.remote_basis = record.remote_basis;
        report.durable = self.positions.clone();
        report.outbox = std::mem::take(&mut self.outbox);
        report.rule_firings = std::mem::take(&mut self.rule_firings);
        Ok(report)
    }

    fn write_partitions(&self, writer: &Writer<'_>) -> Result<()> {
        writer.write_op(|db| {
            for (&partition, principal) in &self.rows.touched {
                if partition == 0 {
                    continue;
                }
                let position = self.positions.partition_positions[&partition];
                let explicit_owner = self.partition_principals.get(&partition);
                let mut writes = db.execute(
                    "UPDATE partitions SET position = ?
                     WHERE part = ? AND position = ? AND (? IS NULL OR principal = ?)",
                    params![
                        sql_position(position)?,
                        partition,
                        sql_position(position - 1)?,
                        explicit_owner,
                        explicit_owner
                    ],
                )?;
                if writes == 0 && position == 1 {
                    let owner = explicit_owner
                        .or(principal.as_ref())
                        .ok_or(Error::Format("New user partition needs a principal"))?;
                    writes = db.execute(
                        "INSERT INTO partitions (part, principal, position) VALUES (?, ?, ?)",
                        params![partition, owner, sql_position(position)?],
                    )?;
                }
                if writes != 1 {
                    return Err(Error::Format(
                        "Partition position or principal changed outside the batch",
                    ));
                }
            }
            Ok(())
        })
    }
}

/// An executable and its original canonical bytes for replay and retention.
pub(super) struct ReplayPlan {
    pub(super) executable: ExecutablePlan,
    bytes: Vec<u8>,
}

impl ReplayPlan {
    pub(super) fn load(db: &Database, hash: &[u8; 32]) -> Result<Self> {
        let mut plans = db.query(
            "SELECT executable FROM plans WHERE hash = ?",
            [hash],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        let bytes = plans.pop().ok_or(Error::Format(
            "Logged plan is missing from the source store",
        ))?;
        if Sha256::digest(&bytes).as_slice() != hash {
            return Err(Error::Format(
                "Logged plan hash differs from its stored executable",
            ));
        }
        let executable = decode_executable(&bytes)?;
        Ok(Self { executable, bytes })
    }

    pub(super) fn persist(&self, db: &Database, hash: &[u8; 32]) -> Result<()> {
        crate::binding::retain_plan_frame(db, PlanHash(*hash), &self.bytes)
    }
}

/// Claims an epoch atomically with the head it authorizes (STORE-27, STORE-49).
pub(super) fn claim_epoch(store: &mut Store) -> Result<(u64, SpacePositions, i64)> {
    store.write(|writer| {
        writer.write_op(|db| {
            let (positions, coarse_time_ms) = read_positions(db)?;
            let epoch = meta(db, "writer_epoch")?
                .checked_add(1)
                .ok_or(Error::Format("Writer epoch is exhausted"))?;
            set_meta(db, "writer_epoch", epoch)?;
            crate::outbox::ensure_queue(db)?;
            Ok((epoch, positions, coarse_time_ms))
        })
    })
}

/// Reads the fence and all three positions at the same SQLite head.
const HEAD: &str = "SELECT (SELECT v FROM meta WHERE k='writer_epoch'),
                          (SELECT v FROM meta WHERE k='batch'),
                          (SELECT v FROM meta WHERE k='generation'),
                          (SELECT v FROM meta WHERE k='space_position')";

fn head(row: &rusqlite::Row<'_>) -> rusqlite::Result<[u64; 4]> {
    use crate::binding::counter;
    Ok([
        counter(row, 0)?,
        counter(row, 1)?,
        counter(row, 2)?,
        counter(row, 3)?,
    ])
}

fn expected(epoch: u64, positions: &SpacePositions) -> [u64; 4] {
    [
        epoch,
        positions.batch,
        positions.generation,
        positions.space_position,
    ]
}

/// Fences a stale writer before it can persist any effects.
pub(super) fn verify_head(db: &Database, epoch: u64, positions: &SpacePositions) -> Result<()> {
    let current = db.query(HEAD, [], head)?[0];
    if current[0] != epoch {
        return Err(Error::Format("Stale writer epoch"));
    }
    if current != expected(epoch, positions) {
        return Err(Error::Format(
            "Durable positions changed outside the sequencer",
        ));
    }
    Ok(())
}

/// The generation of a store and the number of its last batch.
pub(super) fn last_batch(db: &crate::binding::ReadOnlyDb<'_>) -> Result<(u64, u64)> {
    use crate::binding::counter;
    let sql = "SELECT (SELECT v FROM meta WHERE k='generation'),
                      (SELECT v FROM meta WHERE k='batch')";
    Ok(db.query(sql, [], |row| Ok((counter(row, 0)?, counter(row, 1)?)))?[0])
}

/// The comparisons of [`verify_head`], as an answer instead of a refusal.
pub(super) fn holds_head(
    db: &crate::binding::ReadOnlyDb<'_>,
    epoch: u64,
    positions: &SpacePositions,
) -> Result<bool> {
    Ok(db.query(HEAD, [], head)?[0] == expected(epoch, positions))
}

/// Runs an administrative write and unpublishes the text indexes over the
/// relations whose rows it changes, because it writes no posting. The
/// creation of an instance writes its starting rows this way.
pub(super) fn write_without_postings<T>(
    writer: &Writer<'_>,
    write: impl FnOnce() -> Result<T>,
) -> Result<T> {
    writer.changed_relations.replace(Some(BTreeSet::new()));
    let result = write()?;
    let changed = writer.changed_relations.take().unwrap_or_default();
    unpublish_searches(writer, changed)?;
    Ok(result)
}

/// Unpublishes the text indexes over relations whose rows changed without
/// their postings (SEARCH-17).
fn unpublish_searches(
    writer: &Writer<'_>,
    changed: impl IntoIterator<Item = RelationKey>,
) -> Result<()> {
    let mut lineages = BTreeMap::<_, BTreeSet<_>>::new();
    for key in changed {
        lineages
            .entry(key.lineage)
            .or_default()
            .insert(key.relation);
    }
    let mut plans = BTreeMap::new();
    for (lineage, relations) in lineages {
        writer.reset_text(lineage, |site| {
            Ok(searched(writer.db(), &mut plans, site)?
                .is_none_or(|relation| relations.contains(&relation)))
        })?;
    }
    Ok(())
}

/// Finds the relation that a text index covers, which its query scans first.
/// `site` is the part of the index's definition after the lineage. The
/// result is absent for an executable or a query that cannot be read.
fn searched(
    db: &Database,
    plans: &mut BTreeMap<[u8; 32], Option<ExecutablePlan>>,
    site: &[u8],
) -> Result<Option<RelationId>> {
    let Some((&hash, query)) = site.split_first_chunk() else {
        return Ok(None);
    };
    let plan = match plans.entry(hash) {
        Entry::Occupied(plan) => plan.into_mut(),
        Entry::Vacant(entry) => {
            let bytes: Option<Vec<u8>> = db
                .query(
                    "SELECT executable FROM plans WHERE hash = ?",
                    [hash],
                    |row| row.get(0),
                )?
                .pop();
            entry.insert(bytes.and_then(|bytes| decode_executable(&bytes).ok()))
        }
    };
    let scan = plan.as_ref().and_then(|plan| {
        let id = QueryId(u32::from_le_bytes(*query.first_chunk()?));
        plan.queries.get(&id)?.nodes.first()
    });
    Ok(scan.and_then(|node| match node.operator {
        Operator::Scan { relation } => Some(relation),
        _ => None,
    }))
}

/// Loads the relation catalog entry shared by row writes and index maintenance.
pub(super) fn load_schema(db: &Database, relation: RelationKey) -> Result<Schema> {
    let mut schemas = db.query(
        "SELECT schema FROM relation_schema WHERE lineage = ? AND relation = ?",
        params![relation.lineage.0, relation.relation.0],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    let bytes = schemas.pop().ok_or(Error::Format(
        "Relation is absent from the installed catalog",
    ))?;
    rmp_serde::from_slice(&bytes).map_err(|_| Error::Format("Invalid catalog bytes"))
}

pub(super) fn read_positions(db: &Database) -> Result<(SpacePositions, i64)> {
    let positions = SpacePositions {
        generation: meta(db, "generation")?,
        batch: head_batch(db)?,
        space_position: meta(db, "space_position")?,
        partition_positions: db
            .query("SELECT part, position FROM partitions", [], |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, u64>(1)?))
            })?
            .into_iter()
            .collect(),
    };
    sql_position(positions.space_position)?;
    if positions.partition_positions.contains_key(&0) {
        return Err(Error::Format(
            "Space partition position belongs in metadata",
        ));
    }
    let coarse_time_ms = if positions.batch > 0 {
        let mut header = read_batch_header(db, positions.batch)?;
        let complete_head = meta(db, "complete_log_positions")?;
        let logged_space = header.partition_positions.remove(&0);
        let matches = if complete_head == positions.batch {
            logged_space == Some(positions.space_position)
                && header.partition_positions == positions.partition_positions
        } else {
            logged_space.is_none_or(|position| position == positions.space_position)
                && complete_head < positions.batch
                && check_legacy_head(db, &positions, header.partition_positions)?
        };
        // A restore may raise the generation before it writes another batch.
        if header.generation > positions.generation
            || header.space_position != positions.space_position
            || !matches
        {
            return Err(Error::Format(
                "Head batch record disagrees with durable positions",
            ));
        }
        header.coarse_time_ms
    } else {
        0
    };
    Ok((positions, coarse_time_ms))
}

/// Recovers the last logged position of every partition from sparse headers.
/// Saves the verified result alongside its head batch for subsequent wakes.
fn check_legacy_head(
    db: &Database,
    positions: &SpacePositions,
    head_partitions: BTreeMap<u32, u64>,
) -> Result<bool> {
    type LegacyHead = (u64, BTreeMap<u32, u64>);
    let mut saved = db.query(
        "SELECT v FROM meta WHERE k = 'legacy_head_positions'",
        [],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    let saved: Option<LegacyHead> = saved
        .pop()
        .map(|bytes| {
            rmp_serde::from_slice(&bytes)
                .map_err(|_| Error::Format("Invalid legacy head positions"))
        })
        .transpose()?;
    let (recovered, needs_save) = match saved {
        Some((batch, recovered)) if batch == positions.batch => (recovered, false),
        _ => {
            let mut recovered = head_partitions.clone();
            for batch in (1..positions.batch).rev() {
                for (part, position) in read_batch_header(db, batch)?.partition_positions {
                    if part != 0 {
                        recovered.entry(part).or_insert(position);
                    }
                }
            }
            (recovered, true)
        }
    };
    // A partition allocated at zero has no log record until its first write.
    let advanced = positions
        .partition_positions
        .iter()
        .filter(|(_, position)| **position != 0);
    if recovered.iter().ne(advanced)
        || head_partitions
            .iter()
            .any(|(part, position)| recovered.get(part) != Some(position))
    {
        return Ok(false);
    }
    if needs_save {
        let bytes = rmp_serde::to_vec(&(positions.batch, recovered))
            .map_err(|_| Error::Format("Cannot encode legacy head positions"))?;
        db.execute(
            "INSERT INTO meta VALUES ('legacy_head_positions', ?)
             ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            [bytes],
        )?;
    }
    Ok(true)
}

fn set_meta(db: &Database, key: &str, value: u64) -> Result<()> {
    db.execute(
        "INSERT INTO meta (k, v) VALUES (?, ?)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v WHERE v <> excluded.v",
        params![key, value.to_le_bytes()],
    )?;
    Ok(())
}

/// Binds the complete u64 ingress bit pattern to SQLite's signed integer key.
fn sql_ingress(ingress: u64) -> i64 {
    i64::from_le_bytes(ingress.to_le_bytes())
}

fn write_event(
    writer: &Writer<'_>,
    batch: i64,
    event: &LoggedEvent,
    retry_key: Option<&[u8]>,
) -> Result<()> {
    let outcome = event.outcome.encode()?;
    writer.write_op(|db| {
        let writes = db.execute(
            "INSERT INTO events (ingress, principal, target, retry_key, batch, outcome)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(ingress) DO UPDATE SET batch = excluded.batch, outcome = excluded.outcome
             WHERE events.outcome IS NULL AND events.principal = excluded.principal
                   AND events.target = excluded.target AND events.retry_key IS excluded.retry_key",
            params![
                sql_ingress(event.ingress),
                event.principal,
                event.target,
                retry_key,
                batch,
                outcome
            ],
        )?;
        if writes != 1 {
            return Err(Error::Format(
                "Ingress is already committed or belongs to a different event",
            ));
        }
        Ok(())
    })
}

fn write_firings(writer: &Writer<'_>, batch: i64, firings: &[RuleFiring]) -> Result<()> {
    writer.write_op(|db| {
        for firing in firings {
            db.execute(
                "INSERT INTO events (ingress, principal, target, batch) VALUES (?, ?, ?, ?)",
                params![
                    sql_ingress(firing.ingress),
                    firing.principal,
                    firing.target,
                    batch
                ],
            )?;
        }
        Ok(())
    })
}

fn write_outbox(writer: &Writer<'_>, batch: i64, entries: &[OutboxEntry]) -> Result<()> {
    writer.write_op(|db| {
        for entry in entries {
            let digest: [u8; 32] = Sha256::digest(&entry.payload).into();
            db.execute(
                "INSERT INTO outbox (idempotency_key, batch, sink, payload, digest, label,
                                     principal, expires_at_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    entry.idempotency_key,
                    batch,
                    entry.sink,
                    entry.payload,
                    digest,
                    entry.label,
                    entry.principal,
                    entry.expires_at_ms
                ],
            )?;
        }
        Ok(())
    })
}

#[test]
fn one_head_read_checks_the_epoch_and_each_position() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fence");
    let mut store = Store::open(&path)?;
    let (epoch, positions, _) = claim_epoch(&mut store)?;
    store.take_work();
    assert!(holds_head(&store.db(), epoch, &positions)?);
    assert_eq!(store.take_work().rows_read, 1);
    assert_eq!(
        last_batch(&store.db())?,
        (positions.generation, positions.batch)
    );
    assert_eq!(store.take_work().rows_read, 1);
    let other = rusqlite::Connection::open(&path)?;
    for (key, value) in [
        ("writer_epoch", epoch),
        ("generation", positions.generation),
        ("space_position", positions.space_position),
        ("batch", positions.batch),
    ] {
        let change = |value: u64| {
            other.execute(
                "INSERT OR REPLACE INTO meta VALUES (?,?)",
                params![key, value.to_le_bytes()],
            )
        };
        change(value + 1)?;
        assert!(!holds_head(&store.db(), epoch, &positions)?);
        let result = store.write(|w| verify_head(w.db(), epoch, &positions));
        match key {
            "writer_epoch" => assert!(matches!(result, Err(Error::Format("Stale writer epoch")))),
            _ => assert!(matches!(
                result,
                Err(Error::Format(
                    "Durable positions changed outside the sequencer"
                ))
            )),
        }
        change(value)?;
        assert!(holds_head(&store.db(), epoch, &positions)?);
    }
    Ok(())
}
