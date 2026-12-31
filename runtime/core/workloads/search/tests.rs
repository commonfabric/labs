#![cfg(not(target_arch = "wasm32"))]

mod connector;
mod fixture;

use std::{collections::BTreeSet, time::Instant};

use commonfabric_core_exec::{
    Datum, Row,
    effects::embed::{EmbeddingBinding, EmbeddingState, Metric, Vector, index_key},
    outbox::{Failure, derived::DerivedFailure},
};
use commonfabric_core_ir::plan::FieldId;
use commonfabric_core_kernel::{Label, LabelDictionary};
use commonfabric_core_store::outbox::Outbox;
use commonfabric_core_store::vectors::{self, Data, Entry, Image, Index, Query, RowMode, Source};

use fixture::{FIRST, ROWS, Space, id, row};

const INDEX: Index = Index {
    id: 0,
    metric: Metric::Cosine,
};

fn entry(n: u32, key: Option<Vector>) -> Entry {
    Entry {
        row: vectors::RowKey {
            relation: 0,
            id: id(n).as_bytes().to_vec(),
        },
        position: n.into(),
        existence: 0,
        contribution: 0,
        key_label: 0,
        equality: vec![],
        key,
    }
}

fn nearest(
    space: &Space,
    rows: &[Entry],
    target: Option<Vector>,
    limit: usize,
) -> vectors::Results {
    search(space, rows, target, limit, RowMode::Strict, true)
}

fn search(
    space: &Space,
    rows: &[Entry],
    target: Option<Vector>,
    limit: usize,
    mode: RowMode,
    reads_private: bool,
) -> vectors::Results {
    let mut image = Image::default();
    image.load(INDEX, rows).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![fixture::secret()]],
            ..Default::default()
        })
        .unwrap();
    let mut query = Query {
        sources: vec![Source {
            index: INDEX,
            equality: vec![],
        }],
        target,
        target_label: public.clone(),
        predicate_label: public.clone(),
        known_existence: [0].into(),
        readable: [(0, public.clone()), (space.secret_class, private.clone())].into(),
        key_labels: [(0, public), (space.secret_class, private)].into(),
        mode,
        after: None,
        offset: 0,
        limit,
    };
    if !reads_private {
        query.readable.remove(&space.secret_class);
        query.key_labels.remove(&space.secret_class);
    }
    let start = Instant::now();
    let result = query.search(Data::Loaded(&image), &mut labels).unwrap();
    let elapsed = start.elapsed();
    eprintln!(
        "nearest metric=cosine dimension={} indexed={} vectors_read={} hits={} latency_us={}",
        FIRST.dimension,
        rows.iter().filter(|r| r.key.is_some()).count(),
        result.work.vectors_read,
        result.hits.len(),
        elapsed.as_micros()
    );
    result
}

#[test]
fn t_search_8_rebinding_excludes_pending_rows_and_stored_vectors_from_the_old_model() {
    let (mut space, mut outbox) = Space::new();
    let report = space.write(
        &mut outbox,
        0,
        [row(0, "query", 0), row(1, "one", 0), row(2, "two", 0)],
    );
    assert_eq!(report.outbox.len(), 3);
    outbox = space.settle(outbox, 1);
    let EmbeddingState::Ready {
        vector,
        response_label,
    } = space.read(&outbox, 1, 1)
    else {
        panic!("Expected a settled embedding");
    };
    let mut labels = LabelDictionary::new();
    let saved = Row {
        existence: labels.public(),
        fields: [(
            FieldId(0),
            Datum::new(vector, labels.intern(response_label).unwrap()),
        )]
        .into(),
    };
    let stored = || entry(3, index_key(&saved.fields[&FieldId(0)].value).unwrap());
    let first_target = space.read(&outbox, 0, 1).key().unwrap();
    assert_eq!(nearest(&space, &[stored()], first_target, 3).hits.len(), 1);

    let second = EmbeddingBinding {
        model_id: [2; 32],
        ..FIRST
    };
    let report = space.rebind(&mut outbox, 1000, second);
    assert_eq!(report.outbox.len(), 3);
    for n in 0..3 {
        assert_eq!(space.read(&outbox, n, 1000), EmbeddingState::Pending);
    }
    outbox = space.dispatch(outbox, 1001);
    let (old, fresh) = space.connector.received.split_at(3);
    assert_eq!(fresh.len(), 3);
    for previous in old {
        assert_eq!(previous.binding, FIRST);
        let current = fresh
            .iter()
            .find(|r| r.payload == previous.payload)
            .unwrap();
        assert_eq!(current.binding, second);
        assert_ne!(previous.digest, current.digest);
        assert_ne!(previous.idempotency_key, current.idempotency_key);
    }

    // Deliver only the query. Its target is usable while both keys are pending.
    let query = fresh.iter().find(|r| r.payload == b"query").unwrap();
    space.receive(&mut outbox, query.idempotency_key, 1002);
    let target = space.read(&outbox, 0, 1002).key().unwrap().unwrap();
    let keys = |outbox: &Outbox, now| {
        let mut entries = space.entries(outbox, [1, 2], now);
        entries.push(stored());
        entries
    };
    let waiting = nearest(&space, &keys(&outbox, 1002), Some(target.clone()), 3);
    assert!(waiting.hits.is_empty());
    assert_eq!(waiting.work.vectors_read, 0);

    for record in fresh.iter().filter(|r| r.payload != b"query") {
        space.receive(&mut outbox, record.idempotency_key, 1003);
    }
    let ready = nearest(&space, &keys(&outbox, 1003), Some(target), 3);
    assert_eq!(ready.work.vectors_read, 2);
    assert_eq!(ready.hits.len(), 2);
    assert!(ready.hits.iter().all(|h| h.cursor.row != stored().row));
    eprintln!(
        "T-SEARCH-8 requests_enqueued={} fresh_deliveries={} old_vectors_read=0",
        report.outbox.len(),
        fresh.len()
    );
}

#[test]
fn rebinding_retires_unsent_requests_before_dispatch_to_the_new_model() {
    let (mut space, mut outbox) = Space::new();
    let before = space.write(&mut outbox, 0, [row(1, "document", 0)]);
    let old = before.outbox[0].idempotency_key;
    let second = EmbeddingBinding {
        model_id: [2; 32],
        ..FIRST
    };
    let after = space.rebind(&mut outbox, 1000, second);
    let fresh = after.outbox[0].idempotency_key;
    assert_ne!(fresh, old);
    assert_eq!(outbox.ready().unwrap(), [fresh]);
    space.receive(&mut outbox, old, 1001);
    assert_eq!(space.read(&outbox, 1, 1001), EmbeddingState::Pending);
    outbox = space.settle(outbox, 1002);
    assert_eq!(space.connector.received.len(), 1);
    assert_eq!(space.connector.received[0].idempotency_key, fresh);
    assert!(space.read(&outbox, 1, 1002).key().unwrap().is_some());
}

#[test]
fn t_search_9_index_writes_fire_without_a_viewer_and_deny_secret_text() {
    let (mut space, mut outbox) = Space::new();
    let report = space.write(
        &mut outbox,
        0,
        (0..ROWS).map(|n| row(n, &format!("document {n}"), 0)),
    );
    assert_eq!((report.events_processed, report.accepted), (1, 1));
    let count = ROWS as usize;
    assert_eq!(
        (report.handler_row_writes, report.outbox.len()),
        (count, count)
    );
    let enqueued: BTreeSet<_> = report.outbox.iter().map(|r| r.idempotency_key).collect();
    assert_eq!(enqueued.len(), count);
    assert_eq!(outbox.ready().unwrap().len(), count);
    eprintln!(
        "T-SEARCH-9 rows={ROWS} firings={} requests_enqueued={} budget={ROWS}",
        report.accepted,
        report.outbox.len()
    );
    outbox = space.settle(outbox, 1);
    assert_eq!(space.connector.received.len(), count);
    assert_eq!(
        space
            .connector
            .received
            .iter()
            .map(|r| r.idempotency_key)
            .collect::<BTreeSet<_>>(),
        enqueued
    );

    let changed = space.write(
        &mut outbox,
        1000,
        [
            row(7, "updated", 0),
            row(ROWS, "secret", space.secret_class),
        ],
    );
    assert_eq!(changed.outbox.len(), 1);
    assert_eq!(changed.outbox[0].payload, b"updated");
    assert_eq!(space.read(&outbox, 7, 1000), EmbeddingState::Pending);
    assert_eq!(
        space.read(&outbox, ROWS, 1000),
        EmbeddingState::Failed(DerivedFailure::Sink(Failure::Denied))
    );
    outbox = space.settle(outbox, 1001);
    assert_eq!(space.connector.received.len(), count + 1);
    assert_eq!(space.connector.received[count].payload, b"updated");
    assert!(
        space
            .connector
            .received
            .iter()
            .all(|r| r.payload != b"secret")
    );

    let entries = space.entries(&outbox, 0..=ROWS, 1002);
    assert_eq!(entries[count].contribution, space.secret_class);
    assert!(entries[count].key.is_none());
    let target = entries[7].key.clone().unwrap();
    let norm = target
        .components()
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    assert!((norm - 1.0).abs() < 1e-6);
    let result = nearest(&space, &entries, Some(target), count + 1);
    assert_eq!(result.work.vectors_read, count);
    assert_eq!(result.hits.len(), count);
    assert_eq!(result.hits[0].cursor.row, entries[7].row);
    assert!(
        result
            .hits
            .iter()
            .all(|h| h.cursor.row != entries[count].row)
    );
    let view = space.write(&mut outbox, 1002, []);
    assert!(view.outbox.is_empty());
    assert!(outbox.ready().unwrap().is_empty());
    outbox = space.dispatch(outbox, 1003);
    assert!(outbox.ready().unwrap().is_empty());
    assert_eq!(space.connector.received.len(), count + 1);
    eprintln!(
        "T-SEARCH-9 edit_requests={} view_requests={} secret_deliveries=0",
        changed.outbox.len(),
        view.outbox.len()
    );
}

#[test]
fn a_private_best_match_cannot_displace_a_readable_hit() {
    let (mut space, mut outbox) = Space::new();
    space.write(&mut outbox, 0, [row(0, "public", 0), row(1, "private", 0)]);
    outbox = space.settle(outbox, 1);
    let mut rows = space.entries(&outbox, 0..=1, 2);
    let target = rows[1].key.clone();
    rows[1].contribution = space.secret_class;
    rows[1].key_label = space.secret_class;
    let owner = search(&space, &rows, target.clone(), 1, RowMode::Skip, true);
    assert_eq!(owner.hits[0].cursor.row, rows[1].row);
    let reader = search(&space, &rows, target.clone(), 1, RowMode::Skip, false);
    let absent = search(&space, &rows[..1], target, 1, RowMode::Skip, false);
    assert_eq!(reader.work.vectors_read, 1);
    assert_eq!(reader.hits.len(), 1);
    assert_eq!(reader.hits[0].cursor, absent.hits[0].cursor);
    assert_eq!(reader.hits[0].cursor.row, rows[0].row);
}
