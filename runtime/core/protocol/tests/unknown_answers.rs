//! T-CONN-19: an answer that this build does not know ends its own request.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_protocol::{
    interaction,
    outcome::{Outcome as Receipt, Reason, ReasonClass, Response},
    outcome_query::{Settled, SettledState},
    protocol::{
        DecodeError, EventOutcome, FrameMessage, Outcome, Refusal, RefusalMessage, ServerMessage,
    },
    session::{Closing, Control, Refused, Routing},
    space::{CreateResult, Created},
};

/// A number that no version defines.
const LATER: u8 = 200;

fn refusal(number: u8) -> Vec<u8> {
    let mut bytes = ServerMessage::Refusal(RefusalMessage {
        seq: 3,
        sub_id: 0,
        request_id: 9,
        reason: Refusal::Refused,
    })
    .encode()
    .unwrap();
    // The reason stands before the count of the extension fields.
    let at = bytes.len() - 5;
    assert_eq!(bytes[at], 0);
    bytes[at] = number;
    bytes
}

#[test]
fn an_unknown_reason_refuses_the_request_that_it_answers() {
    for (number, reason) in [
        (0, Refusal::Refused),
        (7, Refusal::NoView),
        (LATER, Refusal::Unknown),
    ] {
        let bytes = Routing {
            session: 2,
            ..Default::default()
        }
        .attach(refusal(number))
        .unwrap();
        let ServerMessage::Refusal(message) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Expected a refusal")
        };
        assert_eq!((message.request_id, message.reason), (9, reason));
    }
    // A known number in the wrong place is a damaged message.
    assert!(matches!(
        ServerMessage::decode(&refusal(3)),
        Err(DecodeError::Invalid(_))
    ));
}

/// A later reason states its data in the extension fields. Data that stands
/// between the reason and the fields hides where the fields begin.
#[test]
fn an_unknown_reason_is_read_only_with_its_data_in_the_extension_fields() {
    let bytes = refusal(LATER);
    let (body, _) = bytes.split_at(bytes.len() - 4);
    let sized = |parts: &[&[u8]]| {
        let mut bytes = parts.concat();
        let len = (bytes.len() - 10) as u32;
        bytes[6..10].copy_from_slice(&len.to_le_bytes());
        bytes
    };
    let data = [9, 9, 9, 9];
    let session = [13, 4, 0, 0, 0, 2, 0, 0, 0];
    let fields = sized(&[
        body,
        &2u32.to_le_bytes(),
        &[99, 4, 0, 0, 0],
        &data,
        &session,
    ]);
    assert_eq!(Routing::decode(&fields).unwrap().session, 2);
    let ServerMessage::Refusal(message) = ServerMessage::decode(&fields).unwrap() else {
        panic!("Expected a refusal")
    };
    assert_eq!((message.request_id, message.reason), (9, Refusal::Unknown));

    let before = sized(&[body, &data, &1u32.to_le_bytes(), &session]);
    assert_eq!(Routing::decode(&before), None);
    assert!(matches!(
        ServerMessage::decode(&before),
        Err(DecodeError::Invalid(_))
    ));
}

#[test]
fn an_unknown_class_is_not_read_as_a_known_one() {
    for reply in [
        Response::Rejected {
            reason: Reason::new(ReasonClass::Invalid),
        },
        Response::Settled(Receipt {
            not_kept: vec![],
            observation: None,
            event: Some(vec![4; 32]),
            request: None,
            generation: 1,
            disposition: commonfabric_core_protocol::outcome::Disposition::Refused {
                reason: Reason::new(ReasonClass::Invalid),
            },
        }),
    ] {
        let mut bytes = reply.encode().unwrap();
        // The class stands before an empty detail and the count of fields.
        let at = bytes.len() - 9;
        assert_eq!(bytes[at], 0);
        bytes[at] = LATER;
        let reason = match Response::decode(Some(vec![4; 32]), &bytes).unwrap() {
            Response::Rejected { reason } => reason,
            Response::Settled(receipt) => match receipt.disposition {
                commonfabric_core_protocol::outcome::Disposition::Refused { reason } => reason,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert_eq!(reason.class(), ReasonClass::Unknown);
        assert_eq!(reason.class().name(), "unknown");
    }
}

/// A frame that settles two events, the first with `first` as its reply.
fn frame(first: &[u8]) -> Vec<u8> {
    let reply = |id: u8| EventOutcome {
        client_event_id: vec![id; 32],
        kind: Outcome::Busy { retry_after_ms: 1 },
    };
    let bytes = ServerMessage::Frame(FrameMessage {
        seq: 1,
        outcomes: vec![reply(1), reply(2)],
        ..Default::default()
    })
    .encode()
    .unwrap();
    let known = Response::Busy { retry_after_ms: 1 }.encode().unwrap();
    let mut sized = (known.len() as u32).to_le_bytes().to_vec();
    sized.extend(&known);
    let at = bytes
        .windows(sized.len())
        .position(|window| window == sized)
        .unwrap();
    let mut changed = bytes[..at].to_vec();
    changed.extend((first.len() as u32).to_le_bytes());
    changed.extend(first);
    changed.extend(&bytes[at + sized.len()..]);
    let len = (changed.len() - 10) as u32;
    changed[6..10].copy_from_slice(&len.to_le_bytes());
    changed
}

#[test]
fn an_unknown_kind_of_outcome_leaves_the_rest_of_its_frame_readable() {
    let (message, _) = FrameMessage::decode_batch(&frame(&[LATER, 1, 2, 3])).unwrap();
    let kinds: Vec<_> = message
        .replies
        .into_iter()
        .map(|reply| reply.kind)
        .collect();
    assert_eq!(
        kinds,
        [Outcome::Unknown, Outcome::Busy { retry_after_ms: 1 }]
    );
    // A kind that this build knows has to be whole.
    assert!(FrameMessage::decode_batch(&frame(&[3, 1])).is_err());
    assert!(FrameMessage::decode_batch(&frame(&[])).is_err());
}

fn changed_state(state: SettledState, at: usize) -> Vec<u8> {
    let mut bytes = Settled {
        seq: 1,
        request_id: 5,
        state,
    }
    .encode()
    .unwrap();
    bytes[at] = LATER;
    bytes
}

#[test]
fn an_unknown_answer_about_an_event_is_an_unknown_state() {
    // Header, sequence, count of fields, the request and the head of the state.
    let state = 10 + 8 + 4 + 9 + 5;
    let found = SettledState::Found(Receipt {
        not_kept: vec![],
        observation: None,
        event: Some(vec![4; 32]),
        request: None,
        generation: 1,
        disposition: commonfabric_core_protocol::outcome::Disposition::Fault,
    });
    for bytes in [
        changed_state(SettledState::Admitted, state),
        // The kind of the outcome that was found.
        changed_state(found, state + 1 + 32 + 4),
    ] {
        let settled = Settled::decode(&bytes).unwrap();
        assert_eq!(
            (settled.request_id, settled.state),
            (5, SettledState::Unknown)
        );
    }
}

#[test]
fn an_unknown_answer_to_a_creation_is_an_unknown_result() {
    let mut bytes = Created {
        seq: 1,
        request_id: 5,
        result: CreateResult::Refused,
    }
    .encode()
    .unwrap();
    *bytes.last_mut().unwrap() = LATER;
    let created = Created::decode(&bytes).unwrap();
    assert_eq!(
        (created.request_id, created.result),
        (5, CreateResult::Unknown)
    );
}

#[test]
fn an_unknown_interaction_failure_names_its_event() {
    let mut bytes = interaction::Failure {
        session: 0,
        seq: 1,
        request_id: 2,
        client_event_id: vec![4; 32],
        reason: interaction::Reason::StaleRender,
    }
    .encode()
    .unwrap();
    let at = bytes.len() - 5;
    assert_eq!(bytes[at], 2);
    bytes[at] = LATER;
    let bytes = Routing {
        session: 3,
        ..Default::default()
    }
    .attach(bytes)
    .unwrap();
    let failure = interaction::Failure::decode(&bytes).unwrap();
    assert_eq!((failure.session, failure.client_event_id), (3, vec![4; 32]));
    assert_eq!(failure.reason, interaction::Reason::Unknown);
}

/// T-CONN-17: the time to wait stays readable beside a later reason.
#[test]
fn a_later_reason_is_unknown_and_keeps_its_time_to_wait() {
    for retry_after_ms in [None, Some(700)] {
        let closing = |reason| Control::Closing {
            reason,
            retry_after_ms,
        };
        let refused = |reason| Control::Refused {
            reason,
            features: vec![],
            retry_after_ms,
        };
        for (known, unknown) in [
            (closing(Closing::Restart), closing(Closing::Unknown)),
            (refused(Refused::Features), refused(Refused::Unknown)),
        ] {
            let mut bytes = known.encode().unwrap();
            // Header, count of fields, and the head of the first field.
            let at = 10 + 4 + 5;
            assert_eq!(bytes[at], 0);
            bytes[at] = LATER;
            assert_eq!(Control::decode(&bytes), Some(unknown.clone()));
            assert_eq!(unknown.encode(), None);
        }
    }
}
