//! Hand-written floor operations without the row engine.

/// Read a row, check a label pair, write a row, and increment its tally.
pub fn event(
    row: &mut u64,
    tally: &mut u64,
    input: u64,
    memo_lookup: impl FnOnce(usize) -> bool,
) -> bool {
    let prior = *row;
    let label_pair = ((prior & 3) << 2) | (input & 3);
    if !memo_lookup(label_pair as usize) {
        return false;
    }
    *row = input;
    *tally += 1;
    true
}

#[cfg(target_arch = "wasm32")]
const BUILD_STAMP: &str = concat!(env!("CF_FLOORS_REVISION"), "\n", env!("CF_FLOORS_DIRTY"));

#[cfg(target_arch = "wasm32")]
#[used]
#[unsafe(link_section = "commonfabric.floor-build")]
static BUILD: [u8; BUILD_STAMP.len()] = *BUILD_STAMP.as_bytes().first_chunk().unwrap();

#[cfg(target_arch = "wasm32")]
static MEMO: [bool; 16] = [
    true, false, false, false, false, true, false, false, false, false, true, false, false, false,
    false, true,
];

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn floor_event(previous: u32, input: u32) -> u64 {
    let mut row = u64::from(previous);
    let mut tally = 0;
    let memo = std::hint::black_box(&MEMO);
    let accepted = event(&mut row, &mut tally, u64::from(input), |pair| memo[pair]);
    (row << 32) | (tally << 1) | u64::from(accepted)
}

#[cfg(test)]
mod tests {
    use super::event;

    #[test]
    fn event_agrees_with_policy_and_preserves_denied_state() {
        for previous in 0..16 {
            for desired in 16..32 {
                let allow = |from, to| (from * 3 + to) % 5 < 2;
                let memo: [bool; 16] = std::array::from_fn(|i| allow(i / 4, i % 4));
                let (mut row, mut tally) = (previous, 7);
                let actual = event(&mut row, &mut tally, desired, |pair| memo[pair]);
                let accepted = allow((previous % 4) as usize, (desired % 4) as usize);
                let expected = if accepted {
                    (desired, 8)
                } else {
                    (previous, 7)
                };
                assert_eq!((actual, (row, tally)), (accepted, expected));
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[test]
    fn exported_event_consults_the_prepared_memo() {
        for previous in 0..4 {
            for desired in 4..8 {
                let expected = if previous == desired % 4 {
                    (u64::from(desired) << 32) | 3
                } else {
                    u64::from(previous) << 32
                };
                assert_eq!(super::floor_event(previous, desired), expected);
            }
        }
    }
}
