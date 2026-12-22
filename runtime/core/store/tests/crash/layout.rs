//! Opens stores whose row tables SQLite clusters by identifier.

use std::{
    fs,
    path::{Path, PathBuf},
};

use commonfabric_core_ir::plan::{
    Direction, FieldId, IndexDef, OrderColumn, OrderKey, RelationId, SearchIndexId, TypeDef,
};
use rusqlite::{Connection, OpenFlags, types::Value as Sql};

use super::{
    child_directory,
    fixture::{RELATION, id, lifecycle, plan, row, wake, wake_writer},
    kill_test_at,
};
use crate::{
    TimestampSecs,
    binding::{Database, Error, ParkedRead, Row, Snapshot, Store, Window},
    park::{fault, lock},
    schema::{Index, RelationKey, install_outbox},
};

const NAMED: &str = "(id BLOB NOT NULL PRIMARY KEY ";
const CLUSTERED: &str = "(id BLOB PRIMARY KEY ";

fn strings(db: &Connection, sql: &str) -> Vec<String> {
    db.prepare(sql)
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn row_tables(db: &Connection) -> Vec<String> {
    strings(
        db,
        "SELECT name FROM sqlite_schema WHERE type='table' AND sql GLOB '*(id BLOB *PRIMARY KEY *STRICT'",
    )
}

/// Every definition, without the quotes that SQLite adds when it renames.
fn schema(db: &Connection) -> Vec<String> {
    strings(
        db,
        "SELECT replace(sql,'\"','') FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY type,name",
    )
}

fn select(db: &Connection, sql: &str) -> Vec<Vec<Sql>> {
    let mut statement = db.prepare(sql).unwrap();
    let columns = statement.column_count();
    statement
        .query_map([], |row| (0..columns).map(|n| row.get(n)).collect())
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn stored(db: &Connection, order: &str) -> Vec<Vec<Sql>> {
    row_tables(db)
        .iter()
        .flat_map(|table| select(db, &format!("SELECT * FROM {table} ORDER BY {order}")))
        .collect()
}

/// Rewrites the row tables as a server that clusters them would leave them.
fn cluster(db: &Connection) {
    for table in row_tables(db) {
        let sql = strings(
            db,
            &format!("SELECT sql FROM sqlite_schema WHERE name='{table}'"),
        )
        .remove(0);
        let columns = sql.split_once(NAMED).unwrap().1;
        let columns = columns.strip_suffix(") STRICT").unwrap();
        let indexes = strings(
            db,
            &format!(
                "SELECT sql FROM sqlite_schema WHERE tbl_name='{table}' AND type='index' AND sql IS NOT NULL"
            ),
        );
        db.execute_batch(&format!(
            "CREATE TABLE old {CLUSTERED}{columns}) WITHOUT ROWID, STRICT;
             INSERT INTO old SELECT * FROM {table};
             DROP TABLE {table}; ALTER TABLE old RENAME TO {table};"
        ))
        .unwrap();
        for sql in indexes {
            let implicit = ["_exp ON", "_positions ON", "_admit_"]
                .iter()
                .any(|name| sql.contains(name));
            let sql = if implicit {
                assert!(sql.contains(", id)"), "{sql}");
                sql.replace(", id)", ")")
            } else {
                sql
            };
            db.execute_batch(&sql).unwrap();
        }
    }
}

fn windows(store: &Store) -> Vec<Vec<Row>> {
    store.reader().unwrap().read(read_windows).unwrap()
}

fn read_windows(snapshot: &Snapshot<'_>) -> crate::binding::Result<Vec<Vec<Row>>> {
    let mut all = vec![snapshot.scan_relation(RELATION)?];
    for index in [Index::Owner, Index::Declared(3)] {
        for reverse in [false, true] {
            all.push(snapshot.window(
                RELATION,
                Window {
                    index,
                    class: 0,
                    prefix: &[],
                    reverse,
                    limit: 50,
                },
            )?);
        }
    }
    Ok(all)
}

fn filled(path: &Path) -> Store {
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(3),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(1) },
                    direction: Direction::Descending,
                }],
            },
        );
    // A second relation, and a column that the store adds to a table it holds.
    let mut wider = plan.clone();
    let field = wider.relations[&RELATION.relation].fields[&FieldId(1)].clone();
    let TypeDef::Row { fields } = &mut wider.types[1] else {
        panic!("The fixture's row type moved");
    };
    fields.insert(FieldId(2), field.ty.clone());
    let relation = wider.relations.get_mut(&RELATION.relation).unwrap();
    relation.fields.insert(FieldId(2), field);
    let relation = relation.clone();
    wider.relations.insert(RelationId(2), relation);
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan).unwrap();
    store.install_plan(&wider).unwrap();
    // The writes do not follow the identifiers, and some rows tie in the order.
    for (version, number) in [9, 3, 12, 7, 1, 10].into_iter().enumerate() {
        let mut row = row(number, 0);
        row.version = version as i64 + 1;
        row.fields
            .insert(1, crate::schema::Value::Int(number as i64 / 4));
        row.visibility.insert(Index::Declared(3), 0);
        if number == 7 {
            row.expiry = Some(TimestampSecs(1_000));
        }
        let second = RelationKey {
            relation: RelationId(2),
            ..RELATION
        };
        store
            .write(|tx| {
                tx.upsert(RELATION, &row)?;
                tx.upsert(second, &row)
            })
            .unwrap();
    }
    store
}

/// Data that a store of a real space holds beside its rows: an effect that
/// waits in a queue with computed columns, a text index, and a counter that
/// has passed the last row it numbered.
const OTHER_TABLES: &str = "
    INSERT INTO outbox (idempotency_key, batch, sink, payload, digest, label, principal,
        expires_at_ms, enqueued_at_ms, binding)
    VALUES (x'01', 1, x'02', x'03', x'04', 0, x'05', 6, 7, x'08');
    CREATE VIRTUAL TABLE words USING fts5(body);
    INSERT INTO words(rowid, body) VALUES (7, 'first letter'), (3, 'second letter');
    CREATE TABLE counted (n INTEGER PRIMARY KEY AUTOINCREMENT, note TEXT);
    INSERT INTO counted (note) VALUES ('kept'), ('removed');
    DELETE FROM counted WHERE note = 'removed';
    CREATE INDEX counted_notes ON counted (note);
    CREATE TABLE notes (note TEXT UNIQUE);
    INSERT INTO notes VALUES ('z'), ('a');
    CREATE TRIGGER counts AFTER INSERT ON notes BEGIN
        INSERT INTO counted (note) VALUES (new.note);
    END;";

/// The rows of the tables that hold no rows of the pattern. An open changes
/// what `meta` says about its writer.
fn others(db: &Connection) -> Vec<(String, Vec<Vec<Sql>>)> {
    let rows = row_tables(db);
    let tables = "SELECT name FROM sqlite_schema WHERE type='table' AND name<>'meta'
        AND name NOT GLOB 'words*' ORDER BY name";
    let mut others = Vec::new();
    for table in strings(db, tables) {
        if !rows.contains(&table) {
            let read = select(db, &format!("SELECT * FROM \"{table}\""));
            others.push((table, read));
        }
    }
    assert!(others.iter().filter(|(_, rows)| !rows.is_empty()).count() > 5);
    others
}

fn next(path: &Path) -> PathBuf {
    path.with_file_name("space.sqlite-next")
}

fn is_clustered(path: &Path) -> bool {
    schema(&Connection::open(path).unwrap())
        .iter()
        .any(|sql| sql.contains(CLUSTERED))
}

#[test]
fn an_open_stores_clustered_rows_in_the_order_they_were_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = filled(&path);
    store.write(|tx| tx.write_op(install_outbox)).unwrap();
    let before = windows(&store);
    assert!(before.iter().all(|rows| rows.len() == 6));
    store.park().unwrap();

    let db = Connection::open(&path).unwrap();
    db.execute_batch(OTHER_TABLES).unwrap();
    let current = schema(&db);
    let rows = stored(&db, "id");
    let others = others(&db);
    cluster(&db);
    assert_ne!(schema(&db), current);
    assert_eq!(stored(&db, "id"), rows);
    drop(db);

    let store = Store::open(&path).unwrap();
    assert_eq!(windows(&store), before);
    // The lock moved to the new file with the store.
    assert!(matches!(Store::open(&path), Err(Error::SpaceLocked)));
    store.park().unwrap();
    assert!(!next(&path).exists());

    let db = Connection::open(&path).unwrap();
    assert_eq!(schema(&db), current);
    assert_eq!(strings(&db, "SELECT * FROM pragma_integrity_check"), ["ok"]);
    assert_eq!(stored(&db, "id"), rows);
    assert_eq!(self::others(&db), others);
    let effect = "SELECT hex(request_id || payload_bytes || binding) FROM outbox
        INDEXED BY outbox_ready WHERE state=0 AND binding IS NOT NULL";
    assert_eq!(strings(&db, effect), ["010308"]);
    assert_eq!(
        stored(&db, "rowid")
            .iter()
            .map(|row| row[0].clone())
            .collect::<Vec<_>>(),
        [[9, 3, 12, 7, 1, 10]; 2]
            .concat()
            .into_iter()
            .map(|number| Sql::Blob(id(number).to_vec()))
            .collect::<Vec<_>>()
    );
    let vacuum = "SELECT CAST(auto_vacuum AS TEXT) FROM pragma_auto_vacuum";
    assert_eq!(strings(&db, vacuum), ["2"]);
    assert_eq!(
        strings(&db, "SELECT note FROM notes ORDER BY rowid"),
        ["z", "a"]
    );
    let found = "SELECT body FROM words WHERE words MATCH 'letter' ORDER BY rowid";
    assert_eq!(strings(&db, found), ["second letter", "first letter"]);
    db.execute("INSERT INTO notes VALUES ('new')", []).unwrap();
    let counted = "SELECT n || note FROM counted ORDER BY n";
    assert_eq!(strings(&db, counted), ["1kept", "3new"]);
}

#[test]
fn a_store_is_rewritten_once() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    filled(&path).park().unwrap();
    let file = || path.metadata().unwrap().ino();
    let created = file();
    Store::upgrade(&path).unwrap();
    assert_eq!(file(), created);

    cluster(&Connection::open(&path).unwrap());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let opened = fs::OpenOptions::new().write(true).open(&path).unwrap();
    Store::upgrade(&path).unwrap();
    let rewritten = file();
    assert_ne!(rewritten, created);
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
    // Whoever opened the old file just before it was replaced gets no lock.
    let stale = lock::hold(&path, opened);
    assert!(matches!(stale, Err(Error::SpaceLocked)));
    assert!(!is_clustered(&path));
    Store::upgrade(&path).unwrap();
    Store::open(&path).unwrap().park().unwrap();
    assert_eq!(file(), rewritten);
}

#[test]
fn a_rewrite_includes_the_commits_that_only_the_wal_holds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    filled(&path).park().unwrap();
    let db = Connection::open(&path).unwrap();
    cluster(&db);
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    let table = row_tables(&db).remove(0);
    db.execute(&format!("DELETE FROM {table} WHERE id=?"), [id(12)])
        .unwrap();
    let rows = stored(&db, "id");
    // The process that made this commit ended without a checkpoint.
    let copy = tempfile::tempdir().unwrap();
    let copied = copy.path().join("space.sqlite");
    fs::copy(&path, &copied).unwrap();
    let wal = |path: &Path| path.with_file_name("space.sqlite-wal");
    assert!(fs::copy(wal(&path), wal(&copied)).unwrap() > 0);

    Store::open(&copied).unwrap().park().unwrap();
    assert!(!is_clustered(&copied));
    assert_eq!(stored(&Connection::open(&copied).unwrap(), "id"), rows);
    assert_eq!(rows.len(), 11);
}

#[test]
fn a_rewrite_that_cannot_finish_leaves_the_file_and_a_later_open_tries_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let store = filled(&path);
    let before = windows(&store);
    drop(store);
    cluster(&Connection::open(&path).unwrap());
    let rows = stored(&Connection::open(&path).unwrap(), "id");
    // An earlier attempt was killed.
    fs::write(next(&path), "partial").unwrap();

    let parked = ParkedRead::open(&path).unwrap();
    assert!(Store::open(&path).is_err());
    assert_eq!(read_windows(&parked.snapshot()).unwrap(), before);
    drop(parked);
    for step in ["disk space", "rewrite"] {
        fault::fail_wake(step);
        let error = Store::open(&path).err().unwrap();
        if step == "disk space" {
            assert!(matches!(error, Error::DiskSpace { free: 0, .. }));
        }
        assert!(is_clustered(&path), "{step}");
        assert!(!next(&path).exists(), "{step}");
        assert_eq!(stored(&Connection::open(&path).unwrap(), "id"), rows);
    }

    let store = Store::open(&path).unwrap();
    assert!(!is_clustered(&path));
    assert_eq!(windows(&store), before);
}

#[test]
fn a_store_with_a_damaged_row_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    filled(&path).park().unwrap();
    let db = Connection::open(&path).unwrap();
    cluster(&db);
    let table = row_tables(&db).remove(0);
    let place = "SELECT CAST((rootpage - 1) * page_size AS TEXT)
        FROM sqlite_schema, pragma_page_size WHERE name='";
    let page: usize = strings(&db, &format!("{place}{table}'"))[0]
        .parse()
        .unwrap();
    drop(db);
    let mut bytes = fs::read(&path).unwrap();
    let row = page + bytes[page..].windows(32).position(|w| w == id(9)).unwrap();
    bytes[row] = 0xff;
    fs::write(&path, &bytes).unwrap();

    // The row is still there, but a search for its key does not find it.
    let error = Store::open(&path).err().unwrap().to_string();
    assert!(error.contains("Copied 5 rows"), "{error}");
    assert!(is_clustered(&path));
    assert!(!next(&path).exists());
    let read = select(
        &Connection::open(&path).unwrap(),
        &format!("SELECT id FROM {table}"),
    );
    assert_eq!(read.len(), 6);
}

#[test]
fn a_store_whose_indexes_lack_a_row_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    filled(&path).park().unwrap();
    cluster(&Connection::open(&path).unwrap());
    let edit = |sql: &str| {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(&format!("PRAGMA writable_schema=ON; {sql}"))
            .unwrap();
    };
    let table = row_tables(&Connection::open(&path).unwrap()).remove(0);
    // SQLite does not maintain an index that it does not know.
    edit(&format!(
        "CREATE TABLE hidden AS SELECT * FROM sqlite_schema
             WHERE type='index' AND tbl_name='{table}';
         DELETE FROM sqlite_schema WHERE type='index' AND tbl_name='{table}';"
    ));
    edit(&format!(
        "CREATE TEMP TABLE added AS SELECT * FROM {table} LIMIT 1;
         UPDATE added SET id=randomblob(32);
         INSERT INTO {table} SELECT * FROM added;
         INSERT INTO sqlite_schema SELECT * FROM hidden;
         DROP TABLE hidden;"
    ));

    let error = Store::open(&path).err().unwrap().to_string();
    assert!(
        error.contains("whose index holds 6 and whose table holds 7"),
        "{error}"
    );
    assert!(is_clustered(&path));
}

#[test]
fn a_read_of_a_replaced_file_does_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    filled(&path).park().unwrap();
    let db = Connection::open(&path).unwrap();
    cluster(&db);
    // The rewrite has left WAL mode, so a reader no longer stops it.
    assert_eq!(strings(&db, "PRAGMA journal_mode=DELETE"), ["delete"]);
    let file = path.metadata().unwrap();
    let db = Database::open(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let store = Store::open(&path).unwrap();
    let read = ParkedRead::pin(db, path.clone(), &file);
    assert!(matches!(read, Err(Error::SpaceLocked)));
    drop(store);
    ParkedRead::open(&path).unwrap();
}

#[test]
fn a_killed_rewrite_leaves_the_old_file_or_the_new_one() {
    for (point, replaced) in [
        ("during the rewrite", false),
        ("before the rewritten file is in place", false),
        ("after the rewritten file is in place", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        kill_test_at("crash_tests::layout::rewrite_child", dir.path(), point);
        let killed = dir.path().join("space.sqlite");
        let expected = fs::read(dir.path().join("rows")).unwrap();
        assert_eq!(next(&killed).exists(), !replaced, "{point}");

        for open in ["lease", "read", "writer", "store"] {
            let copy = tempfile::tempdir().unwrap();
            let path = copy.path().join("space.sqlite");
            fs::copy(&killed, &path).unwrap();
            if !replaced {
                fs::copy(next(&killed), next(&path)).unwrap();
            }
            let whole = |clustered: bool| {
                let db = Connection::open(&path).unwrap();
                assert_eq!(digest(&db), expected, "{point}, {open}");
                assert_eq!(
                    strings(&db, "SELECT * FROM pragma_integrity_check"),
                    ["ok"],
                    "{point}, {open}"
                );
                drop(db);
                assert_eq!(is_clustered(&path), clustered, "{point}, {open}");
            };
            whole(!replaced);
            let mut space = lifecycle(&path, 1);
            let failed = |error: &dyn std::fmt::Display| panic!("{point}, {open}: {error}");
            match open {
                "lease" => drop(wake(&mut space, &path).map_err(|error| failed(&error))),
                "read" => {
                    space
                        .open_for_read(0, |_| Ok(()))
                        .unwrap_or_else(|error| failed(&error));
                }
                "writer" => drop(wake_writer(&mut space, &path).map_err(|error| failed(&error))),
                _ => drop(Store::open(&path).unwrap()),
            }
            drop(space);
            whole(false);
            assert!(!next(&path).exists(), "{point}, {open}");
        }
    }
}

fn digest(db: &Connection) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("{:?}", stored(db, "id"))).to_vec()
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn rewrite_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let path = directory.join("space.sqlite");
    filled(&path).park().unwrap();
    let db = Connection::open(&path).unwrap();
    cluster(&db);
    fs::write(directory.join("rows"), digest(&db)).unwrap();
    drop(db);
    fault::arm();
    drop(Store::open(&path));
    panic!("Did not reach the crash point");
}
