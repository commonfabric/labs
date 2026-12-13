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
            reason: Reason::new(ReasonClass::Unavailable)
        })
    );
    bytes[1] = ReasonClass::NotFound as u8;
    assert_eq!(Response::decode(None, &bytes), None);
}
