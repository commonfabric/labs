//! The labels and omitted values that travel with an event reply (CALL-28, CALL-31).

use commonfabric_core_protocol::outcome::*;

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
    let encode = |receipt: &ReceivedOutcome| Response::Settled(receipt.clone()).encode().unwrap();
    let bytes = encode(&receipt);
    // One extension with the tag 4 and no content.
    let (head, notice) = bytes.split_at(bytes.len() - 9);
    assert_eq!(notice, [1, 0, 0, 0, 4, 0, 0, 0, 0]);
    let Disposition::Committed { positions, .. } = &mut receipt.disposition else {
        unreachable!()
    };
    positions.space = TOLD_POSITION;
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
fn a_refusal_without_detail_carries_only_the_disposition_label() {
    let label = ObservationLabel {
        id: 7,
        label: Default::default(),
    };
    let size = encode_label(&label).unwrap().len();
    let mut receipt = Outcome {
        not_kept: vec![],
        observation: Some(Box::new(label)),
        event: None,
        request: None,
        generation: 2,
        disposition: Disposition::Refused {
            reason: ReceivedReason::plain(ReasonClass::Label),
        },
    };
    let response = Response::Settled(receipt.clone());
    let mut bytes = response.encode().unwrap();
    let tag = bytes.len() - size - 5;
    assert_eq!(bytes[tag], 5);
    assert_eq!(Response::decode(None, &bytes), Some(response));
    bytes[tag] = 2;
    assert_eq!(Response::decode(None, &bytes), None);
    receipt.disposition = Disposition::Undisclosed;
    assert_eq!(Response::Settled(receipt).encode(), None);
}
