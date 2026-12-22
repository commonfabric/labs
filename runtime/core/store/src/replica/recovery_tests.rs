//! A file that cannot be read is replaced, and its unsettled calls are kept
//! or their loss is reported.

use super::*;
use rusqlite::config::DbConfig;

const NOTICE: &[u8] = b"calls may be lost";

fn open_file(path: &Path) -> Result<Database> {
    Database::open_or_replace(path, [2; 32], [3; 32], 1 << 20, NOTICE)
}

/// A closed file with one window, one waiting call, one uncertain call and
/// one failure.
fn stored(dir: &tempfile::TempDir) -> Result<PathBuf> {
    let path = dir.path().join("outputs");
    let mut db = open_file(&path)?;
    db.write(Output {
        hold: [1; 32],
        space: [1; 32],
        generation: 1,
        position: 1,
        user_position: None,
        confirmed: 10,
        expires: 20,
        bytes: vec![7; 20_000],
    })?;
    db.enqueue([4; 32], 11, b"refused".to_vec())?;
    db.finish([4; 32], 12, true, b"report".to_vec())?;
    db.enqueue([5; 32], 11, b"sent".to_vec())?;
    let sent = db.calls()?.remove(0);
    db.sending(&sent, b"request".to_vec())?;
    db.enqueue_checked([6; 32], 12, &[[5; 32]], |_| Ok(b"waiting".to_vec()))?;
    Ok(path)
}

/// Overwrites the root page of a table.
fn damage(path: &Path, table: &str) -> Result<()> {
    use std::os::unix::fs::FileExt;
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let page: u64 = db.query_row(
        "SELECT rootpage FROM sqlite_schema WHERE name=?",
        [table],
        |r| r.get(0),
    )?;
    let size: u64 = db.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    drop(db);
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.write_all_at(&vec![0xff; size as usize], (page - 1) * size)?;
    Ok(())
}

fn assert_kept(db: &mut Database) -> Result<()> {
    let calls = db.calls()?;
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].event, calls[0].uncertain), ([5; 32], true));
    assert_eq!(calls[0].bytes, b"request");
    assert_eq!((calls[1].event, calls[1].uncertain), ([6; 32], false));
    assert_eq!(calls[1].bytes, b"waiting");
    assert_eq!(calls[1].after, [[5; 32]]);
    Ok(())
}

#[test]
fn a_damaged_window_costs_the_windows_and_no_call() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = stored(&dir)?;
    damage(&path, "held_output")?;
    assert!(Database::open(&path, [2; 32], [3; 32], 1 << 20).is_err());
    let mut db = open_file(&path)?;
    assert!(db.load([1; 32], 11)?.is_none());
    assert_kept(&mut db)?;
    assert_eq!(db.queue(None, 13)?.reports, [([4; 32], b"report".to_vec())]);
    drop(db);
    assert_kept(&mut open_file(&path)?)
}

#[test]
fn calls_that_cannot_be_read_leave_a_notice_until_it_is_dismissed() -> Result<()> {
    let lose: [fn(&Path) -> Result<()>; 2] = [
        |path| damage(path, "calls"),
        |path| Ok(std::fs::write(path, [7; 8192])?),
    ];
    for lose in lose {
        let dir = tempfile::tempdir()?;
        let path = stored(&dir)?;
        lose(&path)?;
        let mut db = open_file(&path)?;
        assert!(db.calls()?.is_empty());
        let reports = db.queue(None, 13)?.reports;
        let (event, _) = reports.iter().find(|(_, r)| r == NOTICE).unwrap();
        db.dismiss(*event)?;
        db.enqueue([8; 32], 14, b"next".to_vec())?;
        drop(db);
        let mut db = open_file(&path)?;
        assert_eq!(db.calls()?.len(), 1);
        assert!(!db.queue(None, 15)?.reports.iter().any(|(_, r)| r == NOTICE));
    }
    Ok(())
}

#[test]
fn a_format_of_another_build_is_replaced_and_its_calls_are_kept() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = stored(&dir)?;
    let db = Connection::open(&path)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, false)?;
    db.execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE meta SET format=2")?;
    drop(db);
    assert!(Database::open(&path, [2; 32], [3; 32], 1 << 20).is_err());
    let mut db = open_file(&path)?;
    assert!(db.load([1; 32], 11)?.is_none());
    assert_kept(&mut db)
}

#[test]
fn replacement_ends_the_authority_of_a_client_that_still_has_the_file_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = stored(&dir)?;
    let open = open_file(&path)?;
    assert!(open.active()?);
    damage(&path, "held_output")?;
    let mut replacement = open_file(&path)?;
    assert!(!open.active().unwrap_or(false));
    assert!(replacement.active()?);
    assert_kept(&mut replacement)
}

#[test]
fn a_file_that_this_reader_cannot_use_now_is_left_alone() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let path = stored(&dir)?;
    // Another key may open it later.
    assert!(Database::open_or_replace(&path, [2; 32], [9; 32], 1 << 20, NOTICE).is_err());
    // The device may allow writes later. SQLite gives its log the
    // permissions of the file.
    let mode = |mode| -> Result<()> {
        for file in std::fs::read_dir(dir.path())? {
            std::fs::set_permissions(file?.path(), std::fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    };
    mode(0o400)?;
    assert!(open_file(&path).is_err());
    mode(0o600)?;
    let mut db = open_file(&path)?;
    assert!(db.load([1; 32], 11)?.is_some());
    assert_kept(&mut db)
}
