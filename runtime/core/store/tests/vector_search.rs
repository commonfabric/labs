//! Checks exact nearest windows against full recomputation and the durable
//! index against the source projections, including across process death.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{collections::BTreeMap, path::Path, time::Instant};

use commonfabric_core_kernel::{Atom, FactoredLabel, Label, LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    vector::{Metric, Vector, distance},
};
use commonfabric_core_store::{
    binding::{Reader, Retention, Store},
    vectors::{
        Cursor, Data, Entry, Image, Index, Maintained, Query, Results, RowKey, RowMode,
        SearchError, Source,
    },
};
use rusqlite::Connection;

const FIRST: Index = Index {
    id: 1,
    metric: Metric::Euclidean,
};
const SECOND: Index = Index { id: 2, ..FIRST };
const COSINE: Index = Index {
    id: 3,
    metric: Metric::Cosine,
};

fn vector(source: &str, components: &[f64]) -> Vector {
    Vector::new(source, components, &mut Fuel::new(u64::MAX)).unwrap()
}

fn numbers(components: &[f64]) -> Vector {
    vector("numbers", components)
}

fn entry(id: u64, values: &[f64]) -> Entry {
    Entry {
        row: RowKey {
            relation: 1,
            id: id.to_be_bytes().to_vec(),
        },
        position: id,
        existence: 0,
        contribution: 0,
        key_label: 0,
        equality: vec![],
        key: Some(numbers(values)),
    }
}

fn query(labels: &LabelDictionary, index: Index, target: &[f64], limit: usize) -> Query {
    Query {
        sources: vec![Source {
            index,
            equality: vec![],
        }],
        target: Some(numbers(target)),
        target_label: labels.public(),
        predicate_label: labels.public(),
        known_existence: [0].into(),
        readable: BTreeMap::from([(0, labels.public())]),
        key_labels: BTreeMap::from([(0, labels.public())]),
        mode: RowMode::Strict,
        after: None,
        offset: 0,
        limit,
    }
}

fn store(path: &Path, index: Index) -> Store {
    let mut store = Store::open(path).unwrap();
    store.write(|w| w.create_vector_index(index)).unwrap();
    store
}

fn seed(store: &mut Store, index: Index, rows: &[Entry]) {
    for chunk in rows.chunks(192) {
        store
            .write(|writer| {
                for row in chunk {
                    writer.change_vector_index(index, None, Some(row))?;
                }
                Ok(())
            })
            .unwrap();
    }
}

fn stored(
    reader: &mut Reader,
    q: &Query,
    labels: &mut LabelDictionary,
) -> Result<Results, SearchError> {
    reader.read(|snapshot| Ok(q.search(Data::Stored(snapshot), labels)))?
}

fn image(index: Index, rows: &[Entry]) -> Image {
    let mut image = Image::default();
    image.load(index, rows).unwrap();
    image
}

fn reference(q: &Query, inputs: &[&[Entry]]) -> Vec<Cursor> {
    let Some(target) = &q.target else {
        return vec![];
    };
    let mut hits = vec![];
    for (source, (s, rows)) in q.sources.iter().zip(inputs).enumerate() {
        for row in *rows {
            if row.equality != s.equality || !q.readable.contains_key(&row.contribution) {
                continue;
            }
            let Some(key) = &row.key else { continue };
            let Some(distance) =
                distance(key, target, s.index.metric, &mut Fuel::new(u64::MAX)).unwrap()
            else {
                continue;
            };
            hits.push(Cursor {
                source,
                position: row.position,
                row: row.row.clone(),
                distance,
            });
        }
    }
    hits.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then((a.source, a.position, &a.row).cmp(&(b.source, b.position, &b.row)))
    });
    hits.into_iter()
        .filter(|hit| q.after.as_ref().is_none_or(|a| hit > a))
        .skip(q.offset)
        .take(q.limit)
        .collect()
}

fn check(
    reader: &mut Reader,
    q: &Query,
    labels: &mut LabelDictionary,
    inputs: &[&[Entry]],
) -> Results {
    let mut loaded = Image::default();
    for (s, rows) in q.sources.iter().zip(inputs) {
        loaded.load(s.index, *rows).unwrap();
    }
    let result = stored(reader, q, labels).unwrap();
    let memory = q.search(Data::Loaded(&loaded), labels).unwrap();
    assert_eq!(result, memory);
    let cursors = result
        .hits
        .iter()
        .map(|h| h.cursor.clone())
        .collect::<Vec<_>>();
    assert_eq!(cursors, reference(q, inputs));
    result
}

#[test]
#[ignore = "300 release samples per M0 vector fixture and path"]
fn release_figures() {
    const D: usize = 768;
    for (size, classes) in [(10_000, 10), (10_000, 1000), (100_000, 10), (100_000, 1000)] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir.path().join("vectors.sqlite"), FIRST);
        let rows = (0..size)
            .map(|id| {
                let mut row = entry(id as u64, &[id as f64; D]);
                row.contribution = (id / (size / 2 / classes)) as u32;
                row.existence = row.contribution;
                row
            })
            .collect::<Vec<_>>();
        seed(&mut store, FIRST, &rows);
        let loaded = image(FIRST, &rows);
        drop(rows);
        let mut labels = LabelDictionary::new();
        let mut q = query(&labels, FIRST, &[], 20);
        q.readable = (0..classes as u32)
            .map(|id| (id, labels.public()))
            .collect();
        q.known_existence = q.readable.keys().copied().collect();
        let mut reader = store.reader().unwrap();
        for path in ["F19", "F23"] {
            let mut times = vec![];
            let mut pages = vec![];
            for sample in 0..300 {
                let center = (sample * 43 + 17) % (size / 2);
                q.target = Some(numbers(&[center as f64; D]));
                reader.take_work();
                let start = Instant::now();
                let result = if path == "F19" {
                    q.search(Data::Loaded(&loaded), &mut labels).unwrap()
                } else {
                    stored(&mut reader, &q, &mut labels).unwrap()
                };
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                let work = reader.take_work();
                pages.push(work.pages_read);
                assert_eq!(work.rows_written, 0);
                assert_eq!(result.work.vectors_read, size / 2);
                assert_eq!(result.work.rows_read, size / 2);
                let mut expected =
                    (center.saturating_sub(20)..(center + 21).min(size / 2)).collect::<Vec<_>>();
                expected.sort_by_key(|&id| (id.abs_diff(center), id));
                assert_eq!(result.hits.len(), 20);
                for (h, id) in result.hits.iter().zip(expected) {
                    assert_eq!(h.cursor.row.id, (id as u64).to_be_bytes());
                    assert_eq!(
                        h.cursor.distance.to_bits(),
                        ((id.abs_diff(center).pow(2) * D) as f64).sqrt().to_bits()
                    );
                }
            }
            times.sort_by(f64::total_cmp);
            pages.sort();
            println!(
                "{path} size={size} readable_classes={classes} samples=300 median_ms={:.6} p95_ms={:.6} pages={}..{} rows={} vectors={}",
                (times[149] + times[150]) / 2.0,
                times[284],
                pages[0],
                pages[299],
                size / 2,
                size / 2
            );
        }
    }
}

#[test]
fn generated_windows_follow_input_order_and_exact_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut labels = LabelDictionary::new();
    for index in [FIRST, COSINE] {
        let mut store = store(&dir.path().join(format!("{}.sqlite", index.id)), index);
        let mut reader = store.reader().unwrap();
        let mut q = query(&labels, index, &[1., 2.], 1000);
        assert!(check(&mut reader, &q, &mut labels, &[&[]]).hits.is_empty());
        let rows = (0..257)
            .rev()
            .map(|i| {
                let mut row = entry(i, &[(i % 9) as f64, ((i * 11) % 7) as f64]);
                row.position = (i * 13) % 19;
                match i % 13 {
                    0 => row.key = None,
                    1 => row.key = Some(numbers(&[1., 2., 3.])),
                    2 => row.key = Some(vector("model-a", &[1., 2.])),
                    3 => row.key = Some(vector("model-b", &[1., 2.])),
                    4 => row.key = Some(numbers(&[0., -0.])),
                    5 => row.key = Some(numbers(&[])),
                    _ => {}
                }
                row
            })
            .collect::<Vec<_>>();
        seed(&mut store, index, &rows);
        assert_rebuilt(
            &dir.path().join(format!("{}.sqlite", index.id)),
            index,
            &rows,
        );
        for target in [
            None,
            Some(numbers(&[])),
            Some(numbers(&[0., 0.])),
            Some(numbers(&[1., 2.])),
            Some(numbers(&[3., 2., 1.])),
            Some(vector("model-b", &[1., 2.])),
            Some(vector("absent", &[1., 2.])),
        ] {
            q.target = target;
            q.after = None;
            q.offset = 0;
            q.limit = 1000;
            let full = check(&mut reader, &q, &mut labels, &[&rows]);
            assert_eq!(full.work.vectors_read, full.hits.len());
            q.after = full.hits.get(5).map(|h| h.cursor.clone());
            q.limit = 11;
            q.offset = 3;
            check(&mut reader, &q, &mut labels, &[&rows]);
        }
    }
}

#[test]
fn close_vectors_and_pages_past_4096_have_binary64_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("close.sqlite"), FIRST);
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, FIRST, &[0., 0.], 20);
    let mut rows = (0..19).map(|i| entry(i, &[0., 0.])).collect::<Vec<_>>();
    // Binary32 ties these, so the earlier (farther) row wins in binary32.
    let epsilon = 2f64.powi(-13);
    assert_eq!(1.0f32 + (epsilon as f32).powi(2), 1.0);
    rows.push(entry(19, &[1., epsilon]));
    rows.push(entry(20, &[1., 0.]));
    rows.extend((21..5010).map(|i| entry(i, &[(i / 3) as f64, 0.])));
    seed(&mut store, FIRST, &rows);
    let mut reader = store.reader().unwrap();
    let hit = check(&mut reader, &q, &mut labels, &[&rows]);
    assert_eq!(hit.hits[19].cursor.position, 20);
    q.offset = 4111;
    let page = check(&mut reader, &q, &mut labels, &[&rows]);
    assert_eq!(page.hits[0].cursor.position, 4111);
    q.after = Some(page.hits[8].cursor.clone());
    q.offset = 0;
    let next = check(&mut reader, &q, &mut labels, &[&rows]);
    assert_eq!(next.hits[0].cursor.position, 4120);
}

fn private(labels: &mut LabelDictionary, n: u32) -> TimedLabel {
    labels
        .intern(
            FactoredLabel::new(
                Label {
                    confidentiality: vec![vec![Atom::User(format!("did:key:{n}"))]],
                    integrity: vec![],
                },
                vec![],
            )
            .unwrap(),
        )
        .unwrap()
}

#[test]
fn withheld_parts_add_no_candidates_and_distance_labels_are_local() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("parts.sqlite"), FIRST);
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, FIRST, &[0.], 2);
    let key = private(&mut labels, 1);
    let target = private(&mut labels, 2);
    let predicate = private(&mut labels, 3);
    let contribution = labels.join_ids(&key, &predicate).unwrap();
    q.target_label = target.clone();
    q.key_labels.insert(1, key.clone());
    q.readable.insert(3, contribution.clone());
    let mut rows = vec![entry(0, &[10.]), entry(1, &[20.])];
    rows[1].contribution = 3;
    rows[1].key_label = 1;
    seed(&mut store, FIRST, &rows);
    let mut reader = store.reader().unwrap();
    let before = check(&mut reader, &q, &mut labels, &[&rows]);
    assert_eq!(
        before.label,
        labels.join_ids(&target, &contribution).unwrap()
    );
    assert_eq!(before.hits[0].distance_label, target);
    assert_eq!(
        before.hits[1].distance_label,
        labels.join_ids(&key, &target).unwrap()
    );
    for id in 2..10_005 {
        let mut row = entry(id, &[0.]);
        row.existence = 4;
        row.contribution = 4;
        row.key_label = 4;
        rows.push(row);
    }
    seed(&mut store, FIRST, &rows[2..]);
    let after = check(&mut reader, &q, &mut labels, &[&rows]);
    assert_eq!(after, before);
    assert_eq!((after.work.vectors_read, after.work.rows_read), (2, 2));
    q.known_existence.insert(4);
    assert!(matches!(
        stored(&mut reader, &q, &mut labels),
        Err(SearchError::Withheld)
    ));
    assert!(matches!(
        q.search(Data::Loaded(&image(FIRST, &rows)), &mut labels),
        Err(SearchError::Withheld)
    ));
    q.mode = RowMode::Skip;
    let skipped = check(&mut reader, &q, &mut labels, &[&rows]);
    assert!(skipped.audit_required);
    assert_eq!(before.hits, skipped.hits);
    assert_eq!(before.work, skipped.work);
}

#[test]
fn composed_map_and_equality_filters_merge_union_windows_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir.path().join("union.sqlite"), FIRST);
    store.write(|w| w.create_vector_index(SECOND)).unwrap();
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, FIRST, &[2., 3.], 5);
    q.sources.push(Source {
        index: SECOND,
        equality: vec![],
    });
    let mut inputs = [vec![], vec![]];
    let mut reader = store.reader().unwrap();
    for i in 0..80 {
        let branch = i as usize % 2;
        let index = q.sources[branch].index;
        let id = i % 22;
        let rows = &mut inputs[branch];
        let old = rows
            .iter()
            .position(|row: &Entry| row.position == id)
            .map(|p| rows.remove(p));
        // Compose a local predicate, a pair of maps and a room comparison.
        let new = (i % 7 != 0).then(|| {
            let x = (i % 5) as f64 + 1.;
            let mut row = entry(id, &[x, x * 2.]);
            row.row.relation = index.id;
            row.equality = vec![(i % 3) as u8];
            row
        });
        store
            .write(|w| w.change_vector_index(index, old.as_ref(), new.as_ref()))
            .unwrap();
        rows.extend(new);
        store.take_work();
        reader.take_work();
        for room in 0..3 {
            for s in &mut q.sources {
                s.equality = vec![room];
            }
            let result = check(&mut reader, &q, &mut labels, &[&inputs[0], &inputs[1]]);
            let count = inputs
                .iter()
                .flatten()
                .filter(|r| r.equality == [room])
                .count();
            assert_eq!(result.work.vectors_read, count);
        }
        assert_eq!(store.take_work().rows_written, 0);
        assert_eq!(reader.take_work().rows_written, 0);
    }
}

fn encoded(key: &Vector) -> Vec<u8> {
    key.components()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// Compares every stored byte and part with an independent rebuild from
/// the current projections. Physical part numbers may change on a rebuild.
fn assert_rebuilt(path: &Path, index: Index, rows: &[Entry]) {
    let db = Connection::open(path).unwrap();
    let origins = db
        .prepare("SELECT origin,source,dimension FROM vector_origins WHERE idx=?")
        .unwrap()
        .query_map([-1 - i64::from(index.id)], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, usize>(2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let mut actual = BTreeMap::new();
    for (number, source, dimension) in origins {
        let table = format!("vectors_{:08x}_{number:x}", index.id);
        let mut stmt = db
            .prepare(&format!(
                "SELECT relation,id,conf,vals,ord,key_label,vec FROM {table}
            JOIN search_parts USING(part) JOIN search_rows ON row_n=n"
            ))
            .unwrap();
        let mut stored = stmt.query([]).unwrap();
        let mut count = 0;
        while let Some(row) = stored.next().unwrap() {
            count += 1;
            let key = RowKey {
                relation: row.get(0).unwrap(),
                id: row.get(1).unwrap(),
            };
            let payload: Vec<u8> = row.get(6).unwrap();
            assert_eq!(payload.len(), 4 * dimension);
            let record = (
                row.get::<_, u32>(2).unwrap(),
                row.get::<_, Vec<u8>>(3).unwrap(),
                u64::from_be_bytes(row.get(4).unwrap()),
                row.get::<_, u32>(5).unwrap(),
                source.clone(),
                payload,
            );
            assert!(actual.insert(key, record).is_none());
        }
        assert!(count > 0);
    }
    let expected = rows
        .iter()
        .filter_map(|e| {
            let key = e.key.as_ref()?;
            if index.metric == Metric::Cosine && key.components().iter().all(|&x| x == 0.) {
                return None;
            }
            Some((
                e.row.clone(),
                (
                    e.contribution,
                    e.equality.clone(),
                    e.position,
                    e.key_label,
                    key.source().to_owned(),
                    encoded(key),
                ),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(actual, expected);
}

#[test]
#[ignore = "child process for a crash in a vector batch"]
fn interrupted_write() {
    let Some(path) = std::env::var_os("CF_VECTOR_CRASH_PATH") else {
        return;
    };
    let mut store = Store::open(path).unwrap();
    store
        .write::<()>(|w| {
            w.change_vector_index(FIRST, None, Some(&entry(8888, &[12., -5., 77.])))?;
            std::process::exit(73)
        })
        .unwrap();
}

#[test]
fn index_equals_rebuild_across_changes_crash_undo_and_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rebuild.sqlite");
    let mut store = store(&path, FIRST);
    let mut rows = Vec::<Entry>::new();
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, FIRST, &[2., 4.], 100);
    q.readable.insert(1, labels.public());
    for step in 0..80 {
        let id = (step * 7) % 17;
        let old = rows
            .iter()
            .position(|e| e.row == entry(id, &[]).row)
            .map(|p| rows.remove(p));
        let new = (step % 6 != 5).then(|| {
            let mut e = entry(id, &[step as f64, 4.]);
            e.position = 100 - step;
            e.contribution = (step % 2) as u32;
            e.equality = vec![(step % 3) as u8];
            if step % 7 == 4 {
                e.key = None;
            }
            if step % 5 == 2 {
                e.key = Some(vector("model", &[1., 2., 3.]));
            }
            e
        });
        store
            .write(|w| w.change_vector_index(FIRST, old.as_ref(), new.as_ref()))
            .unwrap();
        rows.extend(new.clone());
        assert_rebuilt(&path, FIRST, &rows);
        if step % 11 == 6 {
            store
                .write(|w| w.change_vector_index(FIRST, new.as_ref(), old.as_ref()))
                .unwrap();
            if new.is_some() {
                rows.pop();
            }
            rows.extend(old);
            assert_rebuilt(&path, FIRST, &rows);
        }
        if step == 34 {
            drop(store);
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "interrupted_write", "--ignored"])
                .env("CF_VECTOR_CRASH_PATH", &path)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73));
            store = Store::open(&path).unwrap();
            assert_rebuilt(&path, FIRST, &rows);
        }
        q.sources[0].equality = vec![(step % 3) as u8];
        check(&mut store.reader().unwrap(), &q, &mut labels, &[&rows]);
    }
    store.write(|w| w.begin_vector_rebuild(SECOND)).unwrap();
    q.sources[0].index = SECOND;
    let mut reader = store.reader().unwrap();
    assert!(matches!(
        stored(&mut reader, &q, &mut labels),
        Err(SearchError::NeedsRebuild)
    ));
    seed(&mut store, SECOND, &rows);
    store.write(|w| w.finish_vector_rebuild(SECOND)).unwrap();
    assert_rebuilt(&path, SECOND, &rows);
    check(&mut reader, &q, &mut labels, &[&rows]);
    let old = rows.iter().find(|e| e.key.is_some()).unwrap();
    let mut wrong = old.clone();
    wrong.position += 1;
    assert!(
        store
            .write(|w| {
                w.change_vector_index(SECOND, Some(old), None)?;
                let _ = w.change_vector_index(FIRST, Some(&wrong), None);
                Ok(())
            })
            .is_err()
    );
    assert_rebuilt(&path, FIRST, &rows);
    assert_rebuilt(&path, SECOND, &rows);
}

#[test]
fn overwrite_and_removal_leave_no_old_vector_in_database_or_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("erase.sqlite");
    let wal = path.with_extension("sqlite-wal");
    let mut store = store(&path, FIRST);
    let db = Connection::open(&path).unwrap();
    let first = entry(0, &[14.234567, -391.523, 75.2546, 55.452342]);
    let second = entry(0, &[1223.2345, -32.185135, 446.54531, 39.1792]);
    let survivor = entry(1, &[0.; 4]);
    let contains = |file: &Path, row: &Entry| {
        let bytes = encoded(row.key.as_ref().unwrap());
        std::fs::read(file)
            .unwrap()
            .windows(bytes.len())
            .any(|v| v == bytes)
    };
    let vacuum = |store: &mut Store| {
        store
            .retain_and_reclaim(Retention {
                keep_from: 0,
                now_ms: 0,
                retry_window_ms: 0,
                vacuum_pages: 64,
            })
            .unwrap();
        assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    };
    seed(&mut store, FIRST, &[first.clone(), survivor.clone()]);
    vacuum(&mut store);
    assert!(contains(&path, &first));
    store
        .write(|w| w.change_vector_index(FIRST, Some(&first), Some(&second)))
        .unwrap();
    vacuum(&mut store);
    assert!(contains(&path, &second));
    assert!(!contains(&path, &first));
    store
        .write(|w| w.change_vector_index(FIRST, Some(&second), None))
        .unwrap();
    vacuum(&mut store);
    for file in [&path, &wal] {
        for row in [&first, &second] {
            assert!(!contains(file, row));
        }
    }
    store
        .write(|w| w.change_vector_index(FIRST, Some(&survivor), None))
        .unwrap();
    assert_rebuilt(&path, FIRST, &[]);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'vectors_*'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn maintained_window_matches_recomputation_through_every_event_and_wake() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("window.sqlite");
    let mut store = store(&path, FIRST);
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, FIRST, &[0.], 3);
    let private = private(&mut labels, 1);
    q.readable.insert(1, private.clone());
    q.key_labels.insert(1, private);
    let mut rows = (0..257)
        .map(|id| entry(id, &[id as f64]))
        .collect::<Vec<_>>();
    seed(&mut store, FIRST, &rows);
    let mut view =
        Maintained::open(q.clone(), Data::Loaded(&image(FIRST, &rows)), &mut labels).unwrap();
    for id in 0..280 {
        let old = rows
            .iter()
            .position(|e| e.row == entry(id, &[]).row)
            .map(|i| rows.remove(i));
        let new = (id % 4 != 2).then(|| {
            let mut e = entry(id, &[if id < 256 { 1000. + id as f64 } else { 1. }]);
            e.position = 300 - id;
            e.contribution = (id % 2) as u32;
            e.key_label = e.contribution;
            e
        });
        store
            .write(|w| w.change_vector_index(FIRST, old.as_ref(), new.as_ref()))
            .unwrap();
        rows.extend(new.clone());
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                view.change(
                    FIRST,
                    old.as_ref(),
                    new.as_ref(),
                    Data::Stored(s),
                    &mut labels,
                )
                .unwrap();
                Ok(())
            })
            .unwrap();
        if id == 0 {
            assert!(view.results().work.vectors_read >= 257);
        }
        if id == 255 {
            assert_eq!(view.results().hits[0].cursor.position, 256);
        }
        if id > 256 && new.is_some() {
            assert_eq!(view.results().work.vectors_read, 1);
        }
        let fresh = check(&mut reader, &q, &mut labels, &[&rows]);
        assert_eq!(view.results().hits, fresh.hits);
        assert_eq!(view.results().label, fresh.label);
        drop(reader);
        store.park().unwrap();
        store = Store::open(&path).unwrap();
        view = store
            .reader()
            .unwrap()
            .read(|s| Ok(Maintained::open(q.clone(), Data::Stored(s), &mut labels).unwrap()))
            .unwrap();
        assert_eq!(view.results(), &fresh);
    }
    let loaded = image(FIRST, &rows);
    let data = Data::Loaded(&loaded);
    q.target = Some(numbers(&[1100.]));
    view.reset(q.clone(), data, &mut labels).unwrap();
    assert_eq!(
        view.results(),
        &check(&mut store.reader().unwrap(), &q, &mut labels, &[&rows])
    );
    let old = view.results().hits.clone();
    view.change(SECOND, None, Some(&entry(0, &[1100.])), data, &mut labels)
        .unwrap();
    assert_eq!(view.results().hits, old);
    assert_eq!(view.results().work.vectors_read, 0);
}

#[test]
fn text_and_vector_memberships_preserve_the_same_row_number() {
    use commonfabric_core_oplib::text::Text;
    use commonfabric_core_store::search;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.sqlite");
    let mut store = store(&path, FIRST);
    let mut labels = LabelDictionary::new();
    let q = query(&labels, FIRST, &[1.], 1);
    let row = entry(1, &[7.]);
    let text = search::Index {
        id: FIRST.id,
        fields: 1,
    };
    let document = search::Document {
        key: &row.row,
        position: row.position,
        existence: 0,
        contribution: 0,
        equality: &[],
        fields: &[Text::from("shared")],
        tested: &[],
    };
    store
        .write(|w| {
            w.create_text_index(text)?;
            w.change_text_index(text, None, Some(&document))?;
            w.change_vector_index(FIRST, None, Some(&row))
        })
        .unwrap();
    let db = Connection::open(&path).unwrap();
    let count = || {
        db.query_row("SELECT count(*) FROM search_rows", [], |r| {
            r.get::<_, usize>(0)
        })
        .unwrap()
    };
    assert_eq!(count(), 1);
    store
        .write(|w| w.change_text_index(text, Some(&document), None))
        .unwrap();
    check(
        &mut store.reader().unwrap(),
        &q,
        &mut labels,
        &[std::slice::from_ref(&row)],
    );
    store
        .write(|w| {
            w.change_text_index(text, None, Some(&document))?;
            w.change_vector_index(FIRST, Some(&row), None)
        })
        .unwrap();
    assert_eq!(count(), 1);
    store
        .write(|w| w.change_text_index(text, Some(&document), None))
        .unwrap();
    assert_eq!(count(), 0);
}

#[test]
fn loaded_cursor_refills_on_part_moves_and_loses_an_invalid_site() {
    let mut labels = LabelDictionary::new();
    let mut q = query(&labels, COSINE, &[1., 0.], 2);
    let label = private(&mut labels, 1);
    q.readable.insert(1, label.clone());
    q.key_labels.insert(1, label.clone());
    let mut rows = (0..9)
        .map(|i| entry(i, &[1., i as f64]))
        .collect::<Vec<_>>();
    let mut loaded = image(COSINE, &rows);
    q.after = Some(reference(&q, &[&rows])[0].clone());
    let mut view = Maintained::open(q.clone(), Data::Loaded(&loaded), &mut labels).unwrap();
    for i in [1, 2, 8, 5, 4, 3] {
        let old = rows[i].clone();
        let new = &mut rows[i];
        new.key_label = 1;
        new.contribution = 1;
        match i {
            1 => new.key = None,
            2 => new.key = Some(numbers(&[0., 0.])),
            8 => new.key = Some(numbers(&[1., 0.5])),
            5 => new.key = Some(vector("model", &[1., 2.])),
            4 => new.equality = vec![1],
            _ => new.key = Some(numbers(&[1., 0.])),
        }
        loaded.change(COSINE, Some(&old), Some(new)).unwrap();
        view.change(
            COSINE,
            Some(&old),
            Some(new),
            Data::Loaded(&loaded),
            &mut labels,
        )
        .unwrap();
        let fresh = q
            .search(Data::Loaded(&image(COSINE, &rows)), &mut labels)
            .unwrap();
        assert_eq!(view.results().hits, fresh.hits);
        assert_eq!(view.results().label, label);
        assert_eq!(view.results().label, fresh.label);
        assert_eq!(q.search(Data::Loaded(&loaded), &mut labels).unwrap(), fresh);
    }
    assert!(loaded.change(COSINE, None, Some(&rows[0])).is_err());
    assert!(matches!(
        q.search(Data::Loaded(&loaded), &mut labels),
        Err(SearchError::NeedsRebuild)
    ));
}
