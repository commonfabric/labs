use super::{Result, connect, measure, text, vector};
use rusqlite::{
    Connection,
    ffi::{SQLITE_OK, sqlite3, sqlite3_api_routines, sqlite3_auto_extension},
    params,
};
use std::{
    collections::BinaryHeap,
    ffi::{c_char, c_int},
    path::Path,
};

const CANDIDATES: usize = 64;

type Extension =
    unsafe extern "C" fn(*mut sqlite3, *mut *mut c_char, *const sqlite3_api_routines) -> c_int;

fn register() -> Result<()> {
    // sqlite-vec exposes its C entry point without arguments in the Rust declaration.
    // SQLite calls that same symbol with the standard extension ABI.
    let result = unsafe {
        sqlite3_auto_extension(Some(std::mem::transmute::<*const (), Extension>(
            sqlite_vec::sqlite3_vec_init as *const (),
        )))
    };
    if result != SQLITE_OK {
        return Err(format!("sqlite-vec registration failed: {result}").into());
    }
    Ok(())
}

fn encode(values: impl Iterator<Item = f32>) -> Vec<u8> {
    values.flat_map(f32::to_ne_bytes).collect()
}

fn nearest(
    db: &Connection,
    readable_classes: usize,
    part_size: usize,
    target: &[f32; vector::DIMENSIONS],
) -> Vec<vector::Neighbor> {
    let bytes = encode(target.iter().copied());
    let mut select = db
        .prepare_cached(
            "SELECT id, vector, distance FROM search_vec
         WHERE vector MATCH ?1 AND part=?2 AND k=?3 ORDER BY distance",
        )
        .unwrap();
    let mut heap = BinaryHeap::with_capacity(vector::RETURNED);
    let mut unscanned = Vec::with_capacity(readable_classes);
    for part in 0..readable_classes {
        let mut rows = select
            .query(params![bytes, part, CANDIDATES.min(part_size)])
            .unwrap();
        let mut count = 0;
        let mut last = 0.0_f64;
        while let Some(row) = rows.next().unwrap() {
            let id = row.get::<_, usize>(0).unwrap();
            assert_eq!(id / part_size, part);
            let blob = row.get_ref(1).unwrap().as_blob().unwrap();
            assert_eq!(blob.len(), vector::DIMENSIONS * 4);
            let vector = blob
                .chunks_exact(4)
                .map(|bytes| f32::from_ne_bytes(bytes.try_into().unwrap()));
            vector::keep(&mut heap, id, vector::distance(vector, target));
            last = row.get(2).unwrap();
            count += 1;
        }
        assert_eq!(count, CANDIDATES.min(part_size));
        if count < part_size {
            unscanned.push(last);
        }
    }
    // This fixture has exact f32 integer differences and only finite positive terms.
    // The relative overestimate from f32 square, <=768 additions, and sqrt is
    // bounded by 1024*epsilon. A candidate beyond the frontier cannot enter the result.
    let relative_error = 1.0 + 1024.0 * f64::from(f32::EPSILON);
    let farthest = heap.peek().unwrap().distance;
    assert!(
        unscanned
            .into_iter()
            .all(|sqlite_distance| sqlite_distance / relative_error > farthest),
        "the fixture requires a larger certified candidate window"
    );
    heap.into_sorted_vec()
}

fn read_floor(samples: usize, scratch: &Path, classes: usize) -> Result<()> {
    let part_size = vector::PER_POLICY / classes;
    let path = scratch.join(format!("indexed-{classes}.sqlite"));
    let mut db = Connection::open(&path)?;
    db.execute_batch(
        "CREATE VIRTUAL TABLE search_vec USING vec0(id INTEGER PRIMARY KEY, part INTEGER partition key, vector FLOAT[768]);",
    )?;
    let transaction = db.transaction()?;
    {
        let mut insert = transaction.prepare("INSERT INTO search_vec VALUES(?1,?2,?3)")?;
        for id in 0..vector::PER_POLICY * 2 {
            insert.execute(params![
                id,
                id / part_size,
                encode(std::iter::repeat_n(id as f32, vector::DIMENSIONS))
            ])?;
        }
    }
    transaction.commit()?;
    let count: usize = db.query_row("SELECT count(*) FROM search_vec", [], |row| row.get(0))?;
    assert_eq!(count, vector::PER_POLICY * 2);
    measure(
        &format!("F20-{classes}-classes"),
        samples,
        "sqlite-vec KNN in each readable partition, checked candidate frontier and exact Rust recalculation",
        |sample| nearest(&db, classes, part_size, &vector::target(sample)),
        vector::verify,
    );
    db.close().map_err(|(_, error)| error)?;
    std::fs::remove_file(path)?;
    Ok(())
}

fn write_floor(samples: usize, scratch: &Path) -> Result<()> {
    let path = scratch.join("search-write.sqlite");
    let mut db = connect(&path)?;
    text::ffi::register(&db)?;
    db.execute_batch(
        "CREATE TABLE source (id INTEGER PRIMARY KEY, turn INTEGER NOT NULL);
         CREATE TABLE log (turn INTEGER PRIMARY KEY, id INTEGER NOT NULL);
         CREATE VIRTUAL TABLE search USING fts5(body,content='',contentless_delete=1,tokenize='floor_ascii');
         CREATE VIRTUAL TABLE search_vec USING vec0(id INTEGER PRIMARY KEY, part INTEGER partition key, vector FLOAT[768]);",
    )?;
    let verify = Connection::open(&path)?;
    text::ffi::register(&verify)?;
    measure(
        "F21",
        samples,
        "One source row, log, 200 tokens and one vector in a WAL FULL transaction",
        |sample| -> rusqlite::Result<()> {
            let body = text::document(0, text::terms(0), "searchfloor");
            let vector = encode(std::iter::repeat_n(sample as f32, vector::DIMENSIONS));
            let tx = db.transaction()?;
            tx.execute("INSERT INTO source VALUES (?1,?1)", [sample])?;
            tx.execute("INSERT INTO log VALUES (?1,?1)", [sample])?;
            tx.execute(
                "INSERT INTO search(rowid,body) VALUES (?1,?2)",
                params![sample, body],
            )?;
            tx.execute(
                "INSERT INTO search_vec VALUES (?1,0,?2)",
                params![sample, vector],
            )?;
            tx.commit()
        },
        |sample, written| {
            written.unwrap();
            let (turn, packed, embedding): (usize, i64, Vec<u8>) = verify
                .query_row(
                    "SELECT log.turn,floor_terms(search),search_vec.vector
                 FROM log JOIN source ON source.id=log.id JOIN search ON search.rowid=source.id
                          JOIN search_vec ON search_vec.id=source.id
                 WHERE source.id=?1 AND search MATCH 'c0000alpha AND c0000beta AND c0000gamma'",
                    [sample],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(turn, sample);
            assert_eq!(packed, 0x010101);
            assert_eq!(
                embedding,
                encode(std::iter::repeat_n(sample as f32, vector::DIMENSIONS))
            );
        },
    );
    Ok(())
}

pub(super) fn run(samples: usize, scratch: &Path) -> Result<()> {
    register()?;
    for classes in [10, 1_000] {
        read_floor(samples, scratch, classes)?;
    }
    write_floor(samples, scratch)
}
