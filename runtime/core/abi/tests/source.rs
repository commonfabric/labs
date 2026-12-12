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
    corrupt(0, 20, b"b"); // missing entry
    corrupt(0, 28, &u32::MAX.to_le_bytes());
    corrupt(0, 36, b"/");
    corrupt(0, 44, &u32::MAX.to_le_bytes());
    corrupt(0, 48, &[0xff]); // invalid UTF-8 source
    corrupt(0, 55, &[b'a', 0]); // repeated module
    corrupt(0, 55, &[b'A', 0]); // out of order
    corrupt(0, 56, &[0xd8]); // unpaired surrogate
    corrupt(0, 86, &[2]); // lock flag
    corrupt(0, 87, &[3]); // lock mode
    corrupt(0, 88, &[2]); // expected hash flag
    corrupt(3, 6, &[0]); // request
    corrupt(4, 6, &[0]); // sequence
    corrupt(5, 35, &[0]); // diagnostic line
    corrupt(5, 39, &[0]); // diagnostic column
    corrupt(5, 53, &[1]); // rejection without error
    corrupt(5, 53, &[2]); // severity
    corrupt(6, 18, &[6]); // save result
    corrupt(7, 19, &[0xab; 32]); // equal hashes
    corrupt(13, 50, &[3]); // source result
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
