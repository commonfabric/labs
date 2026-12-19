//! Rebuild and search parity across source changes, recovery and plan upgrades.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, SiteId, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{Atom, FactoredLabel, Label, LabelDictionary};
use commonfabric_core_oplib::{Fuel, search as reference, text::Text};
use commonfabric_core_store::{
    binding::{self, Reader, Row, RowLabels, Snapshot, Store, Window as SourceWindow},
    kept::{Change, CommitError, Definition, Element, TextProjection},
    schema::{Index as SourceIndex, RelationKey, Value},
    search::{Access, Index, RowMode, SearchError, Source, Window},
};

const LINEAGE: LineageId = LineageId([13; 32]);
const NOTES: RelationKey = relation(1);
const ROOMS: RelationKey = relation(2);
const ROOM_INDEX: SearchIndexId = SearchIndexId(9);
const TAG_SITE: SiteId = SiteId([23; 32]);
const JOIN_SITE: SiteId = SiteId([24; 32]);
const QUERY_WORDS: &[&str] = &["plum", "pear", "blue", "red", "gold", "ink", "pink"];

const fn relation(id: u32) -> RelationKey {
    RelationKey {
        lineage: LINEAGE,
        relation: RelationId(id),
    }
}

#[derive(Clone, Copy)]
enum Collection {
    Tags,
    Joined,
}

impl Collection {
    const ALL: [Self; 2] = [Self::Tags, Self::Joined];

    fn definition(self, upgraded: bool) -> Definition {
        let relation = match self {
            Self::Tags => 3,
            Self::Joined => 4,
        };
        Definition {
            key: crate::relation(relation),
            indexes: BTreeMap::from([(relation, if upgraded { 2 } else { 1 })]),
        }
    }

    fn project(
        self,
        space: &SpaceIdentity,
        note: &Row,
        room: Option<&Row>,
        upgraded: bool,
    ) -> Vec<Element> {
        let definition = self.definition(upgraded);
        let (&index, _) = definition.indexes.first_key_value().unwrap();
        let note_id = Id::from_bytes(note.id);
        let position = number(note_id) * 256;
        let element = |id, ordinal: u64, value: Value, second_label, existence| {
            let text = |field| text(field).index_key().to_vec();
            let mut fields = vec![text(&value)];
            if upgraded {
                fields.push(text(&note.fields[&0]));
            }
            Element {
                id,
                position: position + ordinal,
                existence,
                fields: BTreeMap::from([(0, note.fields[&0].clone()), (1, value)]),
                field_labels: BTreeMap::from([(0, note.field_labels[&0]), (1, second_label)]),
                text: BTreeMap::from([(
                    index,
                    TextProjection {
                        contribution: existence
                            | second_label
                            | if upgraded { note.field_labels[&0] } else { 0 },
                        equality: vec![],
                        fields,
                    },
                )]),
            }
        };
        match self {
            Self::Tags => {
                let Value::Array(tags) = &note.fields[&2] else {
                    panic!("expected tags")
                };
                tags.iter()
                    .enumerate()
                    .map(|(ordinal, tag)| {
                        let value = tag.as_ref().unwrap();
                        let units = text(value).to_utf16();
                        element(
                            mint(
                                space,
                                &Cause::Derived {
                                    site: TAG_SITE,
                                    from: Derivation::SubKey {
                                        input: note_id,
                                        key: IdentityKey::String(&units),
                                    },
                                },
                            ),
                            ordinal as u64,
                            value.clone(),
                            note.field_labels[&2],
                            note.labels.existence | note.field_labels[&2],
                        )
                    })
                    .collect()
            }
            Self::Joined => room
                .into_iter()
                .map(|room| {
                    element(
                        mint(
                            space,
                            &Cause::Derived {
                                site: JOIN_SITE,
                                from: Derivation::Join {
                                    left: note_id,
                                    right: Some(Id::from_bytes(room.id)),
                                },
                            },
                        ),
                        0,
                        room.fields[&0].clone(),
                        room.field_labels[&0],
                        note.labels.existence | room.labels.existence | note.field_labels[&1],
                    )
                })
                .collect(),
        }
    }
}

fn plan(upgraded: bool) -> ExecutablePlan {
    let def = |columns: &[(u32, u32)], indexes| {
        let fields: BTreeMap<_, _> = columns
            .iter()
            .map(|&(field, ty)| {
                (
                    FieldId(field),
                    FieldDef {
                        ty: FieldType {
                            ty: TypeId(ty),
                            optional: false,
                            requires_integrity: None,
                        },
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )
            })
            .collect();
        RelationDef {
            row_type: TypeId(0),
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields,
            owner_column: None,
            policies: Default::default(),
            allow_skip: true,
            indexes,
            source: RelationSource::Stored,
        }
    };
    let mut profile = [0; 32];
    profile[0] = u8::from(upgraded);
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash(profile),
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::String,
            TypeDef::Int,
            TypeDef::Array { element: TypeId(0) },
        ],
        relations: BTreeMap::from([
            (
                NOTES.relation,
                def(
                    &[(0, 0), (1, 1), (2, 2)],
                    BTreeMap::from([(
                        ROOM_INDEX,
                        IndexDef::Ordered {
                            keys: vec![
                                OrderKey {
                                    column: OrderColumn::Field { field: FieldId(1) },
                                    direction: Direction::Ascending,
                                },
                                OrderKey {
                                    column: OrderColumn::RowIdentity,
                                    direction: Direction::Ascending,
                                },
                            ],
                        },
                    )]),
                ),
            ),
            (ROOMS.relation, def(&[(0, 0)], BTreeMap::new())),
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

fn id(number: u64) -> Id {
    let mut bytes = [0; 32];
    bytes[24..].copy_from_slice(&number.to_be_bytes());
    Id::from_bytes(bytes)
}

fn number(id: Id) -> u64 {
    u64::from_be_bytes(id.as_bytes()[24..].try_into().unwrap())
}

fn text(value: &Value) -> Text {
    match value {
        Value::Text(bytes) => Text::from_index_key(bytes).unwrap(),
        _ => panic!("expected text"),
    }
}

fn text_value(value: &str) -> Value {
    Value::text(&Text::from(value))
}

fn row(
    id: u64,
    fields: BTreeMap<u32, Value>,
    field_labels: BTreeMap<u32, u32>,
    existence: u32,
) -> Row {
    Row {
        id: *crate::id(id).as_bytes(),
        partition: 0,
        owner: [0; 32],
        issuer: None,
        labels: RowLabels {
            existence,
            ..Default::default()
        },
        expiry: None,
        version: 0,
        occurrence: None,
        fields,
        field_labels,
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(SourceIndex::Owner, 0)]),
    }
}

fn note(id: u64, room: u64, title: &str, tags: &[&str], labels: (u32, u32)) -> Row {
    let mut note = row(
        id,
        BTreeMap::from([
            (0, text_value(title)),
            (1, Value::Int(room.try_into().unwrap())),
            (
                2,
                Value::Array(tags.iter().map(|tag| Some(text_value(tag))).collect()),
            ),
        ]),
        BTreeMap::from([(0, labels.1), (1, 0), (2, labels.1)]),
        labels.0,
    );
    note.visibility
        .insert(SourceIndex::Declared(ROOM_INDEX.0), 0);
    note
}

fn room(id: u64, name: &str, existence: u32, name_label: u32) -> Row {
    row(
        id,
        BTreeMap::from([(0, text_value(name))]),
        BTreeMap::from([(0, name_label)]),
        existence,
    )
}

fn room_number(note: &Row) -> u64 {
    let Value::Int(number) = note.fields[&1] else {
        panic!("expected room number")
    };
    number.try_into().unwrap()
}

fn recompute(
    snapshot: &Snapshot<'_>,
    space: &SpaceIdentity,
    collection: Collection,
    upgraded: bool,
) -> binding::Result<Vec<Element>> {
    let notes = snapshot.scan_relation(NOTES)?;
    let rooms = snapshot.scan_relation(ROOMS)?;
    Ok(notes
        .iter()
        .flat_map(|note| {
            let room = rooms
                .iter()
                .find(|room| number(Id::from_bytes(room.id)) == room_number(note));
            collection.project(space, note, room, upgraded)
        })
        .collect())
}

fn source_rows(
    store: &Store,
    space: &SpaceIdentity,
    collection: Collection,
    upgraded: bool,
) -> Vec<Element> {
    store
        .reader()
        .unwrap()
        .read(|snapshot| recompute(snapshot, space, collection, upgraded))
        .unwrap()
}

fn changes(
    before: Vec<Element>,
    after: Vec<Element>,
) -> BTreeMap<Id, (Option<Element>, Option<Element>)> {
    let mut all = BTreeMap::<_, (Option<Element>, Option<Element>)>::new();
    for row in before {
        let entry = all.entry(row.id).or_default();
        entry.0 = Some(row);
    }
    for row in after {
        let entry = all.entry(row.id).or_default();
        entry.1 = Some(row);
    }
    all.retain(|_, (before, after)| before != after);
    all
}

fn commit(
    store: &mut Store,
    key: RelationKey,
    id: Id,
    after: Option<Row>,
    upgraded: bool,
) -> (u64, usize) {
    let space = store.space_identity().unwrap();
    let mut reader = store.reader().unwrap();
    reader.take_work();
    let by_collection = reader
        .read(|snapshot| {
            let mut before_tags = vec![];
            let mut after_tags = vec![];
            let mut before_pairs = vec![];
            let mut after_pairs = vec![];
            let join = Collection::Joined;
            if key == NOTES {
                let before = snapshot.get(NOTES, id.as_bytes())?;
                for (input, tags, pairs) in [
                    (before.as_ref(), &mut before_tags, &mut before_pairs),
                    (after.as_ref(), &mut after_tags, &mut after_pairs),
                ] {
                    if let Some(note) = input {
                        let room = snapshot.get(ROOMS, crate::id(room_number(note)).as_bytes())?;
                        tags.extend(Collection::Tags.project(&space, note, None, upgraded));
                        pairs.extend(join.project(&space, note, room.as_ref(), upgraded));
                    }
                }
            } else {
                let before = snapshot.get(ROOMS, id.as_bytes())?;
                let notes = snapshot.window(
                    NOTES,
                    SourceWindow {
                        index: SourceIndex::Declared(ROOM_INDEX.0),
                        class: 0,
                        prefix: &[Some(Value::Int(number(id).try_into().unwrap()))],
                        reverse: false,
                        limit: u32::MAX,
                    },
                )?;
                for note in notes {
                    before_pairs.extend(join.project(&space, &note, before.as_ref(), upgraded));
                    after_pairs.extend(join.project(&space, &note, after.as_ref(), upgraded));
                }
            }
            Ok([
                changes(before_tags, after_tags),
                changes(before_pairs, after_pairs),
            ])
        })
        .unwrap();
    let read = reader.take_work().rows_decoded;
    let count = by_collection.iter().map(BTreeMap::len).sum();
    store
        .write_kept(
            |batch| {
                if let Some(row) = &after {
                    batch.writer().upsert(key, row)?;
                } else {
                    batch.writer().delete(key, id.as_bytes())?;
                }
                for (collection, changes) in Collection::ALL.into_iter().zip(by_collection) {
                    let transitions = changes
                        .values()
                        .map(|(before, after)| Change {
                            before: before.as_ref(),
                            after: after.as_ref(),
                        })
                        .collect::<Vec<_>>();
                    batch.change(&collection.definition(upgraded), &transitions)?;
                }
                Ok(())
            },
            |_, _| panic!("consistent batch must not need repair"),
        )
        .unwrap();
    (read, count)
}

fn label_dictionary() -> (
    LabelDictionary,
    BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
) {
    let mut dictionary = LabelDictionary::new();
    let mut labels = BTreeMap::from([(0, dictionary.public())]);
    for (class, name) in [(1, "alpha"), (2, "beta")] {
        let value = dictionary
            .intern(
                FactoredLabel::new(
                    Label {
                        confidentiality: vec![vec![Atom::User(format!("did:key:{name}"))]],
                        integrity: vec![],
                    },
                    vec![],
                )
                .unwrap(),
            )
            .unwrap();
        labels.insert(class, value);
    }
    labels.insert(3, dictionary.join_ids(&labels[&1], &labels[&2]).unwrap());
    (dictionary, labels)
}

type Hit = (Id, u64, Vec<reference::Span>);

fn search(
    reader: &mut Reader,
    definition: &Definition,
    allowed: u32,
    query: &Text,
    options: &reference::Options,
    mode: RowMode,
) -> Result<Vec<Hit>, SearchError> {
    let (mut dictionary, labels) = label_dictionary();
    let readable: BTreeMap<_, _> = labels
        .iter()
        .filter(|(class, _)| *class & !allowed == 0)
        .map(|(&class, label)| (class, label.clone()))
        .collect();
    let existence = readable.keys().copied().collect::<BTreeSet<_>>();
    let (&idx, &fields) = definition.indexes.first_key_value().unwrap();
    let index = Index { id: idx, fields };
    let mut access = Access {
        known_existence: &existence,
        readable: &readable,
        dictionary: &mut dictionary,
        mode,
    };
    reader
        .read(|snapshot| {
            Ok(snapshot.search_text(
                &[Source {
                    index,
                    equality: b"",
                }],
                &mut access,
                query,
                options,
                Window {
                    offset: 0,
                    limit: 1000,
                    after: None,
                },
                |snapshot, _, key| snapshot.kept_text_fields(definition, index, key),
            ))
        })?
        .map(|result| {
            assert_eq!(result.work.documents_read, result.hits.len());
            assert_eq!(result.audit_required, mode == RowMode::Skip);
            result
                .hits
                .into_iter()
                .map(|hit| {
                    (
                        definition.search_id(&hit.cursor.row).unwrap(),
                        hit.cursor.score.to_bits(),
                        hit.spans,
                    )
                })
                .collect()
        })
}

fn fields_for(row: &Element, index: u32) -> Vec<Text> {
    row.text[&index]
        .fields
        .iter()
        .map(|field| Text::from_index_key(field).unwrap())
        .collect()
}

fn index_metadata(path: &Path, index: u32) -> Vec<(u32, Vec<u8>, u32, i64, i64)> {
    let connection = rusqlite::Connection::open(path).unwrap();
    let mut statement = connection
        .prepare(
            "SELECT conf, vals, field, n_rows, n_tokens FROM search_stats
         JOIN search_parts USING (part) WHERE idx = ? ORDER BY conf, vals, field",
        )
        .unwrap();
    statement
        .query_map([index], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn parity(store: &Store, reference_store: &mut Store, upgraded: bool) {
    let space = store.space_identity().unwrap();
    let mut actual = store.reader().unwrap();
    for collection in Collection::ALL {
        let definition = collection.definition(upgraded);
        let mut rows = source_rows(store, &space, collection, upgraded);
        reference_store.rebuild_kept(&definition, &rows).unwrap();
        let mut rebuilt = reference_store.reader().unwrap();
        let contents = |reader: &mut Reader| reader.read(|s| s.kept_contents(&definition)).unwrap();
        assert_eq!(contents(&mut actual), contents(&mut rebuilt));
        let index = *definition.indexes.first_key_value().unwrap().0;
        assert_eq!(
            index_metadata(store.path(), index),
            index_metadata(reference_store.path(), index)
        );
        rows.sort_by_key(|row| (row.position, row.id));

        for viewer in 0..=3 {
            let visible = rows
                .iter()
                .filter(|row| row.text[&index].contribution & !viewer == 0)
                .collect::<Vec<_>>();
            let documents = visible
                .iter()
                .map(|row| fields_for(row, index))
                .collect::<Vec<_>>();
            for (raw, prefix, any) in QUERY_WORDS.iter().map(|term| (*term, false, false)).chain([
                ("pl bl", true, true),
                ("pear gold", false, true),
                ("notpresent", false, false),
            ]) {
                let query = Text::from(raw);
                let options = reference::Options {
                    prefix,
                    any,
                    ..Default::default()
                };
                let expected =
                    reference::search_text(&documents, &query, &options, &mut Fuel::new(u64::MAX))
                        .unwrap()
                        .into_iter()
                        .map(|hit| (visible[hit.position].id, hit.score.to_bits(), hit.spans))
                        .collect::<Vec<_>>();
                assert_eq!(
                    search(
                        &mut actual,
                        &definition,
                        viewer,
                        &query,
                        &options,
                        RowMode::Skip
                    )
                    .unwrap(),
                    expected,
                    "{raw}, viewer {viewer}"
                );
                assert_eq!(
                    search(
                        &mut rebuilt,
                        &definition,
                        viewer,
                        &query,
                        &options,
                        RowMode::Skip
                    )
                    .unwrap(),
                    expected,
                    "{raw}, viewer {viewer}"
                );
            }
            let strict = search(
                &mut actual,
                &definition,
                viewer,
                &Text::from("plum"),
                &reference::Options::default(),
                RowMode::Strict,
            );
            let withheld = rows.iter().any(|row| {
                row.existence & !viewer == 0 && row.text[&index].contribution & !viewer != 0
            });
            assert_eq!(matches!(strict, Err(SearchError::Withheld)), withheld);
            if !withheld {
                strict.unwrap();
            }
        }
    }
}

#[test]
fn kept_flat_map_and_join_search_match_rebuild_through_generated_events() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let mut store = Store::open(&path).unwrap();
    let mut rebuilt = Store::open(dir.path().join("rebuild.sqlite")).unwrap();
    store.install_plan(&plan(false)).unwrap();
    for collection in Collection::ALL {
        store
            .rebuild_kept(&collection.definition(false), &[])
            .unwrap();
    }

    let mut upgraded = false;
    for step in 0..24 {
        let id = (step * 7 % 13) + 1;
        match step {
            0 => {
                commit(
                    &mut store,
                    ROOMS,
                    crate::id(1),
                    Some(room(1, "blue", 0, 0)),
                    upgraded,
                );
            }
            1 => {
                commit(
                    &mut store,
                    ROOMS,
                    crate::id(2),
                    Some(room(2, "red", 0, 2)),
                    upgraded,
                );
            }
            6 | 21 => {
                commit(
                    &mut store,
                    ROOMS,
                    crate::id(1),
                    Some(room(1, "gold", 1, 2)),
                    upgraded,
                );
            }
            9 => {
                drop(store);
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--ignored", "--exact", "crash_during_kept_commit"])
                    .env("CF_KEPT_CRASH_DB", &path)
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(71));
                store = Store::open(&path).unwrap();
                assert!(
                    store
                        .reader()
                        .unwrap()
                        .read(|s| s.get(NOTES, crate::id(99).as_bytes()))
                        .unwrap()
                        .is_none()
                );
            }
            13 => {
                store.install_plan(&plan(true)).unwrap();
                let space = store.space_identity().unwrap();
                let backfill = Collection::ALL
                    .map(|collection| (collection, source_rows(&store, &space, collection, true)));
                for (collection, rows) in &backfill {
                    let new = collection.definition(true);
                    store.write(|w| w.begin_kept_rebuild(&new)).unwrap();
                    let mut reader = store.reader().unwrap();
                    assert!(!reader.read(|s| s.kept_ready(&new)).unwrap());
                    assert!(matches!(
                        search(
                            &mut reader,
                            &new,
                            3,
                            &Text::from("plum"),
                            &reference::Options::default(),
                            RowMode::Strict
                        ),
                        Err(SearchError::NeedsRebuild)
                    ));
                    for chunk in rows.chunks(2) {
                        store.write(|w| w.backfill_kept(&new, chunk)).unwrap();
                    }
                }
                store
                    .write(|w| w.upsert(NOTES, &note(2, 1, "gold", &["pear", "plum"], (1, 2))))
                    .unwrap();
                for (collection, before) in backfill {
                    let new = collection.definition(true);
                    let after = source_rows(&store, &space, collection, true);
                    let changes = changes(before, after);
                    let transitions = changes
                        .values()
                        .map(|(before, after)| Change {
                            before: before.as_ref(),
                            after: after.as_ref(),
                        })
                        .collect::<Vec<_>>();
                    store
                        .write(|w| w.catch_up_kept_rebuild(&new, &transitions))
                        .unwrap();
                    store.write(|w| w.finish_kept_rebuild(&new)).unwrap();
                }
                upgraded = true;
            }
            17 => {
                commit(&mut store, ROOMS, crate::id(2), None, upgraded);
            }
            19 => {
                commit(&mut store, NOTES, crate::id(2), None, upgraded);
            }
            _ => {
                let prior = store
                    .reader()
                    .unwrap()
                    .read(|s| s.get(NOTES, crate::id(id).as_bytes()))
                    .unwrap();
                let tags: &[&str] = match step % 3 {
                    0 => &["pear", "plum"],
                    1 => &["plum", "ink", "pink"],
                    _ => &["pink"],
                };
                let next = note(
                    id,
                    step % 2 + 1,
                    "blue plum",
                    tags,
                    ((step % 2) as u32, (step % 3) as u32),
                );
                commit(&mut store, NOTES, crate::id(id), Some(next), upgraded);
                if step % 5 == 0 {
                    parity(&store, &mut rebuilt, upgraded);
                    commit(&mut store, NOTES, crate::id(id), prior, upgraded);
                }
            }
        }
        parity(&store, &mut rebuilt, upgraded);
    }
}

#[test]
#[ignore = "child process entry point for kept collection crash recovery"]
fn crash_during_kept_commit() {
    let Some(path) = std::env::var_os("CF_KEPT_CRASH_DB") else {
        return;
    };
    let mut store = Store::open(path).unwrap();
    let space = store.space_identity().unwrap();
    let note = note(99, 1, "plum", &["plum"], (0, 0));
    let tags = Collection::Tags.project(&space, &note, None, false);
    store
        .write_kept::<()>(
            |batch| {
                batch.writer().upsert(NOTES, &note)?;
                batch.change(
                    &Collection::Tags.definition(false),
                    &[Change {
                        before: None,
                        after: Some(&tags[0]),
                    }],
                )?;
                std::process::exit(71);
            },
            |_, _| unreachable!(),
        )
        .unwrap();
}

#[test]
fn missing_removal_rolls_back_and_repairs_from_committed_source() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("missing.sqlite")).unwrap();
    store.install_plan(&plan(false)).unwrap();
    let space = store.space_identity().unwrap();
    let note = note(1, 1, "plum", &["pear"], (0, 0));
    let definition = Collection::Tags.definition(false);
    store.write(|w| w.upsert(NOTES, &note)).unwrap();
    store.rebuild_kept(&definition, &[]).unwrap();
    let expected = Collection::Tags.project(&space, &note, None, false);
    let result = store.write_kept(
        |batch| {
            batch.writer().delete(NOTES, &note.id)?;
            batch.change(
                &definition,
                &[Change {
                    before: Some(&expected[0]),
                    after: None,
                }],
            )
        },
        |snapshot, _| recompute(snapshot, &space, Collection::Tags, false),
    );
    assert!(
        matches!(result, Err(CommitError::MissingElement { relation, repair: Ok(()) }) if relation == definition.key)
    );
    let mut reader = store.reader().unwrap();
    assert!(reader.read(|s| s.get(NOTES, &note.id)).unwrap().is_some());
    assert_eq!(
        reader
            .read(|s| s.kept_get(&definition, expected[0].id))
            .unwrap(),
        Some(expected[0].clone())
    );
    assert_eq!(
        search(
            &mut reader,
            &definition,
            3,
            &Text::from("pear"),
            &reference::Options::default(),
            RowMode::Strict
        )
        .unwrap()
        .len(),
        1
    );
}

#[test]
fn one_note_edit_reads_only_the_note_and_its_room() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("work.sqlite")).unwrap();
    store.install_plan(&plan(false)).unwrap();
    for from in (0..512).step_by(32) {
        store
            .write(|w| {
                for offset in 0..32 {
                    let id = from + offset + 1;
                    w.upsert(ROOMS, &room(id, "blue", 0, 0))?;
                    w.upsert(NOTES, &note(id, id, "red", &["plum", "pink"], (0, 0)))?;
                }
                Ok(())
            })
            .unwrap();
    }
    let space = store.space_identity().unwrap();
    for collection in Collection::ALL {
        let rows = source_rows(&store, &space, collection, false);
        store
            .rebuild_kept(&collection.definition(false), &rows)
            .unwrap();
    }
    store.take_work();
    let next = note(257, 257, "gold", &["plum", "pear"], (0, 0));
    let (decoded, changes) = commit(&mut store, NOTES, id(257), Some(next), false);
    assert!((1..=3).contains(&decoded), "decoded {decoded} source rows");
    assert_eq!(changes, 4);
    let work = store.take_work();
    assert!(work.rows_written < 100, "{work:?}");
}
