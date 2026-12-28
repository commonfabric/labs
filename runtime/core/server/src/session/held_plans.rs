//! The plans that a browser kept from earlier sessions (`held-plans`).
//!
//! A browser names them in `open`. Every other part of the server handles a
//! `first` with all of its plans. Only the last step before the socket leaves
//! out bytes, so what a browser names has no effect on what it may read, on
//! what the server computes, or on which plans the message names.

/// The plans that one session can name. A page uses up to about 30.
const MAX_HELD_PLANS: usize = 64;

const HASH_BYTES: usize = 32;

/// The hashes from one `open`, in increasing order.
#[derive(Default)]
pub(crate) struct HeldPlans(Vec<[u8; HASH_BYTES]>);

impl HeldPlans {
    /// Decodes field 17 of an `open`, which holds the hashes end to end.
    pub(super) fn decode(field: &[u8]) -> Option<Self> {
        let (hashes, rest) = field.as_chunks::<HASH_BYTES>();
        (rest.is_empty()
            && (1..=MAX_HELD_PLANS).contains(&hashes.len())
            && hashes.is_sorted_by(|a, b| a < b))
        .then(|| Self(hashes.to_vec()))
    }

    /// Returns the encoded `first` with an empty byte string for each plan
    /// that the browser holds, or `None` if it holds none of them.
    pub(super) fn leave_out(&self, first: &[u8]) -> Option<Vec<u8>> {
        commonfabric_core_protocol::protocol::omit_held_plans(first, &self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_holds_a_bounded_number_of_distinct_hashes_in_order() {
        let field = |hashes: &[u8]| hashes.iter().flat_map(|h| [*h; 32]).collect::<Vec<_>>();
        let most = (0..MAX_HELD_PLANS as u8).collect::<Vec<_>>();
        let more = (0..=MAX_HELD_PLANS as u8).collect::<Vec<_>>();
        assert!(HeldPlans::decode(&field(&most)).is_some());
        for invalid in [
            vec![],
            field(&more),
            field(&[1, 1]),
            field(&[2, 1]),
            vec![1; 31],
            vec![1; 33],
        ] {
            assert!(HeldPlans::decode(&invalid).is_none());
        }
    }
}
