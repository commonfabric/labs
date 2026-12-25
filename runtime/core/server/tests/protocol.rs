#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_server::protocol::{
    ClientMessage, DecodeError, Dictionaries, EarlierEvent, EventMessage, EventOutcome,
    FirstMessage, FrameMessage, MAX_FRAME_BYTES, Outcome, Positions, Refusal, RefusalMessage,
    RowMessage, ServerMessage, StreamMessage, SubscribeMessage, SubscriptionDelta,
    UnsubscribeMessage, ViewWindow, WindowMessage,
};
use commonfabric_core_server::protocol::{Disposition, Shown, call};

fn hex(bytes: &str) -> Vec<u8> {
    hex::decode(bytes).unwrap()
}

fn vectors() -> Vec<RowMessage> {
    let bytes = vec![0, 0xff];
    let text = vec![0xfeff, 0xd800, 0xfffd, 0xdc00, 0xd83d, 0xde00];
    let window = ViewWindow {
        cursor: bytes.clone(),
        count: 50,
    };
    let positions = Positions {
        space: 9_007_199_254_740_999,
        user: Some(12),
    };
    let dictionaries = Dictionaries {
        plans: bytes.clone(),
        identifiers: bytes.clone(),
        labels: bytes.clone(),
    };
    use ClientMessage::{Event, Subscribe, Unsubscribe, Window};
    use ServerMessage::{First, Frame, Refusal as Denial, Stream};
    let replies: Vec<_> = [
        Some(Disposition::Committed {
            positions: call::Positions {
                space: positions.space,
                user: positions.user,
            },
            result: Shown::Value(call::Value::Bytes(bytes.clone())),
            minted: vec![],
        }),
        Some(Disposition::Refused {
            reason: call::Reason::detailed(call::Detail::Handler(text.clone())),
        }),
        Some(Disposition::Fault),
        None,
        Some(Disposition::PlanChanged),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, kind)| EventOutcome {
        client_event_id: vec![b'a' + index as u8],
        kind: kind.map_or(
            Outcome::Busy {
                retry_after_ms: 120,
            },
            |disposition| {
                Outcome::Receipt(Box::new(call::Outcome {
                    observation: None,
                    event: Some(vec![b'a' + index as u8]),
                    request: None,
                    generation: 1,
                    disposition,
                }))
            },
        ),
    })
    .collect();
    vec![
        RowMessage::Client(Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 11,
            space: hex("0100"),
            instance: hex("0080"),
            view: 2,
            parameters: bytes.clone(),
            window: window.clone(),
            held_plan_hashes: vec![[0xaa; 32], [0xbb; 32]],
            positions: Some(positions),
            include_changes: true,
            session_values: vec![],
        })),
        RowMessage::Client(Window(WindowMessage {
            sub_id: 1,
            request_id: 12,
            window,
        })),
        RowMessage::Client(Unsubscribe(UnsubscribeMessage { sub_id: 1 })),
        RowMessage::Client(Event(EventMessage {
            plan: None,
            client_event_id: hex("00d8"),
            space: hex("0100"),
            instance: hex("0080"),
            handler: 3,
            created_at_ms: 12.5,
            owning_row: Some(bytes.clone()),
            arguments: bytes.clone(),
            session_values: Vec::new(),
            dependencies: vec![EarlierEvent {
                instance: hex("0080"),
                client_event_id: hex("ff00"),
            }],
            evidence: Some(Vec::new()),
        })),
        RowMessage::Server(First(FirstMessage {
            seq: 1,
            sub_id: 1,
            request_id: 11,
            positions,
            dictionaries: dictionaries.clone(),
            rows: bytes.clone(),
            support_rows: bytes.clone(),
            changes: Some(Vec::new()),
        })),
        RowMessage::Server(Frame(FrameMessage {
            seq: 2,
            dictionaries,
            deltas: vec![SubscriptionDelta {
                sub_id: 1,
                request_id: Some(12),
                positions,
                delta: bytes.clone(),
            }],
            outcomes: replies.iter().map(EventOutcome::summary).collect(),
            replies,
        })),
        RowMessage::Server(Denial(RefusalMessage {
            seq: 3,
            sub_id: 1,
            request_id: 12,
            reason: Refusal::Refused,
        })),
        RowMessage::Server(Denial(RefusalMessage {
            seq: 4,
            sub_id: 1,
            request_id: 12,
            reason: Refusal::Busy { retry_after_ms: 0 },
        })),
        RowMessage::Server(Denial(RefusalMessage {
            seq: 6,
            sub_id: 1,
            request_id: 12,
            reason: Refusal::Limit {
                limit: call::Limit::Elements,
                value: 4096,
            },
        })),
        RowMessage::Server(Stream(StreamMessage {
            seq: 5,
            sub_id: 1,
            hole: bytes,
            text,
        })),
        RowMessage::Client(ClientMessage::DesignateRoot {
            client_event_id: hex("00d8"),
            space: hex("0100"),
            instance: Some(hex("0080")),
        }),
    ]
}

#[test]
fn identifiers_fit_a_principal_proof_and_the_four_delegation_open_budget() {
    let RowMessage::Client(ClientMessage::Subscribe(mut subscribe)) = vectors().remove(0) else {
        unreachable!()
    };
    for len in [5_261, 65_536] {
        subscribe.space = vec![0xab; len];
        let message = ClientMessage::Subscribe(subscribe.clone());
        assert_eq!(
            ClientMessage::decode(&message.encode().unwrap()).unwrap(),
            message
        );
    }
    subscribe.space.push(0);
    assert!(ClientMessage::Subscribe(subscribe).encode().is_err());
}

#[test]
fn t_conn_1_matches_every_browser_codec_vector_in_both_directions() {
    // T-CONN-1 uses the same bytes in the TypeScript session codec tests.
    let rendered: Vec<_> = include_str!("protocol-vectors.hex")
        .lines()
        .map(hex)
        .collect();
    let vectors = vectors();
    assert_eq!(rendered.len(), vectors.len());
    for (bytes, message) in rendered.into_iter().zip(vectors) {
        assert_eq!(message.encode().unwrap(), bytes);
        assert_eq!(RowMessage::decode(&bytes).unwrap().as_ref(), Some(&message));
        match message {
            RowMessage::Client(client) => {
                assert_eq!(ClientMessage::decode(&bytes).unwrap(), client);
                assert!(ServerMessage::decode(&bytes).is_err());
            }
            RowMessage::Server(server) => {
                assert_eq!(ServerMessage::decode(&bytes).unwrap(), server);
                assert!(ClientMessage::decode(&bytes).is_err());
            }
        }
        for len in 0..bytes.len() {
            assert!(
                RowMessage::decode(&bytes[..len]).is_err(),
                "truncated at {len}"
            );
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(RowMessage::decode(&trailing).is_err());
    }
}

#[test]
fn call_29_every_bound_round_trips_with_its_value() {
    let names = [
        "event-bytes",
        "fuel",
        "commit-pages",
        "elements",
        "value-bytes",
        "rows",
        "hops",
        "call-depth",
        "value-depth",
    ];
    assert_eq!(call::Limit::ALL.map(call::Limit::name), names);
    for (code, limit) in call::Limit::ALL.into_iter().enumerate() {
        // The code on the wire is the bound's place in the closed list.
        assert_eq!(limit as usize, code);
        let message = ServerMessage::Refusal(RefusalMessage {
            seq: 1,
            sub_id: 1,
            request_id: 2,
            reason: Refusal::Limit {
                limit,
                value: 1 << 40,
            },
        });
        let bytes = message.encode().unwrap();
        assert_eq!(ServerMessage::decode(&bytes).unwrap(), message);
    }
}

#[test]
fn call_29_observations_follow_wire_details_even_for_future_limits() {
    let vectors: Vec<_> = include_str!("limits.hex").lines().map(hex).collect();
    assert_eq!(vectors.len(), 13);
    for (i, bytes) in vectors.iter().enumerate() {
        let response = call::Response::decode(None, bytes);
        if i >= 11 {
            assert_eq!(response, None);
            continue;
        }
        let Some(call::Response::Settled(outcome)) = &response else {
            panic!("vector {i}")
        };
        let Disposition::Refused { reason } = &outcome.disposition else {
            panic!()
        };
        assert_eq!(reason.class(), call::ReasonClass::Budget);
        if i < 9 {
            assert_eq!(
                reason.detail(),
                Some(&call::Detail::Limit {
                    limit: call::Limit::ALL[i],
                    value: 1 << 40
                })
            );
            assert_eq!(outcome.observation.as_ref().unwrap().id, 1);
            assert_eq!(response.unwrap().encode().unwrap(), *bytes);
        } else {
            assert_eq!(reason.detail(), None);
            assert_eq!(outcome.observation, None);
        }
    }
}

#[test]
fn encodes_plan_hashes_in_canonical_order_and_rejects_duplicates() {
    let RowMessage::Client(ClientMessage::Subscribe(mut subscribe)) = vectors().remove(0) else {
        unreachable!()
    };
    let bytes = ClientMessage::Subscribe(subscribe.clone())
        .encode()
        .unwrap();
    subscribe.held_plan_hashes.reverse();
    assert_eq!(
        ClientMessage::Subscribe(subscribe.clone())
            .encode()
            .unwrap(),
        bytes
    );
    subscribe.held_plan_hashes[0] = subscribe.held_plan_hashes[1];
    assert!(ClientMessage::Subscribe(subscribe).encode().is_err());
    let mut unsorted = bytes;
    let first_hash = unsorted.iter().position(|&byte| byte == 0xaa).unwrap();
    unsorted[first_hash..first_hash + 32].fill(0xcc);
    assert!(ClientMessage::decode(&unsorted).is_err());
}

#[test]
fn rejects_noncanonical_values_and_unsupported_envelopes() {
    let stream = ServerMessage::Stream(StreamMessage {
        seq: 1,
        sub_id: 1,
        hole: Vec::new(),
        text: vec![0xfeff, 0xd800, 0xfffd, 0xdc00],
    })
    .encode()
    .unwrap();
    assert_eq!(
        stream[stream.len() - 12..stream.len() - 4],
        [0xff, 0xfe, 0, 0xd8, 0xfd, 0xff, 0, 0xdc]
    );
    for (offset, value) in [(0, 0), (4, 2), (6, 0), (10, 0), (22, 255), (27, 255)] {
        let mut corrupt = stream.clone();
        corrupt[offset] = value;
        assert!(RowMessage::decode(&corrupt).is_err());
    }
    let RowMessage::Client(ClientMessage::Event(mut event)) = vectors().remove(3) else {
        unreachable!()
    };
    for time in [-0.0, -1.0, f64::INFINITY, f64::NAN] {
        event.created_at_ms = time;
        assert!(ClientMessage::Event(event.clone()).encode().is_err());
    }
    event.created_at_ms = 0.0;
    event.dependencies.extend(event.dependencies.clone());
    assert!(ClientMessage::Event(event).encode().is_err());
}

fn with_fields(mut frame: Vec<u8>, count: u32, fields: &[u8]) -> Vec<u8> {
    frame.truncate(frame.len() - 4);
    frame.extend(count.to_le_bytes());
    frame.extend(fields);
    let length = (frame.len() - 10) as u32;
    frame[6..10].copy_from_slice(&length.to_le_bytes());
    frame
}

#[test]
fn event_plan_tag_is_optional_unique_and_exactly_one_hash_long() {
    let RowMessage::Client(ClientMessage::Event(event)) = vectors().remove(3) else {
        panic!("Expected the event vector")
    };
    let plain = ClientMessage::Event(event.clone()).encode().unwrap();
    let expected = RowMessage::Client(ClientMessage::Event(EventMessage {
        plan: Some([0xab; 32]),
        ..event
    }));
    let mut field = vec![1, 32, 0, 0, 0];
    field.extend([0xab; 32]);
    assert_eq!(
        expected.encode().unwrap(),
        with_fields(plain.clone(), 1, &field)
    );
    let mut extended = vec![87, 0, 0, 0, 0];
    extended.extend(&field);
    assert_eq!(
        RowMessage::decode(&with_fields(plain.clone(), 2, &extended)).unwrap(),
        Some(expected)
    );
    assert!(RowMessage::decode(&with_fields(plain.clone(), 2, &field.repeat(2))).is_err());
    assert!(RowMessage::decode(&with_fields(plain, 1, &[1, 0, 0, 0, 0])).is_err());
}

/// CLIENT-46. A message without the field is one of an older page.
#[test]
fn an_event_names_the_instance_of_an_earlier_event_elsewhere() {
    let RowMessage::Client(ClientMessage::Event(mut event)) = vectors().remove(3) else {
        panic!("Expected the event vector")
    };
    assert_eq!(event.dependencies[0].instance, event.instance);
    let plain = ClientMessage::Event(event.clone()).encode().unwrap();
    event.dependencies[0].instance = vec![7; 32];
    let mut field = vec![18, 40, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    field.extend([7; 32]);
    let expected = RowMessage::Client(ClientMessage::Event(event));
    let bytes = with_fields(plain.clone(), 1, &field);
    assert_eq!(expected.encode().unwrap(), bytes);
    assert_eq!(RowMessage::decode(&bytes).unwrap(), Some(expected));
    let twice = with_fields(plain.clone(), 2, &field.repeat(2));
    assert!(RowMessage::decode(&twice).is_err());
    // The list has no second place.
    field[9] = 1;
    assert!(RowMessage::decode(&with_fields(plain, 1, &field)).is_err());
}

#[test]
fn t_conn_1_skips_unknown_fields_and_checks_the_message_boundary() {
    for message in vectors() {
        let bytes = message.encode().unwrap();
        assert_eq!(
            u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize,
            bytes.len() - 10
        );
        let extended = with_fields(
            bytes.clone(),
            2,
            &[87, 0, 0, 0, 0, 255, 3, 0, 0, 0, 1, 0, 2],
        );
        assert_eq!(RowMessage::decode(&extended).unwrap(), Some(message));
        for fields in [
            &[][..],
            &[87, 0],
            &[87, 1, 0, 0, 0],
            &[87, 255, 255, 255, 255, 0],
        ] {
            assert!(RowMessage::decode(&with_fields(bytes.clone(), 1, fields)).is_err());
        }
        assert!(RowMessage::decode(&with_fields(bytes.clone(), u32::MAX, &[])).is_err());
        assert!(RowMessage::decode(&with_fields(bytes, 0, &[1])).is_err());
    }
}

#[test]
fn t_conn_1_skips_exactly_one_unknown_frame() {
    let unknown = b"CRAB\x01\xfe\x03\0\0\0\x01\xff\x02";
    let next = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 7 });
    let frames = [unknown.as_slice(), &next.encode().unwrap()];
    let decoded = frames
        .into_iter()
        .filter_map(|frame| RowMessage::decode(frame).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(decoded, [RowMessage::Client(next)]);
    assert_eq!(
        ClientMessage::decode(unknown),
        Err(DecodeError::Unknown { kind: 254 })
    );
    assert_eq!(
        ServerMessage::decode(unknown),
        Err(DecodeError::Unknown { kind: 254 })
    );
    for length in [0, 2, 4, u32::MAX] {
        let mut invalid = *unknown;
        invalid[6..10].copy_from_slice(&length.to_le_bytes());
        assert!(RowMessage::decode(&invalid).is_err());
        assert!(matches!(
            ClientMessage::decode(&invalid),
            Err(DecodeError::Invalid(_))
        ));
    }
}

#[test]
fn t_conn_1_counts_the_entire_envelope_against_the_frame_limit() {
    let stream = |size| {
        ServerMessage::Stream(StreamMessage {
            seq: 1,
            sub_id: 7,
            hole: vec![0; size],
            text: vec![],
        })
    };
    let capacity = MAX_FRAME_BYTES - stream(0).encode().unwrap().len();
    let mut bytes = stream(capacity).encode().unwrap();
    assert_eq!(bytes.len(), MAX_FRAME_BYTES);
    assert_eq!(ServerMessage::decode(&bytes).unwrap(), stream(capacity));
    assert!(stream(capacity + 1).encode().is_err());
    bytes[5] = 254;
    bytes.push(0);
    let len = (bytes.len() - 10) as u32;
    bytes[6..10].copy_from_slice(&len.to_le_bytes());
    assert!(RowMessage::decode(&bytes).is_err());
}

#[test]
fn delivery_matches_decoding_for_opened_receipts_and_predictions() {
    let opened = Outcome::Opened(
        Box::new(call::Outcome {
            event: None,
            request: Some(2),
            generation: 7,
            observation: None,
            disposition: Disposition::Committed {
                positions: Default::default(),
                minted: vec![call::Minted {
                    site: [3; 32],
                    ordinal: 1,
                    place: None,
                    id: [4; 32],
                }],
                result: Shown::Value(call::Value::Ref([5; 32])),
            },
        }),
        "cf://localhost/".into(),
    );
    let replies = [
        opened,
        Outcome::Committed {
            allocations: vec![1, 2, 3],
        },
        Outcome::Refused {
            reason: call::Reason::new(call::ReasonClass::Invalid),
        },
        Outcome::PlanChanged,
        Outcome::Fault,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, kind)| EventOutcome {
        client_event_id: vec![i as u8; 32],
        kind,
    })
    .collect();
    let mut frame = FrameMessage {
        seq: 1,
        replies,
        ..Default::default()
    };
    let bytes = frame.clone().encode_batch(1, &[]).unwrap();
    let (decoded, _) = FrameMessage::decode_batch(&bytes).unwrap();
    frame.normalize_replies();
    assert_eq!(frame, decoded);
}
