//! Local measurement only: `catchup <space.sqlite> <relation> <index> <after a gap of n positions>…`
use std::time::Instant;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_store::{
    binding::Store,
    schema::{Index, RelationKey},
    sequencer::{ChangeWindow, read_change_range},
};
use rusqlite::{Connection, params};

fn median(mut run: impl FnMut() -> usize) -> (f64, usize) {
    let mut times = Vec::new();
    let mut found = 0;
    for _ in 0..21 {
        let start = Instant::now();
        found = run();
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    (times[10], found)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let relation: u32 = args[1].parse().unwrap();
    let index: u32 = args[2].parse().unwrap();
    let db = Connection::open(&args[0]).unwrap();
    let lineage: [u8; 32] = db
        .query_row(
            "SELECT lineage FROM relation_schema WHERE relation = ?",
            [relation],
            |row| row.get(0),
        )
        .unwrap();
    let key = RelationKey {
        lineage: LineageId(lineage),
        relation: RelationId(relation),
    };
    let mut store = Store::open(&args[0]).unwrap();
    let mut reader = store.reader().unwrap();
    for gap in &args[3..] {
        let gap: u64 = gap.parse().unwrap();
        let head = reader.read(|s| s.image_positions()).unwrap().space_position;
        let after = head - gap;
        let (new, found) = median(|| {
            let window = ChangeWindow {
                index: Index::Declared(index),
                partition: 0,
                visibility: 0,
                lower: &[],
                upper: &[],
                after,
            };
            let read = |s: &commonfabric_core_store::binding::Snapshot<'_>| {
                read_change_range(s, key, window)
            };
            reader.read(read).unwrap().len()
        });
        let mut statement = db
            .prepare(
                "SELECT key, position, id, op FROM change_index
                 WHERE relation = ? AND idx = ? AND part = 0 AND vis = 0
                   AND (key,position,id) > (x'',-1,x'') AND key < x'ff' AND position > ?
                 ORDER BY key,position,id",
            )
            .unwrap();
        let (old, rows) = median(|| {
            let rows = statement.query_map(params![relation, index, after], |row| {
                row.get::<_, Vec<u8>>(0)
            });
            rows.unwrap().count()
        });
        println!("gap {gap}: {new:.2} ms for {found} changes, by the index {old:.2} ms for {rows}");
    }
}
