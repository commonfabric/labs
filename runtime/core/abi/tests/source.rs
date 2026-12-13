//! Golden session frames shared with row-client/test/protocol.test.ts.

#![cfg(feature = "tooling")]

use commonfabric_core_abi::{Core, MAX_FRAME_BYTES, source::SourceMessage};

fn vectors() -> Vec<Vec<u8>> {
    include_str!("source.hex")
        .lines()
        .map(|line| {
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
                .collect()
        })
        .collect()
}

#[test]
fn space_identifiers_round_trip_through_the_open_byte_limit() {
    let fetch = |len| SourceMessage::FetchSource {
        request_id: 1,
        space: vec![0xab; len],
        plan_hash: [0; 32],
    };
    for len in [5_261, 65_536] {
        let message = fetch(len);
        assert_eq!(
            SourceMessage::decode(&message.encode().unwrap()),
            Some(message)
        );
    }
    assert_eq!(fetch(65_537).encode(), None);
}

#[test]
fn every_source_variant_has_one_complete_encoding() {
    let frames = vectors();
    assert_eq!(frames.len(), 14);
    for mut frame in frames {
        let message = SourceMessage::decode(&frame).unwrap();
        assert_eq!(message.encode().unwrap(), frame);
        for len in 0..frame.len() {
            assert_eq!(SourceMessage::decode(&frame[..len]), None);
        }
        frame.push(0);
        assert_eq!(SourceMessage::decode(&frame), None);
    }
}

#[test]
fn source_messages_never_enter_the_view_core() {
    let mut core = Core::default();
    for frame in vectors() {
        assert_eq!(core.deliver(&frame)[5], 1);
    }
}

#[test]
fn rejects_noncanonical_fields_and_malformed_lengths() {
    let frames = vectors();
    let corrupt = |index: usize, offset: usize, bytes: &[u8]| {
        let mut frame = frames[index].clone();
        frame[offset..offset + bytes.len()].copy_from_slice(bytes);
        assert_eq!(
            SourceMessage::decode(&frame),
            None,
            "vector {index}, byte {offset}"
        );
    };
    corrupt(0, 24, b"b"); // missing entry
    corrupt(0, 32, &u32::MAX.to_le_bytes());
    corrupt(0, 40, b"/");
    corrupt(0, 48, &u32::MAX.to_le_bytes());
    corrupt(0, 52, &[0xff]); // invalid UTF-8 source
    corrupt(0, 59, &[b'a', 0]); // repeated module
    corrupt(0, 59, &[b'A', 0]); // out of order
    corrupt(0, 60, &[0xd8]); // unpaired surrogate
    corrupt(0, 90, &[2]); // lock flag
    corrupt(0, 91, &[3]); // lock mode
    corrupt(0, 92, &[2]); // expected hash flag
    corrupt(3, 10, &[0]); // request
    corrupt(4, 10, &[0]); // sequence
    corrupt(5, 39, &[0]); // diagnostic line
    corrupt(5, 43, &[0]); // diagnostic column
    corrupt(5, 57, &[1]); // rejection without error
    corrupt(5, 57, &[2]); // severity
    corrupt(6, 22, &[6]); // save result
    corrupt(7, 23, &[0xab; 32]); // equal hashes
    corrupt(13, 54, &[3]); // source result
}

#[test]
fn bounds_the_complete_message_in_both_directions() {
    let mut frame = vectors().remove(0);
    let mut message = SourceMessage::decode(&frame).unwrap();
    frame.resize(MAX_FRAME_BYTES + 1, 0);
    assert_eq!(SourceMessage::decode(&frame), None);
    let SourceMessage::SavePattern { bundle, .. } = &mut message else {
        panic!()
    };
    bundle.lock = Some(frame);
    assert_eq!(message.encode(), None);
}

#[test]
fn source_history_preserves_install_order_and_checks_same_bundle_bits() {
    use commonfabric_core_abi::source::{Installation, SourceResult};
    let legacy = &vectors()[10];
    let SourceMessage::SourceReply {
        seq,
        request_id,
        plan_hash,
        result:
            SourceResult::Found {
                bundle_hash,
                bundle,
                compiler_version,
                declaration,
                debug,
            },
    } = SourceMessage::decode(legacy).unwrap()
    else {
        panic!()
    };
    let history = vec![
        Installation {
            plan_hash: [1; 32],
            bundle_hash: [2; 32],
            same_bundle: false,
        },
        Installation {
            plan_hash: [3; 32],
            bundle_hash: [2; 32],
            same_bundle: true,
        },
        Installation {
            plan_hash,
            bundle_hash,
            same_bundle: false,
        },
    ];
    let message = SourceMessage::SourceReply {
        seq,
        request_id,
        plan_hash,
        result: SourceResult::FoundWithHistory {
            bundle_hash,
            bundle,
            compiler_version,
            declaration,
            debug,
            history,
        },
    };
    let mut bytes = message.encode().unwrap();
    assert_eq!(bytes[54], 3);
    assert_eq!(bytes[55..legacy.len() - 4], legacy[55..legacy.len() - 4]);
    assert_eq!(bytes.len(), legacy.len() + 4 + 3 * 65);
    assert_eq!(SourceMessage::decode(&bytes), Some(message));
    for n in 0..bytes.len() {
        assert!(SourceMessage::decode(&bytes[..n]).is_none());
    }
    for bit in [1, 2] {
        let last_bit = bytes.len() - 5;
        bytes[last_bit] = bit;
        assert!(SourceMessage::decode(&bytes).is_none());
    }
}

#[test]
fn t_conn_1_skips_source_extensions_and_rejects_invalid_lengths() {
    for frame in vectors() {
        let expected = SourceMessage::decode(&frame).unwrap();
        let mut extended = frame.clone();
        extended.truncate(frame.len() - 4);
        extended.extend(2u32.to_le_bytes());
        extended.extend([42, 0, 0, 0, 0, 255, 2, 0, 0, 0, 17, 18]);
        let length = (extended.len() - 10) as u32;
        extended[6..10].copy_from_slice(&length.to_le_bytes());
        assert_eq!(SourceMessage::decode(&extended), Some(expected));
        for offset in [6, frame.len() - 4, frame.len() + 6] {
            let mut bad = extended.clone();
            bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert_eq!(SourceMessage::decode(&bad), None);
        }
        for end in frame.len()..extended.len() {
            let mut short = extended[..end].to_vec();
            short[6..10].copy_from_slice(&((end - 10) as u32).to_le_bytes());
            assert_eq!(SourceMessage::decode(&short), None);
        }
    }
}
