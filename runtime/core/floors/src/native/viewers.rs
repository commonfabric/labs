//! Retained cursor storage and resident growth for 16 viewers of one shared board.

use super::{ROWS, Result, Run, WINDOW};
use serde_json::json;
use std::{array, hint::black_box};

const CLASSES: usize = 16;

struct Cursor<'a> {
    column: &'a [usize],
    window: [usize; WINDOW],
    bindings: [(&'static str, usize); 2],
}

fn resident_bytes() -> Result<u64> {
    unsafe extern "C" {
        fn floor_resident_bytes() -> u64;
    }
    // The probe reads the current process and retains no pointers.
    let bytes = unsafe { floor_resident_bytes() };
    if bytes == 0 {
        return Err("cannot read process resident memory for F42".into());
    }
    Ok(bytes)
}

pub(super) fn measure(run: &Run) -> Result<()> {
    let column: Vec<_> = (0..ROWS).map(|i| (137 * i) % ROWS).collect();
    let mut index: Vec<_> = (0..ROWS).collect();
    index.sort_unstable_by_key(|&row| column[row]);
    let bindings = [("user-partition", 1), ("Home", 2)];
    // Warm the resident probe before measuring the single contiguous arena.
    resident_bytes()?;
    let before = resident_bytes()?;
    let mut arena = Vec::with_capacity(CLASSES);
    for class in 0..CLASSES {
        arena.push(Cursor {
            column: &column,
            window: array::from_fn(|i| index[class + i]),
            bindings,
        });
    }
    black_box(&arena);
    let resident = resident_bytes()?.saturating_sub(before);
    let allocated = arena.capacity() * size_of::<Cursor>();
    for (class, cursor) in arena.iter().enumerate() {
        assert_eq!(cursor.bindings, bindings);
        assert_eq!(
            cursor.window.map(|row| cursor.column[row]),
            array::from_fn(|i| class + i)
        );
    }
    (run.emit)(json!({
        "floor": "F42",
        "revision": env!("CF_FLOORS_REVISION"),
        "dirty": env!("CF_FLOORS_DIRTY") != "false",
        "count": 1, "arenaBytes": allocated, "residentBytes": resident,
        "counts": {"viewerClasses": CLASSES, "sharedRows": ROWS, "windowRows": WINDOW, "bindings": bindings.len()},
        "naiveCheck": true,
        "endpoint": "Retained cursor arena and process resident growth across 16 viewer classes",
        "scope": "Shared sorted board with fixed user-partition and Home bindings. RSS includes page rounding.",
        "hardware": std::env::consts::OS.to_owned() + "/" + std::env::consts::ARCH,
    }));
    Ok(())
}
