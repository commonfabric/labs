//! T-CONN-19: an answer that this build does not know ends its own request.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_ir::plan::{LineageId, PlanHash, WorkCounts};
use commonfabric_core_protocol::{
    describe::{Answer, Callable, Described, Export, Field, Type},
    interaction,
    outcome::{ReasonClass, ReceivedOutcome as Receipt, ReceivedReason, Response},
    outcome_query::{Settled, SettledState},
    protocol::{
        DecodeError, EventOutcome, FrameMessage, Outcome, Refusal, RefusalMessage, ServerMessage,
    },
    resolve::{ExportKind, Kind, Resolved, ResolvedMessage},
    session::{Closing, Control, Refused, Routing},
    source::{SaveResult, SourceMessage, SourceResult},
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
        (LATER, Refusal::Unknown(LATER)),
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
    assert_eq!(
        (message.request_id, message.reason),
        (9, Refusal::Unknown(LATER))
    );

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
            reason: ReceivedReason::plain(ReasonClass::Invalid),
        },
        Response::Settled(Receipt {
            not_kept: vec![],
            observation: None,
            event: Some(vec![4; 32]),
            request: None,
            generation: 1,
            disposition: commonfabric_core_protocol::outcome::Disposition::Refused {
                reason: ReceivedReason::plain(ReasonClass::Invalid),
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
        assert_eq!(reason.class(), ReasonClass::Unknown(LATER));
        assert_eq!(reason.class().name(), "unknown");
    }
}

/// The data of a later class is a detail, whose label has the tag 2. A later
/// role is a case of a class that has no detail, so its label has the tag 5.
#[test]
fn an_unknown_class_with_data_has_the_label_of_a_detail_and_a_later_role_has_not() {
    use commonfabric_core_protocol::outcome::{Disposition, ObservationLabel, encode_label};
    let label = ObservationLabel {
        id: 7,
        label: Default::default(),
    };
    let field = 5 + encode_label(&label).unwrap().len();
    let known = Response::Settled(Receipt {
        not_kept: vec![],
        observation: Some(Box::new(label.clone())),
        event: None,
        request: None,
        generation: 1,
        disposition: Disposition::Refused {
            reason: ReceivedReason::plain(ReasonClass::ENDED),
        },
    });
    let mut bytes = known.encode().unwrap();
    let tag = bytes.len() - field;
    // The class, the length of its data, the case and the count of fields.
    let class = tag - 10;
    assert_eq!((bytes[class], bytes[tag]), (12, 5));
    for (class_sent, case, sent, kept) in [(LATER, 0, 2, None), (11, 200, 5, Some(label))] {
        bytes[class] = class_sent;
        bytes[tag - 5] = case;
        bytes[tag] = sent;
        let Some(Response::Settled(receipt)) = Response::decode(None, &bytes) else {
            panic!("Expected a refusal of the class {class_sent}")
        };
        let Disposition::Refused { reason } = receipt.disposition else {
            panic!("Expected a refusal")
        };
        assert_eq!(reason.class(), ReasonClass::Unknown(class_sent));
        assert_eq!(receipt.observation.as_deref(), kept.as_ref());
        bytes[tag] = 7 - sent;
        assert_eq!(Response::decode(None, &bytes), None, "{class_sent}");
    }
    bytes[class] = LATER;
    let count = (tag - 4..tag).find(|&at| bytes[at] == 1).unwrap();
    bytes[count] = 2;
    for tags in [[5, 2], [2, 5], [5, 5]] {
        let mut two = bytes.clone();
        two[tag] = tags[0];
        two.extend_from_slice(&bytes[tag..]);
        two[tag + field] = tags[1];
        assert_eq!(Response::decode(None, &two), None, "{tags:?}");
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
        [Outcome::Unknown(LATER), Outcome::Busy { retry_after_ms: 1 }]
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
            (5, SettledState::Unknown(LATER))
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
        (5, CreateResult::Unknown(LATER))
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
    assert_eq!(failure.reason, interaction::Reason::Unknown(LATER));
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
            (closing(Closing::Restart), closing(Closing::Unknown(LATER))),
            (refused(Refused::Features), refused(Refused::Unknown(LATER))),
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

/// Two messages of a known kind that differ in one number, with that number
/// set to one that no version defines.
fn later(one: Vec<u8>, other: Vec<u8>) -> Vec<u8> {
    assert_eq!(one.len(), other.len());
    let differs: Vec<_> = (0..one.len()).filter(|&at| one[at] != other[at]).collect();
    let [at] = differs[..] else {
        panic!("Expected one difference, not {differs:?}")
    };
    let mut bytes = one;
    bytes[at] = LATER;
    bytes
}

fn saved(result: SaveResult, outcome: Option<Receipt>) -> Vec<u8> {
    SourceMessage::SavePatternResult {
        seq: 1,
        request_id: 5,
        result,
        outcome: outcome.map(Box::new),
    }
    .encode()
    .unwrap()
}

#[test]
fn an_unknown_answer_to_a_save_is_an_unknown_result() {
    use commonfabric_core_protocol::outcome::Disposition;
    let accepted = |disposition| {
        saved(
            SaveResult::Accepted {
                plan_hash: [1; 32],
                sub_plan_hashes: vec![],
                lock: b"{}".to_vec(),
                diagnostics: vec![],
            },
            Some(Receipt {
                not_kept: vec![],
                observation: None,
                event: None,
                request: Some(5),
                generation: 1,
                disposition,
            }),
        )
    };
    for bytes in [
        later(
            saved(SaveResult::Refused, None),
            saved(SaveResult::Fault, None),
        ),
        // The kind of the outcome in an accepted save.
        later(
            accepted(Disposition::Fault),
            accepted(Disposition::PlanChanged),
        ),
    ] {
        let Some(SourceMessage::SavePatternResult {
            request_id,
            result,
            outcome,
            ..
        }) = SourceMessage::decode(&bytes)
        else {
            panic!("Expected the result of a save")
        };
        assert_eq!(
            (request_id, result, outcome),
            (5, SaveResult::Unknown(LATER), None)
        );
        assert_eq!(
            SourceMessage::SavePatternResult {
                seq: 1,
                request_id,
                result: SaveResult::Unknown(LATER),
                outcome: None,
            }
            .encode(),
            None
        );
    }
}

#[test]
fn an_unknown_answer_about_a_source_is_an_unknown_result() {
    let reply = |result| {
        SourceMessage::SourceReply {
            seq: 1,
            request_id: 5,
            plan_hash: [1; 32],
            result,
        }
        .encode()
    };
    let bytes = later(
        reply(SourceResult::NoSource).unwrap(),
        reply(SourceResult::Refused).unwrap(),
    );
    let Some(SourceMessage::SourceReply {
        request_id, result, ..
    }) = SourceMessage::decode(&bytes)
    else {
        panic!("Expected a source reply")
    };
    assert_eq!((request_id, result), (5, SourceResult::Unknown(LATER)));
    assert_eq!(reply(SourceResult::Unknown(LATER)), None);
}

#[test]
fn an_unknown_answer_or_kind_of_target_is_an_unknown_resolution() {
    let resolved = |result| {
        ResolvedMessage {
            seq: 1,
            request_id: 5,
            result,
        }
        .encode()
    };
    let found = |kind| {
        resolved(Resolved::Found {
            kind,
            space: [1; 32],
            entity: [2; 32],
            canonical: "cf://localhost/space".into(),
        })
        .unwrap()
    };
    let export = |what| found(Kind::Export { export: 7, what });
    let mut answer = resolved(Resolved::NotFound).unwrap();
    *answer.last_mut().unwrap() = LATER;
    for bytes in [
        answer,
        later(found(Kind::Space), found(Kind::Row)),
        later(export(ExportKind::View), export(ExportKind::Query)),
    ] {
        let message = ResolvedMessage::decode(&bytes).unwrap();
        assert_eq!(
            (message.request_id, message.result),
            (5, Resolved::Unknown(LATER))
        );
    }
    assert_eq!(resolved(Resolved::Unknown(LATER)), None);
}

#[test]
fn a_description_with_an_unknown_kind_is_an_unknown_answer() {
    let described = |kind, ty: Type, callable| {
        let verb = kind == ExportKind::Verb;
        Described {
            origins: None,
            existence: None,
            seq: 1,
            request_id: 5,
            lineage: LineageId([1; 32]),
            plan_hash: PlanHash([2; 32]),
            system: false,
            exports: vec![Export {
                id: 17,
                name: "items".into(),
                kind,
                description: None,
                parameters: vec![],
                rows: (!verb).then(|| ty.clone()),
                event: verb.then(|| ty.clone()),
                result: verb.then_some(ty),
                needs_person: false,
                callable: verb.then_some(callable),
                effects: vec![],
                requirements: vec![],
                work: WorkCounts {
                    rows_returned: true,
                    changes_since_read: false,
                    relations_scanned: Default::default(),
                    reference_hops: 0,
                    other_spaces: 0,
                    first_result_round_trips: 1,
                },
            }],
            indexes: vec![],
        }
        .encode()
        .unwrap()
    };
    let rows = |ty| {
        Type::Record(vec![Field {
            id: 1,
            name: "title".into(),
            optional: false,
            label: String::new(),
            ty,
        }])
    };
    let text = || Box::new(Type::Scalar("text".into()));
    let read = |kind, ty| described(kind, rows(ty), Callable::Meets);
    let call = |callable| described(ExportKind::Verb, rows(*text()), callable);
    for bytes in [
        later(
            read(ExportKind::View, *text()),
            read(ExportKind::Query, *text()),
        ),
        later(
            read(ExportKind::View, Type::Array(text())),
            read(ExportKind::View, Type::Optional(text())),
        ),
        later(call(Callable::Meets), call(Callable::AtCommit)),
    ] {
        assert_eq!(
            Answer::decode(&bytes),
            Some(Answer::Unknown {
                request_id: 5,
                kind: LATER
            })
        );
        assert_eq!(Described::decode(&bytes), None);
    }
    // A damaged description is no answer.
    let returned = |rows_returned| {
        let mut known = Described::decode(&read(ExportKind::View, *text())).unwrap();
        known.exports[0].work.rows_returned = rows_returned;
        known.encode().unwrap()
    };
    assert_eq!(
        Answer::decode(&later(returned(false), returned(true))),
        None
    );
}

/// A class that is read is written again with its number.
#[test]
fn an_unknown_class_keeps_its_number() {
    let reason = ReceivedReason::plain(ReasonClass::Unknown(LATER));
    let bytes = Response::Rejected {
        reason: reason.clone(),
    }
    .encode()
    .unwrap();
    assert_eq!(
        Response::decode(None, &bytes),
        Some(Response::Rejected { reason })
    );
}
