//! Exercises the portable receipt independently of subscriptions and server logs.

use commonfabric_core_abi::outcome::ReceivedReason as Reason;
use commonfabric_core_abi::outcome::*;
use commonfabric_core_store::schema;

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
            Label,
            Some(Detail::Policy(LabelDetail {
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
        (Role(schema::Role::Owner), None),
        (Session(SessionReason::Scope), None),
        (Unsupported(schema::outcome::Unsupported::Proposal), None),
    ] {
        let reason = Reason::plain(class);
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
            reason: Reason::plain(ReasonClass::Unknown(255))
        })
    );
    bytes[1] = ReasonClass::NotFound.code();
    assert_eq!(Response::decode(None, &bytes), None);
}

#[test]
fn an_unknown_case_keeps_its_class() {
    use schema::outcome::{SessionReason, Unsupported};
    for (class, shown) in [
        (
            ReasonClass::Role(schema::Role::Sender),
            ReasonClass::Unknown(11),
        ),
        (
            ReasonClass::ENDED,
            ReasonClass::Session(SessionReason::Other),
        ),
        (
            ReasonClass::Unsupported(Unsupported::Branch),
            ReasonClass::Unsupported(Unsupported::Other),
        ),
    ] {
        let reason = Reason::plain(class);
        let mut bytes = Response::Rejected { reason }.encode().unwrap();
        // Tag, class and the length of the case, which is one byte.
        assert_eq!(bytes[2..7], [1, 0, 0, 0, 0]);
        bytes[6] = 255;
        let reason = Reason::plain(shown);
        assert_eq!(
            Response::decode(None, &bytes),
            Some(Response::Rejected { reason })
        );
        assert_eq!(shown.case(), None);
    }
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
    for (group, cases) in file["outcomes"].as_object().unwrap() {
        for v in cases.as_array().unwrap() {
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
                        SettledState::Unknown(_) => return None,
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
            // An unknown state is read, and has no encoding.
            if ["refused", "unknown"].contains(&group.as_str()) {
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
