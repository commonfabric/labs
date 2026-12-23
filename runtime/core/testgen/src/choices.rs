//! The random choices every generator draws from.

/// A deterministic sequence of bounded choices.
///
/// The same seed yields the same sequence on every host, so a seed names a
/// generated case.
pub struct Choices(u64);

impl Choices {
    pub fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    /// Returns a number less than `bound`, or zero when `bound` is zero.
    pub fn below(&mut self, bound: usize) -> usize {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % bound.max(1) as u64) as usize
    }

    /// Returns true in `percent` cases of a hundred.
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    /// Selects an element of a non-empty slice.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}
