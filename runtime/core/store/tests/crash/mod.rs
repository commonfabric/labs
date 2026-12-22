//! Verifies crash recovery and lifecycle transitions with file-backed spaces.

mod fixture;
pub(crate) mod io;
mod layout;
mod maintenance;
mod resources;
mod source;
mod space;
mod wal;

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, UNIX_EPOCH},
};

use crate::{
    binding::Store,
    events::{Admission, pending_internal},
    log::{EventOutcome, read_batch},
    park::{ParkSchedule, fault},
    schema::{Index, Value},
    sequencer::{ChangeWindow, IndexedChange, RuleFiring, read_changes},
};

use fixture::{PRINCIPAL, RELATION, TARGET, admit, id, lifecycle, outcome, plan, submit, wake};

const DIRECTORY: &str = "CF_STORE_CRASH_DIRECTORY";

#[test]
fn every_fault_point_recovers_whole_batches_and_fresh_ingress() {
    for (point, committed, last_reserved) in [
        ("before reservation commit", false, 1),
        ("after reservation sync", false, 2),
        ("after journal sync", false, 2),
        ("before batch commit", false, 2),
        ("during WAL write", false, 2),
        ("during WAL sync", true, 2),
        ("after batch sync", true, 5),
        ("before subscriber deliveries", true, 2),
        ("before park checkpoint", true, 2),
        ("during checkpoint", true, 2),
        ("after park checkpoint", true, 2),
        ("after park directory write", true, 2),
        ("after park close", true, 2),
        ("before checkpoint truncation", true, 2),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("space.sqlite");
        kill_child_at(directory.path(), point);
        let schedule = fs::read(directory.path().join("directory-record"));
        if matches!(point, "after park directory write" | "after park close") {
            assert_eq!(schedule.unwrap(), 1234_u64.to_le_bytes(), "{point}");
        } else {
            assert_eq!(
                schedule.unwrap_err().kind(),
                std::io::ErrorKind::NotFound,
                "{point}"
            );
        }

        let mut space = lifecycle(&path, 1);
        assert!(space.is_parked(), "{point}");
        let open = wake(&mut space, &path).unwrap_or_else(|error| panic!("{point}: {error}"));
        let head = open.durable().clone();
        assert_eq!(head.batch, if committed { 2 } else { 1 }, "{point}");
        assert_eq!(head.space_position, head.batch, "{point}");
        assert_eq!(head.partition_positions[&7], head.batch, "{point}");
        open.read(|snapshot| {
            let first = read_batch(snapshot, head.generation, 1)?.unwrap();
            assert_eq!(first.events[0].ingress, 1, "{point}");
            assert_eq!(first.events[0].outcome, outcome(), "{point}");
            assert!(snapshot.get(RELATION, &id(2))?.is_some(), "{point}");
            assert!(snapshot.get(RELATION, &id(3))?.is_some(), "{point}");
            assert_eq!(
                snapshot.get(RELATION, &id(4))?.is_some(),
                committed,
                "{point}"
            );
            assert_eq!(
                snapshot.get(RELATION, &id(5))?.is_some(),
                committed,
                "{point}"
            );
            assert_eq!(
                read_batch(snapshot, head.generation, 2)?.is_some(),
                committed,
                "{point}"
            );
            let record = read_batch(snapshot, head.generation, head.batch)?.unwrap();
            assert_eq!(record.header.batch, head.batch, "{point}");
            assert_eq!(record.header.generation, head.generation, "{point}");
            assert_eq!(record.header.space_position, head.space_position, "{point}");
            let mut logged = record.header.partition_positions;
            assert_eq!(logged.remove(&0), Some(head.space_position), "{point}");
            assert_eq!(logged, head.partition_positions, "{point}");
            let pending = pending_internal(snapshot)?;
            if point == "after batch sync" {
                assert_eq!(
                    pending
                        .iter()
                        .map(|item| (item.event.ingress(), item.causing_batch))
                        .collect::<Vec<_>>(),
                    [(3, Some(2)), (4, Some(2)), (5, Some(2))]
                );
            } else {
                assert!(pending.is_empty(), "{point}");
            }
            if point == "before subscriber deliveries" {
                let cursor = fs::read(directory.path().join("subscriber-cursor"))?;
                let cursor = u64::from_le_bytes(cursor.try_into().unwrap());
                assert_eq!(cursor, 1);
                let key = [Some(Value::Ref(PRINCIPAL.0))];
                let changes = read_changes(
                    snapshot,
                    RELATION,
                    ChangeWindow {
                        index: Index::Owner,
                        partition: 0,
                        visibility: 0,
                        lower: &key,
                        upper: &key,
                        after: cursor,
                    },
                )?;
                assert_eq!(
                    changes,
                    [IndexedChange {
                        id: id(4),
                        position: 2,
                        present: true
                    }]
                );
                assert_eq!(
                    snapshot.get(RELATION, &changes[0].id)?.unwrap().fields[&1],
                    Value::Int(4)
                );
            }
            Ok(())
        })
        .unwrap();
        assert_redelivery(open, b"acknowledged", 1);
        if committed {
            assert_redelivery(open, b"candidate", 2);
        }
        let renewed = admit(open, if committed { b"new" } else { b"candidate" });
        assert_eq!(renewed.ingress, last_reserved + 1, "{point}");
        space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        assert!(space.is_parked(), "{point}");
        assert_eq!(wake(&mut space, &path).unwrap().durable(), &head, "{point}");
    }
}

fn assert_redelivery(open: &mut crate::park::OpenSpace<'_>, key: &[u8], expected: u64) {
    let reply = open
        .admit(PRINCIPAL, TARGET, Some(key.to_vec()), 100, 100)
        .unwrap();
    assert!(
        matches!(reply, Admission::Redelivery { ingress, outcome: ref bytes }
        if ingress == expected && EventOutcome::decode(bytes).unwrap() == outcome()),
        "{reply:?}"
    );
}

fn child_command(test: &str, directory: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(DIRECTORY, directory);
    command
}

fn kill_child_at(directory: &Path, point: &str) {
    kill_test_at("crash_tests::crash_child", directory, point);
}

fn kill_test_at(test: &str, directory: &Path, point: &str) {
    let mut child = child_command(test, directory)
        .env("CF_STORE_CRASH_POINT", point)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let _control = child.stdin.take().unwrap();
    let reached = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .any(|line| line.unwrap().ends_with(fault::READY));
    if !reached {
        panic!("{point}: child exited early with {}", child.wait().unwrap());
    }
    child.kill().unwrap();
    assert_eq!(
        child.wait().unwrap().signal(),
        Some(libc::SIGKILL),
        "{point}"
    );
}

fn child_directory() -> Option<PathBuf> {
    std::env::var_os(DIRECTORY).map(PathBuf::from)
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn crash_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let point = std::env::var("CF_STORE_CRASH_POINT").unwrap();
    let path = directory.join("space.sqlite");
    let mut space = lifecycle(&path, 1);
    let open = wake(&mut space, &path).unwrap();
    open.install_plan(&plan()).unwrap();
    let first = admit(open, b"acknowledged");
    assert_eq!(
        submit(open, vec![first], true, &[]).unwrap().outcomes,
        [(1, outcome())]
    );
    assert_redelivery(open, b"acknowledged", 1);
    if point == "before subscriber deliveries" {
        let mut file = File::create(directory.join("subscriber-cursor")).unwrap();
        file.write_all(&open.durable().space_position.to_le_bytes())
            .unwrap();
        file.sync_all().unwrap();
    }

    if matches!(
        point.as_str(),
        "before reservation commit" | "after reservation sync" | "after journal sync"
    ) {
        fault::arm();
    }
    let second = admit(open, b"candidate");
    let firings = if point == "after batch sync" {
        (1..=3)
            .map(|rule| {
                let pending = open.reserve_internal(PRINCIPAL, TARGET).unwrap();
                RuleFiring {
                    ingress: pending.ingress(),
                    source_ingress: second.ingress,
                    rule,
                    principal: PRINCIPAL.0,
                    target: second.target.clone(),
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    if matches!(
        point.as_str(),
        "before batch commit"
            | "during WAL write"
            | "during WAL sync"
            | "after batch sync"
            | "before subscriber deliveries"
    ) {
        fault::arm();
    }
    assert_eq!(
        submit(open, vec![second], true, &firings).unwrap().outcomes,
        [(2, outcome())]
    );

    if matches!(
        point.as_str(),
        "during derived backfill" | "during history trim" | "after history trim sync"
    ) {
        drop(space);
        maintenance::crash_at(&point, &path);
    }
    if point == "before checkpoint truncation" {
        drop(space);
        let store = Store::open(&path).unwrap();
        fault::arm();
        store.park().unwrap();
    } else {
        fault::arm();
        let schedule = ParkSchedule {
            next_due: Some(UNIX_EPOCH + Duration::from_secs(1234)),
            watched_spaces: Vec::new(),
        };
        space
            .park(&schedule, |record| {
                let due = record
                    .next_due
                    .unwrap()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                let mut file = File::create(directory.join("directory-record"))?;
                file.write_all(&due.to_le_bytes())?;
                Ok(file.sync_all()?)
            })
            .unwrap();
    }
    panic!("Did not reach {point}");
}

#[test]
fn t_store_25_killed_text_transactions_recover_one_consistent_version() {
    use crate::sequencer::text;
    for (point, committed) in [
        ("before batch commit", false),
        ("during WAL write", false),
        ("during WAL sync", true),
        ("after batch sync", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        kill_test_at("crash_tests::text_child", dir.path(), point);
        let store = Store::open(dir.path().join("text.sqlite")).unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let field = text::Field {
                    relation: RELATION,
                    row: id(1),
                    field: 1,
                };
                assert_eq!(read_batch(snapshot, 0, 2)?.is_some(), committed, "{point}");
                assert_eq!(text::version(snapshot, field)?, u64::from(committed));
                assert_eq!(
                    text::since(snapshot, field, 0)?.unwrap().len(),
                    usize::from(committed)
                );
                let anchors = text::anchors(snapshot, field)?;
                assert_eq!(anchors[0].offset, 1 + u32::from(committed));
                let expected = if committed { "!abc" } else { "abc" };
                assert_eq!(
                    snapshot.get(RELATION, &id(1))?.unwrap().fields[&1],
                    Value::Text(expected.as_bytes().to_vec())
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn text_child() {
    use crate::sequencer::{
        EventOverlay, OverlayView, QueuedEvent,
        text::{Anchor, Field},
    };
    use commonfabric_core_ir::{
        collaborative::Change,
        plan::{FieldId, StorageClass, TypeDef},
    };
    let Some(directory) = child_directory() else {
        return;
    };
    let path = directory.join("text.sqlite");
    let mut space = lifecycle(&path, 1);
    let open = wake(&mut space, &path).unwrap();
    let mut schema = plan();
    schema.types[0] = TypeDef::String;
    schema
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(1))
        .unwrap()
        .storage = StorageClass::CollaborativeText;
    open.install_plan(&schema).unwrap();
    let field = Field {
        relation: RELATION,
        row: id(1),
        field: 1,
    };
    let first = admit(open, b"base");
    open.submit(
        vec![first],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(outcome());
            let mut doc = fixture::row(1, 0);
            doc.fields.insert(1, Value::Text(b"abc".to_vec()));
            overlay.upserts.push((RELATION, doc));
            let anchor = Anchor {
                holder: Field { field: 2, ..field },
                slot: 0,
                offset: 1,
                right: false,
                writer_label: 0,
                field_label: 0,
            };
            view.anchor_text(&mut overlay, field, None, anchor)?
                .unwrap();
            Ok(overlay)
        },
        Default::default(),
    )
    .unwrap();
    let edit = admit(open, b"edit");
    fault::arm();
    open.submit(
        vec![edit],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(outcome());
            view.edit_text(
                &mut overlay,
                field,
                None,
                vec![Change {
                    from: 0,
                    to: 0,
                    insert: vec![33],
                }],
            )?
            .unwrap();
            Ok(overlay)
        },
        Default::default(),
    )
    .unwrap();
}
