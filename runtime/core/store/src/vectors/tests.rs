use super::{Entry, Window, install, nearest, put, remove};
use commonfabric_core_oplib::{
    Fuel,
    vector::{Metric, Vector},
};
use rusqlite::Connection;
use std::collections::BTreeSet;

fn database() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = db.transaction().unwrap();
    install(&tx).unwrap();
    tx.commit().unwrap();
    db
}

fn fixture(source: &str, components: &[f64]) -> Vector {
    Vector::new(source, components, &mut Fuel::new(10_000)).unwrap()
}

#[test]
fn ordinary_index_orders_exact_distances_and_checks_vector_types_and_classes() {
    let mut db = database();
    let tx = db.transaction().unwrap();
    for (key, class, position, source, components) in [
        ("denied", 9, 0, "fixture", [3.0, 4.0]),
        ("later", 7, 3, "fixture", [4.0, 4.0]),
        ("first", 7, 1, "fixture", [2.0, 4.0]),
        ("other_type", 7, 0, "unrelated", [3.0, 4.0]),
    ] {
        put(
            &tx,
            Entry {
                index: "topics",
                key,
                class,
                position,
                vector: &fixture(source, &components),
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let tx = db.transaction().unwrap();
    let target = fixture("fixture", &[3.0, 4.0]);
    let hits = nearest(
        &tx,
        "topics",
        &BTreeSet::from([7]),
        &target,
        Metric::Euclidean,
        20,
        &mut Fuel::new(100),
    )
    .unwrap();
    assert_eq!(
        hits.iter()
            .map(|hit| (&*hit.key, hit.distance.to_bits()))
            .collect::<Vec<_>>(),
        [("first", 1.0_f64.to_bits()), ("later", 1.0_f64.to_bits())]
    );
    assert_eq!(
        nearest(
            &tx,
            "topics",
            &BTreeSet::from([9]),
            &target,
            Metric::Cosine,
            1,
            &mut Fuel::new(100)
        )
        .unwrap()[0]
            .distance,
        0.0
    );
}

#[test]
fn maintained_nearest_window_rechecks_only_permitted_commits_and_discards_revoked_output() {
    let mut db = database();
    let target = fixture("fixture", &[1.0, 1.0]);
    let mut window = Window::new(
        "test".into(),
        BTreeSet::from([1]),
        target,
        Metric::Euclidean,
        1,
    );
    let mut fuel = Fuel::new(100);
    assert!(!window.update(&mut db, &mut fuel).unwrap());
    let tx = db.transaction().unwrap();
    let row = fixture("fixture", &[1.0, 1.0]);
    put(
        &tx,
        Entry {
            index: "test",
            key: "secret",
            class: 2,
            position: 0,
            vector: &row,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    assert!(!window.update(&mut db, &mut Fuel::new(0)).unwrap());
    let tx = db.transaction().unwrap();
    put(
        &tx,
        Entry {
            index: "test",
            key: "public",
            class: 1,
            position: 1,
            vector: &row,
        },
    )
    .unwrap();
    tx.rollback().unwrap();
    assert!(!window.update(&mut db, &mut Fuel::new(0)).unwrap());
    let tx = db.transaction().unwrap();
    put(
        &tx,
        Entry {
            index: "test",
            key: "public",
            class: 1,
            position: 1,
            vector: &row,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    assert!(window.update(&mut db, &mut fuel).unwrap());
    assert_eq!(window.rows()[0].key, "public");
    let tx = db.transaction().unwrap();
    remove(&tx, "test", "public").unwrap();
    tx.commit().unwrap();
    assert!(window.update(&mut db, &mut fuel).unwrap());
    assert!(window.rows().is_empty());
    window.authorize(BTreeSet::from([2]));
    assert!(window.update(&mut db, &mut fuel).unwrap());
    assert_eq!(window.rows()[0].key, "secret");
    window.authorize(BTreeSet::new());
    assert!(window.rows().is_empty());
    assert!(window.update(&mut db, &mut fuel).unwrap());
    assert!(!window.update(&mut db, &mut fuel).unwrap());
}
