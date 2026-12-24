//! Checks that a delivery leaves without the positions of its space (CLIENT-15).
#![cfg(all(feature = "tooling", not(target_arch = "wasm32")))]

use commonfabric_core_protocol::{protocol::*, session::hide_positions};

const POSITIONS: [Positions; 2] = [
    Positions {
        space: 0x0102_0304_0506_0708,
        user: None,
    },
    Positions {
        space: 9,
        user: Some(u64::MAX),
    },
];

fn told(positions: Positions) -> Positions {
    Positions {
        space: Positions::TOLD,
        user: positions.user.map(|_| Positions::TOLD),
    }
}

fn hidden(sent: Vec<u8>) -> Vec<u8> {
    let mut bytes = sent.clone();
    hide_positions(&mut bytes).unwrap();
    assert_eq!(bytes.len(), sent.len());
    bytes
}

#[test]
fn a_first_keeps_everything_but_its_positions() {
    for positions in POSITIONS {
        let first = |positions| {
            ServerMessage::First(FirstMessage {
                seq: 3,
                sub_id: 4,
                request_id: 5,
                positions,
                dictionaries: Dictionaries {
                    plans: vec![1; 9],
                    identifiers: vec![2; 9],
                    labels: vec![3; 9],
                },
                rows: vec![4; 9],
                support_rows: vec![5; 9],
                changes: Some(vec![6; 9]),
            })
            .encode()
            .unwrap()
        };
        assert_eq!(hidden(first(positions)), first(told(positions)));
    }
}

#[test]
fn a_frame_keeps_everything_but_its_positions() {
    let frame = |told: fn(Positions) -> Positions| {
        let delta = |sub_id: u32, positions| SubscriptionDelta {
            sub_id,
            request_id: (sub_id == 1).then_some(6),
            positions: told(positions),
            delta: vec![sub_id as u8; 9],
        };
        let live = |sub_id: u32, kind, positions| LiveChange {
            sub_id,
            kind,
            revision: 7,
            positions: told(positions),
            delta: if kind == LiveKind::Provisional {
                vec![8; 9]
            } else {
                vec![]
            },
        };
        FrameMessage {
            seq: 3,
            dictionaries: Default::default(),
            deltas: vec![delta(1, POSITIONS[0]), delta(2, POSITIONS[1])],
            outcomes: vec![EventOutcome {
                client_event_id: vec![9; 32],
                kind: Outcome::PlanChanged,
            }],
            replies: vec![],
        }
        .encode_live(
            5,
            &[(3, 1)],
            &[
                live(4, LiveKind::Provisional, POSITIONS[0]),
                live(5, LiveKind::Reverted, POSITIONS[1]),
            ],
        )
        .unwrap()
    };
    assert_eq!(hidden(frame(|p| p)), frame(told));
}

#[test]
fn a_message_without_positions_stays_the_same() {
    let refusal = ServerMessage::Refusal(RefusalMessage {
        seq: 3,
        sub_id: 4,
        request_id: 5,
        reason: Refusal::NotFound,
    })
    .encode()
    .unwrap();
    assert_eq!(hidden(refusal.clone()), refusal);
}
