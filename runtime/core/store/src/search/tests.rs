use super::{Document, Query, install, put, ranks, register, remove};
use commonfabric_core_oplib::{Fuel, search, text::Text};
use rusqlite::{Connection, Transaction};
use std::collections::BTreeSet;

fn database() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    register(&db).unwrap();
    let tx = db.transaction().unwrap();
    install(&tx).unwrap();
    tx.commit().unwrap();
    db
}

fn insert(tx: &Transaction<'_>, key: &str, class: u32, position: i64, title: &str, body: &str) {
    put(
        tx,
        Document {
            key,
            class,
            position,
            title,
            body,
        },
    )
    .unwrap();
}

#[test]
fn indexed_visible_ranking_matches_reference_bits_and_ignores_denied_statistics() {
    let mut db = database();
    let tx = db.transaction().unwrap();
    let records = [
        ("recent", 3, "Café", "Tea and café"),
        ("earlier", 2, "cafe\u{301}", "tea"),
        ("other", 1, "Teapot", ""),
    ];
    for (key, position, title, body) in records {
        insert(&tx, key, 7, position, title, body);
    }
    tx.commit().unwrap();
    let visible = BTreeSet::from([7]);
    let query = Query::new("tea ca", true).unwrap();
    let before = ranks(&db, &visible, &query, false, 20).unwrap();
    let reference = records
        .iter()
        .map(|(_, _, title, body)| vec![Text::from(*title), Text::from(*body)])
        .collect::<Vec<_>>();
    let reference = search::search_text(
        &reference,
        &Text::from("tea ca"),
        &search::Options {
            prefix: true,
            ..Default::default()
        },
        &mut Fuel::new(1000),
    )
    .unwrap();
    assert_eq!(
        before
            .iter()
            .map(|hit| (&*hit.key, hit.score.to_bits()))
            .collect::<Vec<_>>(),
        reference
            .iter()
            .map(|hit| (records[hit.position].0, hit.score.to_bits()))
            .collect::<Vec<_>>()
    );
    let tx = db.transaction().unwrap();
    insert(&tx, "secret", 9, 99, "Café tea tea", "Secret café");
    tx.commit().unwrap();
    assert_eq!(ranks(&db, &visible, &query, false, 20).unwrap(), before);
    assert_eq!(
        ranks(&db, &BTreeSet::from([9]), &query, false, 20).unwrap()[0].key,
        "secret"
    );
    assert_eq!(
        ranks(&db, &BTreeSet::new(), &query, false, 20)
            .unwrap()
            .len(),
        0
    );
    let spans = query.spans(["🧪Café", "tea"]).unwrap();
    assert_eq!(
        spans
            .iter()
            .map(|span| (span.field, span.start, span.end))
            .collect::<Vec<_>>(),
        vec![(0, 2, 6), (1, 0, 3)]
    );
}

#[test]
fn broad_rank_window_keeps_key_ties_and_missing_or_phrases() {
    let mut db = database();
    let tx = db.transaction().unwrap();
    for (index, key) in ["z", "a", "c"].into_iter().enumerate() {
        let title = if index == 2 { "Tea" } else { "Café" };
        insert(&tx, key, 1, 4, title, "");
    }
    tx.commit().unwrap();
    let query = Query::new("café te", true).unwrap();
    let classes = BTreeSet::from([1]);
    let ranked = ranks(&db, &classes, &query, true, 20).unwrap();
    assert_eq!(
        ranked
            .iter()
            .map(|hit| hit.key.as_str())
            .collect::<Vec<_>>(),
        ["c", "a", "z"],
    );
    assert_eq!(ranked[1].score.to_bits(), ranked[2].score.to_bits());
    assert_eq!(ranks(&db, &classes, &query, true, 2).unwrap(), ranked[..2]);
    assert!(ranks(&db, &classes, &query, false, 20).unwrap().is_empty());
}

#[test]
fn deletion_replacement_rollback_and_literal_query_syntax() {
    let mut db = database();
    let tx = db.transaction().unwrap();
    insert(&tx, "one", 1, 2, "Mango", "Pineapple");
    insert(&tx, "two", 1, 1, "Mango", "Pineapple");
    tx.commit().unwrap();
    let allowed = BTreeSet::from([1]);
    let query = Query::new("\"mango\"*", false).unwrap();
    assert_eq!(
        ranks(&db, &allowed, &query, false, 1).unwrap()[0].key,
        "one"
    );
    let tx = db.transaction().unwrap();
    insert(&tx, "one", 1, 2, "Melon", "Banana");
    assert_eq!(ranks(&tx, &allowed, &query, false, 20).unwrap().len(), 1);
    tx.rollback().unwrap();
    assert_eq!(ranks(&db, &allowed, &query, false, 20).unwrap().len(), 2);
    let tx = db.transaction().unwrap();
    remove(&tx, "one").unwrap();
    tx.commit().unwrap();
    assert_eq!(
        ranks(&db, &allowed, &query, false, 20).unwrap()[0].key,
        "two"
    );
    let secure: usize = db
        .query_row(
            "SELECT v FROM row_topic_fts_config WHERE k='secure-delete'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(secure, 1);
    assert!(
        ranks(
            &db,
            &allowed,
            &Query::new("title:mango OR banana", false).unwrap(),
            false,
            20
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn maintained_search_stays_still_after_denied_changes_and_updates_allowed_parts() {
    use super::Window;
    let mut db = database();
    let mut window = Window::new(
        Query::new("cafe", false).unwrap(),
        BTreeSet::from([7]),
        false,
        20,
    );
    assert!(!window.update(&mut db).unwrap());
    let tx = db.transaction().unwrap();
    insert(&tx, "denied", 8, 3, "Café", "Private");
    tx.commit().unwrap();
    assert!(!window.update(&mut db).unwrap());
    let tx = db.transaction().unwrap();
    insert(&tx, "old", 7, 1, "Cafe", "One");
    insert(&tx, "new", 7, 2, "Café", "Two");
    tx.commit().unwrap();
    assert!(window.update(&mut db).unwrap());
    assert_eq!(
        window
            .rows()
            .iter()
            .map(|hit| hit.key.as_str())
            .collect::<Vec<_>>(),
        ["new", "old"]
    );
    window.authorize(BTreeSet::from([8]));
    assert!(window.rows().is_empty());
    assert!(window.update(&mut db).unwrap());
    assert_eq!(window.rows()[0].key, "denied");
    window.authorize(BTreeSet::new());
    assert!(window.rows().is_empty());
    assert!(window.update(&mut db).unwrap());
    assert!(!window.update(&mut db).unwrap());
}
