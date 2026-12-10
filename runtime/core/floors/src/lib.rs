//! Hand-written floor operations without the row engine.

/// Read a row, check a label pair, write a row, and increment its tally.
pub fn event(row: &mut u64, tally: &mut u64, input: u64, memo: &[bool]) -> bool {
    let prior = *row;
    let label_pair = ((prior & 3) << 2) | (input & 3);
    if !memo[label_pair as usize] {
        return false;
    }
    *row = input;
    *tally += 1;
    true
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn floor_event(previous: u32, input: u32, mask: u16) -> u64 {
    let mut row = u64::from(previous);
    let mut tally = 0;
    let memo = std::array::from_fn::<_, 16, _>(|index| mask & (1 << index) != 0);
    let accepted = event(&mut row, &mut tally, u64::from(input), &memo);
    (row << 32) | (tally << 1) | u64::from(accepted)
}
