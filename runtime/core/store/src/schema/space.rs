//! The tables that a space has beside those of its patterns.

#![forbid(unsafe_code)]

use super::plan::blobs;

pub(crate) const TEXT_TABLES: &str = r"
CREATE TABLE IF NOT EXISTS text_heads (field BLOB PRIMARY KEY, source BLOB NOT NULL,
    version INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS text_source ON text_heads(source);
CREATE TABLE IF NOT EXISTS text_ops (field BLOB NOT NULL, version INTEGER NOT NULL,
    batch INTEGER NOT NULL, op BLOB NOT NULL, PRIMARY KEY(field,version)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS text_retention ON text_ops(batch);
CREATE TABLE IF NOT EXISTS text_anchors (holder BLOB PRIMARY KEY, owner BLOB NOT NULL,
    target BLOB NOT NULL, source BLOB NOT NULL, offset INTEGER NOT NULL, anchor BLOB NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS text_positions ON text_anchors(target,offset);
CREATE INDEX IF NOT EXISTS anchor_owner ON text_anchors(owner);
CREATE INDEX IF NOT EXISTS anchor_source ON text_anchors(source);
";

pub(crate) const PLAN_HEADER_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS plans_header ON plans(substr(executable, 1, 79))";

pub(crate) const METADATA: &str = concat!(
    r"
CREATE TABLE IF NOT EXISTS file_refs (hash BLOB PRIMARY KEY, holds INTEGER NOT NULL CHECK(holds >= 0),
    removed INTEGER) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS file_claims (id BLOB PRIMARY KEY, holds INTEGER NOT NULL CHECK(holds>=0)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sender_rows (
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, row_id BLOB NOT NULL,
    principal BLOB NOT NULL, bytes INTEGER NOT NULL CHECK(bytes >= 0),
    PRIMARY KEY (lineage, relation, row_id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS partitions (part INTEGER PRIMARY KEY, principal BLOB NOT NULL,
    position INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS layouts (layout INTEGER PRIMARY KEY, relation TEXT NOT NULL,
    fields BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS events (ingress INTEGER PRIMARY KEY, principal BLOB NOT NULL,
    target BLOB NOT NULL, retry_key BLOB, batch INTEGER, outcome BLOB);
CREATE UNIQUE INDEX IF NOT EXISTS events_retry ON events (principal, target, retry_key)
    WHERE retry_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS events_dependency ON events (principal, retry_key) WHERE retry_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS completed_batch ON events (batch) WHERE outcome IS NOT NULL;
CREATE INDEX IF NOT EXISTS waiting_batch ON events (batch) WHERE outcome IS NULL;
CREATE TABLE IF NOT EXISTS retry_limits (batch INTEGER PRIMARY KEY, through_ms INTEGER,
    retired_ms INTEGER);
CREATE TABLE IF NOT EXISTS batch_log (batch INTEGER PRIMARY KEY, record BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS aggregate_defs (
    lineage BLOB NOT NULL, target INTEGER NOT NULL, source INTEGER NOT NULL,
    idx INTEGER NOT NULL, grouping INTEGER NOT NULL, summand INTEGER,
    PRIMARY KEY (lineage,target)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS derived_backfill (
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, plan BLOB NOT NULL,
    generation INTEGER NOT NULL, cursor BLOB NOT NULL,
    PRIMARY KEY (lineage, relation, plan, generation)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS change_index (relation INTEGER NOT NULL, idx INTEGER NOT NULL,
    part INTEGER NOT NULL, vis INTEGER NOT NULL, key BLOB NOT NULL, position INTEGER NOT NULL,
    id BLOB NOT NULL, op INTEGER NOT NULL, hashes BLOB,
    PRIMARY KEY (relation, idx, part, vis, key, position, id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS change_floors (part INTEGER PRIMARY KEY, position INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS change_cursor (relation INTEGER, idx INTEGER, part INTEGER,
    vis INTEGER, key BLOB, position INTEGER, id BLOB, floor INTEGER);
CREATE TABLE IF NOT EXISTS change_index_blobs (hash BLOB PRIMARY KEY,
    refs INTEGER NOT NULL CHECK(refs > 0)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS retiring_blobs (hash BLOB PRIMARY KEY,
    refs INTEGER NOT NULL CHECK(refs > 0)) WITHOUT ROWID;
",
    blobs!(),
    r"CREATE TABLE IF NOT EXISTS label_dict (id INTEGER PRIMARY KEY, class BLOB NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS label_atoms (id INTEGER PRIMARY KEY, atom BLOB NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS policies (id INTEGER PRIMARY KEY, policy BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS grants (id INTEGER PRIMARY KEY, record BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS member_changes (
    position INTEGER PRIMARY KEY, subject BLOB NOT NULL, role INTEGER);
CREATE TABLE IF NOT EXISTS plans (hash BLOB PRIMARY KEY, executable BLOB NOT NULL,
    bundle_hash BLOB, entry_path TEXT, compiler_version TEXT, export_name TEXT,
    debug_hash BLOB, has_files INTEGER) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS relation_schema (
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, schema BLOB NOT NULL,
    PRIMARY KEY (lineage, relation)) WITHOUT ROWID;
"
);

pub(crate) const LABEL_DEADLINES: &str = r"
CREATE TABLE IF NOT EXISTS label_deadlines (
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, row_id BLOB NOT NULL,
    class INTEGER NOT NULL, position INTEGER NOT NULL, binding BLOB NOT NULL,
    PRIMARY KEY (lineage, relation, row_id, class, position)) WITHOUT ROWID;
";

/// Upgrades the sequencer's base queue under the space writer lock.
/// A row needs a checked binding before it becomes eligible for dispatch.
pub(crate) fn install_outbox(db: &crate::binding::Database) -> crate::binding::Result<()> {
    if db
        .query(
            "SELECT 1 FROM pragma_table_xinfo('outbox') WHERE name='request_id'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        crate::outbox::ensure_queue(db)?;
        db.batch(crate::outbox::SCHEMA)?;
        db.batch(crate::outbox::EXTEND_QUEUE)?;
    }
    Ok(())
}
