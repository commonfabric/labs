#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use commonfabric_core_store::{
    binding::Store,
    daily::{DAY_MS, DailyCalls, count_daily_calls, daily_calls},
};

/// EFFECT-87: the two counts of a day are separate, stay after a restart, and end
/// with the day.
#[test]
fn a_space_counts_the_paid_requests_of_one_day() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let (first, last) = (3 * DAY_MS, 4 * DAY_MS - 1);
    assert_eq!(daily_calls(&store, first).unwrap(), DailyCalls::default());

    for (now, unattended, calls) in [(first, false, 2), (last, false, 3), (last, true, 1)] {
        count_daily_calls(&mut store, now, unattended, calls).unwrap();
    }
    drop(store);
    let mut store = Store::open(&path).unwrap();
    let counted = DailyCalls {
        attended: 5,
        unattended: 1,
    };
    assert_eq!(daily_calls(&store, first).unwrap(), counted);
    assert_eq!(daily_calls(&store, last).unwrap(), counted);
    assert_eq!(
        daily_calls(&store, last + 1).unwrap(),
        DailyCalls::default()
    );

    // The first count of a day removes the day before.
    count_daily_calls(&mut store, last + 1, true, 1).unwrap();
    assert_eq!(daily_calls(&store, last).unwrap(), DailyCalls::default());

    // A count that no number can hold stays at the largest one.
    count_daily_calls(&mut store, last + 1, true, u32::MAX).unwrap();
    let full = daily_calls(&store, last + 1).unwrap();
    assert_eq!(full.unattended, u32::MAX);
}
