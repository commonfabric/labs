use super::{Result, Run, connect, probes, text, vector};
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
            let id = probes::candidate(row.get::<_, usize>(0).unwrap());
            assert_eq!(id / part_size, part);
            let blob = row.get_ref(1).unwrap().as_blob().unwrap();
            assert_eq!(blob.len(), vector::DIMENSIONS * 4);
            let vector = blob
                .as_chunks::<4>()
                .0
                .iter()
                .map(|bytes| f32::from_ne_bytes(*bytes));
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

fn read_floor(run: &Run, scratch: &Path, size: usize, classes: usize) -> Result<()> {
    let floor = format!("F20-{size}-{classes}-classes");
    if !run.includes(&floor) {
        return Ok(());
    }
    let part_size = if run.samples < 300 {
        3
    } else {
        size / 2 / classes
    };
    let per_policy = part_size * classes;
    let path = scratch.join(format!("indexed-{classes}.sqlite"));
    let mut db = Connection::open(&path)?;
    let chunk_size = if part_size <= 64 { 64 } else { 1024 };
    db.execute_batch(&format!(
        "CREATE VIRTUAL TABLE search_vec USING vec0(id INTEGER PRIMARY KEY, part INTEGER partition key, vector FLOAT[768], chunk_size={chunk_size});",
    ))?;
    let transaction = db.transaction()?;
    {
        let mut insert = transaction.prepare("INSERT INTO search_vec VALUES(?1,?2,?3)")?;
        for id in 0..per_policy * 2 {
            insert.execute(params![
                id,
                id / part_size,
                encode(std::iter::repeat_n(id as f32, vector::DIMENSIONS))
            ])?;
        }
    }
    transaction.commit()?;
    let count: usize = db.query_row("SELECT count(*) FROM search_vec", [], |row| row.get(0))?;
    assert_eq!(count, per_policy * 2);
    probes::watch_vector_chunks(&db);
    if run.samples < 300 {
        probes::take();
        let result = nearest(&db, classes, part_size, &vector::target(0, per_policy));
        vector::verify(0, result, per_policy);
        assert_eq!(probes::take()[3], per_policy as u64);
    }
    run.measure(
        &floor,
        &format!("sqlite-vec KNN in each readable partition, {chunk_size}-vector chunks, verified frontier and exact Rust recalculation"),
        |sample| nearest(&db, classes, part_size, &vector::target(sample, per_policy)),
        |sample, actual| vector::verify(sample, actual, per_policy),
    );
    db.close().map_err(|(_, error)| error)?;
    std::fs::remove_file(path)?;
    Ok(())
}

fn write_floor(run: &Run, scratch: &Path) -> Result<()> {
    if !run.includes("F21") {
        return Ok(());
    }
    let path = scratch.join("search-write.sqlite");
    let mut db = connect(&path)?;
    text::ffi::register(&db)?;
    db.execute_batch(
        "CREATE TABLE source (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         CREATE TABLE search_stats (part INTEGER PRIMARY KEY, rows INTEGER NOT NULL, tokens INTEGER NOT NULL);
         INSERT INTO search_stats VALUES(0,0,0);
         CREATE TABLE log (turn INTEGER PRIMARY KEY, id INTEGER NOT NULL);
         CREATE VIRTUAL TABLE search USING fts5(body,content='',tokenize='floor_ascii');
         INSERT INTO search(search, rank) VALUES('secure-delete', 1);
         CREATE VIRTUAL TABLE search_vec USING vec0(id INTEGER PRIMARY KEY, part INTEGER partition key, vector FLOAT[768]);",
    )?;
    let verify = Connection::open(&path)?;
    text::ffi::register(&verify)?;
    run.measure(
        "F21",
        "One source row, log, 200 tokens and one vector in a WAL FULL transaction",
        |sample| -> rusqlite::Result<()> {
            let body = text::document(0, text::terms(0), "searchfloor");
            let vector = encode(std::iter::repeat_n(sample as f32, vector::DIMENSIONS));
            let tx = db.transaction()?;
            probes::written(
                tx.execute("INSERT INTO source VALUES (?1,?2)", params![sample, body])?,
            );
            probes::log(tx.execute("INSERT INTO log VALUES (?1,?1)", [sample])?);
            probes::index_write(tx.execute(
                "INSERT INTO search(rowid,body) VALUES (?1,?2)",
                params![sample, body],
            )?);
            probes::index_write(tx.execute(
                "INSERT INTO search_vec VALUES (?1,0,?2)",
                params![sample, vector],
            )?);
            probes::index_write(tx.execute(
                "UPDATE search_stats SET rows=rows+1,tokens=tokens+200 WHERE part=0",
                [],
            )?);
            tx.commit()
        },
        |sample, written| {
            written.unwrap();
            let (turn, packed, embedding, body): (usize, i64, Vec<u8>, String) = verify
                .query_row(
                    "SELECT log.turn,floor_terms(search),search_vec.vector,source.body
                 FROM log JOIN source ON source.id=log.id JOIN search ON search.rowid=source.id
                          JOIN search_vec ON search_vec.id=source.id
                 WHERE source.id=?1 AND search MATCH 'c0000alpha AND c0000beta AND c0000gamma'",
                    [sample],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap();
            assert_eq!(turn, sample);
            assert_eq!(body[5..].split_whitespace().count(), 200);
            let stats: (usize, usize) = verify
                .query_row(
                    "SELECT rows,tokens FROM search_stats WHERE part=0",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(stats, (sample + 1, (sample + 1) * 200));
            assert_eq!(packed, 0x010101);
            assert_eq!(
                embedding,
                encode(std::iter::repeat_n(sample as f32, vector::DIMENSIONS))
            );
        },
    );
    Ok(())
}

pub(super) fn run(run: &Run, scratch: &Path) -> Result<()> {
    if ![10, 1000].into_iter().any(|classes| {
        [10_000, 100_000]
            .into_iter()
            .any(|size| run.includes(&format!("F20-{size}-{classes}-classes")))
    }) && !run.includes("F21")
    {
        return Ok(());
    }
    register()?;
    for (size, classes) in [(10_000, 10), (100_000, 10), (100_000, 1000)] {
        read_floor(run, scratch, size, classes)?;
    }
    write_floor(run, scratch)
}
