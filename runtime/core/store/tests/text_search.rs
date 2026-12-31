#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldDef, FieldId, FieldType, Header, LineageId, ProfileHash, RelationDef,
    RelationId, RelationSource, RowKind, Scope, StorageClass, TypeDef, TypeId,
};
use commonfabric_core_kernel::{Atom, FactoredLabel, Label, LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{Fuel, search as reference, text::Text};
use commonfabric_core_store::{
    binding::{self, Reader, Row, RowLabels, Snapshot, Store, TextNumbers, Writer},
    log::EventOutcome,
    schema::{RelationKey, Value},
    search::{
        self, Access, Document, Index, Results, RowKey, RowMode, SearchError, Source, Window,
    },
    sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use rusqlite::Connection;

const FIRST: Index = Index { id: 1, fields: 2 };
const SECOND: Index = Index { id: 2, fields: 2 };
const LINEAGE: LineageId = LineageId([42; 32]);
const NOTES: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(1),
};
const OTHER: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(2),
};

fn plan() -> ExecutablePlan {
    let ty = FieldType {
        ty: TypeId(0),
        optional: false,
        requires_integrity: None,
    };
    let fields = (0..2)
        .map(|number| {
            (
                FieldId(number),
                FieldDef {
                    ty: ty.clone(),
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let relation = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: true,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::String,
            TypeDef::Row {
                fields: relation
                    .fields
                    .iter()
                    .map(|(field, def)| (*field, def.ty.clone()))
                    .collect(),
            },
        ],
        relations: BTreeMap::from([
            (NOTES.relation, relation.clone()),
            (OTHER.relation, relation),
        ]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

#[derive(Clone)]
struct Note {
    key: RowKey,
    position: u64,
    existence: u32,
    contribution: u32,
    room: Vec<u8>,
    active: bool,
    fields: Vec<Text>,
}

impl Note {
    fn new(id: u64, title: &str, body: &str) -> Self {
        let mut key = vec![0; 32];
        key[24..].copy_from_slice(&id.to_be_bytes());
        Self {
            key: RowKey {
                relation: NOTES.relation.0,
                id: key,
            },
            position: id,
            existence: 0,
            contribution: 0,
            room: Vec::new(),
            active: true,
            fields: vec![Text::from(title), Text::from(body)],
        }
    }

    fn project(&self) -> Option<Document<'_>> {
        self.active.then_some(Document {
            key: &self.key,
            position: self.position,
            existence: self.existence,
            contribution: self.contribution,
            equality: &self.room,
            fields: &self.fields,
            tested: &[],
        })
    }

    fn relation(&self) -> RelationKey {
        RelationKey {
            lineage: LINEAGE,
            relation: RelationId(self.key.relation),
        }
    }

    fn write(&self, writer: &Writer<'_>) -> binding::Result<()> {
        writer.upsert(self.relation(), &self.row())
    }

    fn row(&self) -> Row {
        Row {
            id: self.key.id.as_slice().try_into().unwrap(),
            partition: 0,
            owner: [0; 32],
            issuer: None,
            labels: RowLabels {
                existence: self.existence,
                ..RowLabels::default()
            },
            expiry: None,
            version: 0,
            occurrence: None,
            fields: self
                .fields
                .iter()
                .enumerate()
                .map(|(number, text)| (number as u32, Value::text(text)))
                .collect(),
            field_labels: BTreeMap::new(),
            reference_labels: BTreeMap::new(),
            visibility: BTreeMap::from([(
                commonfabric_core_store::schema::Index::Owner,
                self.existence,
            )]),
        }
    }
}

fn store(path: &Path) -> Store {
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
}

fn create(store: &mut Store, index: Index) {
    store
        .write(|writer| writer.create_text_index(index))
        .unwrap();
}

fn change(
    writer: &Writer<'_>,
    index: Index,
    old: Option<&Note>,
    new: Option<&Note>,
) -> binding::Result<()> {
    writer.change_text_index(
        index,
        old.and_then(Note::project).as_ref(),
        new.and_then(Note::project).as_ref(),
    )?;
    if let Some(new) = new {
        new.write(writer)?;
    } else if let Some(old) = old {
        writer.delete(old.relation(), old.key.id.as_slice().try_into().unwrap())?;
    }
    Ok(())
}

fn seed(store: &mut Store, index: Index, notes: &[Note]) {
    for batch in notes.chunks(256) {
        store
            .write(|writer| {
                for note in batch {
                    change(writer, index, None, Some(note))?;
                }
                Ok(())
            })
            .unwrap();
    }
}

struct Viewer {
    dictionary: LabelDictionary,
    existence: BTreeSet<u32>,
    readable: BTreeMap<u32, TimedLabel>,
}

impl Viewer {
    fn new(readable: &[u32]) -> Self {
        let mut dictionary = LabelDictionary::new();
        let labels = readable
            .iter()
            .map(|class| {
                let label = if *class == 0 {
                    dictionary.public()
                } else {
                    dictionary
                        .intern(
                            FactoredLabel::new(
                                Label {
                                    confidentiality: vec![vec![Atom::User(format!(
                                        "did:key:{class}"
                                    ))]],
                                    integrity: Vec::new(),
                                },
                                Vec::new(),
                            )
                            .unwrap(),
                        )
                        .unwrap()
                };
                (*class, label)
            })
            .collect();
        Self {
            dictionary,
            existence: readable.iter().copied().collect(),
            readable: labels,
        }
    }
}

fn search(
    reader: &mut Reader,
    sources: &[Source<'_>],
    viewer: &mut Viewer,
    query: &str,
    options: &reference::Options,
    window: Window<'_>,
    mode: RowMode,
) -> Result<Results, SearchError> {
    let mut access = Access {
        known_existence: &viewer.existence,
        readable: &viewer.readable,
        dictionary: &mut viewer.dictionary,
        mode,
    };
    reader.read(|snapshot| {
        Ok(snapshot.search_text(
            sources,
            &mut access,
            &Text::from(query),
            options,
            window,
            |snapshot, _, key| stored_fields(snapshot, key),
        ))
    })?
}

fn stored_fields(snapshot: &Snapshot<'_>, key: &RowKey) -> binding::Result<Vec<Text>> {
    let relation = RelationKey {
        lineage: LINEAGE,
        relation: RelationId(key.relation),
    };
    let row = snapshot
        .get(relation, key.id.as_slice().try_into().unwrap())?
        .ok_or(binding::Error::Format("Missing indexed row"))?;
    (0..2)
        .map(|field| match &row.fields[&field] {
            Value::Text(text) => {
                Text::from_index_key(text).map_err(|_| binding::Error::Format("Invalid note text"))
            }
            _ => Err(binding::Error::Format("Expected note text")),
        })
        .collect()
}

fn window(limit: usize) -> Window<'static> {
    Window {
        offset: 0,
        limit,
        after: None,
    }
}

fn source(index: Index) -> [Source<'static>; 1] {
    [Source {
        index,
        equality: b"",
    }]
}

fn result_bits(result: &Results) -> Vec<(&RowKey, u64, &[reference::Span])> {
    result
        .hits
        .iter()
        .map(|hit| {
            (
                &hit.cursor.row,
                hit.cursor.score.to_bits(),
                hit.spans.as_slice(),
            )
        })
        .collect()
}

fn assert_reference(
    result: &Results,
    notes: &[&Note],
    query: &str,
    options: &reference::Options,
    offset: usize,
    limit: usize,
) {
    let rows = notes
        .iter()
        .map(|note| note.fields.clone())
        .collect::<Vec<_>>();
    let expected =
        reference::search_text(&rows, &Text::from(query), options, &mut Fuel::new(u64::MAX))
            .unwrap();
    assert_eq!(
        result_bits(result),
        expected
            .iter()
            .skip(offset)
            .take(limit)
            .map(|hit| {
                (
                    &notes[hit.position].key,
                    hit.score.to_bits(),
                    hit.spans.as_slice(),
                )
            })
            .collect::<Vec<_>>(),
        "query {query:?}"
    );
    assert_eq!(result.work.documents_read, result.hits.len());
}

#[test]
fn indexed_windows_agree_with_reference_and_keep_cursor_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    let mut notes = (0..95)
        .map(|n| {
            let words = [
                "",
                "café",
                "cafe\u{301}",
                "tea teapot",
                "teapot",
                "春季",
                "c",
                "tea tea",
            ];
            let mut note = Note::new(
                n,
                words[(n % 8) as usize],
                words[((n * 7 + 11) % 8) as usize],
            );
            note.existence = (n % 3) as u32;
            note.contribution = note.existence;
            note
        })
        .collect::<Vec<_>>();
    notes[5].fields[0] =
        Text::from_utf16(&[b'c' as u16, 0xd800, b't' as u16, b'e' as u16, b'a' as u16]);
    seed(&mut store, FIRST, &notes);
    let old = notes.remove(7);
    let moved = notes[12].clone();
    notes[12].position = 200;
    store
        .write(|writer| {
            change(writer, FIRST, Some(&old), None)?;
            change(writer, FIRST, Some(&moved), Some(&notes[12]))
        })
        .unwrap();
    notes.sort_by_key(|note| note.position);

    let mut reader = store.reader().unwrap();
    for classes in [&[0][..], &[0, 2], &[0, 1, 2]] {
        let mut viewer = Viewer::new(classes);
        let readable = notes
            .iter()
            .filter(|note| classes.contains(&note.contribution))
            .collect::<Vec<_>>();
        for query in ["", "c", "cafe", "tea tea", "tea cafe", "春", "te"] {
            for (any, prefix) in [(false, false), (true, false), (false, true), (true, true)] {
                let options = reference::Options {
                    weights: Some(vec![2.0, 0.75]),
                    any,
                    prefix,
                };
                let first = search(
                    &mut reader,
                    &source(FIRST),
                    &mut viewer,
                    query,
                    &options,
                    window(7),
                    RowMode::Strict,
                )
                .unwrap();
                assert_reference(&first, &readable, query, &options, 0, 7);
                if let Some(hit) = first.hits.last() {
                    let second = search(
                        &mut reader,
                        &source(FIRST),
                        &mut viewer,
                        query,
                        &options,
                        Window {
                            offset: 1,
                            limit: 6,
                            after: Some(&hit.cursor),
                        },
                        RowMode::Strict,
                    )
                    .unwrap();
                    assert_reference(&second, &readable, query, &options, first.hits.len() + 1, 6);
                }
            }
        }
    }
}

fn segments(db: &Connection) -> usize {
    db.query_row(
        "SELECT count(DISTINCT segid) FROM search_00000001_idx",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

#[test]
fn text_merge_skips_small_indexes_and_position_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    let note = Note::new(1, "message", "body");
    seed(&mut store, FIRST, std::slice::from_ref(&note));
    store.take_work();
    let moved = Note {
        position: 2,
        ..note.clone()
    };
    store
        .write(|w| change(w, FIRST, Some(&note), Some(&moved)))
        .unwrap();
    store.write(|_| Ok(())).unwrap();
    assert_eq!(store.take_work().transactions, 2);
}

#[test]
fn text_merge_limits_synchronous_work_at_multiple_levels_and_under_pressure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    store.write(|w| w.begin_text_rebuild(FIRST)).unwrap();
    let db = Connection::open(&path).unwrap();
    let suffix = "x".repeat(3000);
    let note = |id| {
        let body = (0..12)
            .map(|n| format!("t{id}x{n}{suffix} "))
            .collect::<String>();
        Note::new(id, "message", &body)
    };
    // Only published indexes recover their queue on open. Reopening
    // during a rebuild lets the test accumulate a multi-level backlog.
    for id in 0..=140 {
        if id != 0 {
            drop(store);
            store = Store::open(&path).unwrap();
        }
        seed(&mut store, FIRST, &[note(id)]);
        if id == 15 {
            store.merge_text_index(FIRST).unwrap();
        }
        if id == 54 || id == 140 {
            let count = segments(&db);
            if id == 54 {
                assert!((40..=60).contains(&count), "{count}");
            } else {
                assert!(count >= 128, "{count}");
            }
            store.take_work();
            let original = note(id);
            let moved = Note {
                position: id + 1,
                ..original.clone()
            };
            store
                .write(|w| change(w, FIRST, Some(&original), Some(&moved)))
                .unwrap();
            let merges = store.take_work().transactions - 1;
            let attempts = merges + store.wal_budget_rollbacks();
            assert!(
                merges > 0 && attempts <= 4,
                "{attempts} attempts at {count} segments"
            );
            if count < 128 {
                assert_eq!(merges, 1);
            }
            let rollbacks = store.wal_budget_rollbacks();
            store.write(|_| Ok(())).unwrap();
            let retries =
                store.take_work().transactions - 1 + (store.wal_budget_rollbacks() - rollbacks);
            if count < 128 {
                assert_eq!(retries, 0);
            } else {
                // The last attempt under pressure exhausted its frame budget.
                assert!((1..=4).contains(&retries), "{retries} retries");
            }
        }
    }
}

#[test]
fn park_merges_an_idle_site_deferred_by_the_shared_attempt_limit() {
    park_with_five_sites(true);
}

#[test]
fn direct_park_recovers_the_fifth_text_merge_on_reopen() {
    park_with_five_sites(false);
}

fn park_with_five_sites(write_before_park: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = five_sites(&path, "body");
    if write_before_park {
        store.take_work();
        store.write(|_| Ok(())).unwrap();
        assert_eq!(store.take_work().transactions, 5);
    }
    let db = Connection::open(&path).unwrap();
    let pending = || {
        db.query_row(
            "SELECT count(DISTINCT segid) FROM search_00000005_idx",
            [],
            |row| row.get::<_, usize>(0),
        )
        .unwrap()
    };
    assert_eq!(pending(), 16);
    store.park().unwrap();
    if !write_before_park {
        assert_eq!(segments(&db), 1);
        assert_eq!(pending(), 16);
        let mut reopened = Store::open(&path).unwrap();
        reopened.write(|_| Ok(())).unwrap();
    }
    assert_eq!(pending(), 1);
}

fn descending_batch(store: &mut Store, count: u64) {
    create(store, SECOND);
    let notes = (0..count)
        .map(|id| Note::new(id, "message", "body"))
        .collect::<Vec<_>>();
    // Shared row numbers force a new FTS5 segment for each descending insert.
    seed(store, SECOND, &notes);
    store
        .write(|w| {
            for note in notes.iter().rev() {
                w.change_text_index(FIRST, None, note.project().as_ref())?;
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn text_maintenance_retires_at_the_segment_limit_without_a_wal_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    descending_batch(&mut store, 1792);
    let db = Connection::open(&path).unwrap();
    assert_eq!(segments(&db), 1792);
    store.merge_text_index(FIRST).unwrap();
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert_eq!(segments(&db), 1792);
    let ready: i64 = db
        .query_row("SELECT ready FROM search_formats WHERE idx=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(ready, -1);
}

#[test]
fn descending_text_batch_retires_before_exhausting_segment_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    store.write(|w| w.begin_text_rebuild(FIRST)).unwrap();
    descending_batch(&mut store, 2050);
    let db = Connection::open(&path).unwrap();
    let count = segments(&db);
    assert!((1792..2000).contains(&count), "{count}");
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert!(matches!(
        store.write(|w| w.finish_text_rebuild(FIRST)),
        Err(binding::Error::TextIndexRetired)
    ));
    drop(store);
    let mut reopened = Store::open(&path).unwrap();
    let extra = Note::new(2050, "later", "body");
    reopened
        .write(|w| change(w, FIRST, None, Some(&extra)))
        .unwrap();
    assert_eq!(segments(&db), count);
    assert!(matches!(
        reopened.write(|w| w.finish_text_rebuild(FIRST)),
        Err(binding::Error::TextIndexRetired)
    ));
    reopened
        .write(|w| {
            w.begin_text_rebuild(FIRST)?;
            w.change_text_index(FIRST, None, extra.project().as_ref())?;
            w.finish_text_rebuild(FIRST)
        })
        .unwrap();
    assert_eq!(ranked(&reopened, "later", false, 0, 1).hits.len(), 1);
}

#[test]
fn text_merge_survives_more_than_the_segment_limit_after_an_oversized_posting_list() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let others = [
        SECOND,
        Index { id: 3, fields: 2 },
        Index { id: 4, fields: 2 },
    ];
    for index in others {
        create(&mut store, index);
    }
    let small = |w: &Writer, id| {
        let note = Note::new(id, "small", "body");
        others
            .iter()
            .try_for_each(|&index| w.change_text_index(index, None, note.project().as_ref()))
    };
    for id in 0..15 {
        store.write(|w| small(w, id)).unwrap();
    }
    let body = "a ".repeat(180_000);
    let mut notes = (0..16)
        .map(|id| Note::new(id, if id == 0 { "last" } else { "" }, &body))
        .collect::<Vec<_>>();
    for note in &notes[..15] {
        seed(&mut store, FIRST, std::slice::from_ref(note));
    }
    // The next turn starts just after FIRST. Three small merges leave
    // one attempt for the large site before its page target must carry over.
    store
        .write(|w| {
            small(w, 15)?;
            change(w, FIRST, None, Some(&notes[15]))
        })
        .unwrap();
    assert_eq!(store.wal_budget_rollbacks(), 0);
    store.take_work();
    let marker = Note::new(16, "message", "body");
    seed(&mut store, FIRST, std::slice::from_ref(&marker));
    notes.push(marker);
    assert_eq!(store.take_work().transactions, 4);
    assert_eq!(store.wal_budget_rollbacks(), 1);

    // The 8, 2 and 1 page steps all have to finish the common term.
    // The fourth attempt can use the commit ceiling for that term.
    store.write(|_| Ok(())).unwrap();
    assert_eq!(store.wal_budget_rollbacks(), 4);
    assert_eq!(store.take_work().transactions, 2);
    for id in 17..=2072 {
        let note = Note::new(id, if id >= 2069 { "last" } else { "message" }, "body");
        store
            .write(|w| change(w, FIRST, None, Some(&note)))
            .unwrap_or_else(|error| panic!("append {id}: {error:?}"));
        notes.push(note);
    }
    assert!(segments(&Connection::open(&path).unwrap()) < 128);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    for term in ["last", "a"] {
        let result = ranked(&reopened, term, false, 0, 5);
        assert_eq!(result.hits.len(), 5);
        assert_reference(
            &result,
            &notes.iter().collect::<Vec<_>>(),
            term,
            &Default::default(),
            0,
            5,
        );
    }
}

#[test]
fn sustained_text_appends_survive_a_backlog_of_small_segments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let db = Connection::open(&path).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let large = "word ".repeat(1024);
    for ingress in 1..=2500 {
        let notes = [
            Note::new(
                2 * ingress,
                "message",
                if ingress <= 16 { &large } else { "body" },
            ),
            Note::new(
                2 * ingress + 1,
                if ingress == 2500 { "last" } else { "message" },
                "body",
            ),
        ];
        let event = QueuedEvent {
            ingress,
            principal: [3; 32],
            target: b"append".to_vec(),
            retry_key: None,
            plan_hash: [2; 32],
            arguments: Vec::new(),
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [4; 32],
            provenance: None,
        };
        let report = seq
            .submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    overlay
                        .upserts
                        .extend(notes.iter().map(|note| (NOTES, note.row())));
                    Ok(overlay)
                },
                BatchOptions {
                    write_plane: Some(Box::new(|w, _| {
                        for note in &notes {
                            w.change_text_index(FIRST, None, note.project().as_ref())?;
                        }
                        Ok(())
                    })),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("append {ingress}: {error:?}"));
        assert_eq!(report.accepted, 1);
        if ingress % 100 == 0 {
            let count = segments(&db);
            assert!(count < 128, "{count} segments at append {ingress}");
        }
    }
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert_eq!(ranked(&store, "last", false, 0, 1).hits.len(), 1);
}

#[test]
fn file_backed_backfill_stays_within_the_wal_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    // Wide tokens cross multiple 64-leaf boundaries in a single flush.
    let suffix = "a".repeat(3800);
    let notes = (0..320)
        .map(|id| {
            let body = (0..12)
                .map(|n| format!("t{id}x{n}{suffix} "))
                .collect::<String>();
            Note::new(id, if id == 319 { "last" } else { "message" }, &body)
        })
        .collect::<Vec<_>>();
    for batch in notes.chunks(8) {
        store
            .write(|w| batch.iter().try_for_each(|note| note.write(w)))
            .unwrap();
    }
    store.write(|w| w.begin_text_rebuild(FIRST)).unwrap();
    for (chunk, batch) in notes.chunks(8).enumerate() {
        store
            .write(|w| {
                batch
                    .iter()
                    .try_for_each(|note| w.change_text_index(FIRST, None, note.project().as_ref()))
            })
            .unwrap_or_else(|error| panic!("backfill chunk {chunk}: {error:?}"));
    }
    store.write(|w| w.finish_text_rebuild(FIRST)).unwrap();
    let db = Connection::open(&path).unwrap();
    // Wide batches can add more leaves than a single merge step consumes.
    // Explicit maintenance must still be able to compact the backlog.
    assert!(segments(&db) < 128);
    for _ in 0..64 {
        if segments(&db) < 32 {
            break;
        }
        store.merge_text_index(FIRST).unwrap();
    }
    assert!(segments(&db) < 32);
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert_eq!(ranked(&store, "last", false, 0, 1).hits.len(), 1);
}

/// The search tables are made with the first index. Before that, a build that
/// asked for the numbers would have to stop, because an empty answer would mean
/// that the list has no rows.
#[test]
fn a_store_without_search_tables_does_not_answer_that_no_row_has_a_number() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("space"));
    let numbers = |few| TextNumbers {
        after: 0,
        last: 10,
        few,
    };
    assert!(store.read(|s| s.text_numbering(NOTES)).is_err());
    for few in [false, true] {
        let rows = store.read(|s| s.text_backfill(NOTES, numbers(few)));
        assert!(rows.is_err());
    }
    create(&mut store, FIRST);
    assert_eq!(store.read(|s| s.text_numbering(NOTES)).unwrap(), None);
    for few in [false, true] {
        let rows = store.read(|s| s.text_backfill(NOTES, numbers(few)));
        assert!(rows.unwrap().is_none());
    }
}

#[test]
fn rows_get_their_numbers_in_steps_and_keep_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("space"));
    create(&mut store, FIRST);
    let id = |n: u8| -> [u8; 32] { std::array::from_fn(|at| if at == 31 { n } else { 0 }) };
    store
        .write(|w| {
            for n in 1..=5 {
                let mut row = Note::new(n, "title", "body").row();
                // Rows 2 and 4 belong to a person or a session.
                row.partition = u32::from(n % 2 == 0);
                w.upsert(NOTES, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let numbers = |store: &Store| -> Vec<Option<u64>> {
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                (1..=5)
                    .map(|n| s.text_number(NOTES.relation.0, &id(n)))
                    .collect()
            })
            .unwrap()
    };
    // A step ends after two rows of the list, also if one of them gets no
    // number. So the rows of others cannot make a step long.
    let mut after = vec![];
    let mut ends = vec![];
    while let Some(last) = store
        .write(|w| w.number_text_rows(NOTES, &after, true, 2))
        .unwrap()
    {
        ends.push(last.clone());
        after = last;
    }
    assert_eq!(ends, [id(2), id(4), id(5)]);
    let shared = numbers(&store);
    assert_eq!(
        shared.iter().map(Option::is_some).collect::<Vec<_>>(),
        [true, false, true, false, true]
    );
    assert!(shared[0] < shared[2] && shared[2] < shared[4]);
    // All rows at once: those with a number keep it.
    store
        .write(|w| w.number_text_rows(NOTES, &[], false, 10))
        .unwrap();
    let all = numbers(&store);
    assert!(all.iter().all(Option::is_some));
    assert_eq!([all[0], all[2], all[4]], [shared[0], shared[2], shared[4]]);
}

#[test]
fn long_words_preserve_prefixes_exact_matches_and_field_lengths() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    let boundary = "a".repeat(reference::MAX_TERM_BYTES);
    // The extra posting byte falls inside the two-byte Cyrillic letter.
    let notes = [
        Note::new(1, "first", &format!("{boundary}жmore tail")),
        Note::new(2, "second", &boundary),
    ];
    seed(&mut store, FIRST, &notes);
    let mut viewer = Viewer::new(&[0]);
    let mut reader = store.reader().unwrap();
    for (query, prefix) in [
        ("aaa", true),
        ("tail", false),
        (&boundary, false),
        (&boundary, true),
    ] {
        let options = reference::Options {
            prefix,
            ..Default::default()
        };
        let indexed = search(
            &mut reader,
            &source(FIRST),
            &mut viewer,
            query,
            &options,
            window(10),
            RowMode::Strict,
        )
        .unwrap();
        assert_reference(&indexed, &[&notes[0], &notes[1]], query, &options, 0, 10);
    }
    let oversized = format!("{boundary}x");
    for prefix in [false, true] {
        let mixed = format!("tail {oversized}");
        for (query, any) in [(&oversized, false), (&mixed, false), (&mixed, true)] {
            let result = search(
                &mut reader,
                &source(FIRST),
                &mut viewer,
                query,
                &reference::Options {
                    any,
                    prefix,
                    ..Default::default()
                },
                window(10),
                RowMode::Strict,
            );
            assert!(matches!(result, Err(SearchError::NeedsRebuild)));
        }
    }
    store
        .write(|writer| change(writer, FIRST, Some(&notes[0]), None))
        .unwrap();
    let options = reference::Options {
        prefix: true,
        ..Default::default()
    };
    let indexed = search(
        &mut reader,
        &source(FIRST),
        &mut viewer,
        "aaa",
        &options,
        window(10),
        RowMode::Strict,
    )
    .unwrap();
    assert_reference(&indexed, &[&notes[1]], "aaa", &options, 0, 10);
}

#[test]
fn query_punctuation_is_never_fts_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    let notes = [
        Note::new(0, "NEAR AND OR NOT", "f_1 secret"),
        Note::new(1, "secret", "f_1 OR"),
        Note::new(2, "unbalanced", "and"),
    ];
    seed(&mut store, FIRST, &notes);
    let readable = notes.iter().collect::<Vec<_>>();
    let mut viewer = Viewer::new(&[0]);
    let mut reader = store.reader().unwrap();
    for query in [
        "\"",
        "*",
        "()",
        "^",
        "NEAR",
        "AND",
        "OR",
        "NOT",
        "f_1:secret",
        "\"unbalanced",
        "NEAR(secret OR AND)*",
    ] {
        let options = reference::Options {
            any: true,
            ..Default::default()
        };
        let indexed = search(
            &mut reader,
            &source(FIRST),
            &mut viewer,
            query,
            &options,
            window(10),
            RowMode::Strict,
        )
        .unwrap();
        assert_reference(&indexed, &readable, query, &options, 0, 10);
    }
}

#[test]
fn withheld_part_postings_and_rows_are_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    seed(
        &mut store,
        FIRST,
        &[
            Note::new(0, "match matching match", "match"),
            Note::new(1, "other", ""),
        ],
    );
    let mut viewer = Viewer::new(&[0]);
    let options = reference::Options {
        prefix: true,
        ..Default::default()
    };
    let run = |store: &Store, viewer: &mut Viewer| {
        search(
            &mut store.reader().unwrap(),
            &source(FIRST),
            viewer,
            "match match",
            &options,
            window(10),
            RowMode::Strict,
        )
        .unwrap()
    };
    let baseline = run(&store, &mut viewer);
    assert_eq!(
        baseline.work,
        search::Work {
            parts_read: 1,
            postings_read: 7,
            candidates_read: 1,
            rows_scored: 1,
            documents_read: 1
        }
    );
    for first in (2..100_002).step_by(256) {
        let hidden = (first..(first + 256).min(100_002))
            .map(|n| {
                let mut note = Note::new(n, "match matching match", "match");
                note.existence = 8;
                note.contribution = 8;
                note
            })
            .collect::<Vec<_>>();
        seed(&mut store, FIRST, &hidden);
        store.merge_text_index(FIRST).unwrap();
    }
    let after = run(&store, &mut viewer);
    assert_eq!(result_bits(&baseline), result_bits(&after));
    assert_eq!(baseline.work, after.work);
    assert_eq!(baseline.label, after.label);
    assert_eq!(baseline.audit_required, after.audit_required);

    let mut unrelated = Note::new(1, "match", "");
    unrelated.key.relation = OTHER.relation.0;
    let inspect = Connection::open(&path).unwrap();
    inspect
        .execute_batch(
            "CREATE TRIGGER reject_search_member_insert BEFORE INSERT ON search_members BEGIN
            SELECT RAISE(ABORT, 'unexpected search update');
         END;",
        )
        .unwrap();
    store.write(|writer| unrelated.write(writer)).unwrap();
    let after_unrelated = run(&store, &mut viewer);
    assert_eq!(result_bits(&baseline), result_bits(&after_unrelated));
    assert_eq!(baseline.work, after_unrelated.work);
}

#[test]
fn text_site_lookups_follow_publication_without_scanning_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    let mut reader = store.reader().unwrap();
    let definition = [7; 32];
    let mut check = |expected| {
        reader.read(|_| Ok(())).unwrap();
        reader.take_work();
        reader
            .read(|s| {
                assert_eq!(s.text_site(&definition)?, expected);
                assert_eq!(
                    s.published_text_sites(&definition)?
                        .get(definition.as_slice())
                        .copied(),
                    expected
                );
                assert_eq!(s.retired_directory_text_site(&definition)?, None);
                assert!(s.unfinished_directory_text_sites(&definition)?.is_empty());
                Ok(())
            })
            .unwrap();
        let work = reader.take_work();
        assert!(work.read_steps < 350, "{work:?}");
    };
    check(None);
    store
        .write(|w| w.directory_text_ordinal(&definition))
        .unwrap();
    check(None);
    store
        .write(|w| {
            assert!(w.prepare_text_site(FIRST, &definition)?);
            w.publish_text_site(FIRST, &definition)
        })
        .unwrap();
    check(Some(FIRST.id));
    store.write(|w| w.unpublish_text_site(FIRST)).unwrap();
    check(None);
}

/// A row that a filter leaves out still counts in the answer, since the search
/// tested a value of it. A strict search is refused where it may not read that
/// value (SEARCH-39).
#[test]
fn a_strict_search_finds_the_classes_of_the_rows_that_a_filter_tested() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    store
        .write(|writer| {
            assert!(writer.prepare_text_site(FIRST, b"search")?);
            writer.publish_text_site(FIRST, b"search")
        })
        .unwrap();
    let class = |store: &mut Store, components: &[u32]| {
        store
            .write(|writer| writer.text_class(FIRST, components))
            .unwrap()
    };
    let (open, secret) = (class(&mut store, &[0]), class(&mut store, &[0, 7]));
    assert_eq!(class(&mut store, &[0]), open);
    let key = RowKey {
        relation: NOTES.relation.0,
        id: vec![1; 32],
    };
    let texts = [Text::from("alpha"), Text::from("")];
    let write = |store: &mut Store, old: Option<&[_]>, new: Option<&[_]>| {
        let document = |tested| Document {
            key: &key,
            position: 1,
            existence: 0,
            contribution: open,
            equality: b"left out",
            fields: &texts,
            tested,
        };
        let (old, new) = (old.map(document), new.map(document));
        store
            .write(|writer| writer.change_text_index(FIRST, old.as_ref(), new.as_ref()))
            .unwrap();
    };
    let held = |store: &Store, key: &[u8]| {
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                // A key that only tests a row makes no part to search.
                assert_eq!(s.text_classes_for(FIRST, key)?, []);
                s.text_presence(FIRST, key)
            })
            .unwrap()
    };
    let refused = |store: &Store| {
        let sources = [Source {
            index: FIRST,
            equality: b"room",
        }];
        let found = search(
            &mut store.reader().unwrap(),
            &sources,
            &mut Viewer::new(&[0, open]),
            "alpha",
            &Default::default(),
            window(10),
            RowMode::Strict,
        );
        let refused = matches!(found, Err(SearchError::Withheld));
        assert!(refused || found.unwrap().hits.is_empty());
        refused
    };

    let first = [(b"room".to_vec(), secret), (b"day".to_vec(), open)];
    write(&mut store, None, Some(&first));
    assert_eq!(held(&store, b"room"), [(secret, vec![0, 7])]);
    assert_eq!(held(&store, b"day"), [(open, vec![0])]);
    assert_eq!(held(&store, b"other"), []);
    assert!(refused(&store));

    // A change of the class alone is a change of the row.
    let second = [(b"room".to_vec(), open)];
    write(&mut store, Some(&first), Some(&second));
    assert_eq!(held(&store, b"room"), [(open, vec![0])]);
    assert_eq!(held(&store, b"day"), []);
    assert!(!refused(&store));

    write(&mut store, Some(&second), None);
    assert_eq!(held(&store, b"room"), []);
}

#[test]
fn t_search_3_withheld_matches_cannot_make_a_readable_rare_word_common() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rare.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    // Only the rare-word rule can retain the oldest match beyond the recent window.
    let visible = (0..10_002)
        .map(|n| Note::new(n, if n == 0 { "rare" } else { "other" }, "common"))
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &visible);
    let options = reference::Options {
        any: true,
        ..Default::default()
    };
    let mut viewer = Viewer::new(&[0]);
    let mut run = |store: &Store| {
        let result = search(
            &mut store.reader().unwrap(),
            &source(FIRST),
            &mut viewer,
            "rare common",
            &options,
            window(5),
            RowMode::Strict,
        )
        .unwrap();
        let stats: (usize, f64, f64, usize, usize) = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT a.n_rows, 1.0*a.n_tokens/a.n_rows, 1.0*b.n_tokens/b.n_rows, r.df, c.df
                 FROM search_parts p
                 JOIN search_stats a USING(part) JOIN search_stats b USING(part)
                 JOIN search_term_stats r USING(part) JOIN search_term_stats c USING(part)
                 WHERE p.idx=? AND p.conf=0 AND a.field=0 AND b.field=1
                   AND r.term='rare' AND c.term='common'",
                [FIRST.id],
                |row| row.try_into(),
            )
            .unwrap();
        (result, stats)
    };
    let (before, stats) = run(&store);
    assert_eq!(stats, (10_002, 1.0, 1.0, 1, 10_002));
    assert_eq!(before.work.rows_scored, 10_001);
    assert_eq!(before.hits[0].cursor.position, 0);
    assert_reference(
        &before,
        &visible.iter().collect::<Vec<_>>(),
        "rare common",
        &options,
        0,
        5,
    );
    let hidden = (10_002..20_003)
        .map(|n| {
            let mut note = Note::new(n, "rare rare rare", "rare rare");
            note.existence = 8;
            note.contribution = 8;
            note
        })
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &hidden);
    let (after, updated) = run(&store);
    assert_eq!(updated, stats);
    assert_eq!(result_bits(&after), result_bits(&before));
    assert_eq!(after.label, before.label);
    assert_eq!(after.work, before.work);
}

#[test]
fn index_and_statistics_match_rebuild_through_changes_recovery_and_parking() {
    use commonfabric_core_store::park::{ParkSchedule, ParkedSpace, SpaceLifecycle};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let mut notes = BTreeMap::<u64, Note>::new();
    let mut viewer = Viewer::new(&[0, 1]);
    let options = reference::Options {
        prefix: true,
        any: true,
        ..Default::default()
    };

    for step in 0..36 {
        let key = step * 7 % 13;
        let prior = notes.get(&key).cloned();
        let mut next = Note::new(
            key,
            ["blue", "black", "brown blå"][(step % 3) as usize],
            "blue black",
        );
        next.position = step;
        next.contribution = (step % 2) as u32;
        let new = (step % 5 != 4 || prior.is_none()).then_some(next);
        store
            .write(|writer| change(writer, FIRST, prior.as_ref(), new.as_ref()))
            .unwrap();
        if let Some(new) = new {
            notes.insert(key, new);
        } else {
            notes.remove(&key);
        }

        if step == 20 {
            drop(store);
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "leaves_a_search_write_uncommitted"])
                .env("CF_CRASH_TEXT_SEARCH_DB", &path)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(71));
            store = Store::open(&path).unwrap();
        }

        // Rebuild in separate transactions as an index added by a plan upgrade.
        store
            .write(|writer| writer.begin_text_rebuild(SECOND))
            .unwrap();
        assert!(matches!(
            search(
                &mut store.reader().unwrap(),
                &source(SECOND),
                &mut viewer,
                "bl",
                &options,
                window(30),
                RowMode::Strict,
            ),
            Err(SearchError::NeedsRebuild)
        ));
        for group in notes.values().collect::<Vec<_>>().chunks(7) {
            store
                .write(|writer| {
                    for note in group {
                        let projection = note.project().unwrap();
                        writer.change_text_index(SECOND, None, Some(&projection))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        store
            .write(|writer| writer.finish_text_rebuild(SECOND))
            .unwrap();
        let mut reader = store.reader().unwrap();
        let original = search(
            &mut reader,
            &source(FIRST),
            &mut viewer,
            "bl",
            &options,
            window(30),
            RowMode::Strict,
        )
        .unwrap();
        let rebuilt = search(
            &mut reader,
            &source(SECOND),
            &mut viewer,
            "bl",
            &options,
            window(30),
            RowMode::Strict,
        )
        .unwrap();
        let mut ordered = notes.values().collect::<Vec<_>>();
        ordered.sort_by_key(|note| note.position);
        assert_reference(&original, &ordered, "bl", &options, 0, 30);
        assert_eq!(result_bits(&original), result_bits(&rebuilt));
        assert_eq!(original.work, rebuilt.work);

        let inspect = Connection::open(&path).unwrap();
        let statistics = |index: Index| {
            let mut statement = inspect
                .prepare(
                    "SELECT conf, field, n_rows, n_tokens FROM search_parts
                 JOIN search_stats USING (part) WHERE idx = ? ORDER BY conf, field",
                )
                .unwrap();
            statement
                .query_map([index.id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(statistics(FIRST), statistics(SECOND));
    }

    // Undo a committed move, then verify it survives each park and wake.
    let prior = notes.get(&0).unwrap().clone();
    let mut moved = prior.clone();
    moved.position += 1000;
    store
        .write(|writer| change(writer, FIRST, Some(&prior), Some(&moved)))
        .unwrap();
    store
        .write(|writer| change(writer, FIRST, Some(&moved), Some(&prior)))
        .unwrap();
    store.park().unwrap();

    let mut lifecycle = SpaceLifecycle::new(ParkedSpace::new(path));
    for _ in 0..2 {
        let mut ordered = notes.values().collect::<Vec<_>>();
        ordered.sort_by_key(|note| note.position);
        let (actual, _) = lifecycle
            .open_space(0, |_| Ok(()))
            .unwrap()
            .read(|snapshot| {
                let mut access = Access {
                    known_existence: &viewer.existence,
                    readable: &viewer.readable,
                    dictionary: &mut viewer.dictionary,
                    mode: RowMode::Strict,
                };
                Ok(snapshot
                    .search_text(
                        &source(FIRST),
                        &mut access,
                        &Text::from("bl"),
                        &options,
                        window(30),
                        |snapshot, _, key| stored_fields(snapshot, key),
                    )
                    .unwrap())
            })
            .unwrap();
        assert_reference(&actual, &ordered, "bl", &options, 0, 30);
        lifecycle
            .park(&ParkSchedule::default(), |_| Ok(()))
            .unwrap();
        assert!(lifecycle.is_parked());
    }
}

#[test]
#[ignore = "child process entry point for text search crash recovery"]
fn leaves_a_search_write_uncommitted() {
    let Some(path) = std::env::var_os("CF_CRASH_TEXT_SEARCH_DB") else {
        return;
    };
    let mut store = Store::open(path).unwrap();
    store
        .write::<()>(|writer| {
            let note = Note::new(2000, "blue", "blow");
            change(writer, FIRST, None, Some(&note))?;
            std::process::exit(71);
        })
        .unwrap();
}

#[test]
fn removal_erases_old_tokens_from_database_and_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    const FIRST_TOKEN: &str = "orchidplainswoodpeckerjanuary";
    const NEXT_TOKEN: &str = "basaltmountainsalamanderseptember";
    let first = Note::new(1, FIRST_TOKEN, "");
    let oversized = format!("{NEXT_TOKEN}{}", "z".repeat(reference::MAX_TERM_BYTES));
    let second = Note::new(1, &oversized, "");
    store
        .write(|writer| change(writer, FIRST, None, Some(&first)))
        .unwrap();

    let db = Connection::open(&path).unwrap();
    let uses_secure_delete: i64 = db
        .query_row(
            "SELECT v FROM search_00000001_config WHERE k = 'secure-delete'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(uses_secure_delete, 1);
    let wal = path.with_extension("sqlite-wal");
    let contains = |path: &Path, needle: &str| {
        std::fs::read(path)
            .unwrap_or_default()
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    assert!(contains(&path, FIRST_TOKEN) || contains(&wal, FIRST_TOKEN));
    store
        .write(|writer| change(writer, FIRST, Some(&first), Some(&second)))
        .unwrap();
    assert!(contains(&path, NEXT_TOKEN) || contains(&wal, NEXT_TOKEN));
    store
        .write(|writer| change(writer, FIRST, Some(&second), None))
        .unwrap();

    store
        .retain_and_reclaim(binding::Retention {
            keep_from: 0,
            now_ms: 0,
            retry_window_ms: 0,
            vacuum_pages: 64,
        })
        .unwrap();
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    for token in [FIRST_TOKEN, NEXT_TOKEN] {
        assert!(!contains(&path, token), "{token} remains in SQLite");
        assert!(!contains(&wal, token), "{token} remains in WAL");
    }
}

#[test]
fn score_and_existence_labels_join_all_counted_classes_and_skip_requires_audit() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    let mut labeled = Note::new(1, "other words", "");
    labeled.contribution = 1;
    let mut blocked = Note::new(2, "match match", "");
    blocked.contribution = 2;
    let mut hit = Note::new(0, "match", "");
    hit.contribution = 3;
    seed(&mut store, FIRST, &[hit.clone(), labeled, blocked]);
    let mut reader = store.reader().unwrap();
    let mut viewer = Viewer::new(&[0, 1, 3]);
    let options = reference::Options::default();
    assert!(matches!(
        search(
            &mut reader,
            &source(FIRST),
            &mut viewer,
            "match",
            &options,
            window(10),
            RowMode::Strict
        ),
        Err(SearchError::Withheld)
    ));
    let skipped = search(
        &mut reader,
        &source(FIRST),
        &mut viewer,
        "match",
        &options,
        window(10),
        RowMode::Skip,
    )
    .unwrap();
    let expected = viewer
        .dictionary
        .join_ids(&viewer.readable[&1], &viewer.readable[&3])
        .unwrap();
    assert_eq!(skipped.label, expected);
    assert!(skipped.audit_required);
    assert_eq!(skipped.work.candidates_read, 1);
    assert_eq!(skipped.work.postings_read, 1);
    assert_eq!(skipped.work.parts_read, 2);
    assert_eq!(skipped.hits[0].cursor.row, hit.key);
}

#[test]
fn union_scores_composed_maps_and_filter_parts_as_one_collection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    create(&mut store, SECOND);

    // Compose a row-local mapping with field extraction, and a fixed
    // predicate with one parameter comparison. Each branch has its own index.
    let map_fields = |mut fields: Vec<Text>| {
        let title = String::from_utf16(&fields[0].to_utf16()).unwrap();
        fields[0] = Text::from(format!("{} {}", title.to_uppercase(), title).as_str());
        fields
    };
    let map = |note: &Note| {
        let mut mapped = note.clone();
        mapped.fields = map_fields(mapped.fields);
        mapped
    };
    let mut notes = (0..40)
        .map(|number| {
            let mut note = Note::new(
                number,
                if number % 3 == 0 { "news" } else { "newspaper" },
                "new notes",
            );
            note.room = vec![(number % 2) as u8];
            note.active = number % 5 != 4;
            if number % 7 < 3 {
                note.key.relation = OTHER.relation.0;
            }
            note
        })
        .collect::<Vec<_>>();
    let index = |note: &Note| {
        if note.key.relation == NOTES.relation.0 {
            FIRST
        } else {
            SECOND
        }
    };
    let apply = |writer: &Writer<'_>, old: Option<&Note>, new: &Note| {
        let old_map = old.map(map);
        let projected = map(new);
        writer.change_text_index(
            index(new),
            old_map.as_ref().and_then(Note::project).as_ref(),
            projected.project().as_ref(),
        )?;
        new.write(writer)
    };
    store
        .write(|writer| {
            for note in &notes {
                apply(writer, None, note)?;
            }
            Ok(())
        })
        .unwrap();
    let mut viewer = Viewer::new(&[0]);
    let mut reader = store.reader().unwrap();
    let options = reference::Options {
        prefix: true,
        ..Default::default()
    };
    let inspect = Connection::open(&path).unwrap();
    let version = || {
        inspect
            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    for step in 0..12 {
        let previous = notes[step].clone();
        notes[step].active = !previous.active;
        notes[step].room[0] ^= 1;
        store
            .write(|writer| apply(writer, Some(&previous), &notes[step]))
            .unwrap();
        let before = version();
        for room in [0, 1] {
            let equality = [room];
            let sources = [
                Source {
                    index: FIRST,
                    equality: &equality,
                },
                Source {
                    index: SECOND,
                    equality: &equality,
                },
            ];
            let mapped = [FIRST, SECOND]
                .into_iter()
                .flat_map(|branch| {
                    notes
                        .iter()
                        .filter(move |note| {
                            index(note) == branch && note.active && note.room == equality
                        })
                        .map(map)
                })
                .collect::<Vec<_>>();
            let mut access = Access {
                known_existence: &viewer.existence,
                readable: &viewer.readable,
                dictionary: &mut viewer.dictionary,
                mode: RowMode::Strict,
            };
            let actual = reader
                .read(|snapshot| {
                    Ok(snapshot.search_text(
                        &sources,
                        &mut access,
                        &Text::from("new new"),
                        &options,
                        window(7),
                        |snapshot, _, key| stored_fields(snapshot, key).map(map_fields),
                    ))
                })
                .unwrap()
                .unwrap();
            assert_reference(
                &actual,
                &mapped.iter().collect::<Vec<_>>(),
                "new new",
                &options,
                0,
                7,
            );
            assert_eq!(actual.work.parts_read, 2);
            assert_eq!(actual.work.candidates_read, mapped.len());
            // Every mapped row has one exact "new" and three prefix matches.
            assert_eq!(actual.work.postings_read, mapped.len() * 4);
        }
        assert_eq!(version(), before);
    }
}

#[test]
#[ignore = "run in release mode to measure cold and warm SQLite search"]
fn benchmark_10_000_topics() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("topics.sqlite"));
    create(&mut store, FIRST);
    let options = reference::Options::default();
    let dictionary = [
        "thread",
        "notes",
        "conversation",
        "action",
        "agenda",
        "decision",
        "project",
        "summary",
    ];
    for low in (0..10_000).step_by(32) {
        let notes = (low..(low + 32).min(10_000))
            .map(|id| {
                let mut body = (0..199)
                    .map(|position| dictionary[(id + position) % dictionary.len()])
                    .collect::<Vec<_>>()
                    .join(" ");
                use std::fmt::Write;
                write!(body, " topic{id}").unwrap();
                Note::new(
                    id as u64,
                    if id % 97 == 0 {
                        "archipelago topic"
                    } else {
                        "general topic"
                    },
                    &body,
                )
            })
            .collect::<Vec<_>>();
        seed(&mut store, FIRST, &notes);
        if low % (32 * 8) == 0 {
            store.merge_text_index(FIRST).unwrap();
        }
    }
    let mut viewer = Viewer::new(&[0]);
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    for _ in 0..21 {
        let mut reader = store.reader().unwrap();
        for timings in [&mut cold, &mut warm] {
            let start = Instant::now();
            let result = search(
                &mut reader,
                &source(FIRST),
                &mut viewer,
                "archipelago",
                &options,
                window(20),
                RowMode::Strict,
            )
            .unwrap();
            timings.push(start.elapsed());
            assert_eq!(
                result.work,
                search::Work {
                    parts_read: 1,
                    postings_read: 104,
                    candidates_read: 104,
                    rows_scored: 104,
                    documents_read: 20
                }
            );
        }
    }
    cold.sort_unstable();
    warm.sort_unstable();
    println!(
        "10,000 topics, 200 words each: median cold pager {:?}, warm pager {:?} (104 postings, 104 candidates, 20 rows loaded)",
        cold[cold.len() / 2],
        warm[warm.len() / 2]
    );
    assert!(warm[warm.len() / 2] < Duration::from_millis(5));
    assert!(cold[cold.len() / 2] < Duration::from_millis(5));
}

#[test]
fn sqlite_reports_its_version_and_refuses_extension_loading() {
    let db = Connection::open_in_memory().unwrap();
    let version: String = db
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .unwrap();
    assert_eq!(search::sqlite_version(), version);
    assert!(rusqlite::version_number() >= 3_042_000);
    let error = db
        .query_row("SELECT load_extension('')", [], |_| Ok(()))
        .unwrap_err();
    let message = error.to_string();
    let omit_requested = option_env!("LIBSQLITE3_FLAGS")
        .is_some_and(|flags| flags.contains("SQLITE_OMIT_LOAD_EXTENSION"));
    assert!(
        message.contains("no such function: load_extension")
            || (!omit_requested && message.contains("not authorized")),
        "{message}"
    );
}

fn ranked(store: &Store, query: &str, any: bool, offset: usize, limit: usize) -> Results {
    let mut reader = store.reader().unwrap();
    reader.take_work();
    let result = search(
        &mut reader,
        &source(FIRST),
        &mut Viewer::new(&[0, 1]),
        query,
        &reference::Options {
            any,
            ..Default::default()
        },
        Window {
            offset,
            limit,
            after: None,
        },
        RowMode::Strict,
    )
    .unwrap();
    assert_eq!(reader.take_work().rows_decoded, result.hits.len() as u64);
    result
}

#[test]
fn t_search_18_only_the_window_reads_text() {
    // SQLite shares its page eviction list across connections. Another test
    // can evict the pages between the warmup and the measured lookup.
    const CHILD: &str = "CF_TEXT_READS_CHILD";
    if std::env::var_os(CHILD).is_some() {
        check_text_reads(100_000);
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
#[ignore = "million-row scale measurement"]
fn t_search_18_million_row_postings() {
    check_text_reads(1_000_000);
}

fn check_text_reads(large: u64) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("pages.sqlite"));
    create(&mut store, FIRST);
    let mut start = 0;
    let mut pages = vec![];
    for size in [1_000, large] {
        for low in (start..size).step_by(256) {
            let notes = (low..size.min(low + 256))
                .map(|n| {
                    Note::new(
                        n,
                        if n == 5 {
                            "needle"
                        } else if n == 4 {
                            "nearby"
                        } else {
                            "other"
                        },
                        "word",
                    )
                })
                .collect::<Vec<_>>();
            seed(&mut store, FIRST, &notes);
        }
        start = size;
        let mut reader = store.reader().unwrap();
        let mut viewer = Viewer::new(&[0]);
        let mut read = |reader: &mut Reader, query| {
            search(
                reader,
                &source(FIRST),
                &mut viewer,
                query,
                &Default::default(),
                window(1),
                RowMode::Strict,
            )
            .unwrap()
        };
        // Measure a second distinct lookup on a reader with the catalog
        // and branch pages warm. No common lists are traversed to prime it.
        read(&mut reader, "nearby");
        reader.take_work();
        let found = read(&mut reader, "needle");
        let work = reader.take_work();
        assert_eq!(found.work.rows_scored, 1);
        assert_eq!(found.work.postings_read, 1);
        assert_eq!(work.rows_decoded, 1);
        assert_eq!(found.hits[0].cursor.position, 5);
        pages.push(work.pages_read);
        let page = ranked(&store, "word", false, 913, 17);
        assert_eq!(page.work.documents_read, 17);
    }
    assert_eq!(pages[0], pages[1]);
}

#[test]
fn t_search_19_rare_words_prune_only_below_the_worst_winner() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("prune.sqlite"));
    create(&mut store, FIRST);
    let notes = (0..15_000)
        .map(|n| {
            let rare = if n < 1_200 { "rare" } else { "" };
            let common = if n % 10 == 9 { "other" } else { "common" };
            Note::new(
                n,
                &format!("{rare} {common}"),
                if n % 3 == 0 { "also also" } else { "also" },
            )
        })
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &notes);
    for any in [true, false] {
        for query in [
            "rare common",
            "also rare common",
            "common rare also",
            "rare also",
        ] {
            let result = ranked(&store, query, any, 0, 2000);
            assert_eq!(result.hits.len(), 1000);
            assert_eq!(
                result.work.rows_scored,
                if any || !query.contains("common") {
                    1200
                } else {
                    1080
                }
            );
            assert_reference(
                &result,
                &notes.iter().collect::<Vec<_>>(),
                query,
                &reference::Options {
                    any,
                    ..Default::default()
                },
                0,
                2000,
            );
        }
    }
    assert!(ranked(&store, "common", true, 1000, 9).hits.is_empty());

    // A common word near saturation can beat a rarer one. Replacing
    // k1 + 1 by k1 in the upper bound would discard this winner.
    let mut store = self::store(&dir.path().join("saturation.sqlite"));
    create(&mut store, FIRST);
    let notes = (0..3200)
        .map(|n| {
            let text = if n < 1000 {
                "rare x x x".into()
            } else if n == 1000 {
                "often ".repeat(80)
            } else if n < 2500 {
                "often x x x".into()
            } else {
                "x x x x".into()
            };
            Note::new(n, &text, &text)
        })
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &notes);
    let hits = ranked(&store, "rare often", true, 0, 1000);
    assert_eq!(hits.hits[0].cursor.position, 1000);
    let idf = reference::inverse_frequencies(notes.len(), &[1000, 1500]).unwrap();
    assert!(hits.hits.last().unwrap().cursor.score > idf[1] * 2.0 * 1.2);
    assert_reference(
        &hits,
        &notes.iter().collect::<Vec<_>>(),
        "rare often",
        &reference::Options {
            any: true,
            ..Default::default()
        },
        0,
        1000,
    );
}

#[test]
fn t_search_20_last_entries_across_classes_and_early_rare_matches() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("recent.sqlite"));
    create(&mut store, FIRST);
    let mut notes = (0..100_000)
        .map(|n| {
            let mut note = Note::new(
                n,
                "one two three",
                if !(5..99_995).contains(&n) {
                    "rare"
                } else {
                    "other"
                },
            );
            note.contribution = (n % 2) as u32;
            note
        })
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &notes[..9999]);
    assert_eq!(
        ranked(&store, "one two three", false, 0, 50)
            .work
            .rows_scored,
        9999
    );
    seed(&mut store, FIRST, &notes[9999..]);
    for (query, any, expected) in [("one two three", false, 10_000), ("one rare", true, 10_010)] {
        let result = ranked(&store, query, any, 0, 1000);
        assert_reference(
            &result,
            &notes.iter().collect::<Vec<_>>(),
            query,
            &reference::Options {
                any,
                ..Default::default()
            },
            0,
            1000,
        );
        assert_eq!(result.work.rows_scored, expected);
        if any {
            assert!(
                result
                    .hits
                    .iter()
                    .take(5)
                    .map(|hit| hit.cursor.position)
                    .eq(0..5)
            );
            assert_eq!(result.hits[10].cursor.position, 89_995);
        } else {
            assert_eq!(result.hits[0].cursor.position, 90_000);
        }
    }
    let last = Note::new(100_000, "one two three one two three", "other");
    seed(&mut store, FIRST, std::slice::from_ref(&last));
    notes.push(last);
    let result = ranked(&store, "one two three", false, 0, 50);
    assert_eq!(result.work.rows_scored, 10_000);
    assert_eq!(result.hits[0].cursor.position, 100_000);
    assert_eq!(result.hits[1].cursor.position, 90_001);
}

#[test]
fn mounted_authors_share_the_collection_candidate_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("authors.sqlite"));
    create(&mut store, FIRST);
    let notes = (0..=10_000)
        .map(|n| {
            let mut note = Note::new(n, "one", "two");
            note.room = vec![(n % 2) as u8];
            note
        })
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &notes);
    let mut viewer = Viewer::new(&[0]);
    let mut access = Access {
        known_existence: &viewer.existence,
        readable: &viewer.readable,
        dictionary: &mut viewer.dictionary,
        mode: RowMode::Strict,
    };
    let ranked = store
        .read(|snapshot| {
            Ok(snapshot.rank_partitions(
                &[
                    Source {
                        index: FIRST,
                        equality: &[0],
                    },
                    Source {
                        index: FIRST,
                        equality: &[1],
                    },
                ],
                &mut access,
                &Text::from("one"),
                &reference::Options::default(),
            ))
        })
        .unwrap()
        .unwrap();
    assert_eq!(ranked.output.work.rows_scored, 10_000);
    assert_eq!(ranked.output.hits[0].cursor.position, 1);
}

fn five_sites(path: &Path, body: &str) -> Store {
    let mut store = store(path);
    let indexes = (1..=5)
        .map(|id| Index { id, fields: 2 })
        .collect::<Vec<_>>();
    for &index in &indexes {
        create(&mut store, index);
    }
    for id in 0..16 {
        let note = Note::new(id, "message", "body");
        let first = Note::new(id, "message", body);
        store
            .write(|w| {
                for &index in &indexes {
                    w.change_text_index(
                        index,
                        None,
                        if index == FIRST { &first } else { &note }
                            .project()
                            .as_ref(),
                    )?;
                }
                note.write(w)
            })
            .unwrap();
    }
    store
}

#[test]
fn empty_rebuild_replaces_deferred_text_merge() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = five_sites(&path, "body");
    let replacement = Index { id: 5, fields: 1 };
    store
        .write(|w| {
            w.begin_text_rebuild(replacement)?;
            w.finish_text_rebuild(replacement)
        })
        .unwrap();
    store.write(|_| Ok(())).unwrap();
    store.park().unwrap();
}

#[test]
fn short_leases_finish_indivisible_and_deferred_text_merges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    drop(five_sites(&path, &"a ".repeat(180_000)));
    let db = Connection::open(&path).unwrap();
    let counts = || {
        (1..=5)
            .map(|id| {
                db.query_row(
                    &format!("SELECT count(DISTINCT segid) FROM search_{id:08}_idx"),
                    [],
                    |r| r.get::<_, usize>(0),
                )
                .unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(), [16; 5]);
    for _ in 0..3 {
        Store::open(&path).unwrap().park().unwrap();
    }
    assert_eq!(counts(), [1; 5]);
}

#[test]
fn retired_text_cleanup_releases_only_orphaned_entry_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    create(&mut store, SECOND);
    let notes = (0..300)
        .map(|id| Note::new(id, "alpha", ""))
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &notes);
    seed(&mut store, SECOND, &notes[1..2]);
    let number = |store: &Store, i: usize| {
        store
            .read(|s| {
                s.text_number(
                    NOTES.relation.0,
                    notes[i].key.id.as_slice().try_into().unwrap(),
                )
            })
            .unwrap()
    };
    let before = [0, 1, 2].map(|i| number(&store, i).unwrap());
    store
        .write(|w| {
            w.unpublish_text_site(FIRST)?;
            // Reproduce a source deletion that bypassed text maintenance.
            for note in &notes[..2] {
                w.delete(NOTES, note.key.id.as_slice().try_into().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(number(&store, 0), Some(before[0]));
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    for _ in 0..32 {
        let progress = store
            .retain_and_reclaim(binding::Retention {
                keep_from: 0,
                now_ms: 0,
                retry_window_ms: 0,
                vacuum_pages: 64,
            })
            .unwrap();
        if !progress.cleanup_pending {
            break;
        }
    }
    assert_eq!(number(&store, 0), None);
    assert_eq!(number(&store, 1), Some(before[1]));
    assert_eq!(number(&store, 2), Some(before[2]));
    seed(&mut store, FIRST, &notes[..1]);
    assert!(number(&store, 0).unwrap() > before[2]);
}

#[test]
fn retired_text_recovers_numbers_after_table_drop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    store.write(|w| w.unpublish_text_site(FIRST)).unwrap();
    store.park().unwrap();

    // A retired database can have entry numbers left over from a purge
    // that dropped the table without recording a reconciliation cursor.
    let note = Note::new(1, "alpha", "");
    let db = Connection::open(&path).unwrap();
    assert!(
        db.query_row(
            "SELECT ready=-1 AND NOT EXISTS (
                SELECT 1 FROM sqlite_schema WHERE name='search_00000001')
             FROM search_formats WHERE idx=1",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    db.execute("DELETE FROM meta WHERE k='text_cleanup/1'", [])
        .unwrap();
    db.execute(
        "INSERT INTO search_rows(relation,id) VALUES (?,?)",
        rusqlite::params![note.key.relation, note.key.id],
    )
    .unwrap();
    let before = db.last_insert_rowid() as u64;
    drop(db);

    let number = |store: &Store| {
        store
            .read(|s| {
                s.text_number(
                    note.key.relation,
                    note.key.id.as_slice().try_into().unwrap(),
                )
            })
            .unwrap()
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(number(&store), Some(before));
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(number(&store), None);
    seed(&mut store, FIRST, std::slice::from_ref(&note));
    assert!(number(&store).unwrap() > before);
}

#[test]
fn retired_text_cleanup_erases_deleted_tokens_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let token = "retiredorchidplainswoodpeckerjanuary";
    let note = Note::new(1, token, "body");
    seed(&mut store, FIRST, std::slice::from_ref(&note));
    store.write(|w| w.unpublish_text_site(FIRST)).unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    store
        .write(|w| change(w, FIRST, Some(&note), None))
        .unwrap();
    store
        .retain_and_reclaim(binding::Retention {
            keep_from: 0,
            now_ms: 0,
            retry_window_ms: 0,
            vacuum_pages: 64,
        })
        .unwrap();
    store.park().unwrap();
    let store = Store::open(&path).unwrap();
    assert!(store.read(|s| s.text_site_retired(FIRST.id)).unwrap());
    store.park().unwrap();
    let db = Connection::open(&path).unwrap();
    for table in ["search_term_stats", "search_members", "search_rows"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'search_00000001*'",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        0
    );
    assert!(
        !std::fs::read(&path)
            .unwrap()
            .windows(token.len())
            .any(|w| w == token.as_bytes())
    );
}

#[test]
fn aborted_empty_rebuild_preserves_deferred_text_merge() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = five_sites(&path, "body");
    let result = store.write(|w| {
        w.begin_text_rebuild(Index { id: 5, fields: 1 })?;
        Err::<(), _>(binding::Error::Format("Abort rebuild"))
    });
    assert!(matches!(
        result,
        Err(binding::Error::Format("Abort rebuild"))
    ));
    store.park().unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(DISTINCT segid) FROM search_00000005_idx",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn short_leases_rotate_cleanup_and_retention_finishes_all_sites() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = five_sites(&path, "body");
    store
        .write(|w| {
            for id in 1..=5 {
                w.unpublish_text_site(Index { id, fields: 2 })?;
            }
            Ok(())
        })
        .unwrap();
    drop(store);
    let db = Connection::open(&path).unwrap();
    let leaves = || {
        db.query_row(
            "SELECT count(*) FROM search_00000005_data WHERE id>10",
            [],
            |r| r.get::<_, usize>(0),
        )
        .unwrap()
    };
    Store::open(&path).unwrap().park().unwrap();
    assert_eq!(leaves(), 16);
    Store::open(&path).unwrap().park().unwrap();
    assert_eq!(leaves(), 0);
    let mut store = Store::open(&path).unwrap();
    for _ in 0..10 {
        let progress = store
            .retain_and_reclaim(binding::Retention {
                keep_from: 0,
                now_ms: 0,
                retry_window_ms: 0,
                vacuum_pages: 64,
            })
            .unwrap();
        if !progress.cleanup_pending {
            break;
        }
    }
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM search_formats WHERE ready=-1",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        5
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'search_0000000?_data'",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM search_rows", [], |r| r
            .get::<_, usize>(0))
            .unwrap(),
        16
    );
}

#[test]
fn mail_merge_keeps_rare_reads_small_during_bulk_ingest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let db = Connection::open(&path).unwrap();
    let mut peak = 0;
    // A Zipf vocabulary mixes long shared position lists with new terms
    // in every batch. Each message has a searchable unique reference.
    for batch in 0..96 {
        let notes = (0..16)
            .map(|i| {
                let id = batch * 16 + i;
                let mut body = String::new();
                for rank in 1..=256 {
                    let word = format!(
                        "word{}{} ",
                        if rank > 128 { id * 256 + rank } else { rank },
                        "x".repeat(64)
                    );
                    body.push_str(&word);
                    body.push_str(&format!("t{rank} ").repeat(256 / rank as usize));
                }
                Note::new(id, &format!("reference{id}"), &body)
            })
            .collect::<Vec<_>>();
        seed(&mut store, FIRST, &notes);
        peak = peak.max(segments(&db));
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    }
    let mut reader = store.reader().unwrap();
    reader.take_work();
    let result = search(
        &mut reader,
        &source(FIRST),
        &mut Viewer::new(&[0]),
        "reference1",
        &Default::default(),
        window(1),
        RowMode::Strict,
    )
    .unwrap();
    let work = reader.take_work();
    assert_eq!(result.hits.len(), 1);
    assert_eq!(work.rows_decoded, 1);
    assert!(peak < 48, "{peak} segments");
    assert!(work.pages_read < 120, "{work:?}");
    assert_eq!(store.wal_budget_rollbacks(), 0);
}

#[test]
fn mail_merge_leaves_unrelated_writes_to_their_own_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let db = Connection::open(&path).unwrap();
    for id in 0..16 {
        seed(
            &mut store,
            FIRST,
            &[Note::new(id, "message", &"common ".repeat(4096))],
        );
    }
    assert_eq!(segments(&db), 16);
    let mut scalar = Note::new(99, "setting", "on");
    scalar.key.relation = OTHER.relation.0;
    store.take_work();
    store.write(|w| scalar.write(w)).unwrap();
    let work = store.take_work();
    assert_eq!(work.transactions, 1);
    assert_eq!(work.rows_written, 1);
    assert_eq!(segments(&db), 16);
    drop(store);
    Store::open(&path).unwrap().park().unwrap();
    assert_eq!(segments(&db), 1);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(ranked(&reopened, "common", false, 0, 16).hits.len(), 16);
}

#[test]
fn mail_merge_applies_backpressure_before_another_descending_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    create(&mut store, SECOND);
    let body = (0..350).map(|i| format!("word{i} ")).collect::<String>();
    let notes = (0..140)
        .map(|id| Note::new(id, "message", &body))
        .collect::<Vec<_>>();
    seed(&mut store, SECOND, &notes);
    store
        .write(|w| {
            notes
                .iter()
                .rev()
                .try_for_each(|note| w.change_text_index(FIRST, None, note.project().as_ref()))
        })
        .unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(segments(&db), 140);
    store.take_work();
    seed(&mut store, FIRST, &[Note::new(140, "last", "body")]);
    let work = store.take_work();
    assert!(segments(&db) < 128);
    assert!(work.transactions <= 5);
    assert_eq!(store.wal_budget_rollbacks(), 0);
    assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    drop(store);
    assert_eq!(
        ranked(&Store::open(&path).unwrap(), "last", false, 0, 1)
            .hits
            .len(),
        1
    );
}

#[test]
fn scheduled_text_merges_yield_to_writes_and_resume_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = five_sites(&path, "body");
    store.schedule_text_maintenance();
    let db = Connection::open(&path).unwrap();
    let first = Note::new(16, "message", "first");
    let edited = Note::new(16, "message", "edited");
    store.take_work();
    seed(&mut store, FIRST, std::slice::from_ref(&first));
    store
        .write(|w| change(w, FIRST, Some(&first), Some(&edited)))
        .unwrap();
    assert_eq!(store.take_work().transactions, 2);
    assert!(store.text_maintenance_pending());
    store.maintain_text_indexes().unwrap();
    assert_eq!(store.take_work().transactions, 1);
    assert!(store.text_maintenance_pending());
    drop(store);

    let mut store = Store::open(&path).unwrap();
    store.schedule_text_maintenance();
    assert!(store.text_maintenance_pending());
    for _ in 0..8 {
        store.take_work();
        store.maintain_text_indexes().unwrap();
        assert!(store.take_work().transactions <= 1);
    }
    assert!(!store.text_maintenance_pending());
    assert_eq!(segments(&db), 1);
    assert_eq!(ranked(&store, "edited", false, 0, 1).hits.len(), 1);
    assert!(ranked(&store, "first", false, 0, 1).hits.is_empty());
}

#[test]
fn scheduled_text_merges_leave_the_log_for_a_later_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    store.schedule_text_maintenance();
    for id in 0..16 {
        let body = (0..20_000)
            .map(|word| format!("w{id}x{word} "))
            .collect::<String>();
        seed(&mut store, FIRST, &[Note::new(id, "", &body)]);
    }
    // Waits for the checkpoints the writes above asked for.
    store.take_checkpoint_work().unwrap();

    store.take_work();
    for _ in 0..32 {
        store.maintain_text_indexes().unwrap();
    }
    assert!(!store.text_maintenance_pending());
    let merged = store.take_work();
    assert!(merged.transactions > 1);
    // Together the steps write more than one ordinary transaction may.
    let ordinary = binding::WAL_BATCH_FRAMES as u64 * 4096;
    assert!(merged.bytes_written > ordinary, "{merged:?}");
    assert_eq!(store.take_checkpoint_work().unwrap().syncs, 0);
    assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    assert_eq!(segments(&Connection::open(&path).unwrap()), 1);
}

#[cfg(feature = "test-support")]
#[test]
fn t_store_8_a_text_merge_drains_a_full_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("text.sqlite"));
    create(&mut store, FIRST);
    store.schedule_text_maintenance();
    for id in 0..16 {
        seed(&mut store, FIRST, &[Note::new(id, "", "message")]);
    }
    let pages = 2 * commonfabric_core_store::binding::COMMIT_PAGES as u32;
    store.fill_wal_for_test(pages).unwrap();
    // The merge does not wait for a copy of the log that is running.
    store.take_checkpoint_work().unwrap();
    let full = store.wal_bytes().unwrap();
    assert!(store.text_maintenance_pending());
    store.maintain_text_indexes().unwrap();
    assert!(store.wal_bytes().unwrap() < full);
}

#[test]
fn consecutive_oversized_postings_each_need_only_one_failed_probe_after_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.sqlite");
    let mut store = store(&path);
    create(&mut store, FIRST);
    let body = "a b ".repeat(90_000);
    for id in 0..16 {
        seed(&mut store, FIRST, &[Note::new(id, "", &body)]);
    }
    drop(store);

    // Both terms require the commit ceiling. The second gets a fresh
    // ordinary one-page probe before it can use the larger allowance.
    let mut store = Store::open(&path).unwrap();
    store.schedule_text_maintenance();
    for _ in 0..4 {
        store.maintain_text_indexes().unwrap();
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    }
    assert_eq!(store.wal_budget_rollbacks(), 2);
    assert_eq!(segments(&Connection::open(&path).unwrap()), 1);
}
