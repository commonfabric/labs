//! Reads a store at one position while its writer goes on.

#![forbid(unsafe_code)]

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use rusqlite::{
    OpenFlags,
    hooks::{AuthAction, AuthContext, Authorization},
};

use super::{
    Database, Error, Reader, Result, Snapshot, Store, TextMerges, Work, next_unlogged,
    read_gate::{Held, ReadGate},
    unwanted,
};
use crate::image::Positions;

/// What a copy of a store could not do for the read that asked for it. The read
/// can have taken the refusal for something that is not there, so that its
/// result cannot be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refused {
    /// The read tried to change the space. It runs again where it can, and the
    /// read that writes has to be repaired.
    Write(String),
    /// The read needs something that the copy does not have.
    Missing(&'static str),
}

/// The first thing that a copy has refused. Its read ends then, because the
/// result cannot be used.
struct Refusal {
    first: Mutex<Option<Refused>>,
    ended: Arc<AtomicBool>,
}

impl Refusal {
    fn note(&self, refused: impl FnOnce() -> Refused) {
        let mut first = self.first.lock().expect("refusal");
        first.get_or_insert_with(refused);
        self.ended.store(true, Ordering::Relaxed);
    }
}

/// The copy of one store, shared by its connections and by what reads it.
#[derive(Clone)]
pub struct Copied(Arc<State>);

struct State {
    /// Connections that no reader uses now. They have the position of the copy.
    idle: Mutex<Vec<Database>>,
    refusal: Arc<Refusal>,
    positions: Positions,
    time: u64,
    /// Counts the copy as one read until its last connection has closed.
    held: Held,
}

impl Copied {
    /// The position that every connection of the copy has.
    pub fn positions(&self) -> &Positions {
        &self.0.positions
    }

    /// The second at which the copy was made. Its reads see what expires as it
    /// was then.
    pub fn time(&self) -> u64 {
        self.0.time
    }

    /// Notes that the copy cannot do something, and ends its read. The first
    /// note stays.
    pub fn refuse(&self, refused: Refused) {
        self.0.refusal.note(|| refused);
    }

    /// Whether the copy has refused anything.
    pub fn refused(&self) -> Option<Refused> {
        self.0.refusal.first.lock().expect("refusal").clone()
    }

    /// Runs `read`, and ends it with [`Error::ReadEnded`] when a commit needs the
    /// room in the log or the space closes.
    pub fn during<T>(&self, read: impl FnOnce() -> T) -> Result<T> {
        unwanted::read_until(&self.0.held.ended, read)
    }

    /// Makes the copy's reads end.
    pub fn end(&self) {
        self.0.held.ended.store(true, Ordering::Relaxed);
    }

    /// How many more readers the copy can give out now.
    fn spare(&self) -> usize {
        self.0.idle.lock().expect("idle connections").len()
    }

    fn reader(&self) -> Result<Reader> {
        let db = self.0.idle.lock().expect("idle connections").pop();
        let Some(db) = db else {
            self.refuse(Refused::Missing("a connection"));
            return Err(Error::Format("The copy has no connection left"));
        };
        let connection = Lent {
            connection: Some(db),
            copy: Some(self.clone()),
        };
        Ok(Reader::at(connection, self.time()))
    }

    pub(super) fn read_counted<T>(
        &self,
        store: &Store,
        query: impl FnOnce(&Snapshot<'_>) -> Result<T>,
    ) -> Result<(T, Work)> {
        store.db.request_work(|| {
            query(&Snapshot {
                combined: None,
                observe: None,
                db: &store.db,
                catalog: &store.catalog,
            })
        })
    }

    pub(super) fn refuse_write<T>(&self, what: &str) -> Result<T> {
        self.refuse(Refused::Write(what.into()));
        Err(Error::Format("A copy of a space is read-only"))
    }
}

/// The connection of a reader. One that belongs to a copy goes back to it.
pub(super) struct Lent {
    connection: Option<Database>,
    copy: Option<Copied>,
}

impl Lent {
    pub(super) fn own(connection: Database) -> Self {
        Self {
            connection: Some(connection),
            copy: None,
        }
    }
}

impl std::ops::Deref for Lent {
    type Target = Database;

    fn deref(&self) -> &Database {
        self.connection.as_ref().expect("open connection")
    }
}

impl std::ops::DerefMut for Lent {
    fn deref_mut(&mut self) -> &mut Database {
        self.connection.as_mut().expect("open connection")
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(copy) = self.copy.take() {
            let mut idle = copy.0.idle.lock().expect("idle connections");
            idle.extend(self.connection.take());
        }
    }
}

impl Database {
    /// Opens a connection at the store's position now, which stays there. The
    /// caller holds the writer.
    fn pin(store: &Store, refusal: &Arc<Refusal>) -> Result<(Self, Positions)> {
        let mut db = Self::open(&store.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.let_reads_end()?;
        // The snapshot begins with the first statement that reads, not here.
        db.batch("BEGIN DEFERRED")?;
        let positions = Snapshot {
            combined: None,
            observe: None,
            db: &db,
            catalog: &store.catalog,
        }
        .image_positions()?;
        db.only_reads(refusal.clone())?;
        Ok((db, positions))
    }

    /// Denies each statement that does more than read, and notes it.
    fn only_reads(&mut self, refusal: Arc<Refusal>) -> Result<()> {
        let strict = self.authorizing_read();
        Ok(self
            .db
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::Read { .. } | AuthAction::Select | AuthAction::Recursive => {
                    Authorization::Allow
                }
                AuthAction::Function { function_name }
                    if !function_name.eq_ignore_ascii_case("load_extension") =>
                {
                    Authorization::Allow
                }
                AuthAction::Pragma { .. } if !strict.load(Ordering::Relaxed) => {
                    Authorization::Allow
                }
                action => {
                    refusal.note(|| Refused::Write(format!("{action:?}")));
                    Authorization::Deny
                }
            }))?)
    }
}

impl Store {
    /// Makes a read-only copy that stays at this position, with `readers`
    /// connections besides its own. All of them are open when this returns, and
    /// the copy opens no other. The caller holds the writer.
    ///
    /// The copy has its own members, and its own gate, because the store's can
    /// wait for the very read that the copy is for. Dropping it closes nothing
    /// that belongs to the store.
    pub fn reading_copy(&self, time: u64, readers: usize) -> Result<(Self, Copied)> {
        if self.lock.is_none() {
            return Err(Error::Format("A copy requires a file-backed space"));
        }
        let held = self.readers.hold()?;
        let refusal = Arc::new(Refusal {
            first: Default::default(),
            ended: held.ended.clone(),
        });
        let (db, positions) = Database::pin(self, &refusal)?;
        let mut idle = Vec::with_capacity(readers);
        for _ in 0..readers {
            let (mut reader, position) = Database::pin(self, &refusal)?;
            // The copy loads its own image while the live store serves other requests.
            reader.blob_work = db.blob_work.clone();
            if position != positions {
                return Err(Error::Format("The store moved while it was copied"));
            }
            idle.push(reader);
        }
        let copied = Copied(Arc::new(State {
            idle: Mutex::new(idle),
            refusal,
            positions,
            time,
            held,
        }));
        let store = Self {
            members: self.members.frozen()?,
            db: Box::new(db),
            checkpointer: None,
            catalog: self.catalog.clone(),
            path: self.path.clone(),
            page_size: self.page_size,
            readers: Arc::<ReadGate>::default(),
            idle_reader: Default::default(),
            idle_projections: Default::default(),
            retry_limits: self.retry_limits.clone(),
            release_jobs: Default::default(),
            text_merges: TextMerges::default(),
            wal_budget_rollbacks: 0,
            unlogged: next_unlogged(),
            reference_publisher: None,
            lock: None,
            projection: true,
            copied: Some(copied.clone()),
        };
        Ok((store, copied))
    }

    /// The copy that this store is, if it is one.
    pub fn copied(&self) -> Option<&Copied> {
        self.copied.as_ref()
    }

    /// How many readers can be open at the same time for one load, which wants
    /// `wanted`. Only a copy of a store has a limit.
    pub fn readers_for(&self, wanted: usize) -> usize {
        self.copied
            .as_ref()
            .map_or(wanted, |copy| copy.spare().min(wanted))
    }

    pub(super) fn copied_reader(&self) -> Option<Result<Reader>> {
        self.copied.as_ref().map(Copied::reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events::PrincipalId,
        members::{Role, Subject},
    };

    const OWNER: PrincipalId = PrincipalId([1; 32]);
    const GUEST: PrincipalId = PrincipalId([2; 32]);

    fn put(store: &mut Store, value: u8) -> Result<()> {
        store.transact(|db, _| {
            db.execute("INSERT OR REPLACE INTO meta VALUES ('test', ?)", [[value]])?;
            Ok(())
        })
    }

    fn value(snapshot: &Snapshot<'_>) -> Result<Vec<u8>> {
        let sql = "SELECT v FROM meta WHERE k='test'";
        let values = snapshot
            .db()
            .query(sql, [], |row| row.get::<_, Vec<u8>>(0))?;
        Ok(values.concat())
    }

    fn opened() -> Result<(tempfile::TempDir, Store)> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("space"))?;
        store.set_member(Subject::Principal(OWNER), Some(Role::Owner))?;
        store.set_member(Subject::Principal(GUEST), Some(Role::Reader))?;
        put(&mut store, 1)?;
        Ok((dir, store))
    }

    #[test]
    fn every_connection_of_a_copy_keeps_its_position() -> Result<()> {
        let (_dir, mut store) = opened()?;
        let (copy, copied) = store.reading_copy(7, 2)?;
        put(&mut store, 2)?;
        store.set_member(Subject::Principal(GUEST), None)?;

        assert_eq!(copy.read(value)?, [1]);
        assert!(copy.members().me(GUEST).is_some());
        assert_eq!(copy.readers_for(4), 2);
        let mut readers = [copy.reader()?, copy.relation_reader()?];
        for reader in &mut readers {
            assert_eq!(reader.snapshot_time(), Some(7));
            assert_eq!(reader.read(value)?, [1]);
            assert!(reader.read(|s| s.me(GUEST))?.is_some());
        }
        // A nested read needs no further connection.
        assert_eq!(copy.read(|_| copy.read(value))?, [1]);
        assert_eq!(copied.refused(), None);

        assert!(store.members().me(GUEST).is_none());
        assert_eq!(store.read(value)?, [2]);
        Ok(())
    }

    #[test]
    fn the_copy_and_the_writer_count_their_own_blob_reads() -> Result<()> {
        let (_dir, store) = opened()?;
        let (copy, _) = store.reading_copy(0, 1)?;
        let reader = copy.reader()?;
        store.take_work();
        copy.take_work();
        store.db.blob_work.lock().unwrap().rows_read = 2;
        reader.db.blob_work.lock().unwrap().rows_read += 3;
        assert_eq!(copy.take_work().rows_read, 3);
        assert_eq!(store.take_work().rows_read, 2);
        Ok(())
    }

    #[test]
    fn a_connection_goes_back_to_its_copy() -> Result<()> {
        let (_dir, store) = opened()?;
        let (copy, copied) = store.reading_copy(0, 1)?;
        assert_eq!(copy.reader()?.read(value)?, [1]);
        let mut reader = copy.reader()?;
        assert_eq!(reader.read(value)?, [1]);
        assert_eq!(copied.refused(), None);
        assert!(copy.reader().is_err());
        assert_eq!(copied.refused(), Some(Refused::Missing("a connection")));
        // The read cannot use what it finds from here on.
        let ended = copied.during(|| ());
        assert!(matches!(ended, Err(Error::ReadEnded)));
        drop(reader);
        assert_eq!(copy.readers_for(4), 1);
        Ok(())
    }

    #[test]
    fn a_dropped_copy_leaves_the_store_open() -> Result<()> {
        let (_dir, mut store) = opened()?;
        drop(store.reading_copy(0, 2)?);
        assert!(!store.is_read());
        put(&mut store, 2)?;
        assert_eq!(store.read(value)?, [2]);
        assert!(store.members().me(OWNER).is_some());
        store.park()
    }

    #[test]
    fn a_copy_notes_what_it_refuses_to_write() -> Result<()> {
        let (_dir, store) = opened()?;
        let (mut copy, copied) = store.reading_copy(0, 1)?;
        assert!(put(&mut copy, 2).is_err());
        assert!(matches!(copied.refused(), Some(Refused::Write(_))));

        let (copy, copied) = store.reading_copy(0, 1)?;
        let written = copy.read(|s| s.db().query("DELETE FROM meta RETURNING k", [], |_| Ok(())));
        assert!(written.is_err());
        assert!(matches!(copied.refused(), Some(Refused::Write(_))));
        assert_eq!(store.read(value)?, [1]);
        Ok(())
    }

    #[test]
    #[cfg(feature = "test-support")]
    fn a_commit_that_needs_the_log_ends_a_copy() -> Result<()> {
        let (_dir, mut store) = opened()?;
        let (copy, copied) = store.reading_copy(0, 1)?;
        store
            .reader()?
            .set_checkpoint_timeout_for_test(std::time::Duration::ZERO);
        store.fill_wal_for_test(super::super::END_READS_PAGES)?;
        put(&mut store, 2)?;
        let ended = copied.during(|| copy.read(value));
        assert!(matches!(ended, Err(Error::ReadEnded)));
        assert!(store.is_read());
        drop((copy, copied));
        assert!(!store.is_read());
        put(&mut store, 3)
    }

    #[test]
    fn closing_the_space_ends_a_copy() -> Result<()> {
        let (_dir, store) = opened()?;
        let (copy, copied) = store.reading_copy(0, 1)?;
        drop(store);
        let ended = copied.during(|| copy.read(value));
        assert!(matches!(ended, Err(Error::ReadEnded)));
        Ok(())
    }
}
