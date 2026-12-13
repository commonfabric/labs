//! The space ACL and its append-only restore journal (SPACE-9, LABEL-51).
//! Membership positions advance independently of reversible row history.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use rusqlite::{Connection, OpenFlags, params};

use crate::{
    binding::{Database, Error, Result, Store},
    events::PrincipalId,
    park::lock::sidecar,
};

/// The empty key names everyone. Every principal key has exactly 32 bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Subject {
    Principal(PrincipalId),
    Everyone,
}

impl Subject {
    fn key(&self) -> &[u8] {
        match self {
            Self::Principal(id) => &id.0,
            Self::Everyone => &[],
        }
    }

    fn decode(key: &[u8]) -> Result<Self> {
        match key {
            [] => Ok(Self::Everyone),
            _ => Ok(Self::Principal(PrincipalId(
                key.try_into()
                    .map_err(|_| Error::Format("Invalid member subject"))?,
            ))),
        }
    }
}

/// Durable codes in increasing order of authority (SPACE-10).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u8)]
pub enum Role {
    /// RULING-PENDING(SPACE-10). Admission as a sender requires `sender_role`.
    Sender = 0,
    Reader = 1,
    Writer = 2,
    Owner = 3,
}

impl Role {
    fn decode(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Sender),
            1 => Ok(Self::Reader),
            2 => Ok(Self::Writer),
            3 => Ok(Self::Owner),
            _ => Err(Error::Format("Invalid member role")),
        }
    }

    /// Admits subscriptions subject to the read labels.
    pub fn can_read(self) -> bool {
        self >= Self::Reader
    }

    /// Admits ordinary writes subject to their integrity checks.
    pub fn can_write(self) -> bool {
        self >= Self::Writer
    }

    /// Admits administration of the space.
    pub fn is_owner(self) -> bool {
        self == Self::Owner
    }
}

/// One subject's current entry and the position of its last change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Member {
    pub subject: Subject,
    pub role: Role,
    pub changed_at: u64,
}

/// All handles share the store's live relation. A lookup observes both entries
/// and the presence of an ACL under one lock.
#[derive(Clone, Default)]
pub struct Members(Arc<RwLock<Relation>>);

#[derive(Default)]
struct Relation {
    entries: HashMap<Subject, Member>,
    fenced: bool,
}

impl Members {
    /// Reads one entry without applying any authorization policy.
    pub fn get(&self, subject: Subject) -> Option<Member> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return None;
        }
        state.entries.get(&subject).copied()
    }

    /// Returns the two applicable entries, or `None` for an unpopulated space.
    pub fn entries(&self, principal: PrincipalId) -> Result<Option<(Option<Role>, Option<Role>)>> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return Err(Error::Format("Member relation unavailable"));
        }
        let entries = &state.entries;
        let lookup = |key| entries.get(&key).map(|m| m.role);
        Ok((!entries.is_empty()).then(|| {
            (
                lookup(Subject::Principal(principal)),
                lookup(Subject::Everyone),
            )
        }))
    }

    pub(crate) fn close(&self) {
        self.0.write().expect("member relation").fenced = true;
    }
}

#[derive(Debug, PartialEq)]
struct Change {
    position: u64,
    subject: Subject,
    role: Option<Role>,
}

impl Change {
    fn read(row: &rusqlite::Row<'_>) -> Result<Self> {
        Ok(Self {
            position: row.get(0)?,
            subject: Subject::decode(&row.get::<_, Vec<u8>>(1)?)?,
            role: row.get::<_, Option<u8>>(2)?.map(Role::decode).transpose()?,
        })
    }

    fn apply(&self, db: &Database) -> Result<()> {
        let key = self.subject.key();
        db.execute(
            "INSERT INTO member_changes VALUES (?,?,?)",
            params![self.position, key, self.role.map(|r| r as u8)],
        )?;
        if let Some(role) = self.role {
            db.execute(
                "INSERT INTO members VALUES (?,?,?) ON CONFLICT(subject)
                DO UPDATE SET role=excluded.role,changed_at=excluded.changed_at",
                params![key, role as u8, self.position],
            )?;
        } else {
            db.execute("DELETE FROM members WHERE subject=?", [key])?;
        }
        Ok(())
    }

    fn append(&self, journal: &Connection) -> Result<()> {
        journal.execute(
            "INSERT INTO changes VALUES (?,?,?)",
            params![
                self.position,
                self.subject.key(),
                self.role.map(|r| r as u8)
            ],
        )?;
        Ok(())
    }
}

impl Store {
    /// Returns a shared view of this space's current member relation.
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// Changes one subject at the next monotone position. A removal has no role.
    pub fn set_member(&mut self, subject: Subject, role: Option<Role>) -> Result<()> {
        if subject == Subject::Everyone && role == Some(Role::Owner) {
            return Err(Error::Format("Everyone cannot own a space"));
        }
        let members = self.members.clone();
        let mut state = members.0.write().expect("member relation");
        if state.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let entries = &state.entries;
        if entries.get(&subject).map(|m| m.role) == role {
            return Ok(());
        }
        if role != Some(Role::Owner)
            && !entries
                .values()
                .any(|m| m.subject != subject && m.role == Role::Owner)
        {
            return Err(Error::Format("A space must retain an owner"));
        }
        let head = self.member_head()?;
        let journal = self.member_journal(head == 0)?;
        let position = head + 1;
        let change = Change {
            position,
            subject,
            role,
        };
        // Until both syncs complete, an indeterminate commit or a journal
        // failure forces a reopen before any further read or write (SERVER-48).
        state.fenced = true;
        self.write(|w| w.write_op(|db| change.apply(db)))?;
        change.append(&journal)?;
        state.fenced = false;
        let entries = &mut state.entries;
        match role {
            Some(role) => {
                entries.insert(
                    subject,
                    Member {
                        subject,
                        role,
                        changed_at: position,
                    },
                );
            }
            None => {
                entries.remove(&subject);
            }
        }
        Ok(())
    }

    fn member_head(&self) -> Result<u64> {
        Ok(self.db().query(
            "SELECT coalesce(max(position),0) FROM member_changes",
            [],
            |row| row.get(0),
        )?[0])
    }

    fn member_journal(&self, create: bool) -> Result<Connection> {
        let path = sidecar(self.path(), ".members");
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let journal = Connection::open_with_flags(path, flags)?;
        journal.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
        let id = self.db().identity()?.instance_id;
        if create {
            journal.execute_batch(
                "CREATE TABLE IF NOT EXISTS origin(
                    singleton INTEGER PRIMARY KEY CHECK(singleton=1), id BLOB NOT NULL);
                 CREATE TABLE IF NOT EXISTS changes(
                    position INTEGER PRIMARY KEY, subject BLOB NOT NULL, role INTEGER);",
            )?;
            journal.execute("INSERT OR IGNORE INTO origin VALUES(1,?)", [id])?;
        }
        let origin = journal.query_row("SELECT id FROM origin WHERE singleton=1", [], |r| {
            r.get::<_, [u8; 32]>(0)
        })?;
        if origin != id {
            return Err(Error::Format("Member journal belongs to another space"));
        }
        Ok(journal)
    }

    /// The two logs share a prefix. Only the final space write can be
    /// missing from the journal after an interrupted second sync.
    pub(crate) fn open_members(&mut self) -> Result<()> {
        let head = self.member_head()?;
        if head == 0 && !sidecar(self.path(), ".members").try_exists()? {
            return Ok(());
        }
        let journal = self.member_journal(head == 0)?;
        let mut statement =
            journal.prepare("SELECT position,subject,role FROM changes ORDER BY position")?;
        let mut rows = statement.query([])?;
        let mut next = 1;
        let mut pending = None;
        self.db().scan(
            "SELECT position,subject,role FROM member_changes ORDER BY position",
            [],
            |row| {
                let change = Change::read(row)?;
                if change.position != next {
                    return Err(Error::Format("Missing member change"));
                }
                match rows.next()? {
                    Some(prior) if Change::read(prior)? == change => {}
                    None if next == head => pending = Some(change),
                    _ => return Err(Error::Format("Inconsistent member journal")),
                }
                next += 1;
                Ok(true)
            },
        )?;
        if let Some(change) = pending {
            change.append(&journal)?;
        } else {
            // A restored file can lack an arbitrary suffix of the journal.
            while let Some(row) = rows.next()? {
                let change = Change::read(row)?;
                if change.position != next {
                    return Err(Error::Format("Missing member change"));
                }
                self.write(|w| w.write_op(|db| change.apply(db)))?;
                next += 1;
            }
        }
        let mut state = self.members.0.write().expect("member relation");
        for (key, code, changed_at) in
            self.db()
                .query("SELECT subject,role,changed_at FROM members", [], |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?, r.get(2)?))
                })?
        {
            let subject = Subject::decode(&key)?;
            state.entries.insert(
                subject,
                Member {
                    subject,
                    role: Role::decode(code)?,
                    changed_at,
                },
            );
        }
        if next > 1
            && !state
                .entries
                .values()
                .any(|m| m.role.is_owner() && matches!(m.subject, Subject::Principal(_)))
        {
            return Err(Error::Format("Missing space owner"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_changes_preserve_the_owner_and_position() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        let founder = Subject::Principal(PrincipalId([0; 32]));
        store.set_member(founder, Some(Role::Owner)).unwrap();
        assert!(
            store
                .set_member(Subject::Everyone, Some(Role::Owner))
                .is_err()
        );
        assert!(store.set_member(founder, Some(Role::Writer)).is_err());
        assert!(store.set_member(founder, None).is_err());
        assert_eq!(store.members().get(Subject::Everyone), None);
        assert_eq!(store.members().get(founder).unwrap().role, Role::Owner);
        assert_eq!(store.member_head().unwrap(), 1);
        let db = Connection::open(store.path()).unwrap();
        assert!(
            db.execute("INSERT INTO members VALUES(x'',3,2)", [])
                .is_err()
        );
    }

    #[test]
    fn opening_repairs_a_crash_between_the_space_and_journal_syncs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let mut store = Store::open(&path).unwrap();
        let founder = Subject::Principal(PrincipalId([1; 32]));
        store.set_member(founder, Some(Role::Owner)).unwrap();
        let pending = Change {
            position: 2,
            subject: Subject::Everyone,
            role: Some(Role::Reader),
        };
        store.write(|w| w.write_op(|db| pending.apply(db))).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.members().get(Subject::Everyone).unwrap().role,
            Role::Reader
        );
        let journal = store.member_journal(false).unwrap();
        assert_eq!(
            journal
                .query_row("SELECT count(*) FROM changes", [], |r| r.get::<_, u64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn failed_journal_sync_fences_access_and_retries_until_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let mut store = Store::open(&path).unwrap();
        let principal = PrincipalId([1; 32]);
        store
            .set_member(Subject::Principal(principal), Some(Role::Owner))
            .unwrap();
        let journal = store.member_journal(false).unwrap();
        journal
            .execute_batch(
                "CREATE TRIGGER fail BEFORE INSERT ON changes
            BEGIN SELECT RAISE(ABORT,'sync failed'); END;",
            )
            .unwrap();
        assert!(
            store
                .set_member(Subject::Everyone, Some(Role::Reader))
                .is_err()
        );
        assert!(store.members().entries(principal).is_err());
        assert!(
            store
                .set_member(Subject::Everyone, Some(Role::Reader))
                .is_err()
        );
        journal.execute_batch("DROP TRIGGER fail").unwrap();
        drop(journal);
        drop(store);
        let store = Store::open(path).unwrap();
        assert_eq!(
            store.members().get(Subject::Everyone).unwrap().changed_at,
            2
        );
    }

    #[test]
    fn inconsistent_or_missing_journals_keep_a_populated_space_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let mut store = Store::open(&path).unwrap();
        store
            .set_member(Subject::Principal(PrincipalId([1; 32])), Some(Role::Owner))
            .unwrap();
        store
            .set_member(Subject::Everyone, Some(Role::Reader))
            .unwrap();
        let journal = store.member_journal(false).unwrap();
        store.park().unwrap();
        journal
            .execute("UPDATE changes SET role=2 WHERE position=1", [])
            .unwrap();
        assert!(Store::open(&path).is_err());
        drop(journal);
        std::fs::remove_file(sidecar(&path, ".members")).unwrap();
        assert!(Store::open(&path).is_err());
    }
}
