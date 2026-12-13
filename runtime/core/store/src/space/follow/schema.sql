CREATE TABLE IF NOT EXISTS publications(
    lineage BLOB PRIMARY KEY, publisher BLOB NOT NULL, members_only INTEGER NOT NULL,
    deprecated INTEGER NOT NULL, number BLOB NOT NULL, plan BLOB NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS release_statements(
    sequence INTEGER PRIMARY KEY, lineage BLOB NOT NULL, recorded_at_ms INTEGER NOT NULL,
    release_number BLOB, retraction BLOB, statement BLOB NOT NULL,
    UNIQUE(lineage,release_number), UNIQUE(lineage,retraction)
);
CREATE INDEX IF NOT EXISTS publication_order ON release_statements(lineage,sequence);

-- Each follow change has a position independent of the rewindable batch log.
-- An upgrade stores its proof in upgrade_records at the same position.
CREATE TABLE IF NOT EXISTS follow_log(
    sequence INTEGER PRIMARY KEY, change BLOB
);
CREATE TABLE IF NOT EXISTS follows(
    follow_id BLOB PRIMARY KEY, lineage BLOB NOT NULL, source_space BLOB NOT NULL,
    publisher BLOB NOT NULL, owner BLOB NOT NULL, recorded_at_ms INTEGER NOT NULL,
    terms BLOB NOT NULL, installed_number BLOB NOT NULL CHECK(length(installed_number)=8),
    installed_digest BLOB, active INTEGER NOT NULL, replacement_applied INTEGER NOT NULL,
    sequence INTEGER NOT NULL UNIQUE
) WITHOUT ROWID;
CREATE UNIQUE INDEX IF NOT EXISTS active_follow ON follows(lineage) WHERE active=1;
CREATE TRIGGER IF NOT EXISTS follow_monotonic BEFORE UPDATE ON follows
WHEN NEW.installed_number < OLD.installed_number
  OR (NEW.installed_number = OLD.installed_number AND NEW.installed_digest IS NOT OLD.installed_digest)
  OR NEW.active > OLD.active OR NEW.replacement_applied < OLD.replacement_applied
BEGIN SELECT RAISE(ABORT,'Invalid follow transition'); END;
CREATE TABLE IF NOT EXISTS standing_follows(
    sequence INTEGER PRIMARY KEY, publisher BLOB, source_space BLOB,
    owner BLOB NOT NULL, recorded_at_ms INTEGER NOT NULL, terms BLOB NOT NULL,
    active INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS active_standing ON standing_follows(active) WHERE active=1;
CREATE TABLE IF NOT EXISTS upgrade_records(
    sequence INTEGER PRIMARY KEY, follow_id BLOB NOT NULL, number BLOB NOT NULL,
    statement BLOB NOT NULL, UNIQUE(follow_id,number)
);
