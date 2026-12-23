//! Exercises the real SQLite WAL format and the mandatory open-time checks.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use rusqlite::Connection;

use crate::{
    binding::{Error, FullSyncFailure, Store, with_failed_fullfsync},
    log::read_batch,
    park::{fault, lock::sidecar},
    schema::Value,
};

use std::collections::BTreeMap;

use super::{
    child_directory,
    fixture::{RELATION, admit, id, lifecycle, plan, row, submit, wake, wake_writer},
    io::{COMMIT_HEADER, Trace},
    kill_test_at,
};

fn committed_files(directory: &Path) -> (PathBuf, Vec<u8>, usize) {
    let path = directory.join("source.sqlite");
    let mut space = lifecycle(&path, 16);
    let open = wake(&mut space, &path).unwrap();
    open.install_plan(&plan()).unwrap();
    for batch in 1..=4 {
        let event = admit(open, &[batch]);
        assert_eq!(event.ingress, u64::from(batch));
        submit(open, vec![event], batch < 4, &[]).unwrap();
    }
    drop(space);
    let wal = fs::read(sidecar(&path, "-wal")).unwrap();
    let page_size = u32::from_be_bytes(wal[8..12].try_into().unwrap()) as usize;
    let frame_size = 24 + page_size;
    let frames = &wal[32..];
    assert_eq!(frames.len() % frame_size, 0);
    let commits = frames
        .chunks_exact(frame_size)
        .filter(|frame| frame[4..8] != [0; 4])
        .count();
    assert!(commits >= 4, "The fixture needs several commits in the WAL");
    (path, wal, frame_size)
}

fn copy_without_index(source: &Path, target: &Path, wal: &[u8]) {
    fs::copy(source, target).unwrap();
    let shm = sidecar(target, "-shm");
    if shm.exists() {
        fs::remove_file(shm).unwrap();
    }
    File::create(sidecar(target, "-wal"))
        .unwrap()
        .write_all(wal)
        .unwrap();
}

#[test]
fn cold_lease_recovers_the_wal_without_a_write_and_promotes_before_admission() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, _) = committed_files(directory.path());
    let target = directory.path().join("reserved%3F?#.sqlite");
    copy_without_index(&source, &target, &wal);
    // An abandoned index cannot be trusted after a crash.
    fs::write(sidecar(&target, "-shm"), [0x55; 32768]).unwrap();
    let mut space = lifecycle(&target, 16);
    let open = wake(&mut space, &target).unwrap();
    assert_eq!(open.durable().batch, 4);
    let (row, read) = open
        .read(|snapshot| snapshot.get(RELATION, &id(8)))
        .unwrap();
    assert_eq!(row.unwrap().fields[&1], Value::Int(8));
    assert_eq!(read.rows_decoded, 1);
    let work = open.take_work();
    assert_eq!(work.wal_validation_bytes, wal.len() as u64);
    for observed in [work, read] {
        assert_eq!(
            (
                observed.transactions,
                observed.bytes_written,
                observed.syncs
            ),
            (0, 0, 0)
        );
    }
    assert_eq!(fs::read(sidecar(&target, "-wal")).unwrap(), wal);
    let event = admit(open, b"promoted");
    assert!(event.ingress > 4);
    let claim = open.take_work();
    assert!(claim.syncs > 0);
    if cfg!(target_os = "macos") {
        assert!(claim.full_syncs > 0);
    }
    submit(open, vec![event], false, &[]).unwrap();
    assert_eq!(open.take_work().syncs, 1);
    drop(space);
    assert_eq!(
        wake(&mut lifecycle(&target, 16), &target)
            .unwrap()
            .durable()
            .batch,
        5
    );
}

#[test]
fn every_incomplete_last_frame_preserves_earlier_commits() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, frame) = committed_files(directory.path());
    let target = directory.path().join("each-offset.sqlite");
    let start = wal.len() - frame;
    for offset in 0..frame {
        copy_without_index(&source, &target, &wal[..start + offset]);
        // Use the same validated open as Store::open, with automatic
        // checkpoint-on-close disabled to keep thousands of copies cheap.
        let store = Store::open_locked(&target, Some(0), true)
            .unwrap_or_else(|error| panic!("Last-frame offset {offset}: {error}"));
        assert!(
            store.wal_bytes().unwrap() <= start as u64,
            "Offset {offset}"
        );
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                for batch in 1..=3 {
                    let record = read_batch(snapshot, 0, batch)?.unwrap();
                    assert_eq!(record.events[0].ingress, batch, "Offset {offset}");
                    for number in [batch * 2, batch * 2 + 1] {
                        let row = snapshot.get(RELATION, &id(number))?.unwrap();
                        assert_eq!(row.fields[&1], Value::Int(number as i64), "Offset {offset}");
                    }
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn rejects_both_salts_corrupted_in_the_commit_after_a_restart() {
    let directory = tempfile::tempdir().unwrap();
    let (source, before, frame) = committed_files(directory.path());
    let mut space = lifecycle(&source, 16);
    let open = wake(&mut space, &source).unwrap();
    let event = admit(open, b"after restart");
    let ingress = event.ingress;
    assert_eq!(
        submit(open, vec![event], false, &[]).unwrap().outcomes[0].0,
        ingress
    );
    drop(space);
    let wal = fs::read(sidecar(&source, "-wal")).unwrap();
    assert_ne!(&wal[16..24], &before[16..24], "The WAL must restart");
    assert_ne!(&wal[12..16], &[0; 4], "The test requires a restart cycle");
    let target = directory.path().join("restarted.sqlite");
    copy_without_index(&source, &target, &wal);
    let mut control = lifecycle(&target, 16);
    assert_eq!(wake(&mut control, &target).unwrap().durable().batch, 5);
    drop(control);

    let start = wal.len() - frame;
    assert_ne!(
        &wal[start + 4..start + 8],
        &[0; 4],
        "The last frame commits"
    );
    let mut corrupt = wal;
    let salt = u32::from_be_bytes(corrupt[16..20].try_into().unwrap()).wrapping_sub(1);
    corrupt[start + 8..start + 12].copy_from_slice(&salt.to_be_bytes());
    corrupt[start + 12] ^= 0x80;
    copy_without_index(&source, &target, &corrupt);
    let error = Store::open(&target).err().expect("Both salts are corrupt");
    assert!(matches!(error, Error::WalCorrupt { offset } if offset == start as u64));
    assert_eq!(fs::read(sidecar(&target, "-wal")).unwrap(), corrupt);
}

#[test]
fn complete_frame_corruption_is_rejected_before_sqlite_can_skip_it() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, frame) = committed_files(directory.path());
    let target = directory.path().join("corrupt.sqlite");
    for (start, within) in [(32, 24), (wal.len() - frame, 16), (wal.len() - frame, 12)] {
        let mut corrupt = wal.clone();
        corrupt[start + within] ^= 0x80;
        copy_without_index(&source, &target, &corrupt);
        let error = Store::open(&target)
            .err()
            .expect("Corruption should fail open");
        assert!(
            matches!(error, Error::WalCorrupt { offset } if offset == start as u64),
            "{error}"
        );
        assert_eq!(fs::read(sidecar(&target, "-wal")).unwrap(), corrupt);
    }
    copy_without_index(&source, &target, &wal);
    Store::open(&target).unwrap();
}

#[test]
fn open_rejects_head_positions_that_disagree_with_the_log() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, _) = committed_files(directory.path());
    for (index, sql) in [
        "UPDATE meta SET v = x'0100000000000000' WHERE k = 'batch'",
        "UPDATE meta SET v = x'0100000000000000' WHERE k = 'space_position'",
        "UPDATE partitions SET position = 100 WHERE part = 7",
        "INSERT INTO partitions VALUES (8, zeroblob(32), 1)",
        "DELETE FROM partitions WHERE part = 7",
        "DELETE FROM batch_log WHERE batch = 4",
    ]
    .into_iter()
    .enumerate()
    {
        let target = directory.path().join(format!("head-{index}.sqlite"));
        copy_without_index(&source, &target, &wal);
        let db = Connection::open(&target).unwrap();
        db.execute(sql, []).unwrap();
        drop(db);
        let error = Store::open(&target)
            .err()
            .expect("Inconsistent head should fail open");
        assert!(
            matches!(
                error,
                Error::Format(
                    "Batch log head differs from durable metadata"
                        | "Head batch record disagrees with durable positions"
                )
            ),
            "{error}"
        );
    }
}

#[test]
fn legacy_head_validates_partitions_untouched_by_the_last_batch() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, _) = committed_files(directory.path());
    let target = directory.path().join("legacy.sqlite");
    copy_without_index(&source, &target, &wal);
    let db = Connection::open(&target).unwrap();
    let transaction = db.unchecked_transaction().unwrap();
    transaction
        .execute("DELETE FROM meta WHERE k = 'complete_log_positions'", [])
        .unwrap();
    for batch in 1..=4 {
        let bytes: Vec<u8> = transaction
            .query_row(
                "SELECT record FROM batch_log WHERE batch = ?",
                [batch],
                |row| row.get(0),
            )
            .unwrap();
        let mut record = crate::log::BatchRecord::decode(&bytes).unwrap();
        if batch == 4 {
            assert_eq!(record.header.partition_positions.remove(&7), Some(3));
        }
        transaction
            .execute(
                "UPDATE batch_log SET record = ? WHERE batch = ?",
                rusqlite::params![record.encode().unwrap(), batch],
            )
            .unwrap();
    }
    transaction.commit().unwrap();
    db.execute("UPDATE partitions SET position = 100 WHERE part = 7", [])
        .unwrap();
    drop(db);
    let reject = || {
        let error = Store::open(&target)
            .err()
            .expect("The untouched partition is corrupt");
        assert!(
            matches!(
                error,
                Error::Format("Head batch record disagrees with durable positions")
            ),
            "{error}"
        );
    };
    reject();

    let db = Connection::open(&target).unwrap();
    db.execute("UPDATE partitions SET position = 3 WHERE part = 7", [])
        .unwrap();
    drop(db);
    let mut space = lifecycle(&target, 16);
    assert_eq!(
        wake(&mut space, &target)
            .unwrap()
            .durable()
            .partition_positions,
        BTreeMap::from([(7, 3)])
    );
    drop(space);

    let db = Connection::open(&target).unwrap();
    db.execute("UPDATE partitions SET position = 100 WHERE part = 7", [])
        .unwrap();
    drop(db);
    reject();
}

#[test]
fn torn_uncommitted_tail_and_zero_stop_marker_reopen_twice() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, size) = committed_files(directory.path());
    for (index, offset) in [0, 8, 24].into_iter().enumerate() {
        let target = directory.path().join(format!("tail-{index}"));
        let mut damaged = wal.clone();
        let mut frame = wal[32..32 + size].to_vec();
        frame[4..8].fill(0);
        if offset == 0 {
            frame[..4].fill(0);
        } else {
            frame[offset] ^= 0x80;
        }
        damaged.extend(frame);
        copy_without_index(&source, &target, &damaged);
        for _ in 0..2 {
            let mut space = lifecycle(&target, 16);
            assert_eq!(wake(&mut space, &target).unwrap().durable().batch, 4);
        }
    }
}

/// More bytes than the commits of these tests write.
const REFUSED_BYTES: u64 = 512 * 4096;

/// Commits row 1, then leaves the frames of a refused transaction in the WAL.
/// The connection keeps SQLite from starting the WAL over.
fn refuse_a_transaction(path: &Path) -> (Store, Connection) {
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
        .write(|writer| writer.upsert(RELATION, &row(1, 0)))
        .unwrap();
    let reader = Connection::open(path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema;")
        .unwrap();
    exceed_the_budget(&mut store);
    (store, reader)
}

/// Leaves the frames of a refused transaction in the log.
fn exceed_the_budget(store: &mut Store) {
    let refused = store.write(|writer| {
        for number in 1_000..13_000 {
            writer.upsert(RELATION, &row(number, 0))?;
        }
        Ok(())
    });
    assert!(matches!(refused, Err(Error::WalBudgetExceeded)));
    assert!(store.wal_bytes().unwrap() > REFUSED_BYTES);
}

/// Opens a connection as the server does for its own records.
fn other_connection(path: &Path) -> Connection {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
    let db = Connection::open_with_flags_and_vfs(path, flags, "cf_store_observed").unwrap();
    // SQLite opens the WAL for the first read.
    db.execute_batch("PRAGMA synchronous=FULL; SELECT count(*) FROM sqlite_schema;")
        .unwrap();
    db
}

#[test]
fn a_commit_removes_the_frames_of_a_refused_transaction() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("store.sqlite");
    let (mut store, _reader) = refuse_a_transaction(&path);
    store
        .write_batch(|writer| writer.upsert(RELATION, &row(2, 0)))
        .unwrap();
    assert!(store.wal_bytes().unwrap() < REFUSED_BYTES);

    let path = directory.path().join("other.sqlite");
    let (store, _reader) = refuse_a_transaction(&path);
    other_connection(&path)
        .execute_batch("CREATE TABLE other(value)")
        .unwrap();
    assert!(store.wal_bytes().unwrap() < REFUSED_BYTES);
}

#[test]
fn a_space_opens_after_a_kill_that_follows_a_refused_transaction() {
    let store = "crash_tests::wal::refused_transaction_child";
    let other = "crash_tests::wal::refused_transaction_other_child";
    for (child, point, old_frames, committed) in [
        (store, "before batch commit", true, false),
        (store, COMMIT_HEADER, false, false),
        (store, "during WAL sync", false, true),
        (other, COMMIT_HEADER, false, false),
    ] {
        let directory = tempfile::tempdir().unwrap();
        kill_test_at(child, directory.path(), point);
        let point = format!("{child}, {point}");
        let path = directory.path().join("space.sqlite");
        let wal = fs::metadata(sidecar(&path, "-wal")).unwrap().len();
        let mut store = Store::open(&path).unwrap_or_else(|error| panic!("{point}: {error}"));
        assert_eq!(wal > REFUSED_BYTES, old_frames, "{point}");
        assert!(store.wal_bytes().unwrap() < REFUSED_BYTES, "{point}");
        let has = |store: &Store, number| {
            let row = store.read(|snapshot| snapshot.get(RELATION, &id(number)));
            row.unwrap().is_some()
        };
        assert!(has(&store, 1), "{point}");
        assert_eq!(has(&store, 2), committed, "{point}");
        assert!(!has(&store, 1_000), "{point}");
        store
            .write(|writer| writer.upsert(RELATION, &row(3, 0)))
            .unwrap();
        drop(store);
        assert!(has(&Store::open(&path).unwrap(), 3), "{point}");
    }
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn refused_transaction_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let (mut store, _reader) = refuse_a_transaction(&directory.join("space.sqlite"));
    fault::arm();
    store
        .write_batch(|writer| writer.upsert(RELATION, &row(2, 0)))
        .unwrap();
    panic!("The commit was not killed");
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn refused_transaction_other_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let path = directory.join("space.sqlite");
    let _refused = refuse_a_transaction(&path);
    let other = other_connection(&path);
    fault::arm();
    let _io = Trace::writer(&other);
    other.execute_batch("CREATE TABLE other(value)").unwrap();
    panic!("The commit was not killed");
}

#[test]
fn zero_wal_magic_discards_the_unsynced_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty");
    drop(Store::open(&path).unwrap());
    fs::write(sidecar(&path, "-wal"), [0; 64]).unwrap();
    drop(Store::open(&path).unwrap());
    Store::open(&path).unwrap();
}

/// One space's files around the sync of its last commit, whose transaction
/// writes several frames.
struct LastCommit {
    source: PathBuf,
    wal: Vec<u8>,
    frame: usize,
    /// Where the last commit's frames start in the WAL.
    start: usize,
    /// The synced record while the last commit's sync is running.
    before: Vec<u8>,
    /// The synced record once that sync has returned.
    after: Vec<u8>,
}

impl LastCommit {
    fn new(directory: &Path) -> Self {
        let source = directory.join("source.sqlite");
        let mut space = lifecycle(&source, 16);
        let open = wake(&mut space, &source).unwrap();
        open.install_plan(&plan()).unwrap();
        for batch in 1..=2 {
            let event = admit(open, &[batch]);
            submit(open, vec![event], false, &[]).unwrap();
        }
        let event = admit(open, &[3]);
        let start = fs::metadata(sidecar(&source, "-wal")).unwrap().len() as usize;
        let before = fs::read(sidecar(&source, "-synced")).unwrap();
        submit(open, vec![event], false, &[]).unwrap();
        drop(space);
        let wal = fs::read(sidecar(&source, "-wal")).unwrap();
        let after = fs::read(sidecar(&source, "-synced")).unwrap();
        assert_ne!(before, after);
        let frame = 24 + u32::from_be_bytes(wal[8..12].try_into().unwrap()) as usize;
        let last = Self {
            source,
            wal,
            frame,
            start,
            before,
            after,
        };
        let frames = last.wal[start..].chunks_exact(frame);
        assert!(frames.remainder().is_empty());
        let commits: Vec<bool> = frames.map(|frame| frame[4..8] != [0; 4]).collect();
        assert!(commits.len() > 1, "The last commit needs several frames");
        assert_eq!(commits.iter().filter(|&&commit| commit).count(), 1);
        last
    }

    /// Each way that one frame of the last commit can be damaged.
    fn damaged(&self) -> Vec<(String, Vec<u8>)> {
        let mut logs = Vec::new();
        for start in (self.start..self.wal.len()).step_by(self.frame) {
            let end = start + self.frame;
            for (name, range) in [
                ("whole frame", start..end),
                ("frame header", start..start + 24),
                ("page number", start..start + 4),
                ("commit mark", start + 4..start + 8),
                ("payload", start + 24..end),
                (
                    "second half of the payload",
                    start + 24 + (self.frame - 24) / 2..end,
                ),
            ] {
                let mut wal = self.wal.clone();
                wal[range].fill(0);
                if wal != self.wal {
                    logs.push((format!("{name} at {start}"), wal));
                }
            }
        }
        logs
    }

    fn copy(&self, target: &Path, wal: &[u8], synced: Option<&[u8]>) {
        copy_without_index(&self.source, target, wal);
        let record = sidecar(target, "-synced");
        match synced {
            Some(synced) => fs::write(record, synced).unwrap(),
            None if record.exists() => fs::remove_file(record).unwrap(),
            None => {}
        }
    }

    /// Asserts that the open reports corruption and leaves the WAL alone.
    fn assert_refused(&self, target: &Path, name: &str) {
        let wal = fs::read(sidecar(target, "-wal")).unwrap();
        let error = Store::open(target).err().expect(name);
        assert!(matches!(error, Error::WalCorrupt { .. }), "{name}: {error}");
        assert_eq!(fs::read(sidecar(target, "-wal")).unwrap(), wal, "{name}");
    }
}

#[test]
fn a_torn_unsynced_commit_is_discarded_and_earlier_commits_stay_readable() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("torn.sqlite");
    for (name, wal) in last.damaged() {
        last.copy(&target, &wal, Some(&last.before));
        for _ in 0..2 {
            let mut space = lifecycle(&target, 16);
            let open = wake(&mut space, &target).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(open.durable().batch, 2, "{name}");
            open.read(|snapshot| {
                for batch in 1..=2 {
                    assert!(read_batch(snapshot, 0, batch)?.is_some(), "{name}");
                    let row = snapshot.get(RELATION, &id(batch * 2))?.unwrap();
                    assert_eq!(row.fields[&1], Value::Int(batch as i64 * 2), "{name}");
                }
                assert!(read_batch(snapshot, 0, 3)?.is_none(), "{name}");
                Ok(())
            })
            .unwrap();
        }
        let wal = fs::read(sidecar(&target, "-wal")).unwrap();
        assert_eq!(wal, last.wal[..last.start], "{name}");
    }

    // The next commit takes the discarded commit's place in the log.
    let mut space = lifecycle(&target, 16);
    let open = wake(&mut space, &target).unwrap();
    let event = admit(open, b"replacement");
    submit(open, vec![event], false, &[]).unwrap();
    drop(space);
    let mut space = lifecycle(&target, 16);
    assert_eq!(wake(&mut space, &target).unwrap().durable().batch, 3);
}

#[test]
fn damage_to_a_synced_last_commit_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("damaged.sqlite");
    for (name, wal) in last.damaged() {
        last.copy(&target, &wal, Some(&last.after));
        last.assert_refused(&target, &name);
    }
    for (name, len) in [
        ("missing commit", last.start),
        ("missing last frame", last.wal.len() - last.frame),
        ("incomplete last frame", last.wal.len() - 1),
        ("missing frames", 32),
    ] {
        last.copy(&target, &last.wal[..len], Some(&last.after));
        last.assert_refused(&target, name);
    }
    for len in [4, 32, 512, 4096] {
        let mut wal = last.wal.clone();
        wal[..len].fill(0);
        last.copy(&target, &wal, Some(&last.after));
        last.assert_refused(&target, &format!("first {len} bytes"));
    }
}

#[test]
fn damage_before_a_later_commit_is_refused_under_an_old_synced_record() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    // The reader keeps the WAL cycle open, so the wake's epoch commit follows
    // the last commit in the log.
    let parked = crate::binding::ParkedRead::open(&last.source).unwrap();
    let mut space = lifecycle(&last.source, 16);
    wake_writer(&mut space, &last.source).unwrap();
    drop((space, parked));
    let later = fs::read(sidecar(&last.source, "-wal")).unwrap();
    assert!(later.starts_with(&last.wal) && later.len() > last.wal.len());
    let target = directory.path().join("later.sqlite");
    for start in (last.start..last.wal.len()).step_by(last.frame) {
        let mut wal = later.clone();
        wal[start + last.frame / 2..start + last.frame].fill(0);
        last.copy(&target, &wal, Some(&last.before));
        last.assert_refused(&target, &format!("Frame at {start}"));

        let mut wal = later.clone();
        wal[start + 8..start + 16].fill(0xff);
        last.copy(&target, &wal, Some(&last.before));
        last.assert_refused(&target, &format!("Salts at {start}"));
    }
}

/// SQLite can fail to publish a commit whose sync returned. The caller sees an
/// error, and the next transaction takes the commit's place in the log.
#[test]
fn a_space_opens_after_a_recorded_commit_is_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("store.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
        .write(|writer| writer.upsert(RELATION, &row(1, 0)))
        .unwrap();
    // An open reader keeps the store from emptying a long log.
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema;")
        .unwrap();
    let copy = |name: &str| copied_rows(&path, name);
    with_failed_fullfsync(FullSyncFailure::Publication, || {
        store.write(|writer| writer.upsert(RELATION, &row(2, 0)))
    })
    .unwrap_err();
    assert_eq!(copy("unpublished"), [true, true]);

    exceed_the_budget(&mut store);
    assert_eq!(copy("replaced"), [true, false]);

    // The old frames are gone from the disk before a commit is written there.
    store.take_work();
    store
        .write_batch(|writer| writer.upsert(RELATION, &row(3, 0)))
        .unwrap();
    assert_eq!(store.take_work().syncs, 3, "Record, shorter log, commit");
    store
        .write(|writer| writer.upsert(RELATION, &row(4, 0)))
        .unwrap();
    assert_eq!(store.take_work().syncs, 1);
    assert_eq!(copy("committed"), [true, false]);
}

/// SQLite keeps the salts of a cycle whose first transaction failed.
#[test]
fn a_space_opens_after_the_first_commit_of_a_cycle_is_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("store.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
        .write(|writer| writer.upsert(RELATION, &row(1, 0)))
        .unwrap();
    other_connection(&path)
        .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            assert_eq!(row.get::<_, u32>(1)?, row.get::<_, u32>(2)?);
            Ok(())
        })
        .unwrap();
    let salts = || fs::read(sidecar(&path, "-wal")).unwrap()[16..24].to_vec();
    let checkpointed = salts();
    with_failed_fullfsync(FullSyncFailure::Publication, || {
        store.write(|writer| writer.upsert(RELATION, &row(2, 0)))
    })
    .unwrap_err();
    let failed = salts();
    assert_ne!(failed, checkpointed);
    assert_eq!(copied_rows(&path, "unpublished"), [true, true]);

    exceed_the_budget(&mut store);
    assert_eq!(salts(), failed);
    assert_eq!(copied_rows(&path, "replaced"), [true, false]);
}

/// Whether a copy of the space holds rows 1 and 2.
fn copied_rows(path: &Path, name: &str) -> [bool; 2] {
    let target = path.with_file_name(name);
    for suffix in ["", "-wal", "-synced"] {
        fs::copy(sidecar(path, suffix), sidecar(&target, suffix)).unwrap();
    }
    let store = Store::open(&target).unwrap_or_else(|error| panic!("{name}: {error}"));
    [1, 2].map(|number| {
        let row = store.read(|snapshot| snapshot.get(RELATION, &id(number)));
        row.unwrap().is_some()
    })
}

#[test]
fn every_connection_records_its_commits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("store.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    let recorded = || {
        let record = fs::read(sidecar(&path, "-synced")).unwrap();
        let wal = fs::metadata(sidecar(&path, "-wal")).unwrap().len();
        (u64::from_be_bytes(record[16..24].try_into().unwrap()), wal)
    };
    let (end, wal) = recorded();
    assert_eq!(end, wal);
    other_connection(&path)
        .execute_batch("CREATE TABLE other(value)")
        .unwrap();
    let (next, wal) = recorded();
    assert_eq!(next, wal);
    assert!(next > end);
}

#[test]
fn an_unreadable_synced_record_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("unreadable.sqlite");
    // Without a record, this damage reads as a corrupt log.
    let mut wal = last.wal.clone();
    *wal.last_mut().unwrap() ^= 1;
    last.copy(&target, &wal, None);
    // Reading a directory fails on every platform that keeps the record.
    fs::create_dir(sidecar(&target, "-synced")).unwrap();
    let error = Store::open(&target).err().unwrap();
    assert!(matches!(error, Error::Io(_)), "{error}");
}

#[test]
fn a_damaged_last_commit_is_refused_without_a_readable_synced_record() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("unrecorded.sqlite");
    let mut wal = last.wal.clone();
    let half = wal.len() - (last.frame - 24) / 2;
    wal[half..].fill(0);
    let mut flipped = last.before.clone();
    flipped[20] ^= 1;
    for (name, record) in [
        ("missing record", None),
        ("empty record", Some(&[][..])),
        ("short record", Some(&last.before[..31])),
        ("long record", Some(&[&last.before[..], &[0]].concat()[..])),
        ("zeroed record", Some(&[0; 32][..])),
        ("damaged record", Some(&flipped[..])),
    ] {
        last.copy(&target, &wal, record);
        last.assert_refused(&target, name);
        // The record is evidence about damage. An intact log needs none.
        last.copy(&target, &last.wal, record);
        let mut space = lifecycle(&target, 16);
        assert_eq!(wake_writer(&mut space, &target).unwrap().durable().batch, 3);
        drop(space);
        assert_ne!(
            fs::read(sidecar(&target, "-synced")).unwrap(),
            record.unwrap_or_default(),
            "{name}"
        );
    }
}

#[test]
fn a_torn_first_commit_of_a_new_wal_cycle_is_discarded() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    // The wake checkpoints the finished cycle and its epoch commit restarts
    // the WAL. The record of the finished cycle is the one on disk until then.
    let mut space = lifecycle(&last.source, 16);
    wake_writer(&mut space, &last.source).unwrap();
    drop(space);
    let restarted = fs::read(sidecar(&last.source, "-wal")).unwrap();
    assert_ne!(&restarted[16..24], &last.wal[16..24]);
    let target = directory.path().join("cycle.sqlite");
    let mut wal = restarted.clone();
    wal[32 + 24 + 100..].fill(0);
    last.copy(&target, &wal, Some(&last.after));
    let mut space = lifecycle(&target, 16);
    assert_eq!(wake(&mut space, &target).unwrap().durable().batch, 3);
    drop(space);
    assert_eq!(fs::read(sidecar(&target, "-wal")).unwrap(), restarted[..32]);

    // SQLite can choose unrelated salts after a header with no frames.
    let mut space = lifecycle(&target, 16);
    let open = wake_writer(&mut space, &target).unwrap();
    assert_eq!(open.durable().batch, 3);
    drop(space);
    let mut space = lifecycle(&target, 16);
    assert_eq!(wake(&mut space, &target).unwrap().durable().batch, 3);
}

/// A backup or a restore can bring together files from different moments.
#[test]
fn a_copied_space_opens_unless_its_log_is_older_than_its_record() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let backup = directory.path().join("backup.sqlite");
    last.copy(&backup, &last.wal, None);
    let mut space = lifecycle(&last.source, 16);
    let open = wake_writer(&mut space, &last.source).unwrap();
    let event = admit(open, b"next cycle");
    submit(open, vec![event], false, &[]).unwrap();
    drop(space);
    let next_wal = fs::read(sidecar(&last.source, "-wal")).unwrap();
    let next_record = fs::read(sidecar(&last.source, "-synced")).unwrap();
    assert_ne!(next_wal[16..24], last.wal[16..24], "The WAL must restart");
    assert_ne!(next_record[8..16], last.after[8..16]);

    let target = directory.path().join("copied.sqlite");
    for (name, database, wal, record, batch) in [
        ("older record", &backup, &last.wal, &last.before, 3),
        (
            "record of a later cycle",
            &backup,
            &last.wal,
            &next_record,
            3,
        ),
        (
            "record of an earlier cycle",
            &last.source,
            &next_wal,
            &last.after,
            4,
        ),
        ("empty log", &last.source, &Vec::new(), &last.after, 3),
    ] {
        last.copy(&target, wal, Some(record));
        fs::copy(database, &target).unwrap();
        for commits in 0..2 {
            let mut space = lifecycle(&target, 16);
            let open = wake_writer(&mut space, &target)
                .unwrap_or_else(|error| panic!("{name}, {commits} commits: {error}"));
            assert_eq!(open.durable().batch, batch + commits, "{name}");
            let event = admit(open, &commits.to_le_bytes());
            submit(open, vec![event], false, &[]).unwrap();
        }
    }

    // Removing the record accepts the older log.
    let older = &last.wal[..last.start];
    last.copy(&target, older, Some(&last.after));
    last.assert_refused(&target, "older log");
    last.copy(&target, older, None);
    let mut space = lifecycle(&target, 16);
    assert_eq!(wake(&mut space, &target).unwrap().durable().batch, 2);
}

#[test]
fn a_recovered_commit_is_recorded_before_a_writer_changes_the_log() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("recovered.sqlite");
    // The process stopped between the last commit's sync and its record.
    last.copy(&target, &last.wal, Some(&last.before));
    crate::park::synced::prepare(&target).unwrap();
    assert_eq!(fs::read(sidecar(&target, "-synced")).unwrap(), last.after);
}

#[test]
fn a_parked_read_ignores_a_torn_unsynced_commit() {
    let directory = tempfile::tempdir().unwrap();
    let last = LastCommit::new(directory.path());
    let target = directory.path().join("parked.sqlite");
    let mut wal = last.wal.clone();
    let half = wal.len() - (last.frame - 24) / 2;
    wal[half..].fill(0);
    last.copy(&target, &wal, Some(&last.before));
    // A parked read requires an existing WAL index, which SQLite rebuilds.
    drop(Connection::open_with_flags(
        &target,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ));
    fs::write(sidecar(&target, "-shm"), []).unwrap();
    let read = crate::binding::ParkedRead::open(&target).unwrap();
    assert_eq!(read.head().batch, 2);
    drop(read);
    assert_eq!(fs::read(sidecar(&target, "-wal")).unwrap(), wal);
    last.copy(&target, &wal, Some(&last.after));
    fs::write(sidecar(&target, "-shm"), []).unwrap();
    assert!(matches!(
        crate::binding::ParkedRead::open(&target),
        Err(Error::WalCorrupt { .. })
    ));
}
