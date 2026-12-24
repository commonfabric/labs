//! Checks the canonical wire rules and limits at their exact boundaries.

use super::*;

/// Offset of the literal's tag in `literal_plan` with a type of one byte.
const LITERAL: usize = 80;

fn text_plan(value: &str) -> Plan {
    literal_plan(
        TypeDef::String,
        Literal::String {
            value: Text::from(value),
        },
    )
}

/// Replaces the literal of a unit plan with `literal`.
fn with_literal(literal: &[u8]) -> Vec<u8> {
    let mut bytes =
        encode_executable(&literal_plan(TypeDef::Unit, Literal::Unit).executable).unwrap();
    assert_eq!(bytes[LITERAL], 0);
    bytes.splice(LITERAL..LITERAL + 1, literal.iter().copied());
    bytes
}

fn located(rule: CodecError, offset: usize) -> Result<ExecutablePlan, DecodeError> {
    Err(DecodeError { rule, offset })
}

#[test]
fn an_executable_payload_is_one_frame_with_the_supported_magic() {
    let bytes = encode_executable(&generated_plan(0).executable).unwrap();
    for index in 0..5 {
        let mut invalid = bytes.clone();
        invalid[index] ^= 1;
        assert_eq!(decode_executable(&invalid), Err(CodecError::InvalidMagic));
    }
    let end = bytes.len();
    let mut trailing = bytes;
    trailing.push(0);
    assert_eq!(
        decode_executable_located(&trailing),
        located(CodecError::TrailingBytes, end)
    );
}

#[cfg(feature = "measure")]
#[test]
fn a_test_can_make_one_plan_unreadable() {
    let plan = text_plan("unreadable").executable;
    let bytes = encode_executable(&plan).unwrap();
    let hash = executable_hash(&plan).unwrap();
    UNREADABLE.lock().unwrap().insert(hash);
    assert_eq!(
        decode_executable_located(&bytes),
        located(CodecError::UnsupportedFormat, 5)
    );
    assert_eq!(executable_lineage(&bytes), Ok(plan.header.lineage));
    UNREADABLE.lock().unwrap().remove(&hash);
    assert_eq!(decode_executable(&bytes), Ok(plan));
}

#[test]
fn a_plan_names_its_lineage_before_a_part_that_does_not_decode() {
    let plan = text_plan("lineage").executable;
    let mut bytes = encode_executable(&plan).unwrap();
    bytes.push(0);
    assert!(decode_executable(&bytes).is_err());
    assert_eq!(executable_lineage(&bytes), Ok(plan.header.lineage));
    bytes[0] ^= 1;
    assert_eq!(executable_lineage(&bytes), Err(CodecError::InvalidMagic));
}

#[test]
fn a_truncated_integer_reports_the_first_missing_byte() {
    for length in 0..5 {
        let mut bytes = b"CRPL\x01".to_vec();
        bytes.extend(vec![0x80; length]);
        assert_eq!(
            decode_executable_located(&bytes),
            located(CodecError::UnexpectedEnd, bytes.len())
        );
    }
}

#[test]
fn signed_integers_round_trip_at_their_bounds_and_reject_a_tenth_byte_overflow() {
    for value in [i64::MIN, -1, 0, 1, i64::MAX] {
        let plan = literal_plan(TypeDef::Int, Literal::Int { value });
        assert_eq!(decode_plan(&encode_plan(&plan).unwrap()).unwrap(), plan);
    }
    let plan = literal_plan(TypeDef::Int, Literal::Int { value: i64::MIN });
    let minimum = [&[0xff; 9][..], &[1]].concat();
    let bytes = encode_executable(&plan.executable).unwrap();
    let start = LITERAL + 1;
    assert_eq!(bytes[start..start + 10], minimum);
    for last in [0, 2] {
        let mut invalid = bytes.clone();
        invalid[start + 9] = last;
        assert_eq!(decode_executable(&invalid), Err(CodecError::InvalidInteger));
    }
}

#[test]
fn text_keys_sort_by_length_prefix_and_then_by_bytes() {
    let mut plan = generated_plan(0);
    let template = plan.executable.templates.get_mut(&TemplateId(0)).unwrap();
    let TemplateNode::Element { events, .. } = &mut template.root else {
        panic!("expected an element");
    };
    events.clear();
    let binding = EventBinding {
        target: EventBindingTarget::Handler { handler: HANDLER },
        argument_row_type: ROW,
        arguments: PlanTable::new(),
        lookups: vec![],
        session_reads: PlanKeys::new(),
        prediction: Prediction::ConfirmedOnly,
    };
    let names = [
        Text::from("\u{fffd}"),
        Text::from_utf16(&[0xd800]),
        Text::from("aa"),
        Text::from("z"),
    ];
    for name in &names {
        events.insert(name.clone(), binding.clone());
    }
    let bytes = encode_executable(&plan.executable).unwrap();
    let position = |key: &[u8]| {
        bytes
            .windows(key.len())
            .rposition(|window| window == key)
            .unwrap()
    };
    let positions = [
        position(&[1, b'z']),
        position(&[2, b'a', b'a']),
        position(&[3, 0xed, 0xa0, 0x80]),
        position(&[3, 0xef, 0xbf, 0xbd]),
    ];
    assert!(positions.is_sorted(), "{positions:?}");
    assert_eq!(decode_executable(&bytes).unwrap(), plan.executable);
}

#[test]
fn text_keeps_byte_order_marks_and_rejects_malformed_sequences() {
    for text in ["\u{feff}a", "a\u{feff}", "\0", "é\u{301}😃"] {
        let plan = text_plan(text);
        assert_eq!(decode_plan(&encode_plan(&plan).unwrap()).unwrap(), plan);
    }
    let mixed = literal_plan(
        TypeDef::String,
        Literal::String {
            value: Text::from_utf16(&[0xdc00, 0x61, 0xd83d, 0xde03, 0xd800]),
        },
    );
    assert_eq!(decode_plan(&encode_plan(&mixed).unwrap()).unwrap(), mixed);

    let string = {
        let bytes = encode_executable(&text_plan("").executable).unwrap();
        bytes[LITERAL]
    };
    for malformed in [&[0x80][..], &[0xe2, 0x82], &[0xe2, 0x28, 0xa1], &[0xff]] {
        let literal = [&[string, malformed.len() as u8], malformed].concat();
        assert_eq!(
            decode_executable(&with_literal(&literal)),
            Err(CodecError::InvalidText),
            "{malformed:x?}"
        );
    }
}

#[test]
fn debug_text_is_strict_utf8() {
    let mut plan = empty_plan();
    let mut debug = debug_info();
    debug.compiler_version = "\u{feff}1".into();
    plan.debug = Some(debug);
    let bytes = encode_plan(&plan).unwrap();
    assert_eq!(decode_plan(&bytes).unwrap(), plan);

    let start = encode_executable(&plan.executable).unwrap().len() + 1;
    assert_eq!(bytes[start..start + 4], [4, 0xef, 0xbb, 0xbf]);
    let mut surrogate = bytes;
    surrogate[start + 1..start + 4].copy_from_slice(&[0xed, 0xa0, 0x80]);
    assert_eq!(decode_plan(&surrogate), Err(CodecError::InvalidText));
}

#[test]
fn vector_components_preserve_signed_zero() {
    let plan = literal_plan(
        TypeDef::Vector {
            source: VectorSource::Numbers,
        },
        Literal::Vector {
            origin: VectorOrigin::Numbers,
            components: [0.0, -0.0, f32::MIN_POSITIVE, f32::MAX]
                .map(|value| Component::new(value).unwrap())
                .into(),
        },
    );
    let bytes = encode_plan(&plan).unwrap();
    assert!(
        bytes
            .windows(8)
            .any(|window| window == [0, 0, 0, 0, 0x80, 0, 0, 0])
    );
    let decoded = decode_plan(&bytes).unwrap();
    assert_eq!(encode_plan(&decoded).unwrap(), bytes);
}

#[test]
fn frames_accept_sixteen_mebibytes_and_reject_one_more_byte() {
    const MAX_BYTES: usize = 16 * 1024 * 1024;
    let size = |length: usize| encode_executable(&text_plan(&"a".repeat(length)).executable);
    let overhead = size(MAX_BYTES / 2).unwrap().len() - MAX_BYTES / 2;
    let full = size(MAX_BYTES - overhead).unwrap();
    assert_eq!(full.len(), MAX_BYTES);
    assert!(decode_executable(&full).is_ok());
    assert_eq!(
        size(MAX_BYTES - overhead + 1),
        Err(CodecError::LimitExceeded)
    );
    assert_eq!(
        decode_executable(&vec![0; MAX_BYTES + 1]),
        Err(CodecError::LimitExceeded)
    );
}

#[test]
fn containers_accept_65_536_entries_and_reject_one_more_on_both_paths() {
    let mut plan = empty_plan();
    plan.executable.types = vec![TypeDef::Unit; 65_536];
    let bytes = encode_plan(&plan).unwrap();
    assert_eq!(decode_plan(&bytes).unwrap(), plan);
    plan.executable.types.push(TypeDef::Unit);
    assert_eq!(encode_plan(&plan), Err(CodecError::LimitExceeded));
    let mut bytes = bytes;
    const TYPES: usize = 71;
    assert_eq!(bytes[TYPES..TYPES + 3], [0x80, 0x80, 0x04]);
    bytes.splice(TYPES..TYPES + 3, [0x81, 0x80, 0x04, 0]);
    assert_eq!(decode_plan(&bytes), Err(CodecError::LimitExceeded));
}

#[test]
fn nesting_accepts_64_active_values_and_rejects_one_more_on_both_paths() {
    // The plan, the constant and the innermost literal each count once.
    let nested = |depth: usize| {
        let value = (0..depth).fold(Literal::Unit, |value, _| Literal::Some {
            value: Box::new(value),
        });
        literal_plan(TypeDef::Unit, value).executable
    };
    let deepest = nested(61);
    let bytes = encode_executable(&deepest).unwrap();
    assert_eq!(decode_executable(&bytes).unwrap(), deepest);
    assert_eq!(
        encode_executable(&nested(62)),
        Err(CodecError::LimitExceeded)
    );
    let mut deeper = bytes;
    deeper.insert(LITERAL, 16);
    assert_eq!(decode_executable(&deeper), Err(CodecError::LimitExceeded));
}

#[test]
fn the_executable_and_debug_frames_share_one_entry_budget() {
    // Four arrays and their four constants use the whole budget of 262,144.
    let plan = |last: usize| {
        let mut plan = empty_plan();
        plan.executable.constants = [65_536, 65_536, 65_536, last]
            .map(|length| Constant::Value {
                ty: TypeId(0),
                value: Literal::Array {
                    elements: vec![Literal::Unit; length],
                },
            })
            .into();
        plan
    };
    let full = plan(65_532);
    let bytes = encode_plan(&full).unwrap();
    assert_eq!(decode_plan(&bytes).unwrap(), full);
    assert_eq!(encode_plan(&plan(65_533)), Err(CodecError::LimitExceeded));

    let mut attached = full;
    attached.debug = Some(debug_info());
    assert_eq!(encode_plan(&attached), Err(CodecError::LimitExceeded));
    let mut empty = empty_plan();
    empty.debug = Some(debug_info());
    let suffix = encode_plan(&empty)
        .unwrap()
        .split_off(encode_executable(&empty.executable).unwrap().len());
    let combined = [&bytes[..bytes.len() - 1], &suffix].concat();
    assert_eq!(decode_plan(&combined), Err(CodecError::LimitExceeded));
}

/// A call without a time has the bytes that it had before a call could wait for
/// one, so a server still reads the plans that it stored.
#[test]
fn the_options_of_a_call_are_one_tag_and_the_values_that_it_names() {
    let (row, time) = (Some(ValueId(80)), Some(ValueId(81)));
    let forms = [
        (None, None, &[0][..]),
        (row, None, &[1, 80]),
        (None, time, &[2, 81]),
        (row, time, &[3, 80, 81]),
    ];
    for (owner, at, options) in forms {
        let mut plan = generated_plan(0).executable;
        plan.functions[0].body.instructions.push(Instruction {
            result: Some(TypeId(0)),
            operation: Operation::Issue {
                rule: RuleId(77),
                event: ValueId(78),
                key: ValueId(79),
                options: IssueOptions { owner, at },
            },
        });
        let mut bytes = encode_executable(&plan).unwrap();
        assert_eq!(decode_executable(&bytes).unwrap(), plan);
        let call = [109, 77, 78, 79];
        let start = bytes.windows(4).position(|part| part == call).unwrap() + 4;
        assert!(bytes[start..].starts_with(options), "{owner:?} {at:?}");
        bytes[start] = 4;
        assert_eq!(decode_executable(&bytes), Err(CodecError::UnknownTag(4)));
    }
}
