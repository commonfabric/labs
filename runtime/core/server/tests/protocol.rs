use commonfabric_core_server::protocol::{
    ClientMessage, Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage, Outcome,
    Positions, Refusal, RefusalMessage, RowMessage, ServerMessage, StreamMessage, SubscribeMessage,
    SubscriptionDelta, UnsubscribeMessage, ViewWindow, WindowMessage,
};

fn hex(bytes: &str) -> Vec<u8> {
    bytes
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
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
        })),
        RowMessage::Client(Window(WindowMessage {
            sub_id: 1,
            request_id: 12,
            window,
        })),
        RowMessage::Client(Unsubscribe(UnsubscribeMessage { sub_id: 1 })),
        RowMessage::Client(Event(EventMessage {
            client_event_id: hex("00d8"),
            space: hex("0100"),
            instance: hex("0080"),
            handler: 3,
            created_at_ms: 12.5,
            owning_row: Some(bytes.clone()),
            arguments: bytes.clone(),
            session_values: Vec::new(),
            dependencies: vec![hex("ff00")],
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
            outcomes: [
                Outcome::Committed {
                    allocations: bytes.clone(),
                },
                Outcome::Refused {
                    reason: text.clone(),
                },
                Outcome::Fault,
                Outcome::Busy {
                    retry_after_ms: 120,
                },
                Outcome::PlanChanged,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| EventOutcome {
                client_event_id: vec![b'a' + index as u8],
                kind,
            })
            .collect(),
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
        RowMessage::Server(Stream(StreamMessage {
            seq: 5,
            sub_id: 1,
            hole: bytes,
            text,
        })),
    ]
}

#[test]
fn matches_every_browser_codec_vector_in_both_directions() {
    // The fixture is the TypeScript codec's output for row-client/test/protocol.test.ts.
    let rendered: Vec<_> = include_str!("protocol-vectors.hex")
        .lines()
        .map(hex)
        .collect();
    let vectors = vectors();
    assert_eq!(rendered.len(), vectors.len());
    for (bytes, message) in rendered.into_iter().zip(vectors) {
        assert_eq!(message.encode().unwrap(), bytes);
        assert_eq!(RowMessage::decode(&bytes).unwrap(), message);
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
        stream[stream.len() - 8..],
        [0xff, 0xfe, 0, 0xd8, 0xfd, 0xff, 0, 0xdc]
    );
    for (offset, value) in [(0, 0), (4, 2), (5, 255), (6, 0), (18, 255), (23, 255)] {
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
