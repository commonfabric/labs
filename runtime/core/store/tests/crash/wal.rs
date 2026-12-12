//! Exercises the real SQLite WAL format and the mandatory open-time checks.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use rusqlite::Connection;

use crate::{
    binding::{Error, Store},
    log::read_batch,
    park::lock::sidecar,
    schema::Value,
};

use super::fixture::{RELATION, admit, id, lifecycle, plan, submit, wake};

fn committed_files(directory: &Path) -> (PathBuf, Vec<u8>, usize) {
    let path = directory.join("source.sqlite");
    let mut space = lifecycle(&path, 16);
    let open = wake(&mut space, &path).unwrap();
    open.install_plan(&plan()).unwrap();
    for batch in 1..=4 {
        let event = admit(open, &[batch]);
        assert_eq!(event.ingress, u64::from(batch));
        submit(open, vec![event], batch < 4, None).unwrap();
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
fn every_incomplete_last_frame_preserves_earlier_commits() {
    let directory = tempfile::tempdir().unwrap();
    let (source, wal, frame) = committed_files(directory.path());
    let target = directory.path().join("each-offset.sqlite");
    let start = wal.len() - frame;
    for offset in 1..frame {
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
