//! File-backed bulk commits through the ordinary sequencer and FTS writer.

use super::*;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_oplib::text::Text;
use commonfabric_core_store::{binding, log::trim_batch_log, search};
use std::time::Instant;

const ROWS: usize = 1000;
const BYTES: usize = 8 * 1024 * 1024;
const TEXT: search::Index = search::Index { id: 42, fields: 1 };

fn bulk_event(ingress: u64) -> QueuedEvent {
    let mut input = event(ingress);
    let sentence =
        " We received your invitation and will meet you at the station tomorrow morning.";
    let body = sentence.repeat(120);
    for i in 0..ROWS {
        let len = BYTES / ROWS + usize::from(i < BYTES % ROWS);
        let mut value = format!("message {ingress} number {i} {body}").into_bytes();
        value.truncate(len);
        input.arguments.push(LoggedArgument { value, label: 2 });
    }
    input
}

fn submit(
    seq: &mut Sequencer<'_>,
    input: QueuedEvent,
) -> binding::Result<commonfabric_core_store::sequencer::BatchReport> {
    let mut documents = Vec::new();
    let first = input.ingress * ROWS as u64;
    for (i, arg) in input.arguments.iter().enumerate() {
        let n = first + i as u64;
        let key = search::RowKey {
            relation: RELATION.relation.0,
            id: id(n).to_vec(),
        };
        documents.push((key, n, [Text::from_index_key(&arg.value).unwrap()]));
    }
    seq.submit(
        vec![input],
        &mut |input: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = accepted();
            for (i, arg) in input.arguments.iter().enumerate() {
                let n = first + i as u64;
                let mut r = row(n, 0, n as i64);
                r.fields.insert(4, Value::Text(arg.value.clone()));
                overlay.upserts.push((RELATION, r));
            }
            Ok(overlay)
        },
        BatchOptions {
            write_plane: Some(Box::new(|writer, _| {
                for (key, position, fields) in &documents {
                    writer.change_text_index(
                        TEXT,
                        None,
                        Some(&search::Document {
                            key,
                            position: *position,
                            existence: 2,
                            contribution: 2,
                            equality: &[],
                            fields,
                            tested: &[],
                        }),
                    )?;
                }
                Ok(())
            })),
            ..Default::default()
        },
    )
}

fn indexed(path: &Path) -> Store {
    let mut store = installed(path);
    store
        .write(|writer| writer.create_text_index(TEXT))
        .unwrap();
    store
}

#[test]
fn t_store_27_one_sync_recovers_every_row_key_and_posting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bulk");
    let expected = bulk_event(1);
    assert_eq!(
        expected
            .arguments
            .iter()
            .map(|a| a.value.len())
            .sum::<usize>(),
        BYTES
    );
    {
        let mut store = indexed(&path);
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        seq.store().take_work();
        let report = submit(&mut seq, expected.clone()).unwrap();
        let work = seq.store().take_work();
        eprintln!("bulk commit {work:?}");
        assert_eq!((work.transactions, work.syncs, work.full_syncs), (1, 1, 1));
        assert_eq!(report.accepted, 1);
        assert_eq!(report.physical_row_writes, ROWS);
        assert_eq!(report.change_index_writes, ROWS * 3);
        assert!(report.log_record_bytes < BYTES / 16);
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(record(&store, 0, 1).events[0].arguments, expected.arguments);
    let db = Connection::open(&path).unwrap();
    let secure: i64 = db
        .query_row(
            "SELECT v FROM search_0000002a_config WHERE k='secure-delete'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(secure, 1);
    assert_eq!(count(&db, "blobs"), ROWS);
    let held: usize = db
        .query_row(
            "SELECT count(*) FROM blobs WHERE refs % (1 << 60) = 2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(held, ROWS);
    store
        .read(|snapshot| {
            let stored = snapshot.window(
                RELATION,
                binding::Window {
                    index: ORDERED,
                    class: 8,
                    prefix: &[],
                    reverse: false,
                    limit: ROWS as u32 + 1,
                },
            )?;
            assert_eq!(stored.len(), ROWS);
            for (i, (r, arg)) in stored.iter().zip(&expected.arguments).enumerate() {
                assert_eq!(r.id, id((ROWS + i) as u64));
                assert_eq!(r.fields[&4], Value::Text(arg.value.clone()));
            }
            let mut dictionary = LabelDictionary::new();
            let mut access = search::Access {
                known_existence: &[2].into(),
                readable: &[(2, dictionary.public())].into(),
                dictionary: &mut dictionary,
                mode: search::RowMode::Strict,
            };
            let matches = snapshot
                .search_text(
                    &[search::Source {
                        index: TEXT,
                        equality: &[],
                    }],
                    &mut access,
                    &Text::from("message"),
                    &Default::default(),
                    search::Window {
                        offset: 0,
                        limit: ROWS,
                        after: None,
                    },
                    |_, _, key| {
                        let n = u64::from_be_bytes(key.id[24..].try_into().unwrap());
                        let Value::Text(bytes) = &stored[n as usize - ROWS].fields[&4] else {
                            panic!()
                        };
                        Ok(vec![Text::from_index_key(bytes).unwrap()])
                    },
                )
                .unwrap();
            let mut ids: Vec<_> = matches
                .hits
                .into_iter()
                .map(|hit| hit.cursor.row.id)
                .collect();
            ids.sort();
            assert_eq!(
                ids,
                stored.iter().map(|r| r.id.to_vec()).collect::<Vec<_>>()
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_store_27_commit_pages_rolls_back_only_the_excess_event() {
    check_rollback(false);
    check_rollback(true);
}

#[derive(Default)]
struct Postings {
    documents: Vec<(search::RowKey, Text)>,
    attempts: usize,
    retired: Vec<search::RowKey>,
}

impl DeriveHook for Postings {
    fn flush(&mut self, _: RelationKey, _: &BatchView) -> Result<DerivedRows> {
        unreachable!()
    }

    fn finish(&mut self, view: &BatchView) -> Result<DerivedBatch> {
        self.documents = view
            .changes()
            .iter()
            .map(|((_, id), change)| {
                let row = change.after.as_ref().unwrap();
                let Value::Text(text) = &row.fields[&4] else {
                    unreachable!()
                };
                (
                    search::RowKey {
                        relation: RELATION.relation.0,
                        id: id.to_vec(),
                    },
                    Text::from_index_key(text).unwrap(),
                )
            })
            .collect();
        Ok(DerivedBatch::default())
    }

    fn write_indexes(&mut self, writer: &binding::Writer) -> Result<()> {
        self.attempts += 1;
        for key in &self.retired {
            writer.change_text_number(key, true)?;
        }
        for (key, text) in &self.documents {
            writer.change_text_index(
                TEXT,
                None,
                Some(&search::Document {
                    key,
                    position: 1,
                    existence: 2,
                    contribution: 2,
                    equality: &[],
                    fields: std::slice::from_ref(text),
                    tested: &[],
                }),
            )?;
        }
        Ok(())
    }
}

/// The rows whose text holds a word that everyone may read.
fn found(store: &Store, word: &str) -> Vec<Vec<u8>> {
    let mut dictionary = LabelDictionary::new();
    let mut access = search::Access {
        known_existence: &[2].into(),
        readable: &[(2, dictionary.public())].into(),
        dictionary: &mut dictionary,
        mode: search::RowMode::Strict,
    };
    let result = store.read(|s| {
        Ok(s.search_text(
            &[search::Source {
                index: TEXT,
                equality: &[],
            }],
            &mut access,
            &Text::from(word),
            &Default::default(),
            search::Window {
                offset: 0,
                limit: ROWS,
                after: None,
            },
            |_, _, _| Ok(vec![Text::from(word)]),
        )
        .unwrap())
    });
    let hits = result.unwrap().hits.into_iter();
    let mut rows: Vec<_> = hits.map(|hit| hit.cursor.row.id).collect();
    rows.sort();
    rows
}

fn check_rollback(with_hook: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("guard");
    {
        let mut store = indexed(&path);
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        let mut calls = 0;
        let mut hook_calls = 0;
        let mut postings = Postings::default();
        let mut options = BatchOptions {
            derive: Some(&mut postings),
            ..Default::default()
        };
        if with_hook {
            options.write_plane = Some(Box::new(|_, _| {
                hook_calls += 1;
                Ok(())
            }));
        }
        let report = seq
            .submit(
                vec![event(1), event(2)],
                &mut |e: &QueuedEvent, _: &mut OverlayView<'_>| {
                    calls += 1;
                    if e.ingress == 1 {
                        let mut first = row(1, 0, 7);
                        first.fields.insert(4, Value::text(&Text::from("accepted")));
                        return Ok(put(first));
                    }
                    let mut overlay = accepted();
                    for n in 1..=binding::COMMIT_PAGES as u64 / 256 + 1 {
                        let mut r = row(n, 0, 20);
                        r.fields.insert(4, Value::text(&Text::from("refused")));
                        r.fields.insert(2, Value::Bytes(vec![n as u8; 1024 * 1024]));
                        overlay.upserts.push((RELATION, r));
                    }
                    overlay.outbox.push(outbox(2));
                    Ok(overlay)
                },
                options,
            )
            .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(postings.attempts, if with_hook { 1 } else { 2 });
        assert_eq!(hook_calls, usize::from(with_hook));
        assert_eq!((report.accepted, report.refused), (1, 1));
        assert_eq!(
            report.outcomes[1].1,
            EventOutcome::Refused(RefusalReason::CommitPages)
        );
        assert!(report.outbox.is_empty());
        assert_eq!(report.changed, [(RELATION, id(1))]);
        assert_eq!(seq.durable(), seq.sequenced());
        let next = seq
            .submit(
                vec![event(3)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(99, 0, 9))),
                BatchOptions::default(),
            )
            .unwrap();
        assert_eq!(next.durable.batch, 2);
    }
    let store = Store::open(&path).unwrap();
    let data = rows(&store);
    assert_eq!(data[&RELATION].len(), 2);
    assert_eq!(data[&RELATION][&id(1)].fields[&1], Value::Int(7));
    assert!(data[&RELATION].contains_key(&id(99)));
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 0);
    assert_eq!(count(&db, "outbox"), 0);
    assert_eq!(count(&db, "search_members"), 1);
    assert_eq!(found(&store, "accepted"), [id(1).to_vec()]);
    assert!(found(&store, "refused").is_empty());
    let refusal = EventOutcome::Refused(RefusalReason::CommitPages);
    assert_eq!(stored_outcomes(&path)[1].1, refusal);
    assert_eq!(record(&store, 0, 1).events[1].outcome, refusal);
}

/// The definition of the index, which names the lineage and an executable.
fn definition() -> Vec<u8> {
    [&LINEAGE.0[..], &[7; 32], &[0; 4]].concat()
}

fn publish(store: &mut Store, rows: &[Row]) -> binding::Result<()> {
    let site = definition();
    store.write(|w| w.prepare_text_site(TEXT, &site))?;
    for row in rows {
        let Value::Text(text) = &row.fields[&4] else {
            unreachable!()
        };
        let key = search::RowKey {
            relation: RELATION.relation.0,
            id: row.id.to_vec(),
        };
        let document = search::Document {
            key: &key,
            position: 1,
            existence: 2,
            contribution: 2,
            equality: &[],
            fields: &[Text::from_index_key(text).unwrap()],
            tested: &[],
        };
        store.write(|w| w.change_text_index(TEXT, None, Some(&document)))?;
    }
    store.write(|w| w.publish_text_site(TEXT, &site))
}

/// Commits rows with their postings in one event.
fn commit(store: &mut Store, ingress: u64, rows: &[Row], postings: &mut Postings) -> BatchReport {
    let mut overlay = accepted();
    overlay
        .upserts
        .extend(rows.iter().map(|row| (RELATION, row.clone())));
    Sequencer::open(store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(ingress)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.clone()),
            BatchOptions {
                derive: Some(postings),
                write_plane: Some(Box::new(|_, _| Ok(()))),
                ..Default::default()
            },
        )
        .unwrap()
}

/// STORE-76. The copies hold more bytes than a commit can write.
#[test]
fn one_event_copies_stored_texts_of_any_size() {
    copy_texts(false);
}

#[test]
fn one_event_copies_texts_stored_with_narrow_counts() {
    copy_texts(true);
}

fn copy_texts(older: bool) {
    const TEXTS: u64 = 100;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copies");
    let mut store = indexed(&path);
    let mut copies = Vec::new();
    for n in 0..TEXTS {
        let mut original = row(n, 0, n as i64);
        let mut text = format!(
            "copied {n} {}",
            " a long note with words to index".repeat(34000)
        );
        text.truncate(1 << 20);
        original.fields.insert(4, Value::text(&Text::from(&*text)));
        store.write(|w| w.upsert(RELATION, &original)).unwrap();
        original.id = id(TEXTS + n);
        copies.push(original);
    }
    if older {
        store.park().unwrap();
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE blobs SET refs = 1", [])
            .unwrap();
        store = Store::open(&path).unwrap();
    }
    store.take_work();
    let report = commit(&mut store, 1, &copies, &mut Postings::default());
    assert_eq!(report.accepted, 1, "{:?}", report.outcomes);
    let written = store.take_work().bytes_written;
    if !older {
        assert!(written < 4 << 20, "{written}");
    }
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert!(store.read(|s| s.text_site_reset_pending(TEXT.id)).unwrap());
    let stored = rows(&store);
    assert_eq!(stored[&RELATION].len(), 2 * TEXTS as usize);
    if older {
        return;
    }
    // The site projects the copies, which have the second block of IDs.
    let persisted: Vec<_> = copies
        .iter()
        .map(|row| stored[&RELATION][&row.id].clone())
        .collect();
    store.clear_text_site(TEXT.id).unwrap();
    publish(&mut store, &persisted).unwrap();
    let expected: Vec<_> = copies.iter().map(|row| row.id.to_vec()).collect();
    assert_eq!(found(&store, "copied"), expected);
    for copy in &copies {
        assert_eq!(stored[&RELATION][&copy.id].fields[&4], copy.fields[&4]);
    }
    let db = Connection::open(&path).unwrap();
    let twice = "blobs WHERE refs % (1 << 60) = 2";
    assert_eq!(count(&db, twice) as u64, TEXTS);
}

/// The projection budget counts the text of every row, even when all the
/// rows refer to the same stored value.
#[test]
fn repeated_projections_leave_the_index_for_a_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("repeated");
    let mut store = installed(&path);
    publish(&mut store, &[]).unwrap();
    let text = Value::text(&Text::from("word ".repeat(110_000).as_str()));
    let copies: Vec<_> = (0..8)
        .map(|n| {
            let mut copy = row(n, 0, n as i64);
            copy.fields.insert(4, text.clone());
            copy
        })
        .collect();
    let report = commit(&mut store, 1, &copies, &mut Postings::default());
    assert_eq!(report.accepted, 1);
    assert!(store.read(|s| s.text_site_reset_pending(TEXT.id)).unwrap());
    store.clear_text_site(TEXT.id).unwrap();
    let persisted: Vec<_> = rows(&store)[&RELATION].values().cloned().collect();
    publish(&mut store, &persisted).unwrap();
    assert_eq!(found(&store, "word").len(), copies.len());
}

/// SEARCH-17. The rows fit in the commit, and the postings do not fit beside them.
#[test]
fn an_event_commits_without_the_postings_that_do_not_fit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("postings");
    let mut store = installed(&path);
    publish(&mut store, &[]).unwrap();
    let mut seed = 1_u32;
    let mut written = Vec::new();
    for n in 0..42 {
        let mut row = row(n, 0, n as i64);
        let mut text = String::from("stored");
        // Each word is new, so that its postings take more room than the word.
        while n % 10 == 0 && text.len() < 1 << 20 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            text.push_str(&format!(" {seed:x}"));
        }
        row.fields.insert(4, Value::text(&Text::from(&*text)));
        if n % 10 != 0 {
            row.fields
                .insert(2, Value::Bytes(vec![n as u8; (1 << 20) + (1 << 16)]));
        }
        written.push(row);
    }
    // A retired search still numbers its rows, in insertion order.
    let mut postings = Postings::default();
    for n in [2, 1] {
        postings.retired.push(search::RowKey {
            relation: RELATION.relation.0 + 1,
            id: id(n).to_vec(),
        });
    }
    let report = commit(&mut store, 1, &written, &mut postings);
    assert_eq!(report.accepted, 1, "{:?}", report.outcomes);
    assert_eq!(rows(&store)[&RELATION].len(), written.len());
    assert_eq!(store.read(|s| s.text_site(&definition())).unwrap(), None);

    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.read(|s| s.text_site(&definition())).unwrap(), None);
    {
        let db = Connection::open(&path).unwrap();
        let mut query = db
            .prepare("SELECT id FROM search_rows WHERE relation=? ORDER BY n")
            .unwrap();
        let ids = query
            .query_map([RELATION.relation.0 + 1], |row| row.get::<_, [u8; 32]>(0))
            .unwrap();
        assert_eq!(
            ids.map(|id| id.unwrap()).collect::<Vec<_>>(),
            [id(2), id(1)]
        );
    }
    // One row with all distinct terms exceeds even a rebuild transaction.
    // The server can still search the stored rows by scanning them (SEARCH-17).
    assert!(store.read(|s| s.text_site_reset_pending(TEXT.id)).unwrap());
    store.clear_text_site(TEXT.id).unwrap();
    let persisted: Vec<_> = rows(&store)[&RELATION].values().cloned().collect();
    assert!(matches!(
        publish(&mut store, &persisted),
        Err(binding::Error::WalBudgetExceeded)
    ));
    store.clear_text_site(TEXT.id).unwrap();
    assert_eq!(store.read(|s| s.text_site(&definition())).unwrap(), None);
    for row in &written {
        assert_eq!(
            persisted
                .iter()
                .find(|stored| stored.id == row.id)
                .unwrap()
                .fields,
            row.fields
        );
    }
}

/// STORE-76. A server that counts from zero can run on the store in between.
#[test]
fn an_older_server_keeps_the_values_that_are_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("older");
    let [kept, dropped, added] = b"kda".map(|byte| vec![byte; 1 << 13]);
    let holding = |n, bytes: &Vec<u8>| {
        let mut row = row(n, 0, 1);
        row.fields.insert(2, Value::Bytes(bytes.clone()));
        row
    };
    let write = |row: &Row| {
        let mut store = Store::open(&path).unwrap();
        store.write(|w| w.upsert(RELATION, row)).unwrap();
        store.park().unwrap();
    };
    let older = |sql: &str, bytes: &Vec<u8>| {
        let db = Connection::open(&path).unwrap();
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        db.execute(sql, params![hash, bytes]).unwrap()
    };
    let retain = "INSERT INTO blobs (hash, refs, bytes) VALUES (?1, 1, ?2)
        ON CONFLICT(hash) DO UPDATE SET refs = refs + 1 WHERE bytes = excluded.bytes";
    let remove = "DELETE FROM blobs WHERE hash = ?1 AND refs = 1 AND ?2 IS NOT NULL";
    let release = "UPDATE blobs SET refs = refs - 1
        WHERE hash = ?1 AND refs > 1 AND ?2 IS NOT NULL";
    installed(&path).park().unwrap();
    write(&holding(1, &kept));
    write(&holding(2, &dropped));

    assert_eq!(older(retain, &kept), 1);
    assert_eq!(older(retain, &dropped), 1);
    assert_eq!(older(retain, &added), 1);
    // This server stores one of the values again, and drops its use of another.
    write(&holding(3, &added));
    let mut store = Store::open(&path).unwrap();
    assert!(store.write(|w| w.delete(RELATION, &id(2))).unwrap());
    store.park().unwrap();
    for bytes in [&kept, &dropped, &added] {
        assert_eq!(older(remove, bytes), 0);
        assert_eq!(older(release, bytes), 1);
    }
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 3);
    db.execute("DROP INDEX blobs_unheld", []).unwrap();
    drop(db);

    let mut store = Store::open(&path).unwrap();
    let policy = binding::Retention {
        keep_from: 0,
        now_ms: 1000,
        retry_window_ms: 100,
        vacuum_pages: 64,
    };
    while store.retain_and_reclaim(policy).unwrap().cleanup_pending {}
    let stored = rows(&store);
    assert_eq!(stored[&RELATION][&id(1)].fields[&2], Value::Bytes(kept));
    assert_eq!(stored[&RELATION][&id(3)].fields[&2], Value::Bytes(added));
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs WHERE refs % (1 << 60) = 1"), 2);
    assert_eq!(count(&db, "blobs"), 2);
    for n in [1, 3] {
        assert!(store.write(|w| w.delete(RELATION, &id(n))).unwrap());
    }
    assert_eq!(count(&db, "blobs"), 0);
}

#[test]
fn call_29_wal_guard_settles_an_invocation_and_redelivers_after_reopen() {
    use commonfabric_core_store::{
        events::{Admission, EventAdmission, EventTarget, PrincipalId},
        schema::outcome::{Detail, Disposition, Limit, Outcome, Positions, Reason, Shown},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invocation");
    let open = |store| EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let admit = |events: &mut EventAdmission<'_>| {
        events
            .admit(
                PrincipalId(SPACE_PRINCIPAL),
                EventTarget {
                    instance: [9; 32],
                    handler: 7,
                    owning_row: None,
                },
                Some(vec![8; 16]),
                1,
                1,
            )
            .unwrap()
    };
    let mut events = open(installed(&path));
    let Admission::New(action) = admit(&mut events) else {
        panic!()
    };
    let input = action.queue([2; 32], vec![], None, 1, [4; 32]);
    let mut store = events.into_store();
    let mut decision = EventOutcome::Invocation {
        applied: true,
        receipt: Box::new(Outcome {
            generation: 0,
            request: None,
            event: Some(vec![8; 16]),
            not_kept: vec![],
            observation: None,
            disposition: Disposition::Committed {
                positions: Positions::default(),
                result: Shown::Value(Value::Unit),
                minted: vec![],
            },
        }),
    };
    decision.record_observation(Some(Default::default()));
    let mut overlay = EventOverlay::new(decision.clone());
    for n in 1..=binding::COMMIT_PAGES as u64 / 256 + 1 {
        let mut r = row(n, 0, 20);
        r.fields.insert(2, Value::Bytes(vec![n as u8; 1024 * 1024]));
        overlay.upserts.push((RELATION, r));
    }
    let ingress = input.ingress;
    let proof = commonfabric_core_store::space::Provenance {
        delegate: PrincipalId([4; 32]),
        delegation_ids: vec![[5; 16]],
    };
    let mut overlay = Some(overlay);
    let report = Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![input],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            BatchOptions {
                delegates: [(ingress, proof.clone())].into(),
                ..Default::default()
            },
        )
        .unwrap();
    let EventOutcome::Invocation { receipt, applied } = &mut decision else {
        panic!()
    };
    *applied = false;
    receipt.disposition = Disposition::Refused {
        reason: Reason::detailed(Detail::Limit {
            limit: Limit::CommitPages,
            value: binding::COMMIT_PAGES as u64,
        }),
    };
    assert_eq!(report.outcomes[0].1, decision);
    assert_eq!(report.accepted, 0);
    assert!(report.changed.is_empty());
    assert!(rows(&store).get(&RELATION).is_none_or(|r| r.is_empty()));
    let retry = |store| {
        let mut events = open(store);
        let Admission::Redelivery { outcome, .. } = admit(&mut events) else {
            panic!()
        };
        assert_eq!(EventOutcome::decode(&outcome).unwrap(), decision);
        events.into_store()
    };
    drop(retry(store));
    let mut store = retry(Store::open(&path).unwrap());
    assert_eq!(store.event_provenance(ingress).unwrap(), Some(proof));
    let report = Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(2)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(99, 0, 9))),
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(rows(&store)[&RELATION].len(), 1);
}

#[test]
fn logged_utf16_shares_row_hash_until_trim() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log");
    let mut input = event(1);
    let units = [0xd800, 0x78, 0xfffe].repeat(400);
    let mut value = vec![1, 0, 0, 0, 4, 0, 0, 0, 4];
    value.extend((units.len() as u32).to_le_bytes());
    value.extend(units.iter().flat_map(|v: &u16| v.to_le_bytes()));
    input.arguments.push(LoggedArgument { value, label: 5 });
    {
        let mut store = installed(&path);
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        let mut r = row(1, 0, 1);
        r.fields.insert(4, Value::text(&Text::from_utf16(&units)));
        seq.submit(
            vec![input.clone()],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(r.clone())),
            BatchOptions::default(),
        )
        .unwrap();
        seq.submit(
            vec![event(2)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions::default(),
        )
        .unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(record(&store, 0, 1).events[0].arguments, input.arguments);
    assert_eq!(count(&db, "blobs"), 1);
    let refs = || {
        db.query_row("SELECT refs % (1 << 60) FROM blobs", [], |r| {
            r.get::<_, u64>(0)
        })
        .unwrap()
    };
    assert_eq!(refs(), 2);
    assert_eq!(trim_batch_log(&mut store, 2).unwrap(), 1);
    assert_eq!(trim_batch_log(&mut store, 2).unwrap(), 2);
    assert_eq!(refs(), 1);
}

#[test]
#[ignore = "release throughput measurement on a local disk"]
fn consecutive_bulk_throughput() {
    const BATCHES: usize = 20;
    let dir = tempfile::tempdir().unwrap();
    let mut store = indexed(&dir.path().join("curve"));
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut times = Vec::new();
    for i in 1..=BATCHES {
        let input = bulk_event(i as u64);
        seq.store().take_work();
        let start = Instant::now();
        let report = submit(&mut seq, input).unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        times.push(elapsed);
        assert_eq!(report.physical_row_writes, ROWS);
        let work = seq.store().take_work();
        eprintln!(
            "batch {i} {elapsed:.3}s syncs={} bytes={}",
            work.syncs, work.bytes_written
        );
    }
    let rate = |t: &[f64]| {
        let rows = (ROWS * t.len()) as f64 / t.iter().sum::<f64>();
        eprintln!(
            "{rows:.1} rows/s {:.2} MB/s",
            rows * BYTES as f64 / ROWS as f64 / 1e6
        );
        rows
    };
    let all = rate(&times);
    let first = rate(&times[..BATCHES / 10]);
    let last = rate(&times[BATCHES - BATCHES / 10..]);
    eprintln!("last/first {:.3}", last / first);
    assert!(all >= 400. && last >= first / 2.);
}
