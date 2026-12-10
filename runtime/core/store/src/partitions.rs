//! SQLite row partitions. Session-scoped state cannot enter durable storage.

use commonfabric_core_ir::partition::Partition;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// A bound durable partition from the authenticated scope resolver.
#[derive(Clone, Copy)]
pub struct DurablePartition<'a> {
    space: &'a str,
    kind: i64,
    actor: &'a str,
}

/// A session partition cannot be used with the durable row store.
#[derive(Debug, Eq, PartialEq)]
pub struct SessionIsVolatile;

impl<'a> TryFrom<Partition<'a>> for DurablePartition<'a> {
    type Error = SessionIsVolatile;

    fn try_from(partition: Partition<'a>) -> Result<Self, Self::Error> {
        match partition {
            Partition::Space { space } => Ok(Self {
                space,
                kind: 0,
                actor: "",
            }),
            Partition::User { space, actor } => Ok(Self {
                space,
                kind: 1,
                actor,
            }),
            Partition::Session { .. } => Err(SessionIsVolatile),
        }
    }
}

/// Creates the per-scope row and revision tables.
pub fn install_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS crr_partition_revision (
            space TEXT NOT NULL, kind INTEGER NOT NULL CHECK(kind IN (0,1)),
            actor TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision >= 0),
            PRIMARY KEY(space,kind,actor),
            CHECK((kind=0 AND actor='') OR (kind=1 AND actor<>''))
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_partition_row (
            space TEXT NOT NULL, kind INTEGER NOT NULL CHECK(kind IN (0,1)), actor TEXT NOT NULL,
            relation TEXT NOT NULL, key TEXT NOT NULL, body BLOB NOT NULL,
            PRIMARY KEY(space,kind,actor,relation,key),
            FOREIGN KEY(space,kind,actor) REFERENCES crr_partition_revision(space,kind,actor)
        ) STRICT, WITHOUT ROWID;
    ",
    )
}

impl DurablePartition<'_> {
    /// Reads one row in this partition inside the caller's snapshot.
    pub fn get(
        &self,
        tx: &Transaction<'_>,
        relation: &str,
        key: &str,
    ) -> rusqlite::Result<Option<Vec<u8>>> {
        tx.query_row(
            "SELECT body FROM crr_partition_row WHERE space=? AND kind=? AND actor=? AND relation=? AND key=?",
            params![self.space,self.kind,self.actor,relation,key], |row| row.get(0),
        ).optional()
    }

    /// Returns the revision of this partition alone.
    pub fn revision(&self, tx: &Transaction<'_>) -> rusqlite::Result<i64> {
        Ok(tx
            .query_row(
                "SELECT revision FROM crr_partition_revision WHERE space=? AND kind=? AND actor=?",
                params![self.space, self.kind, self.actor],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Stores a row after the caller checks label authorization and returns its partition revision.
    pub fn put_authorized(
        &self,
        tx: &mut Transaction<'_>,
        relation: &str,
        key: &str,
        body: &[u8],
    ) -> rusqlite::Result<i64> {
        if self.get(tx, relation, key)?.as_deref() == Some(body) {
            return self.revision(tx);
        }
        // A single SQL savepoint protects the revision and row even if the
        // caller catches the error and continues its enclosing transaction.
        let savepoint = tx.savepoint_with_name("crr_partition_put")?;
        let revision = savepoint.query_row(
            "INSERT INTO crr_partition_revision VALUES(?,?,?,1)
             ON CONFLICT(space,kind,actor) DO UPDATE SET revision=revision+1 RETURNING revision",
            params![self.space, self.kind, self.actor],
            |row| row.get(0),
        )?;
        savepoint.execute(
            "INSERT INTO crr_partition_row VALUES(?,?,?,?,?,?)
             ON CONFLICT(space,kind,actor,relation,key) DO UPDATE SET body=excluded.body",
            params![self.space, self.kind, self.actor, relation, key, body],
        )?;
        savepoint.commit()?;
        Ok(revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::partition::{AuthenticatedScope, Scope};
    use std::fs;

    #[test]
    fn a_user_preference_survives_reopen_without_moving_a_session_draft() {
        let directory =
            std::env::temp_dir().join(format!("crr-partitions-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let scratch = Cleanup(directory);
        let database = scratch.0.join("partition.sqlite");
        let first = AuthenticatedScope::new("room", "ada", "ada-tab1");
        let second = AuthenticatedScope::new("room", "ada", "ada-tab2");
        let other = AuthenticatedScope::new("room", "bea", "bea-tab");
        let preference = DurablePartition::try_from(first.partition(Scope::User)).unwrap();
        let shared = DurablePartition::try_from(first.partition(Scope::Space)).unwrap();
        let stranger = DurablePartition::try_from(other.partition(Scope::User)).unwrap();
        assert!(matches!(
            DurablePartition::try_from(first.partition(Scope::Session)),
            Err(SessionIsVolatile)
        ));
        {
            let mut connection = Connection::open(&database).unwrap();
            install_schema(&connection).unwrap();
            let mut tx = connection.transaction().unwrap();
            assert_eq!(
                preference
                    .put_authorized(&mut tx, "settings", "theme", b"dark")
                    .unwrap(),
                1
            );
            assert_eq!(
                preference
                    .put_authorized(&mut tx, "settings", "theme", b"dark")
                    .unwrap(),
                1
            );
            assert_eq!(
                preference
                    .put_authorized(&mut tx, "settings", "theme", b"light")
                    .unwrap(),
                2
            );
            assert_eq!(
                shared
                    .put_authorized(&mut tx, "room", "topic", b"public")
                    .unwrap(),
                1
            );
            assert_eq!(stranger.revision(&tx).unwrap(), 0);
            tx.commit().unwrap();
        }
        let mut connection = Connection::open(&database).unwrap();
        let tx = connection.transaction().unwrap();
        let same_user = DurablePartition::try_from(second.partition(Scope::User)).unwrap();
        assert_eq!(
            same_user.get(&tx, "settings", "theme").unwrap(),
            Some(b"light".to_vec())
        );
        assert_eq!(same_user.revision(&tx).unwrap(), 2);
        assert_eq!(stranger.get(&tx, "settings", "theme").unwrap(), None);
        assert_eq!(stranger.revision(&tx).unwrap(), 0);
        let other_shared = DurablePartition::try_from(other.partition(Scope::Space)).unwrap();
        assert_eq!(
            other_shared.get(&tx, "room", "topic").unwrap(),
            Some(b"public".to_vec())
        );
        assert_eq!(other_shared.revision(&tx).unwrap(), 1);
    }
}
