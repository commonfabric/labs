//! Kills the sequencer at SQLite transaction boundaries and recovers the space.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    num::NonZeroU64,
    path::Path,
    process,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::events::{
    Admission, AdmissionConfig, EventAdmission, EventOutcome, EventTarget, PrincipalId,
};

use super::Store;

const CRASH_DIR: &str = "CF_STORE_EVENTS_CRASH_DIR";
const CRASH_POINT: &str = "CF_STORE_EVENTS_CRASH_POINT";
const CRASH_READY: &str = "At event admission crash point";
const PRINCIPAL: PrincipalId = PrincipalId([1; 32]);
const TARGET: EventTarget = EventTarget {
    instance: [2; 32],
    handler: 3,
    owning_row: None,
};

fn config() -> AdmissionConfig {
    AdmissionConfig {
        block_size: NonZeroU64::new(4).unwrap(),
        ..AdmissionConfig::default()
    }
}

fn submit(events: &mut EventAdmission<'_>, key: Option<&[u8]>) -> Admission {
    events
        .admit(PRINCIPAL, TARGET, key.map(<[u8]>::to_vec), 1000, 1000)
        .unwrap()
}

fn sql_bound(store: &Store) -> u64 {
    let bounds = store
        .db()
        .query("SELECT v FROM meta WHERE k = 'ingress_bound'", [], |row| {
            row.get::<_, [u8; 8]>(0)
        })
        .unwrap();
    bounds.first().copied().map_or(0, u64::from_le_bytes)
}

fn journal_bounds(path: &Path) -> Vec<u64> {
    let bytes = fs::read(path).unwrap();
    let (entries, tail) = bytes.as_chunks::<8>();
    assert!(tail.is_empty());
    entries.iter().copied().map(u64::from_le_bytes).collect()
}

#[test]
fn crash_recovery_skips_reserved_ids_and_recovers_only_committed_outcomes() {
    for (point, bound, journal_bound, committed) in [
        ("before-reservation", 0, 0, false),
        ("inside-reservation", 4, 4, false),
        ("before-journal", 4, 0, false),
        ("after-admission", 4, 4, false),
        ("inside-batch", 4, 4, false),
        ("before-acknowledgment", 4, 4, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        let backup = dir.path().join("backup.sqlite");
        let journal_path = dir.path().join("restore.journal");
        File::create(&journal_path).unwrap().sync_all().unwrap();
        if point == "inside-reservation" {
            Store::open(&path).unwrap().park().unwrap();
            fs::copy(&path, &backup).unwrap();
        }

        kill_child_at(dir.path(), point);

        let store = Store::open(&path).unwrap();
        assert_eq!(sql_bound(&store), bound, "{point}");
        let persisted = journal_bounds(&journal_path);
        let recovered = persisted.last().copied().unwrap_or(0);
        assert_eq!(recovered, journal_bound, "{point}");
        // Open the pre-reservation backup with the journal persisted by the child.
        let store = if point == "inside-reservation" {
            let restored = Store::open(&backup).unwrap();
            assert_eq!(sql_bound(&restored), 0);
            restored
        } else {
            store
        };
        let mut journal = OpenOptions::new().append(true).open(&journal_path).unwrap();
        let mut events = EventAdmission::open(store, config(), recovered, |bound| {
            journal.write_all(&bound.to_le_bytes())?;
            Ok(journal.sync_all()?)
        })
        .unwrap();
        assert_eq!(sql_bound(events.store()), bound, "{point}");

        let retry = submit(&mut events, Some(b"key"));
        let next = if committed {
            assert!(matches!(
                retry,
                Admission::Redelivery { ingress: 1, outcome } if outcome == b"committed"
            ));
            submit(&mut events, None)
        } else {
            retry
        };
        assert!(
            matches!(next, Admission::New(event) if event.ingress() == bound + 1),
            "{point}"
        );
        let expected = if bound == 0 { vec![4] } else { vec![4, 8] };
        assert_eq!(journal_bounds(&journal_path), expected, "{point}");
    }
}

/// Kills the child only once it has reached the selected crash point.
fn kill_child_at(dir: &Path, point: &str) {
    let mut child = process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "binding::event_crash_tests::events_crash_child",
            "--ignored",
        ])
        .env(CRASH_DIR, dir)
        .env(CRASH_POINT, point)
        .stdin(process::Stdio::piped())
        .stdout(process::Stdio::piped())
        .spawn()
        .unwrap();
    // `wait()` would close this pipe first. A killed child that is still
    // running would read the end of the file, and its commit would go through.
    let _control = child.stdin.take().unwrap();
    let reached = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .any(|line| line.unwrap().ends_with(CRASH_READY));
    if !reached {
        panic!("{point}: child exited early with {}", child.wait().unwrap());
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success(), "{point}");
}

#[test]
#[ignore = "child entry point for the file-backed crash recovery test"]
fn events_crash_child() {
    let Some(dir) = std::env::var_os(CRASH_DIR).map(std::path::PathBuf::from) else {
        return;
    };
    let point = std::env::var(CRASH_POINT).unwrap();
    let mut store = Store::open(dir.join("space.sqlite")).unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    let crash_at_commit = armed.clone();
    store
        .db
        .db
        .commit_hook(Some(move || {
            if crash_at_commit.load(Ordering::Relaxed) {
                await_crash();
            }
            false
        }))
        .unwrap();
    let mut journal = OpenOptions::new()
        .append(true)
        .open(dir.join("restore.journal"))
        .unwrap();
    let mut events = EventAdmission::open(store, config(), 0, |bound| {
        if point == "before-journal" {
            await_crash();
        }
        journal.write_all(&bound.to_le_bytes())?;
        Ok(journal.sync_all()?)
    })
    .unwrap();
    if point == "before-reservation" {
        await_crash();
    }
    let Admission::New(action) = submit(&mut events, Some(b"key")) else {
        panic!("Expected a fresh action");
    };
    assert_eq!(action.ingress(), 1);
    if point == "after-admission" {
        await_crash();
    }
    if point == "inside-reservation" {
        for ingress in 2..=4 {
            assert!(
                matches!(submit(&mut events, None), Admission::New(event) if event.ingress() == ingress)
            );
        }
        armed.store(true, Ordering::Relaxed);
        submit(&mut events, None);
        panic!("The reservation commit hook did not stop the child");
    }
    if point == "inside-batch" {
        armed.store(true, Ordering::Relaxed);
    }
    events
        .write_batch(
            1,
            &[EventOutcome {
                event: &action,
                outcome: b"committed",
            }],
            |_| Ok(()),
        )
        .unwrap();
    assert_eq!(point, "before-acknowledgment");
    await_crash();
}

/// Signals readiness and keeps the process parked until the parent kills it.
fn await_crash() -> ! {
    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{CRASH_READY}").unwrap();
        stdout.flush().unwrap();
    }
    let mut byte = [0];
    io::stdin().read_exact(&mut byte).unwrap();
    panic!("The crash parent wrote to the control pipe");
}
