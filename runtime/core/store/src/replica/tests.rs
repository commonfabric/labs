//! Durable output windows retain whole generations and position pairs.

use super::*;

fn window(hold: u8, position: u64) -> Output {
    Output {
        hold: [hold; 32],
        space: [1; 32],
        generation: 1,
        position,
        user_position: Some(9),
        confirmed: 10,
        expires: 20,
        bytes: vec![hold; 8],
    }
}

#[test]
fn mixed_positions_and_old_writers_cannot_replace_a_newer_image() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 1000);
    let mut first = connect()?;
    let mut second = connect()?;
    first.write(window(1, 5))?;
    for (position, user_position) in [(4, Some(10)), (6, Some(7)), (6, None)] {
        second.write(Output {
            user_position,
            bytes: vec![2; 8],
            ..window(1, position)
        })?;
    }
    assert_eq!(first.load([1; 32], 11)?, Some((vec![1; 8], 20)));
    second.write(Output {
        generation: 2,
        ..window(2, 1)
    })?;
    first.write(window(1, 15))?;
    assert!(first.load([1; 32], 11)?.is_none());
    assert!(first.load([2; 32], 11)?.is_some());
    first.remove([3; 32], Some(([1; 32], 3)))?;
    assert!(second.load([2; 32], 11)?.is_none());
    first.clear()?;
    first.clear()?;
    let mut reopened = connect()?;
    reopened.write(window(3, 1))?;
    second.clear()?;
    assert!(second.write(window(4, 2)).is_err());
    assert_eq!(reopened.load([3; 32], 11)?, Some((vec![3; 8], 20)));
    Ok(())
}

#[test]
fn eviction_clock_regression_expiry_and_invalid_records_withdraw_whole_windows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut db = Database::open(&path, [2; 32], [3; 32], 72)?;
    db.write(window(1, 1))?;
    db.write(window(2, 1))?;
    assert!(db.load([1; 32], 12)?.is_some());
    db.write(Output {
        confirmed: 13,
        ..window(3, 1)
    })?;
    assert!(db.load([2; 32], 13)?.is_none());
    assert!(db.load([1; 32], 13)?.is_some());
    assert!(db.load([3; 32], 12)?.is_none());
    assert!(db.load([1; 32], 20)?.is_none());
    db.write(window(1, 1))?;
    db.db.execute("UPDATE held_output SET expires=30", [])?;
    assert!(db.load([1; 32], 15)?.is_none());
    db.write(window(1, 1))?;
    db.db.execute("UPDATE held_output SET record=X'00'", [])?;
    assert!(db.load([1; 32], 15)?.is_none());
    Ok(())
}

#[test]
fn preload_cannot_displace_an_existing_window_and_is_evicted_first() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut writer = Database::open(&path, [2; 32], [3; 32], 72)?;
    let mut reader = Database::open(&path, [2; 32], [3; 32], 72)?;
    writer.write(window(1, 1))?;
    assert!(!reader.preload(window(1, 2))?);
    assert!(reader.preload(window(2, 1))?);
    assert!(!reader.preload(window(3, 1))?);
    assert!(!reader.preload(Output {
        bytes: vec![4; 64],
        ..window(1, 2)
    })?);
    assert!(writer.load([3; 32], 11)?.is_none());
    writer.write(window(4, 2))?;
    assert!(reader.load([2; 32], 12)?.is_none());
    assert_eq!(reader.load([1; 32], 12)?, Some((vec![1; 8], 20)));
    assert!(reader.load([4; 32], 12)?.is_some());
    Ok(())
}

#[test]
fn a_mounted_hold_observes_replacement_with_the_same_position_and_deadline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 1000);
    let mut writer = connect()?;
    let mut reader = connect()?;
    writer.write(window(1, 3))?;
    let (_, first) = reader.load_versioned([1; 32], 11)?.unwrap();
    assert!(reader.contains(&first, 11)?);
    assert!(!reader.contains(&first, 9)?);
    assert!(!reader.contains(&first, 20)?);
    writer.write(Output {
        bytes: vec![2; 8],
        ..window(1, 3)
    })?;
    assert!(!reader.contains(&first, 11)?);
    let (_, next) = reader.load_versioned([1; 32], 11)?.unwrap();
    assert!(reader.contains(&next, 11)?);
    writer.remove([1; 32], None)?;
    assert!(!reader.contains(&next, 11)?);
    Ok(())
}

#[test]
fn withdrawn_positions_bar_another_writer_and_preload_until_a_strict_successor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 65536);
    let mut first = connect()?;
    let mut other = connect()?;
    let deny = |position, user_position| {
        Some(Withdrawal {
            space: [1; 32],
            generation: 1,
            position,
            user_position,
        })
    };
    // A denial can arrive before the other process commits its first image.
    first.withdraw([1; 32], deny(5, Some(9)))?;
    for (position, user_position) in [
        (4, Some(9)),
        (5, Some(9)),
        (4, Some(10)),
        (6, Some(8)),
        (6, None),
    ] {
        let candidate = || Output {
            user_position,
            ..window(1, position)
        };
        other.write(candidate())?;
        assert!(!other.preload(candidate())?);
        assert!(first.load([1; 32], 11)?.is_none());
    }
    assert!(other.preload(window(1, 6))?);
    first.withdraw([1; 32], deny(5, Some(9)))?;
    assert!(first.load([1; 32], 11)?.is_some());
    first.withdraw([1; 32], None)?;
    other.write(window(1, 6))?;
    assert!(first.load([1; 32], 11)?.is_none());
    let authorized = other.checkpoint()?;
    assert!(other.install_after(
        Output {
            user_position: Some(10),
            ..window(1, 6)
        },
        false,
        authorized
    )?);
    assert!(first.load([1; 32], 11)?.is_some());
    // Incomparable denials fence both axes, with no side effect on other keys.
    first.withdraw([1; 32], deny(7, Some(9)))?;
    assert!(!other.install_after(window(1, 8), false, authorized)?);
    other.write(window(2, 1))?;
    assert!(first.load([1; 32], 11)?.is_none());
    assert!(first.load([2; 32], 11)?.is_some());
    let mut reopened = connect()?;
    assert!(!reopened.install_after(window(1, 8), false, authorized)?);
    assert!(first.load([1; 32], 11)?.is_none());
    assert!(reopened.install_after(
        Output {
            generation: 2,
            ..window(1, 1)
        },
        false,
        authorized
    )?);
    first.withdraw([1; 32], deny(9, Some(10)))?;
    assert!(other.load([1; 32], 11)?.is_some());
    // A space-only hold has no user position to advance.
    reopened.withdraw(
        [3; 32],
        Some(Withdrawal {
            space: [1; 32],
            generation: 2,
            position: 1,
            user_position: None,
        }),
    )?;
    let space_only = |p| Output {
        generation: 2,
        user_position: None,
        ..window(3, p)
    };
    assert!(!other.preload(space_only(1))?);
    assert!(other.preload(space_only(2))?);
    Ok(())
}

#[test]
fn exhausting_withdrawal_metadata_retires_writers_but_preserves_queued_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 65536);
    let mut first = connect()?;
    let mut second = connect()?;
    first.write(window(1, 1))?;
    first.enqueue([4; 32], 10, vec![8])?;
    first.db.execute(
        "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<?)
        INSERT INTO withdrawals SELECT CAST(printf('%032d',n) AS BLOB),?,1,NULL FROM ids",
        params![MAX_WITHDRAWALS, [1u8; 32]],
    )?;
    assert!(first.withdraw([1; 32], None).is_err());
    assert!(!second.active()?);
    assert!(second.write(window(1, 9)).is_err());
    let mut reopened = connect()?;
    assert_eq!(reopened.calls()?[0].bytes, vec![8]);
    assert!(reopened.load([1; 32], 11)?.is_none());
    reopened.write(window(1, 1))?;
    assert!(reopened.load([1; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn unpositioned_refusals_require_a_fresh_opening_but_do_not_hide_a_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 65536);
    let mut first = connect()?;
    let mut second = connect()?;
    first.write(window(1, 1))?;
    let old = first.checkpoint()?;
    second.withdraw([2; 32], None)?;
    assert!(!first.install_after(window(2, 4), false, old)?);
    let between = first.checkpoint()?;
    second.withdraw([2; 32], None)?;
    let fresh = first.checkpoint()?;
    assert!(old < between && between < fresh);
    assert!(second.load([1; 32], 11)?.is_some());
    assert!(!first.install_after(
        Output {
            generation: 2,
            ..window(2, 1)
        },
        true,
        between
    )?);
    assert!(second.load([1; 32], 11)?.is_none());
    assert!(second.load([2; 32], 11)?.is_none());
    assert!(first.install_after(
        Output {
            generation: 2,
            ..window(2, 1)
        },
        true,
        fresh
    )?);
    assert!(second.load([2; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn failed_frame_rolls_back_replacements_and_refusal_fences_on_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 1000);
    let mut db = connect()?;
    db.write(window(1, 1))?;
    db.write(window(2, 1))?;
    let frame = || {
        vec![
            OutputChange::Install(
                Output {
                    bytes: vec![4; 8],
                    ..window(1, 2)
                },
                0,
            ),
            OutputChange::Withdraw([2; 32], None),
            OutputChange::Install(window(3, 2), 0),
        ]
    };
    db.db.execute_batch(
        "CREATE TEMP TRIGGER interrupt BEFORE INSERT ON held_output
        WHEN (SELECT count(*) FROM barriers) > 0
        BEGIN SELECT raise(ABORT,'interrupted'); END;",
    )?;
    assert!(db.publish_frame(frame()).is_err());
    drop(db);
    let mut db = connect()?;
    assert_eq!(db.checkpoint()?, 0);
    assert_eq!(db.load([1; 32], 11)?, Some((vec![1; 8], 20)));
    assert!(db.load([2; 32], 11)?.is_some());
    assert!(db.load([3; 32], 11)?.is_none());
    db.publish_frame(frame())?;
    let mut other = connect()?;
    assert_eq!(other.load([1; 32], 11)?, Some((vec![4; 8], 20)));
    assert!(other.load([2; 32], 11)?.is_none());
    assert!(other.load([3; 32], 11)?.is_some());
    assert!(!other.install_after(window(2, 3), false, 0)?);
    Ok(())
}

#[test]
fn eviction_uses_the_combined_size_after_the_last_removal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Database::open(&dir.path().join("outputs"), [2; 32], [3; 32], 72)?;
    db.write(window(1, 1))?;
    db.write(window(2, 1))?;
    db.publish_frame(vec![
        OutputChange::Install(window(3, 2), 0),
        OutputChange::Withdraw([2; 32], None),
    ])?;
    assert!(db.load([1; 32], 11)?.is_some());
    assert!(db.load([2; 32], 11)?.is_none());
    assert!(db.load([3; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn a_foreign_withdrawal_cannot_advance_another_space() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Database::open(&dir.path().join("outputs"), [2; 32], [3; 32], 1000)?;
    db.write(window(1, 1))?;
    db.withdraw(
        [2; 32],
        Some(Withdrawal {
            space: [9; 32],
            generation: 1,
            position: 3,
            user_position: Some(9),
        }),
    )?;
    db.publish_frame(vec![
        OutputChange::Install(
            Output {
                generation: 2,
                ..window(2, 2)
            },
            0,
        ),
        OutputChange::Install(window(3, 2), 0),
    ])?;
    assert!(db.load([1; 32], 11)?.is_some());
    assert!(db.load([2; 32], 11)?.is_none());
    assert!(db.load([3; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn a_foreign_deferred_output_cannot_advance_another_space() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Database::open(&dir.path().join("outputs"), [2; 32], [3; 32], 36)?;
    db.set_live_outputs(&[[1; 32], [2; 32]])?;
    db.write(window(1, 1))?;
    db.write(Output {
        space: [9; 32],
        ..window(2, 1)
    })?;
    assert!(!db.install_after(
        Output {
            generation: 2,
            ..window(2, 2)
        },
        false,
        0
    )?);
    assert!(db.load([1; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn a_busy_writer_cannot_cancel_retirement_of_a_shared_window() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 36);
    let mut source = connect()?;
    let mut peer = connect()?;
    source.write(window(1, 1))?;
    let source = std::sync::Mutex::new(source);
    let mut lock = Some(
        peer.db
            .transaction_with_behavior(TransactionBehavior::Immediate)?,
    );
    Database::retire_when_idle(&source, || {
        // Local sign-out must be able to acquire the connection during backoff.
        assert!(source.try_lock().unwrap().active().unwrap());
        // Force SQLite to report busy once, then let the peer finish.
        lock.take().unwrap().commit().unwrap();
    })?;
    assert!(lock.is_none());
    drop(lock);
    assert!(!peer.active()?);
    assert!(connect()?.load([1; 32], 11)?.is_none());
    Ok(())
}

#[test]
fn a_live_resume_can_skip_a_contended_database() -> Result<()> {
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut db = Database::open(&path, [2; 32], [3; 32], 36)?;
    db.write(window(1, 1))?;
    assert!(db.permit_lifetime(100)?);
    db.db.busy_timeout(Duration::from_secs(10))?;
    let mut writer = Database::open(&path, [2; 32], [3; 32], 36)?;
    let lock = writer
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (send, recv) = std::sync::mpsc::channel();
    let task = std::thread::spawn(move || {
        assert!(db.permit_lifetime(100).unwrap());
        let busy = db.try_resume([1; 32], 11).unwrap_err();
        send.send(busy).unwrap();
        db
    });
    let result = recv.recv_timeout(Duration::from_secs(3));
    drop(lock);
    let mut db = task.join().unwrap();
    assert_eq!(
        result?.downcast::<rusqlite::Error>()?.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy)
    );
    assert_eq!(
        db.db
            .query_row("PRAGMA busy_timeout", [], |r| r.get::<_, u64>(0))?,
        10000
    );
    assert!(db.try_resume([1; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn every_reader_must_close_before_eviction_but_withdrawal_is_immediate() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 72);
    let mut first = connect()?;
    let mut second = connect()?;
    let mut writer = connect()?;
    writer.write(window(1, 1))?;
    let (_, version) = first.load_mounted([1; 32], 10)?.unwrap();
    second.set_live_outputs(&[[1; 32]])?;
    first.set_live_outputs(&[])?;
    writer.write(window(2, 1))?;
    writer.write(window(3, 1))?;
    assert!(first.contains(&version, 11)?);
    assert!(writer.load([2; 32], 11)?.is_none());
    second.set_live_outputs(&[])?;
    writer.write(window(4, 1))?;
    assert!(!first.contains(&version, 11)?);
    let (_, live) = second.load_mounted([4; 32], 11)?.unwrap();
    writer.withdraw([4; 32], None)?;
    assert!(!second.contains(&live, 11)?);
    Ok(())
}

#[test]
fn a_replacement_too_large_to_keep_fences_only_its_positions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut active = Database::open(&path, [2; 32], [3; 32], 72)?;
    let mut writer = Database::open(&path, [2; 32], [3; 32], 72)?;
    active.set_live_outputs(&[[1; 32], [2; 32], [3; 32]])?;
    let checkpoint = writer.checkpoint()?;
    writer.write(window(1, 1))?;
    writer.publish_frame(vec![
        OutputChange::Install(
            Output {
                bytes: vec![9; 100],
                ..window(1, 2)
            },
            checkpoint,
        ),
        OutputChange::Install(window(2, 1), checkpoint),
    ])?;
    assert!(active.load([2; 32], 11)?.is_some());
    assert_eq!(writer.checkpoint()?, checkpoint);
    writer.install_after(window(1, 1), false, checkpoint)?;
    assert!(active.load([1; 32], 11)?.is_none());
    writer.install_after(window(1, 3), false, checkpoint)?;
    assert!(active.load([1; 32], 11)?.is_some());
    writer.write(window(3, 2))?;
    assert!(active.load([3; 32], 11)?.is_none());
    assert!(active.load([2; 32], 11)?.is_some());
    active.set_live_outputs(&[[1; 32], [3; 32]])?;
    writer.install_after(window(3, 1), false, checkpoint)?;
    assert!(active.load([3; 32], 11)?.is_none());
    writer.install_after(
        Output {
            confirmed: 9,
            ..window(3, 2)
        },
        false,
        checkpoint,
    )?;
    assert!(active.load([3; 32], 11)?.is_none());
    writer.install_after(
        Output {
            confirmed: 11,
            ..window(3, 2)
        },
        false,
        checkpoint,
    )?;
    assert!(active.load([3; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn a_new_window_can_fit_beside_a_live_one_when_a_replacement_cannot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Database::open(&dir.path().join("outputs"), [2; 32], [3; 32], 72)?;
    db.set_live_outputs(&[[1; 32], [2; 32], [3; 32]])?;
    db.write(window(1, 1))?;
    db.write(window(2, 1))?;
    db.publish_frame(vec![
        OutputChange::Install(
            Output {
                bytes: vec![9; 22],
                ..window(1, 2)
            },
            0,
        ),
        OutputChange::Install(window(3, 1), 0),
    ])?;
    assert!(db.load([1; 32], 11)?.is_none());
    assert!(db.load([2; 32], 11)?.is_some());
    assert!(db.load([3; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn many_deferred_windows_do_not_retire_a_live_reader() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Database::open(&dir.path().join("outputs"), [2; 32], [3; 32], 36)?;
    db.set_live_outputs(&[[1; 32], [2; 32]])?;
    let old = db.checkpoint()?;
    db.write(window(1, 1))?;
    db.db.execute(
        "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<?)
        INSERT INTO deferred_output SELECT CAST(printf('%032d',n) AS BLOB),?,1,NULL,10 FROM ids",
        params![MAX_DEFERRED, [1u8; 32]],
    )?;
    db.write(window(2, 1))?;
    let fresh = db.checkpoint()?;
    assert!(fresh > old);
    assert!(db.install_after(window(1, 2), false, old)?);
    assert!(db.load([1; 32], 11)?.is_some());
    db.set_live_outputs(&[[2; 32]])?;
    assert!(!db.install_after(window(2, 1), false, old)?);
    assert!(db.install_after(window(2, 1), false, fresh)?);
    assert!(db.load([2; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn a_policy_withdrawal_still_blocks_a_deferred_window_at_equal_positions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut active = Database::open(&path, [2; 32], [3; 32], 36)?;
    active.set_live_outputs(&[[1; 32], [2; 32]])?;
    active.write(window(1, 1))?;
    active.write(window(2, 1))?;
    assert!(active.load([2; 32], 11)?.is_none());
    active.withdraw(
        [2; 32],
        Some(Withdrawal {
            space: [1; 32],
            generation: 1,
            position: 1,
            user_position: Some(9),
        }),
    )?;
    drop(active);
    let mut reopened = Database::open(&path, [2; 32], [3; 32], 72)?;
    reopened.write(Output {
        confirmed: 12,
        ..window(2, 1)
    })?;
    assert!(reopened.load([2; 32], 13)?.is_none());
    reopened.write(Output {
        confirmed: 13,
        ..window(2, 2)
    })?;
    assert!(reopened.load([2; 32], 13)?.is_some());
    Ok(())
}

#[test]
fn an_expired_window_needs_new_capacity_when_reopened() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut active = Database::open(&path, [2; 32], [3; 32], 72)?;
    active.write(window(1, 1))?;
    active.write(Output {
        expires: 100,
        ..window(2, 1)
    })?;
    active.set_live_outputs(&[[1; 32], [2; 32]])?;
    let mut smaller = Database::open(&path, [2; 32], [3; 32], 36)?;
    smaller.write(Output {
        confirmed: 21,
        expires: 100,
        ..window(1, 2)
    })?;
    assert!(active.load([1; 32], 21)?.is_none());
    assert!(active.load([2; 32], 21)?.is_some());
    Ok(())
}

#[test]
fn a_disconnected_instance_cannot_keep_its_claim_after_slot_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 36);
    let mut writer = connect()?;
    let mut first = connect()?;
    first.set_live_outputs(&[[1; 32]])?;
    writer.write(window(1, 1))?;
    drop(first);
    let _replacement = connect()?;
    writer.write(window(2, 1))?;
    assert!(writer.load([2; 32], 11)?.is_some());
    Ok(())
}

#[test]
fn process_exit_releases_a_window_even_without_an_unmount() -> Result<()> {
    const CHILD: &str = "CF_REPLICA_WINDOW_CHILD";
    let connect = |path: &Path| Database::open(path, [2; 32], [3; 32], 36);
    if let Some(path) = std::env::var_os(CHILD) {
        let mut reader = connect(Path::new(&path))?;
        let mut sibling = connect(Path::new(&path))?;
        let (_, lease) = reader.load_mounted([1; 32], 11)?.unwrap();
        sibling.write(Output {
            confirmed: 12,
            ..window(2, 1)
        })?;
        assert!(reader.contains(&lease, 12)?);
        assert!(sibling.load([2; 32], 12)?.is_none());
        // Skip destructors so the surviving writer has to detect exit.
        std::process::exit(23);
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let mut writer = connect(&path)?;
    writer.write(window(1, 1))?;
    let status = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "replica::tests::process_exit_releases_a_window_even_without_an_unmount",
        ])
        .env(CHILD, &path)
        .status()?;
    assert_eq!(status.code(), Some(23));
    writer.write(Output {
        confirmed: 13,
        ..window(3, 1)
    })?;
    assert!(writer.load([1; 32], 13)?.is_none());
    assert!(writer.load([3; 32], 13)?.is_some());
    Ok(())
}

#[test]
fn expiry_and_sign_out_clear_claimed_windows_across_instances() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("outputs");
    let connect = || Database::open(&path, [2; 32], [3; 32], 72);
    let mut reader = connect()?;
    let mut writer = connect()?;
    writer.write(window(1, 1))?;
    let (_, lease) = reader.load_mounted([1; 32], 11)?.unwrap();
    assert!(writer.load([1; 32], 20)?.is_none());
    assert!(!reader.contains(&lease, 20)?);
    writer.write(window(2, 1))?;
    let (_, lease) = reader.load_mounted([2; 32], 11)?.unwrap();
    writer.clear()?;
    assert!(!reader.contains(&lease, 12)?);
    let mut fresh = connect()?;
    assert!(reader.set_live_outputs(&[[1; 32]]).is_err());
    fresh.write(window(1, 2))?;
    fresh.write(window(2, 2))?;
    fresh.write(window(3, 2))?;
    assert!(fresh.load([1; 32], 12)?.is_none());
    Ok(())
}

#[test]
fn server_description_keeps_original_lifetime_and_yields_space_to_outputs() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("replica");
    let connect = || Database::open(&file, [2; 32], [3; 32], 96);
    let mut db = connect()?;
    let mut other = connect()?;
    let save = |db: &mut Database, start| db.try_save_description(start, 30, vec![7; 40]);
    save(&mut db, 10)?;
    assert_eq!(other.load_description(9)?, None);
    assert_eq!(
        connect()?.load_description(29)?,
        Some((10, 30, vec![7; 40]))
    );
    let mut small = Database::open(&file, [2; 32], [3; 32], 1)?;
    small.try_save_description(9, 70, vec![6])?;
    assert!(db.load_description(29)?.is_some());
    assert_eq!(db.load_description(30)?, None);
    assert_eq!(db.load_description(29)?, None);
    other.try_save_description(9, 70, vec![6])?;
    assert_eq!(db.load_description(31)?, None);
    save(&mut db, 11)?;
    assert!(db.load_description(11)?.is_some());
    assert!(other.preload(window(2, 1))?);
    assert_eq!(db.load_description(12)?, None);
    save(&mut db, 12)?;
    assert_eq!(db.load_description(12)?, None);
    assert!(other.load([2; 32], 12)?.is_some());
    db.try_save_description(13, 30, vec![4])?;
    assert!(other.load_description(13)?.is_some());
    other.write(window(3, 1))?;
    assert_eq!(db.load_description(14)?, None);
    other.remove([3; 32], None)?;
    other.remove([2; 32], None)?;
    save(&mut db, 15)?;
    other
        .db
        .execute("UPDATE server_description SET expires=31", [])?;
    assert_eq!(db.load_description(15)?, None);
    save(&mut db, 16)?;
    other.try_save_description(17, 17, vec![])?;
    save(&mut db, 16)?;
    assert_eq!(db.load_description(18)?, None);
    save(&mut db, 19)?;
    other.retire()?;
    assert_eq!(db.load_description(19)?, None);
    let mut fresh = connect()?;
    assert!(save(&mut db, 20).is_err());
    save(&mut fresh, 21)?;
    assert!(fresh.load_description(21)?.is_some());
    fresh.clear()?;
    assert_eq!(connect()?.load_description(22)?, None);
    Ok(())
}

#[test]
fn plan_archives_are_bound_to_one_root_and_yield_to_window_storage() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("replica");
    let connect = || Database::open(&file, [2; 32], [3; 32], 96);
    let mut db = connect()?;
    let mut other = connect()?;
    let key = [1; 32];
    db.try_save_archive(key, vec![3; 40])?;
    assert_eq!(other.load_archive(key)?, Some(vec![3; 40]));
    db.db
        .execute("UPDATE plan_archive SET root=?", [[2u8; 32]])?;
    assert_eq!(other.load_archive([2; 32])?, None);
    db.try_save_archive(key, vec![3; 40])?;
    assert!(other.preload(window(2, 1))?);
    assert!(db.load_archive(key)?.is_none());
    db.try_save_archive(key, vec![3; 40])?;
    assert!(other.load_archive(key)?.is_none());
    assert!(other.load([2; 32], 12)?.is_some());
    other.remove([2; 32], None)?;
    db.try_save_archive(key, vec![3; 40])?;
    assert!(other.load_archive(key)?.is_some());
    other.retire()?;
    assert!(db.load_archive(key)?.is_none());
    assert!(db.try_save_archive(key, vec![3; 40]).is_err());
    assert!(connect()?.load_archive(key)?.is_none());
    Ok(())
}

#[test]
fn login_observer_survives_epoch_retirement_but_not_sign_out_and_immediate_reopen() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("replica");
    let open = || Database::open(&file, [2; 32], [3; 32], 65536);
    let mut first = open()?;
    let mut login = first.observe_login()?;
    let mut delayed = first.observe_login()?;
    assert!(login.present()?);
    let mut second = open()?;
    second.retire()?;
    let mut renewed = open()?;
    assert!(!first.active()?);
    assert!(login.present()?);
    let mut watcher = renewed.observe_login()?;
    let lock = renewed
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    assert!(watcher.present()?);
    drop(lock);
    second.clear()?;
    let mut next = open()?;
    let mut current = next.observe_login()?;
    assert!(!login.present()?);
    assert!(!watcher.present()?);
    assert!(!delayed.present()?);
    assert!(current.present()?);
    first.clear()?;
    assert!(current.present()?);
    next.clear()?;
    assert!(!current.present()?);
    Ok(())
}
