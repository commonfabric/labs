//! Repeats every pattern test in browser pages on a server. A press must not
//! show anything before the answer that neither the page before the press nor
//! the page after the answer shows (T-REPLICA-4), and no page may fail.
#![cfg(not(target_arch = "wasm32"))]

mod compare;
mod page;
mod repeat;
#[path = "../../../server/tests/support/review.rs"]
mod review;

use compare::Class;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// How many tests share the files, so that they can run at the same time.
const PARTS: usize = 24;

fn test_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a folder of patterns") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            test_files(&path, found);
        } else if [".test.ts", ".test.tsx"]
            .iter()
            .any(|end| path.to_string_lossy().ends_with(end))
        {
            found.push(path);
        }
    }
}

fn check(part: usize) {
    let patterns = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns");
    let mut files = vec![];
    test_files(&patterns, &mut files);
    files.sort();
    let files: Vec<_> = files.into_iter().skip(part).step_by(PARTS).collect();
    // The parts themselves already run at the same time.
    let records = repeat::repeat(&files, 2).expect("the tests run");
    // The numbers belong in the log of a run that passes too.
    let _ = write!(std::io::stderr(), "{}", repeat::table(&records));
    let wrong: Vec<_> = records
        .iter()
        .filter(|record| matches!(record.class, Class::Different | Class::Failed))
        .map(|record| serde_json::to_string_pretty(record).expect("a record"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(
        records.iter().any(|record| record.class != Class::LeftOut),
        "the part repeats no press"
    );
}

macro_rules! parts {
    ($($name:ident $part:literal)*) => {
        $(#[test]
        fn $name() {
            check($part);
        })*

        #[test]
        fn the_parts_cover_every_file() {
            assert_eq!([$($part),*], std::array::from_fn::<usize, PARTS, _>(|part| part));
        }
    };
}

parts! {
    part_1 0
    part_2 1
    part_3 2
    part_4 3
    part_5 4
    part_6 5
    part_7 6
    part_8 7
    part_9 8
    part_10 9
    part_11 10
    part_12 11
    part_13 12
    part_14 13
    part_15 14
    part_16 15
    part_17 16
    part_18 17
    part_19 18
    part_20 19
    part_21 20
    part_22 21
    part_23 22
    part_24 23
}
