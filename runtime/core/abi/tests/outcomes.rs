//! Exercises the portable receipt independently of subscriptions and server logs.

use commonfabric_core_abi::outcome::*;

#[test]
fn t_call_8_closed_classes_and_separate_observations() {
    use ReasonClass::*;
    let mut decisions = vec![
        Disposition::Fault,
        Disposition::PlanChanged,
        Disposition::Undisclosed,
        Disposition::Committed {
            positions: Positions {
                space: 12,
                user: Some(5),
            },
            result: Shown::Withheld,
            minted: vec![],
        },
        Disposition::Committed {
            positions: Positions {
                space: 13,
                user: None,
            },
            result: Shown::Value(Value::Unit),
            minted: vec![Minted {
                site: [1; 32],
                ordinal: 4,
                place: None,
                id: [3; 32],
            }],
        },
    ];
    for (class, detail) in [
        (Invalid, Some(Detail::Position(1))),
        (NotFound, None),
        (Expired, Some(Detail::Window(200))),
        (Dependency, Some(Detail::Dependency(vec![2]))),
        (Handler, Some(Detail::Handler(vec![0xd800]))),
        (
            Policy,
            Some(Detail::Policy(PolicyDetail {
                function: 1,
                instruction: 2,
                source: 3,
                destination: 4,
            })),
        ),
        (Guard, Some(Detail::Row([7; 32]))),
        (Evidence, Some(Detail::Field(2))),
        (Budget, None),
        (Unavailable, None),
    ] {
        let reason = Reason::new(class);
        assert_eq!(reason.detail(), None);
        decisions.push(Disposition::Refused { reason });
        if let Some(detail) = detail {
            let reason = Reason::detailed(detail);
            assert_eq!(reason.class(), class);
            decisions.push(Disposition::Refused { reason });
        }
    }
    for disposition in decisions {
        let event = Some(vec![8]);
        let reply = Response::Settled(Outcome {
            not_kept: vec![],
            observation: None,
            event: event.clone(),
            request: None,
            generation: 1,
            disposition,
        });
        let bytes = reply.encode().unwrap();
        assert_eq!(Response::decode(event, &bytes), Some(reply));
    }
}

#[test]
fn t_call_13_only_visible_positions_and_no_sequencer_identifiers() {
    let reply = Response::Settled(Outcome {
        not_kept: vec![],
        observation: None,
        event: Some(vec![1]),
        request: None,
        generation: 2,
        disposition: Disposition::Committed {
            positions: Positions {
                space: 3,
                user: None,
            },
            result: Shown::Value(Value::Unit),
            minted: vec![],
        },
    });
    // Tag, generation, absent request, space, absent user, shown unit, empty names and extensions.
    let mut expected = vec![0];
    expected.extend(2u64.to_le_bytes());
    expected.push(0);
    expected.extend(3u64.to_le_bytes());
    expected.extend([0, 1, 0]);
    expected.extend([0; 8]);
    assert_eq!(reply.encode().unwrap(), expected);
}

/// An earlier decoder skips the tag, as it does with each one it does not know.
#[test]
fn a_committed_reply_says_that_a_value_is_not_kept() {
    let mut receipt = Outcome {
        not_kept: vec![NotKept::Unnamed],
        observation: None,
        event: None,
        request: None,
        generation: 2,
        disposition: Disposition::Committed {
            positions: Positions {
                space: 3,
                user: None,
            },
            result: Shown::Withheld,
            minted: vec![],
        },
    };
    let encode = |receipt: &Outcome| Response::Settled(receipt.clone()).encode().unwrap();
    let bytes = encode(&receipt);
    // One extension with the tag 4 and no content.
    let (head, notice) = bytes.split_at(bytes.len() - 9);
    assert_eq!(notice, [1, 0, 0, 0, 4, 0, 0, 0, 0]);
    let decoded = Response::decode(None, &bytes);
    assert_eq!(decoded, Some(Response::Settled(receipt.clone())));
    let twice = [head, &[2, 0, 0, 0], &notice[4..], &notice[4..]].concat();
    assert_eq!(Response::decode(None, &twice), None);

    let content = |data: &[u8]| {
        let length = (data.len() as u32).to_le_bytes();
        let bytes = [head, &[1, 0, 0, 0, 4], &length, data].concat();
        Response::decode(None, &bytes).map(|reply| match reply {
            Response::Settled(receipt) => receipt.not_kept,
            _ => panic!("{reply:?}"),
        })
    };
    let named = |name: &str| NotKept::Named(name.into());
    let note = [1, 1, 0, 0, 0, 4, 0, 0, 0, b'n', b'o', b't', b'e'];
    // The place of a field stays on the server.
    let place = NotKept::Field {
        plan: [1; 32],
        relation: 1,
        field: 2,
        row: [2; 32],
    };
    receipt.not_kept = vec![named("note"), place.clone(), named("note")];
    assert_eq!(
        encode(&receipt),
        [head, &[1, 0, 0, 0, 4, 13, 0, 0, 0], &note].concat()
    );
    assert_eq!(content(&note), Some(vec![named("note"), NotKept::Unnamed]));
    receipt.not_kept = vec![place];
    assert_eq!(encode(&receipt), bytes);

    // A sender leaves out what is past the limits, and a receiver refuses it.
    let long = "n".repeat(MAX_LOST_NAME_BYTES + 1);
    receipt.not_kept = vec![named(&long), named("")];
    assert_eq!(encode(&receipt), bytes);
    let mut names: Vec<_> = (0..=MAX_LOST_NAMES)
        .map(|n| named(&n.to_string()))
        .collect();
    receipt.not_kept = names.clone();
    let most = encode(&receipt);
    names[MAX_LOST_NAMES] = NotKept::Unnamed;
    receipt.not_kept = names;
    let decoded = Response::decode(None, &most);
    assert_eq!(decoded, Some(Response::Settled(receipt.clone())));
    let list = |names: &[&[u8]]| {
        let mut data = vec![0];
        data.extend((names.len() as u32).to_le_bytes());
        for name in names {
            data.extend((name.len() as u32).to_le_bytes());
            data.extend(*name);
        }
        data
    };
    assert_eq!(content(&list(&[b"a"])), Some(vec![named("a")]));
    for refused in [
        list(&[]),
        list(&[b""]),
        list(&[long.as_bytes()]),
        list(&[&[255]]),
        list(&[b"a".as_slice(); MAX_LOST_NAMES + 1]),
        [list(&[b"a"]), vec![0]].concat(),
        vec![2, 1, 0, 0, 0, 1, 0, 0, 0, b'a'],
        vec![7],
    ] {
        assert_eq!(content(&refused), None, "{refused:?}");
    }

    // A caller who may not learn the outcome does not learn this either.
    receipt.disposition = Disposition::Undisclosed;
    let hidden = encode(&receipt);
    receipt.not_kept.clear();
    assert_eq!(hidden, encode(&receipt));
}

#[test]
fn unknown_class_skips_the_complete_detail() {
    let mut bytes = Response::Rejected {
        reason: Reason::detailed(Detail::Handler(vec![65])),
    }
    .encode()
    .unwrap();
    bytes[1] = 255;
    assert_eq!(
        Response::decode(None, &bytes),
        Some(Response::Rejected {
            reason: Reason::new(ReasonClass::Unavailable)
        })
    );
    bytes[1] = ReasonClass::NotFound as u8;
    assert_eq!(Response::decode(None, &bytes), None);
}

#[cfg(feature = "tooling")]
#[test]
fn t_call_18_shared_outcome_envelopes() {
    use commonfabric_core_abi::outcome_query::*;
    let file: serde_json::Value =
        serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
    let hex = |s: &str| {
        s.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect::<Vec<_>>()
    };
    for group in ["accepted", "skipped", "refused"] {
        for v in file["outcomes"][group].as_array().unwrap() {
            let bytes = hex(v["hex"].as_str().unwrap());
            let encoded = match bytes[5] {
                OUTCOME => OutcomeQuery::decode(&bytes).and_then(|m| {
                    assert_eq!(
                        (m.request_id, m.space_id, m.client_event_id),
                        (9, [0x11; 32], [0x33; 32])
                    );
                    assert_eq!(
                        m.target.as_slice(),
                        hex(v["value"]["target"].as_str().unwrap())
                    );
                    m.encode()
                }),
                SETTLED => Settled::decode(&bytes).and_then(|m| {
                    assert_eq!((m.seq, m.request_id), (3, 9));
                    let expected = &v["value"]["state"];
                    match &m.state {
                        SettledState::Found(receipt) => {
                            assert_eq!(receipt.event, Some(vec![0x33; 32]));
                            assert_eq!(receipt.generation, 2);
                            assert_eq!(receipt.request, None);
                            let kind = match &receipt.disposition {
                                Disposition::Committed {
                                    positions,
                                    result,
                                    minted,
                                } => {
                                    assert_eq!(
                                        *positions,
                                        Positions {
                                            space: 42,
                                            user: Some(3)
                                        }
                                    );
                                    assert_eq!(
                                        minted,
                                        &[Minted {
                                            site: [0x55; 32],
                                            ordinal: 0,
                                            place: None,
                                            id: [0x44; 32]
                                        }]
                                    );
                                    assert_eq!(
                                        *result,
                                        if expected["outcome"]["result"]["kind"] == "value" {
                                            Shown::Value(Value::Int(-7))
                                        } else {
                                            Shown::Withheld
                                        }
                                    );
                                    "committed"
                                }
                                Disposition::Refused { reason } => {
                                    assert_eq!(
                                        *reason,
                                        Reason::detailed(Detail::Handler(
                                            "no".encode_utf16().collect()
                                        ))
                                    );
                                    "refused"
                                }
                                Disposition::Fault => "fault",
                                Disposition::PlanChanged => "plan-changed",
                                Disposition::Undisclosed => "undisclosed",
                            };
                            assert_eq!(expected["outcome"]["kind"], kind);
                        }
                        SettledState::Admitted => assert_eq!(expected["kind"], "admitted"),
                        SettledState::NotRecorded { trimmed_before_ms } => {
                            assert_eq!(*trimmed_before_ms, -123)
                        }
                        SettledState::NotRecordedWithRestore { .. } => {
                            panic!("Unexpected restore metadata in {v}")
                        }
                    }
                    m.encode()
                }),
                _ => panic!("Unexpected outcome kind"),
            };
            if group == "refused" {
                assert!(encoded.is_none(), "{v}");
            } else {
                assert_eq!(
                    encoded.unwrap(),
                    hex(v.get("canonical").unwrap_or(&v["hex"]).as_str().unwrap())
                );
            }
        }
    }
}
