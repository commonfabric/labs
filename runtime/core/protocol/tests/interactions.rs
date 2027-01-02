#![cfg(all(feature = "tooling", not(target_arch = "wasm32")))]

use commonfabric_core_identity::{SigningKey, session_anchor, sha256, space_digest};
use commonfabric_core_kernel::trusted::interaction::{
    Binding, Delivery, Refusal, Review, Verifier,
};
use commonfabric_core_protocol::{interaction::*, session::Control};
use serde_json::Value;

fn bytes(x: &Value) -> Vec<u8> {
    let hex = x.as_str().unwrap();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn c1_interactions() {
    let v: Value =
        serde_json::from_str(include_str!("../../abi/vectors/interactions.json")).unwrap();
    let signer = SigningKey::from_seed(&[0; 32]);
    let key = signer.public_key();
    let anchor = session_anchor(v["serverDid"].as_str().unwrap(), &[1; 16], &[2; 16], key);
    assert_eq!(anchor.as_slice(), bytes(&v["anchor"]));
    assert_eq!(space_digest(&[12; 1952]).as_slice(), bytes(&v["space"]));
    let mut heads = [[0; 32]; 4];
    let mut openings = Vec::new();
    let mut target = None;
    let mut predecessor = None;
    for c in v["accepted"].as_array().unwrap() {
        let f = bytes(&c["hex"]);
        let encoded = match f[5] {
            14 | 15 => {
                let session = Session::decode(&f).unwrap();
                assert_eq!(session.session_anchor, anchor);
                use commonfabric_core_protocol::lifecycle::{open_bytes, verify_welcome};
                let server = v["serverDid"].as_str().unwrap();
                match Control::decode(&f).unwrap() {
                    Control::Open(o) => {
                        let public = o.signing_key.as_slice().try_into().unwrap();
                        use commonfabric_core_protocol::cose;
                        commonfabric_core_identity::verify_signature(
                            &public,
                            &cose::to_be_signed(&open_bytes(&[1; 16], server, "example.org")),
                            cose::read_sign1(&o.signature).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(
                            session_anchor(server, &[1; 16], &o.client_nonce, &public),
                            anchor
                        );
                    }
                    Control::Welcome {
                        principal,
                        server_key,
                        server_signature,
                        ..
                    } => {
                        verify_welcome(
                            server,
                            &[2; 16],
                            &principal,
                            server_key.as_deref().unwrap(),
                            &server_signature,
                        )
                        .unwrap();
                        // The signature covers the `Sig_structure` of the
                        // statement, as the proof of an `open` does, and
                        // not the statement alone.
                        use commonfabric_core_protocol::{cose, lifecycle::welcome_bytes};
                        let statement = welcome_bytes(&[2; 16], &principal);
                        assert_eq!(
                            cose::to_be_signed(&statement),
                            bytes(&v["welcomeToBeSigned"])
                        );
                        let deployment = SigningKey::from_seed(&[1; 32]);
                        assert_eq!(
                            server_signature,
                            cose::sign1(
                                &deployment
                                    .try_sign_deterministic(&cose::to_be_signed(&statement))
                                    .unwrap()
                            )
                        );
                        assert!(
                            commonfabric_core_identity::verify_signature(
                                deployment.public_key(),
                                &statement,
                                cose::read_sign1(&server_signature).unwrap(),
                            )
                            .is_err()
                        );
                    }
                    _ => unreachable!(),
                }

                session
                    .attach(&Control::decode(&f).unwrap().encode().unwrap())
                    .unwrap()
            }
            39 => {
                let m = Micro::verified(&f, 0, &[8; 32]).unwrap();
                assert!(Micro::verified(&f, 0, &[9; 32]).is_err());
                assert_eq!(m.step_bytes, bytes(&c["step"]));
                use commonfabric_core_ir::plan::Text;
                use commonfabric_core_protocol::argument::{Argument, encode_arguments};
                let value = match (m.burst_slot, m.burst_seq) {
                    (1, 1) => "abc",
                    (1, 2) => "d",
                    (2, 1) => "XYZ",
                    (2, 2) => "!",
                    (3, 1) => "solo",
                    _ => unreachable!(),
                };
                let arg =
                    Argument::Text(Text::from_utf16(&value.encode_utf16().collect::<Vec<_>>()));
                assert_eq!(m.step_bytes, encode_arguments(&[(1, arg)].into()).unwrap());
                let slot = m.burst_slot as usize;
                let head = &mut heads[slot];
                let trace = |seq: u16| {
                    v["trace"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|x| x["slot"] == slot && x["seq"] == seq)
                        .unwrap()
                };
                if let Some(o) = &m.opening {
                    openings.push((slot, o.target.owning_row.is_some()));
                    if slot == 3 {
                        assert_eq!(o.after_burst_id, None);
                    } else {
                        assert_eq!(o.after_burst_id, predecessor);
                        if let Some(t) = &target {
                            assert_eq!(&o.target, t);
                        }
                        predecessor = Some(o.burst_id);
                        target = Some(o.target.clone());
                    }
                    *head = o.initial_head(anchor, sha256).unwrap();
                    assert_eq!(head.as_slice(), bytes(&trace(0)["head"]));
                }
                assert!(f.len() - m.step_bytes.len() <= if m.opening.is_some() { 256 } else { 36 });
                assert_eq!(m.step_bytes, bytes(&trace(m.burst_seq)["step"]));
                *head = step_head(*head, m.burst_seq.into(), &m.step_bytes, sha256);
                assert_eq!(head.as_slice(), bytes(&trace(m.burst_seq)["head"]));
                m.encode().unwrap()
            }
            43 => {
                let failure = Failure::decode(&f).unwrap();
                assert_eq!(failure.session, 3);
                assert_eq!(
                    commonfabric_core_protocol::session::Routing::decode(&f)
                        .unwrap()
                        .session,
                    3
                );
                assert_eq!(
                    failure.seq,
                    match failure.reason {
                        Reason::ExpiredBurst(_) => 1,
                        Reason::StaleRender => 2,
                        Reason::BudgetBatchPair(_) => 3,
                        Reason::Unknown(_) => panic!("Unknown reason"),
                    }
                );
                failure.encode().unwrap()
            }
            _ => {
                let msg = Signed::decode(&f).unwrap();
                let payload = msg.payload(anchor, target.as_ref(), sha256).unwrap();
                assert_eq!(sha256(&payload).as_slice(), bytes(&c["payloadHash"]));
                let verifier = Verifier {
                    anchor,
                    slot: 0,
                    space_digest: space_digest(&[12; 1952]),
                };
                let verify = |v: &Verifier| msg.verify(v, key, [0; 32], [3; 32], target.as_ref());
                verify(&verifier).unwrap();
                assert!(
                    verify(&Verifier {
                        slot: 1,
                        ..verifier
                    })
                    .is_err()
                );
                assert!(
                    verify(&Verifier {
                        space_digest: [1; 32],
                        ..verifier
                    })
                    .is_err()
                );
                assert!(
                    verify(&Verifier {
                        anchor: session_anchor(
                            v["serverDid"].as_str().unwrap(),
                            &[3; 16],
                            &[2; 16],
                            key
                        ),
                        ..verifier
                    })
                    .is_err()
                );
                if c["name"] == "recover" {
                    assert!(msg.verify(&verifier, key, [1; 32], [3; 32], None).is_err());
                    assert!(msg.verify(&verifier, key, [0; 32], [4; 32], None).is_err());
                    for handler in [1, 2, 4, 5] {
                        let mut changed = msg.clone();
                        let Body::Invoke(Invocation {
                            action: Action::Event(event),
                            ..
                        }) = &mut changed.body
                        else {
                            panic!("expected a recovery");
                        };
                        event.target.handler = handler;
                        let payload = changed.payload(anchor, None, sha256).unwrap();
                        changed.signature = signer.try_sign_cose(&payload).unwrap().to_vec();
                        assert!(
                            changed
                                .verify(&verifier, key, [0; 32], [3; 32], None)
                                .is_err()
                        );
                    }
                }
                if c["name"] == "space" {
                    assert!(msg.verify(&verifier, key, [1; 32], [3; 32], None).is_err());
                    let mut other = msg.clone();
                    let Body::Invoke(Invocation {
                        action: Action::Event(event),
                        ..
                    }) = &mut other.body
                    else {
                        panic!("expected a space event");
                    };
                    let Authority::Space(act) = &mut event.authority else {
                        panic!("expected a signed act");
                    };
                    act.act.space[0] ^= 1;
                    let payload = other.payload(anchor, None, sha256).unwrap();
                    other.signature = signer.try_sign_cose(&payload).unwrap().to_vec();
                    assert!(
                        other
                            .verify(&verifier, key, [0; 32], [3; 32], None)
                            .is_err()
                    );
                }
                let mut changed = msg.clone();
                changed.signature[0] ^= 1;
                assert!(
                    changed
                        .verify(&verifier, key, [0; 32], [3; 32], target.as_ref())
                        .is_err()
                );
                // A statement that nobody signed does not pass as signed.
                let mut stated = msg.clone();
                if let Body::Invoke(Invocation {
                    action: Action::Event(e),
                    ..
                }) = &mut stated.body
                {
                    e.statement.push(1);
                    assert!(
                        stated
                            .verify(&verifier, key, [0; 32], [3; 32], target.as_ref())
                            .is_err()
                    );
                    if stated.encode().is_ok() {
                        let bytes = stated.encode().unwrap();
                        assert_eq!(Signed::decode(&bytes).unwrap(), stated);
                    }
                }
                if let Body::Invoke(Invocation {
                    action: Action::Event(e),
                    ..
                }) = &msg.body
                    && let Authority::Reviewed(r) = &e.authority
                {
                    let mut b = Binding {
                        name: b"cost",
                        value: b"10",
                        label: b"label",
                        provenance: b"provenance",
                        threshold: b"threshold",
                    };
                    let delivery = Delivery {
                        expected: r,
                        rendered_at_ms: 100,
                        valid_until_ms: 110,
                        acts_for: false,
                    };
                    let check = |review: &Review, now, b: &Binding<'_>| {
                        delivery.check(review, now, std::slice::from_ref(b), sha256)
                    };
                    assert_eq!(check(r, 99, &b), Err(Refusal::Invalid));
                    assert_eq!(check(r, 100, &b), Ok(()));
                    assert_eq!(check(r, 110, &b), Ok(()));
                    assert_eq!(check(r, 111, &b), Err(Refusal::StaleRender));
                    if c["name"] == "review-without-acts" {
                        assert!(r.acts.is_empty());
                    } else {
                        let mut altered = r.clone();
                        altered.acts[0].space[0] ^= 1;
                        assert_eq!(check(&altered, 110, &b), Err(Refusal::Invalid));
                    }
                    let mut changed = r.clone();
                    changed.render_seq += 1;
                    assert_eq!(check(&changed, 110, &b), Err(Refusal::Invalid));
                    b.label = b"changed";
                    assert_eq!(check(r, 110, &b), Err(Refusal::Invalid));
                }
                msg.encode().unwrap()
            }
        };
        assert_eq!(encoded, f, "{}", c["name"]);
    }
    assert_eq!(openings, [(1, true), (2, true), (3, false)]);
    for c in v["refused"].as_array().unwrap() {
        let f = bytes(&c["hex"]);
        assert!(
            match f[5] {
                14 | 15 => Session::decode(&f).is_err(),
                39 => Micro::decode(&f).is_err(),
                43 => Failure::decode(&f).is_err(),
                _ => Signed::decode(&f).is_err(),
            },
            "{}",
            c["name"]
        );
    }
}

#[test]
fn call_18_restore_evidence_and_settled_stale_render() {
    use commonfabric_core_protocol::{
        outcome::{Disposition, Outcome, ReasonClass, ReceivedReason},
        outcome_query::{RestoreGeneration, Settled, SettledState},
    };
    let reply = |state| Settled {
        seq: 9,
        request_id: 7,
        state,
    };
    let missing = |journal_gap_gen| SettledState::NotRecordedWithRestore {
        trimmed_before_ms: -1,
        restore: RestoreGeneration {
            generation: 5,
            journal_gap_gen,
        },
    };
    let stale = SettledState::Found(Outcome {
        event: Some(vec![1; 32]),
        request: None,
        generation: 5,
        disposition: Disposition::Refused {
            reason: ReceivedReason::plain(ReasonClass::StaleRender),
        },
        not_kept: vec![],
        observation: None,
    });
    for state in [
        SettledState::NotRecorded {
            trimmed_before_ms: -1,
        },
        missing(None),
        missing(Some(3)),
        missing(Some(5)),
        stale,
    ] {
        let message = reply(state);
        let encoded = message.encode().unwrap();
        let decoded = Settled::decode(&encoded).unwrap();
        assert_eq!(decoded, message);
        assert_eq!(decoded.encode().unwrap(), encoded);
    }
    assert!(reply(missing(Some(6))).encode().is_none());
    let mut invalid = reply(missing(Some(5))).encode().unwrap();
    let gap = invalid.len() - 8;
    invalid[gap..].copy_from_slice(&6u64.to_le_bytes());
    assert!(Settled::decode(&invalid).is_none());
}

fn invocation(authority: Authority, owning_row: Option<[u8; 32]>) -> Signed {
    Signed {
        request_id: 1,
        session_slot: 0,
        space: vec![12; 1952],
        body: Body::Invoke(Invocation {
            branch: None,
            client_event_id: vec![1; 16],
            event_seq: 1,
            created_at_ms: 42,
            action: Action::Event(Box::new(Event {
                target: Target {
                    instance: [2; 32],
                    handler: 3,
                    owning_row,
                },
                plan_hash: [4; 32],
                after_burst_id: None,
                sealed_burst: None,
                arguments: vec![],
                dependencies: vec![],
                session_scope_values: vec![],
                authority,
                statement: vec![],
            })),
        }),
        signature: vec![0; 3309],
    }
}

#[test]
fn a_verb_signature_binds_the_export_and_its_owning_row() {
    let signer = SigningKey::from_seed(&[7; 32]);
    let verifier = Verifier {
        anchor: [8; 32],
        slot: 0,
        space_digest: space_digest(&[12; 1952]),
    };
    let verify =
        |message: &Signed| message.verify(&verifier, signer.public_key(), [0; 32], [0; 32], None);
    for row in [None, Some([5; 32])] {
        let mut call = invocation(Authority::Export, row);
        let payload = call.payload(verifier.anchor, None, sha256).unwrap();
        call.signature = signer.try_sign_cose(&payload).unwrap().to_vec();
        let received = Signed::decode(&call.encode().unwrap()).unwrap();
        assert_eq!(received, call);
        verify(&received).unwrap();

        for mut changed in [
            invocation(Authority::Ordinary, row),
            invocation(Authority::Export, Some([6; 32])),
        ] {
            changed.signature.clone_from(&call.signature);
            assert!(verify(&changed).is_err());
        }
    }
}

#[test]
fn a_verb_call_neither_follows_nor_seals_a_burst() {
    let burst = SealedBurst::Live(LiveBurst {
        burst_slot: 1,
        burst_id: [2; 16],
        after_burst_id: None,
        plan_hash: [4; 32],
        created_at_ms: 40,
        to_seq: 1,
        chain_head: [5; 32],
    });
    for (after, seal) in [(Some([2; 16]), None), (None, Some(burst))] {
        let mut message = invocation(Authority::Ordinary, Some([6; 32]));
        let Body::Invoke(Invocation {
            action: Action::Event(event),
            ..
        }) = &mut message.body
        else {
            unreachable!()
        };
        event.after_burst_id = after;
        event.sealed_burst = seal;
        let mut bytes = message.encode().unwrap();
        // The authority tag immediately precedes the signature and empty
        // trailing field list.
        let tag = bytes.len() - 4 - message.signature.len() - 1;
        assert_eq!(bytes[tag], 0);
        bytes[tag] = 4;
        assert!(Signed::decode(&bytes).is_err());
    }
}
