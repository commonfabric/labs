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
    use crate::protocol::{Dictionaries, FirstMessage, Positions, ServerMessage, with_restore};

    fn table(plans: &[(u8, &[u8])]) -> Vec<u8> {
        let mut table = (plans.len() as u32).to_le_bytes().to_vec();
        for (hash, bytes) in plans {
            table.extend([*hash; 32]);
            table.extend((bytes.len() as u32).to_le_bytes());
            table.extend(*bytes);
        }
        table
    }

    fn first(plans: &[(u8, &[u8])], user: Option<u64>) -> Vec<u8> {
        let message = ServerMessage::First(FirstMessage {
            seq: 7,
            sub_id: 3,
            request_id: 9,
            positions: Positions { space: 5, user },
            dictionaries: Dictionaries {
                plans: table(plans),
                identifiers: vec![1; 40],
                labels: vec![2; 5],
            },
            rows: vec![3; 6],
            support_rows: vec![4; 7],
            changes: Some(vec![5; 8]),
        });
        with_restore(message.encode().unwrap(), 11, 10).unwrap()
    }

    fn held(hashes: &[u8]) -> HeldPlans {
        HeldPlans::decode(&hashes.iter().flat_map(|h| [*h; 32]).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn leaves_out_only_the_bytes_of_held_plans_that_the_message_carries() {
        for user in [None, Some(6)] {
            let whole = first(&[(2, b"two"), (1, b"one"), (4, b"four")], user);
            // The page does not use the plans 3 and 9.
            let shorter = held(&[1, 2, 3, 9]).leave_out(&whole).unwrap();
            assert_eq!(shorter, first(&[(2, b""), (1, b""), (4, b"four")], user));
            assert_eq!(
                ServerMessage::decode_restore(&shorter).unwrap().1,
                ServerMessage::decode_restore(&whole).unwrap().1
            );
        }
    }

    #[test]
    fn a_plan_that_the_message_does_not_carry_changes_nothing() {
        let whole = first(&[(1, b"one")], None);
        assert_eq!(held(&[3]).leave_out(&whole), None);
        assert_eq!(HeldPlans::default().leave_out(&whole), None);
        assert_eq!(held(&[1]).leave_out(&first(&[], None)), None);
    }

    #[test]
    fn a_message_of_another_kind_stays_as_it_is() {
        let frame = ServerMessage::Frame(crate::protocol::FrameMessage {
            seq: 7,
            dictionaries: Dictionaries {
                plans: table(&[(1, b"one")]),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(held(&[1]).leave_out(&frame.encode().unwrap()), None);
    }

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
