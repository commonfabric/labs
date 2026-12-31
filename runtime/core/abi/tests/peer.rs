//! Exercises the `cf-peer/1` encodings without a server.

#![cfg(all(feature = "tooling", not(target_arch = "wasm32")))]

use commonfabric_core_abi::peer::*;
use commonfabric_core_exec::client::views::Field;
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, RelationId, UnavailableReason},
};
use commonfabric_core_kernel::{Atom, CommandCapture, IntegrityAtom, Label, UnknownAtom};
use commonfabric_core_protocol::{payload::evidence, wire::Writer};
use commonfabric_core_store::schema::Value;
use std::collections::{BTreeMap, BTreeSet};

fn readers(people: &[&str]) -> Label {
    Label {
        confidentiality: vec![people.iter().map(|p| Atom::User((*p).into())).collect()],
        integrity: vec![],
    }
}

/// The label of a text that Alice gave as a command by a press (LABEL-129).
fn commanded() -> Label {
    let capture = CommandCapture {
        kernel_name: "commonfabric-server".into(),
        subject: "alice".into(),
        surface: "bakery".into(),
        event_id: "e1".into(),
        value_digest: [7; 32],
    };
    Label {
        integrity: vec![IntegrityAtom::PromptSlotBound(capture.into())],
        ..readers(&["alice"])
    }
}

#[test]
fn an_image_keeps_the_mark_of_a_link_that_a_person_typed() {
    let mut value = image();
    let field = value.fields.get_mut("title").unwrap();
    field.value = Some(Value::text(&"https://example.org".into()));
    field.labels[0].integrity = vec![commonfabric_core_kernel::links::direct_event(
        "did:ada".into(),
    )];
    round_trip(vec![Reply::Image(Box::new(value))]);
}

/// The consumer can follow a typed web address even when the text also carries ingest evidence.
#[test]
fn a_typed_text_keeps_its_mark_beside_ordinary_ingest_evidence() {
    use commonfabric_core_kernel::{ExternalIngest, links};

    let url = "https://example.org";
    let channel = |name: &str, digest: &str| {
        IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
            channel: name.into(),
            audience: "did:alice".into(),
            received_at: String::new(),
            value_digest: digest.into(),
        })
    };
    let typed = links::direct_event("did:alice".into());
    let uploaded = channel("upload", "digest");
    for atom in [
        &uploaded,
        &channel("upload", ""),
        &channel(links::DIRECT_EVENT, "digest"),
    ] {
        assert!(!links::is_direct_event(atom));
    }
    for (integrity, follows) in [
        (vec![uploaded.clone()], false),
        (vec![uploaded, typed], true),
    ] {
        let mut source = image();
        let field = source.fields.get_mut("title").unwrap();
        field.value = Some(Value::text(&url.into()));
        field.labels[0].integrity = integrity;
        let reply = Reply::Image(Box::new(source));
        let bytes = Framed::from(reply.clone()).encode().unwrap();
        let received = Framed::<Reply>::decode(&bytes).unwrap();
        assert_eq!(received.message, reply);
        let Reply::Image(image) = received.message else {
            panic!("Expected a peer image");
        };
        let labels = &image.fields["title"].labels;
        assert_eq!(links::may_follow(url, labels, "alice", false), follows);
    }
}

fn open(visited_path: Vec<[u8; 32]>) -> Request {
    Request::Open(Open {
        space: [9; 32],
        expected_epoch: 7,
        viewer_evidence: ViewerEvidence::ForwardedSession(Box::new(ForwardedSession {
            principal: [1; 32],
            binding: Binding {
                slot: 3,
                anchor: [4; 32],
                render_validity_ms: 60_000,
                public_key: vec![5; 1952],
            },
            binding_proof: vec![6; 64],
            delegation: Some(vec![0, 0, 0]),
            authority: "fabric.test".into(),
        })),
        visited_path,
    })
}

fn signed() -> Request {
    Request::Open(Open {
        space: [9; 32],
        expected_epoch: 7,
        viewer_evidence: ViewerEvidence::SignedReadProof(Box::new(SignedReadProof {
            consumer_server: [1; 32],
            source_authority: "source.test".into(),
            source_space: [9; 32],
            not_before_ms: 10,
            expires_ms: 20,
            nonce: [2; 16],
            public_key: vec![3; 1952],
            chain: vec![vec![4; 10], vec![]],
            signature: vec![5; 3309],
        })),
        visited_path: vec![],
    })
}

fn image() -> Image {
    Image {
        watch_id: 5,
        cut: Cut {
            epoch: 7,
            generation: 1,
            position: 42,
        },
        provider_plan_hash: PlanHash([8; 32]),
        role: ReadRole::Reader,
        audience_label: readers(&["alice", "bob"]),
        existence_label: Label::default(),
        fields: BTreeMap::from([
            (
                "price".into(),
                Field {
                    wrapped: false,
                    reason: Some(UnavailableReason::Error),
                    value: None,
                    labels: vec![readers(&["alice"])],
                    references: Default::default(),
                },
            ),
            (
                "title".into(),
                Field {
                    wrapped: false,
                    reason: None,
                    value: Some(Value::text(&"Kettle".into())),
                    labels: vec![commanded()],
                    references: [([2; 32], RelationId(4)), ([1; 32], RelationId(3))]
                        .into_iter()
                        .collect(),
                },
            ),
        ]),
        pending: BTreeMap::from([
            ("avatar".into(), Pending::Waiting),
            ("inherited".into(), Pending::Separate),
            ("missing".into(), Pending::Unavailable),
        ]),
        sources: BTreeMap::from([(
            [6; 32],
            SourceCut {
                generation: 2,
                position: 11,
            },
        )]),
        height: 1,
    }
}

fn requests() -> Vec<Request> {
    vec![
        open(vec![]),
        open((10..26).map(|n| [n; 32]).collect()),
        signed(),
        Request::Watch(Watch {
            watch_id: u64::MAX,
            instance: [1; 32],
            export_names: BTreeSet::from(["title".into(), "[UI]".into()]),
            last_cut: None,
            arguments: None,
            open_levels: None,
        }),
        Request::Watch(Watch {
            watch_id: 0,
            instance: [1; 32],
            export_names: BTreeSet::from(["recent".into()]),
            last_cut: Some(Cut {
                epoch: 1,
                generation: 2,
                position: 3,
            }),
            arguments: Some(QueryArguments::new(vec![1, 2, 3])),
            open_levels: Some(3),
        }),
        Request::Renew { seq: 9 },
        Request::Unwatch { watch_id: 9 },
        Request::Plan {
            plan_hash: PlanHash([3; 32]),
        },
    ]
}

fn replies() -> Vec<Reply> {
    let bytes = b"plan".to_vec();
    let mut replies = vec![
        Reply::Image(Box::new(image())),
        Reply::PlanData {
            plan_hash: PlanHash(content_hash(&bytes)),
            bytes,
        },
        Reply::Renewed {
            seq: 9,
            cut: image().cut,
        },
        Reply::Refused { watch_id: None },
        Reply::Refused { watch_id: Some(5) },
    ];
    replies.extend(
        [
            EndReason::Moving,
            EndReason::Parking,
            EndReason::Closing,
            EndReason::EvidenceExpired,
            EndReason::OverBudget,
            EndReason::EpochMismatch {
                current_epoch: None,
            },
            EndReason::EpochMismatch {
                current_epoch: Some(8),
            },
        ]
        .map(|reason| Reply::Ended { reason }),
    );
    replies
}

fn round_trip<M: Message + Clone + PartialEq + std::fmt::Debug>(messages: Vec<M>) {
    let mut encodings = BTreeSet::new();
    for message in messages {
        let bytes = Framed::from(message.clone()).encode().unwrap();
        let read = Framed::<M>::decode(&bytes).unwrap();
        assert_eq!(read.message, message);
        assert!(read.extensions.is_empty());
        assert_eq!(read.encode().unwrap(), bytes);
        for end in 0..bytes.len() {
            assert!(Framed::<M>::decode(&bytes[..end]).is_err(), "{end}");
        }
        assert!(encodings.insert(bytes), "{message:?}");
    }
}

/// Builds one envelope from a kind and its tagged fields.
fn envelope(kind: u8, fields: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut body = (fields.len() as u32).to_le_bytes().to_vec();
    for (tag, bytes) in fields {
        body.push(*tag);
        body.extend((bytes.len() as u32).to_le_bytes());
        body.extend(bytes);
    }
    let mut out = b"CRAB\x01".to_vec();
    out.push(kind);
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn kind(bytes: &[u8]) -> u8 {
    bytes[5]
}

#[test]
fn t_xspace_18_every_message_has_one_encoding_that_reads_back() {
    round_trip(requests());
    round_trip(replies());
}

#[test]
fn a_failed_value_has_exactly_one_label() {
    for labels in [vec![], vec![readers(&["alice"]), readers(&["bob"])]] {
        let mut image = image();
        image.fields.get_mut("price").unwrap().labels = labels;
        let bytes = Framed::from(Reply::Image(Box::new(image))).encode();
        assert!(Framed::<Reply>::decode(&bytes.unwrap()).is_err());
    }
}

#[test]
fn t_xspace_18_a_message_reads_in_its_own_direction_only() {
    for request in requests() {
        let bytes = Framed::from(request).encode().unwrap();
        assert!(Framed::<Reply>::decode(&bytes).is_err());
    }
    for reply in replies() {
        let bytes = Framed::from(reply).encode().unwrap();
        assert!(Framed::<Request>::decode(&bytes).is_err());
    }
}

#[test]
fn t_xspace_18_unknown_fields_survive_or_fail() {
    let renew = Framed::from(Request::Renew { seq: 9 }).encode().unwrap();
    let seq = || (1, 9u64.to_le_bytes().to_vec());
    assert_eq!(envelope(kind(&renew), &[seq()]), renew);

    let advisory = envelope(
        kind(&renew),
        &[seq(), (FIRST_ADVISORY_TAG, vec![1, 2]), (255, vec![])],
    );
    let read = Framed::<Request>::decode(&advisory).unwrap();
    assert_eq!(read.message, Request::Renew { seq: 9 });
    assert_eq!(
        read.extensions,
        BTreeMap::from([(FIRST_ADVISORY_TAG, vec![1, 2]), (255, vec![])])
    );
    assert_eq!(read.encode().unwrap(), advisory);

    for fields in [
        // A tag the reader has to understand.
        vec![seq(), (2, vec![])],
        vec![seq(), (FIRST_ADVISORY_TAG - 1, vec![])],
        // A repeated tag, a descending tag and a missing field.
        vec![seq(), seq()],
        vec![(FIRST_ADVISORY_TAG, vec![]), seq()],
        vec![],
        vec![(1, vec![0; 9])],
    ] {
        assert!(
            Framed::<Request>::decode(&envelope(kind(&renew), &fields)).is_err(),
            "{fields:?}"
        );
    }
    assert!(Framed::<Request>::decode(&envelope(111, &[seq()])).is_err());

    let known = Framed {
        message: Request::Renew { seq: 9 },
        extensions: BTreeMap::from([(2, vec![])]),
    };
    assert!(known.encode().is_err());
}

/// The open levels take one byte. A source that knows the field refuses any
/// other length, and does not count from a part of it.
#[test]
fn t_xspace_59_a_watch_states_its_open_levels_in_one_byte() {
    let watch = |levels: Vec<u8>| {
        envelope(
            97,
            &[
                (1, 7u64.to_le_bytes().to_vec()),
                (2, vec![4; 32]),
                (3, [&[1, 0, 0, 0, 1, 0, 0, 0][..], b"t"].concat()),
                (FIRST_ADVISORY_TAG, levels),
            ],
        )
    };
    let read = Framed::<Request>::decode(&watch(vec![16])).unwrap();
    let Request::Watch(open) = read.message else {
        panic!("{read:?}")
    };
    assert_eq!(open.open_levels, Some(16));
    for levels in [vec![], vec![16, 0]] {
        assert!(Framed::<Request>::decode(&watch(levels)).is_err());
    }
}

#[test]
fn t_xspace_59_an_open_bounds_its_path_and_refuses_a_cycle() {
    let path = |n: u8| (10..10 + n).map(|n| [n; 32]).collect::<Vec<_>>();
    assert!(Framed::from(open(path(16))).encode().is_ok());
    let repeated = vec![[1; 32], [2; 32], [1; 32]];
    for bad in [path(17), vec![[1; 32], [9; 32]], repeated] {
        assert!(Framed::from(open(bad)).encode().is_err());
    }

    // The reader applies the same rules to a sender that does not.
    let good = Framed::from(open(path(2))).encode().unwrap();
    let list = |path: &[[u8; 32]]| {
        let mut bytes = (path.len() as u32).to_le_bytes().to_vec();
        bytes.extend(path.concat());
        bytes
    };
    let replace = |with: &[[u8; 32]]| {
        let (old, new) = (list(&path(2)), list(with));
        let at = good
            .windows(old.len())
            .position(|window| window == old)
            .unwrap();
        let mut bytes = good[..at - 4].to_vec();
        bytes.extend((new.len() as u32).to_le_bytes());
        bytes.extend(new);
        bytes.extend(&good[at + old.len()..]);
        let body = (bytes.len() - 10) as u32;
        bytes[6..10].copy_from_slice(&body.to_le_bytes());
        bytes
    };
    assert_eq!(replace(&path(2)), good);
    assert!(Framed::<Request>::decode(&replace(&path(16))).is_ok());
    for bad in [path(17), vec![[1; 32], [9; 32]], vec![[1; 32], [1; 32]]] {
        assert!(Framed::<Request>::decode(&replace(&bad)).is_err());
    }
}

#[test]
fn t_xspace_18_an_image_stays_within_its_budget() {
    let sized = |len: usize| {
        let mut image = image();
        image.fields.get_mut("title").unwrap().value = Some(Value::Bytes(vec![7; len]));
        Framed::from(Reply::Image(Box::new(image)))
    };
    let overhead = sized(0).encode().unwrap().len();
    let largest = sized(MAX_IMAGE_BYTES - overhead).encode().unwrap();
    assert_eq!(largest.len(), MAX_IMAGE_BYTES);
    assert!(Framed::<Reply>::decode(&largest).is_ok());
    assert!(sized(MAX_IMAGE_BYTES - overhead + 1).encode().is_err());

    // One more advisory byte takes a valid image past the limit.
    let mut fields = largest[10..].to_vec();
    let count = u32::from_le_bytes(fields[..4].try_into().unwrap()) + 1;
    fields[..4].copy_from_slice(&count.to_le_bytes());
    fields.push(FIRST_ADVISORY_TAG);
    fields.extend(0u32.to_le_bytes());
    let mut oversized = largest[..6].to_vec();
    oversized.extend((fields.len() as u32).to_le_bytes());
    oversized.extend(fields);
    assert!(Framed::<Reply>::decode(&oversized).is_err());
}

#[test]
fn a_label_beyond_a_limit_withholds_only_its_own_value() {
    let unknown = |n: usize| {
        let atom = UnknownAtom::new(format!("{n:02}"), vec![7; 510]).unwrap();
        vec![Atom::Unknown(Box::new(atom))]
    };
    let atoms = |count| Label {
        confidentiality: (0..count).map(unknown).collect(),
        integrity: vec![],
    };
    let priced = |label: Label| {
        let mut image = image();
        image.fields.get_mut("price").unwrap().labels = vec![label];
        Reply::Image(Box::new(image))
    };
    let read = |bytes: &[u8]| Framed::<Reply>::decode(bytes).unwrap().message;

    // 32 atoms have 16 KiB. A label can also be too long without such atoms.
    let largest = priced(atoms(32));
    let bytes = Framed::from(largest.clone()).encode().unwrap();
    assert_eq!(read(&bytes), largest);
    for label in [atoms(33), readers(&["n".repeat(70_000).as_str()])] {
        let bytes = Framed::from(priced(label)).encode().unwrap();
        assert_eq!(read(&bytes), priced(beyond_limit()));
    }

    // A source without the limit writes one byte more into an atom.
    let mut longer = Framed::from(priced(atoms(1))).encode().unwrap();
    let find = |part: &[u8]| {
        let mut windows = longer.windows(part.len());
        windows.position(|window| window == part).unwrap()
    };
    let mut label = Writer::payload();
    evidence::encode(&mut label, &atoms(1)).unwrap();
    let content = [&510u32.to_le_bytes()[..], &[7; 510]].concat();
    let name = [&5u32.to_le_bytes()[..], b"price"].concat();
    // The lengths of the content, the label, the tagged field and the message.
    let lengths = [find(&content), find(&label.finish()), find(&name) - 8, 6];
    for at in lengths {
        let length = u32::from_le_bytes(longer[at..at + 4].try_into().unwrap()) + 1;
        longer[at..at + 4].copy_from_slice(&length.to_le_bytes());
    }
    longer.insert(lengths[0] + 4, 7);
    assert_eq!(read(&longer), priced(beyond_limit()));
}

#[test]
fn t_xspace_18_an_image_is_consistent() {
    let mut both = image();
    both.pending.insert("title".into(), Pending::Waiting);
    let mut high = image();
    high.height = 17;
    for bad in [both, high] {
        assert!(Framed::from(Reply::Image(Box::new(bad))).encode().is_err());
    }
}

#[test]
fn t_xspace_18_a_plan_and_arguments_match_their_digests() {
    let forged = Reply::PlanData {
        plan_hash: PlanHash([1; 32]),
        bytes: b"plan".to_vec(),
    };
    assert!(Framed::from(forged).encode().is_err());
    let hash = content_hash(b"plan").to_vec();
    let good = envelope(113, &[(1, hash.clone()), (2, b"plan".to_vec())]);
    assert!(Framed::<Reply>::decode(&good).is_ok());
    let changed = envelope(113, &[(1, hash), (2, b"plam".to_vec())]);
    assert!(Framed::<Reply>::decode(&changed).is_err());

    let Request::Watch(mut watch) = requests().remove(4) else {
        unreachable!()
    };
    watch.arguments.as_mut().unwrap().hash[0] ^= 1;
    assert!(Framed::from(Request::Watch(watch)).encode().is_err());
}

#[test]
fn t_xspace_18_a_watch_names_at_least_one_export() {
    let Request::Watch(mut watch) = requests().remove(3) else {
        unreachable!()
    };
    watch.export_names.clear();
    assert!(
        Framed::from(Request::Watch(watch.clone()))
            .encode()
            .is_err()
    );
    watch
        .export_names
        .insert("n".repeat(MAX_EXPORT_NAME_BYTES + 1));
    assert!(Framed::from(Request::Watch(watch)).encode().is_err());
}

#[test]
fn t_xspace_18_malformed_frames_and_bounds_are_refused() {
    // Empty text is rejected on both encode and decode, and exceeding the export
    // count or argument byte limit fails cleanly.
    let Request::Watch(mut watch) = requests().remove(3) else {
        unreachable!()
    };
    watch.export_names = BTreeSet::from([String::new()]);
    assert!(
        Framed::from(Request::Watch(watch.clone()))
            .encode()
            .is_err()
    );
    watch.export_names = (0..=MAX_WATCHED_EXPORTS).map(|i| format!("e{i}")).collect();
    assert!(
        Framed::from(Request::Watch(watch.clone()))
            .encode()
            .is_err()
    );
    watch.export_names = BTreeSet::from(["ok".into()]);
    watch.arguments = Some(QueryArguments::new(vec![0; MAX_ARGUMENT_BYTES + 1]));
    assert!(Framed::from(Request::Watch(watch)).encode().is_err());

    // Decoding a Watch with zero export names, empty export name, or non-ascending
    // export names is refused.
    let zero_names = 0u32.to_le_bytes().to_vec();
    let empty_name = [1u32.to_le_bytes().as_slice(), 0u32.to_le_bytes().as_slice()].concat();
    let mut dup_names = 2u32.to_le_bytes().to_vec();
    for name in ["b", "a"] {
        dup_names.extend((name.len() as u32).to_le_bytes());
        dup_names.extend(name.as_bytes());
    }
    for bad_names in [zero_names, empty_name, dup_names] {
        let frame = envelope(
            97,
            &[
                (1, 1u64.to_le_bytes().to_vec()),
                (2, vec![1; 32]),
                (3, bad_names),
            ],
        );
        assert!(Framed::<Request>::decode(&frame).is_err());
    }

    // Open must carry exactly one of ForwardedSession (4) or SignedReadProof (5),
    // and inner evidence refuses any trailing/advisory fields.
    let no_evidence = envelope(
        96,
        &[
            (1, vec![9; 32]),
            (2, 7u64.to_le_bytes().to_vec()),
            (3, 0u32.to_le_bytes().to_vec()),
        ],
    );
    assert!(Framed::<Request>::decode(&no_evidence).is_err());

    let extra_inner = envelope(
        96,
        &[
            (1, vec![9; 32]),
            (2, 7u64.to_le_bytes().to_vec()),
            (3, 0u32.to_le_bytes().to_vec()),
            (
                4,
                // ForwardedSession with an unexpected advisory tag 128 inside evidence.
                {
                    let mut body = 6u32.to_le_bytes().to_vec();
                    let mut binding = 3u16.to_le_bytes().to_vec();
                    binding.extend([4u8; 32]);
                    binding.extend(60_000u64.to_le_bytes());
                    binding.extend([5u8; 8]);
                    for (tag, val) in [
                        (1u8, vec![1u8; 32]),
                        (2, binding),
                        (3, vec![6u8; 8]),
                        (5, {
                            let mut s = 1u32.to_le_bytes().to_vec();
                            s.push(b'a');
                            s
                        }),
                        (FIRST_ADVISORY_TAG, vec![]),
                    ] {
                        body.push(tag);
                        body.extend((val.len() as u32).to_le_bytes());
                        body.extend(val);
                    }
                    // Fix field count to 5.
                    body[..4].copy_from_slice(&5u32.to_le_bytes());
                    body
                },
            ),
        ],
    );
    assert!(Framed::<Request>::decode(&extra_inner).is_err());

    // Image refuses unknown ReadRole or Pending variants on decode.
    let good_image = Framed::from(Reply::Image(Box::new(image())))
        .encode()
        .unwrap();
    // Flip role tag 4 value from 1 to 2 by decoding raw envelope fields.
    let mut role_bad = good_image.clone();
    // Tag 4 is encoded as: tag=4, len=1 (01 00 00 00), val=1.
    let needle = [4u8, 1, 0, 0, 0, 1];
    let pos = role_bad
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    role_bad[pos + 5] = 2;
    assert!(Framed::<Reply>::decode(&role_bad).is_err());

    // Flip Pending::Separate (2) to invalid variant (3) inside tag 8 ("inherited").
    let mut pending_bad = good_image.clone();
    let p_needle = b"inherited\x02";
    let p_pos = pending_bad
        .windows(p_needle.len())
        .position(|w| w == p_needle)
        .unwrap();
    pending_bad[p_pos + p_needle.len() - 1] = 3;
    assert!(Framed::<Reply>::decode(&pending_bad).is_err());

    // Ended refuses unknown reason codes and unexpected current_epoch on non-EpochMismatch.
    assert!(Framed::<Reply>::decode(&envelope(116, &[(1, vec![6])])).is_err());
    assert!(
        Framed::<Reply>::decode(&envelope(
            116,
            &[(1, vec![0]), (2, 1u64.to_le_bytes().to_vec())]
        ))
        .is_err()
    );
}
