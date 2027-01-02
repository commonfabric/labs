use std::collections::BTreeMap;

use commonfabric_core_ir::plan::PlanTable;
use commonfabric_core_oplib::text::Text;

use super::{
    BlobRef, Upload, Value,
    key::{Kind, encode},
    packed::Layout,
};

/// CLIENT-46: an outcome has the same layout with and without places.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[test]
fn the_log_keeps_the_place_of_a_row_in_the_number_of_its_ordinal() {
    use super::{outcome::Minted, projection::Place};
    let place = Some(Place::new([0x11; 32]));
    let row = |ordinal, place| Minted {
        site: [1; 32],
        ordinal,
        place,
        id: [2; 32],
    };
    for (ordinal, place, number, read) in [
        (5, None, 5, None),
        (5, place, 0x9111_1111_1100_0005_u64, place),
        // The number has no room for a place beside this ordinal.
        (1 << 24, place, 1 << 24, None),
    ] {
        let bytes = rmp_serde::to_vec(&row(ordinal, place)).unwrap();
        let plain = rmp_serde::to_vec(&([1u8; 32], number, [2u8; 32])).unwrap();
        assert_eq!(bytes, plain);
        let decoded: Minted = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded, row(ordinal, read));
        let report = serde_json::to_value(row(ordinal, place)).unwrap();
        assert_eq!(report["ordinal"], ordinal);
        assert!(report.get("place").is_none());
    }
}

#[test]
fn t_store_17_packed_codec_rejects_wrong_fields_and_corrupt_offsets() {
    let layout = Layout::new(
        7,
        PlanTable::from([(9, Kind::Int), (12, Kind::Bool), (21, Kind::Text)]),
    );
    for value in [i64::MIN, -1, 0, 1, i64::MAX] {
        let fields = PlanTable::from([(9, Value::Int(value)), (21, Value::text(&Text::from("x")))]);
        let payload = layout.encode(&fields, |_| None).unwrap();
        assert_eq!(payload[4], 0b101);
        assert_eq!(layout.decode(&payload, |_| None).unwrap(), fields);
        for i in 0..payload.len() {
            assert!(
                layout.decode(&payload[..i], |_| None).is_err(),
                "truncated at {i}"
            );
        }
        let mut corrupt = payload.clone();
        corrupt[4] |= 0b1000;
        let error = layout.decode(&corrupt, |_| None).unwrap_err();
        assert_eq!((error.check, error.offset), ("presence bitmap padding", 4));
    }
    assert!(
        layout
            .encode(&PlanTable::from([(10, Value::Bool(true))]), |_| None)
            .is_err()
    );
    assert!(
        layout
            .encode(&PlanTable::from([(9, Value::Bool(true))]), |_| None)
            .is_err()
    );
}

#[test]
fn core_91_keys_preserve_scalar_order_and_use_one_absence_marker() {
    let strings =
        ["", "a", "a\0", "b", "\u{e000}", "\u{10000}"].map(|text| Value::text(&Text::from(text)));
    let numbers = [f64::NEG_INFINITY, -1.0, -0.0, 1.0, f64::INFINITY, f64::NAN].map(Value::number);
    for (kind, values) in [
        (Kind::Text, strings.as_slice()),
        (Kind::Number, numbers.as_slice()),
        (Kind::Bool, &[Value::Bool(false), Value::Bool(true)]),
        (Kind::Ref, &[Value::Ref([0; 32]), Value::Ref([255; 32])]),
    ] {
        let asc = values
            .iter()
            .map(|value| encode(kind, Some(value), false).unwrap())
            .collect::<Vec<_>>();
        let desc = values
            .iter()
            .map(|value| encode(kind, Some(value), true).unwrap())
            .collect::<Vec<_>>();
        assert!(asc.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(desc.windows(2).all(|pair| pair[0] > pair[1]));
        let absent = encode(kind, None, false).unwrap();
        assert_eq!(absent, encode(kind, None, true).unwrap());
        assert!(asc.iter().chain(&desc).all(|present| present < &absent));
    }
    for descending in [false, true] {
        assert_eq!(
            encode(Kind::Number, Some(&Value::number(-0.0)), descending).unwrap(),
            encode(Kind::Number, Some(&Value::number(0.0)), descending).unwrap()
        );
    }
}

#[test]
fn compound_values_use_an_explicit_absence_tag_and_reject_messagepack_nil() {
    let layout = Layout::new(7, PlanTable::from([(9, Kind::Compound)]));
    let fields = PlanTable::from([(
        9,
        Value::Array(vec![None, Some(Value::Unit), Some(Value::Union(1, None))]),
    )]);
    let payload = layout.encode(&fields, |_| None).unwrap();
    assert_eq!(layout.decode(&payload, |_| None).unwrap(), fields);

    let implicit_array = rmp_serde::to_vec(&BTreeMap::from([("Array", [None::<Value>])])).unwrap();
    let implicit_union =
        rmp_serde::to_vec(&BTreeMap::from([("Union", (1, None::<Value>))])).unwrap();
    let nil_unit = rmp_serde::to_vec(&BTreeMap::from([("Unit", ())])).unwrap();
    let nil_in_record = rmp_serde::to_vec(&BTreeMap::from([(
        "Record",
        BTreeMap::from([(1, BTreeMap::from([("Unit", ())]))]),
    )]))
    .unwrap();
    for bytes in [
        vec![0xc0],
        implicit_array,
        implicit_union,
        nil_unit,
        nil_in_record,
    ] {
        assert!(Kind::Compound.load(&bytes).is_err());
        let external = layout.encode(&fields, |_| Some([0; 32])).unwrap();
        assert!(layout.decode(&external, |_| Some(bytes.clone())).is_err());
    }
    assert!(
        layout
            .encode(&PlanTable::from([(9, Value::Unit)]), |_| None)
            .is_err()
    );
}

#[test]
fn packed_decimal_slots_round_trip_their_declared_scale() {
    let layout = Layout::new(7, PlanTable::from([(9, Kind::Decimal(2))]));
    let fields = PlanTable::from([(
        9,
        Value::Decimal {
            coefficient: -123,
            scale: 2,
        },
    )]);
    let payload = layout.encode(&fields, |_| None).unwrap();
    assert_eq!(layout.decode(&payload, |_| None).unwrap(), fields);
    assert!(
        layout
            .encode(
                &PlanTable::from([(
                    9,
                    Value::Decimal {
                        coefficient: -123,
                        scale: 3
                    }
                )]),
                |_| None,
            )
            .is_err()
    );
}

#[test]
fn compound_keys_rows_and_external_values_match_the_serde_wire_format() {
    let mut elements = vec![
        None,
        Some(Value::Unit),
        Some(Value::Bool(true)),
        Some(Value::number(-0.0)),
        Some(Value::number(f64::NAN)),
        Some(Value::number(f64::NEG_INFINITY)),
        Some(Value::Decimal {
            coefficient: i64::MIN,
            scale: u32::MAX,
        }),
        Some(Value::text(&Text::from("a\0𐀀"))),
        Some(Value::Text(vec![0xed, 0xa0, 0x80])),
        Some(Value::Bytes(vec![0xff; 256])),
        Some(Value::Opaque(vec![0, 128])),
        Some(Value::Ref(std::array::from_fn(|i| (i * 8) as u8))),
        Some(Value::Enum(u32::MAX)),
        Some(Value::Union(128, None)),
        Some(Value::Union(1, Some(Box::new(Value::Unit)))),
        Some(Value::Vector(vec![
            0,
            (-0.0_f32).to_bits(),
            f32::MAX.to_bits(),
        ])),
    ];
    for n in [
        i64::MIN,
        -2147483649,
        -32769,
        -32768,
        -129,
        -33,
        -32,
        0,
        127,
        128,
        255,
        256,
        65536,
        4294967296,
        i64::MAX,
    ] {
        elements.push(Some(Value::Int(n)));
    }
    let record = Value::Record(BTreeMap::from([
        (u32::MAX, Value::Array(elements)),
        (0, Value::Unit),
    ]));
    let bytes = rmp_serde::to_vec(&record).unwrap();
    assert_eq!(Kind::Compound.store(&record).unwrap(), bytes);
    assert_eq!(Kind::Compound.load(&bytes).unwrap(), record);
    for descending in [false, true] {
        let mut expected = vec![0];
        for &byte in &bytes {
            expected.extend(if descending { [0, !byte] } else { [1, byte] });
        }
        expected.push(u8::from(descending));
        assert_eq!(
            encode(Kind::Compound, Some(&record), descending).unwrap(),
            expected
        );
    }

    let layout = Layout::new(7, PlanTable::from([(9, Kind::Compound)]));
    let fields = PlanTable::from([(9, record)]);
    let mut expected = vec![7, 0, 0, 0, 1];
    expected.extend((bytes.len() as u32).to_le_bytes());
    expected.extend(&bytes);
    assert_eq!(layout.encode(&fields, |_| None).unwrap(), expected);
    let external = layout
        .encode(&fields, |payload| {
            assert_eq!(payload, bytes);
            Some([42; 32])
        })
        .unwrap();
    assert_eq!(
        external,
        [&[7, 0, 0, 0, 1, 32, 0, 0, 128][..], &[42; 32]].concat()
    );
    assert_eq!(
        layout.decode(&external, |_| Some(bytes.clone())).unwrap(),
        fields
    );
}

#[test]
fn keys_of_a_nullable_number_compare_the_two_zeros_as_equal() {
    let nullable = |tag, value| Value::Union(tag, Some(Box::new(value)));
    let number = |number| nullable(1, Value::number(number));
    let null = nullable(0, Value::Unit);
    let [negative, zero, one, nan] = [-0.0, 0.0, 1.0, f64::NAN].map(number);
    for descending in [false, true] {
        let key = |value| encode(Kind::Compound, value, descending).unwrap();
        assert_eq!(key(Some(&negative)), key(Some(&zero)));
        let values = [None, Some(&null), Some(&zero), Some(&one), Some(&nan)];
        let keys = values.map(key);
        let distinct: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len());
    }
    // The column keeps the sign.
    let stored = Kind::Compound.store(&negative).unwrap();
    assert_eq!(Kind::Compound.load(&stored).unwrap(), negative);
    assert_ne!(stored, Kind::Compound.store(&zero).unwrap());
}

#[test]
fn compound_values_preserve_messagepack_length_boundaries() {
    for len in [0, 15, 16, 65536] {
        let value = Value::Record((0..len).map(|field| (field, Value::Unit)).collect());
        let bytes = rmp_serde::to_vec(&value).unwrap();
        assert_eq!(Kind::Compound.store(&value).unwrap(), bytes);
        assert_eq!(Kind::Compound.load(&bytes).unwrap(), value);
    }
    for len in [0, 15, 16, 255, 256, 65535, 65536] {
        let value = Value::Union(
            0,
            Some(Box::new(Value::Array(vec![
                Some(Value::Bytes(vec![0; len])),
                Some(Value::Vector(vec![1; len])),
            ]))),
        );
        let bytes = rmp_serde::to_vec(&value).unwrap();
        assert_eq!(Kind::Compound.store(&value).unwrap(), bytes);
        assert_eq!(Kind::Compound.load(&bytes).unwrap(), value);
    }
}

#[test]
fn compound_values_reject_truncation_noncanonical_encodings_and_invalid_children() {
    let mut bytes = rmp_serde::to_vec(&Value::Array(vec![
        Some(Value::Union(
            3,
            Some(Box::new(Value::Bytes(vec![0xff; 256]))),
        )),
        None,
    ]))
    .unwrap();
    for end in 0..bytes.len() {
        assert!(Kind::Compound.load(&bytes[..end]).is_err());
    }
    bytes.push(0);
    assert!(Kind::Compound.load(&bytes).is_err());

    for bytes in [
        &b"\x81\xa6Vector\x91\xcc\x01"[..],
        b"\x81\xa6Vector\xdd\xff\xff\xff\xff",
        b"\x81\xa6Record\x82\x02\xa4Unit\x01\xa4Unit",
        b"\x81\xa6Record\x82\x01\xa4Unit\x01\xa4Unit",
        b"\x81\xa5Union\x92\x01\x81\xa6Absent",
        b"\x81\xa5Array\x91\x81\xa7Present\x81\xa5Bytes\xc6\xff\xff\xff\xff",
    ] {
        assert!(Kind::Compound.load(bytes).is_err());
    }
    for invalid in [
        Value::Text(vec![0xff]),
        Value::Number(0x7ff0_0000_0000_0001),
        Value::Vector(vec![f32::INFINITY.to_bits()]),
        Value::Vector(vec![f32::NAN.to_bits()]),
    ] {
        let value = Value::Array(vec![Some(invalid)]);
        assert!(Kind::Compound.store(&value).is_err());
        assert!(
            Kind::Compound
                .load(&rmp_serde::to_vec(&value).unwrap())
                .is_err()
        );
    }
}

#[test]
fn compound_depth_counts_values_and_excludes_presence_tags() {
    let mut value = Value::Unit;
    for _ in 1..32 {
        value = Value::Union(1, Some(Box::new(value)));
    }
    let bytes = rmp_serde::to_vec(&value).unwrap();
    assert_eq!(Kind::Compound.store(&value).unwrap(), bytes);
    assert_eq!(Kind::Compound.load(&bytes).unwrap(), value);
    let deeper = Value::Array(vec![Some(value)]);
    assert!(Kind::Compound.store(&deeper).is_err());
    assert!(
        Kind::Compound
            .load(&rmp_serde::to_vec(&deeper).unwrap())
            .is_err()
    );
}

/// A server of the release before reads an outcome by the position of its parts.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[test]
fn the_log_keeps_no_notice_of_a_dropped_value() {
    use super::outcome::{Disposition, NotKept, Outcome};
    let mut outcome: Outcome = Outcome {
        event: Some(vec![1]),
        request: None,
        generation: 2,
        disposition: Disposition::PlanChanged,
        not_kept: vec![],
        observation: None,
    };
    let plain = rmp_serde::to_vec(&outcome).unwrap();
    outcome.not_kept = vec![NotKept::Named("note".into())];
    assert_eq!(rmp_serde::to_vec(&outcome).unwrap(), plain);
    let read = rmp_serde::from_slice::<Outcome>(&plain).unwrap();
    assert!(read.not_kept.is_empty());
}

#[test]
fn a_withheld_outcome_tells_only_that_the_event_has_one() {
    use super::outcome::{Disposition, NotKept, ObservationLabel, Outcome};
    let mut outcome: Outcome = Outcome {
        event: Some(vec![1]),
        request: Some(3),
        generation: 2,
        disposition: Disposition::PlanChanged,
        not_kept: vec![NotKept::Named("note".into())],
        observation: Some(Box::new(ObservationLabel {
            id: 4,
            label: commonfabric_core_kernel::Label::default(),
        })),
    };
    outcome.withhold();
    let told = Outcome {
        event: Some(vec![1]),
        request: Some(3),
        generation: 2,
        disposition: Disposition::Undisclosed,
        not_kept: vec![],
        observation: None,
    };
    assert_eq!(outcome, told);
}

#[test]
fn an_upload_keeps_its_stored_form_and_a_picture_from_an_address_adds_one_item() {
    let file = |from_address| {
        Value::Blob(Box::new(BlobRef {
            space: [1; 32],
            hash: [2; 32],
            media_type: "image/png".into(),
            size: 3,
            upload: Some(Box::new(Upload {
                id: [4; 32],
                received_at: 5,
                from_address,
            })),
        }))
    };
    let [upload, picture] = [false, true].map(|from_address| {
        let value = file(from_address);
        let bytes = rmp_serde::to_vec(&value).unwrap();
        assert_eq!(Kind::Compound.store(&value).unwrap(), bytes);
        assert_eq!(Kind::Compound.load(&bytes).unwrap(), value);
        assert_eq!(rmp_serde::from_slice::<Value>(&bytes).unwrap(), value);
        bytes
    });
    // The last items are the list of the evidence, its identifier and its time.
    let evidence = upload.len() - (1 + 3 + 32 + 1);
    assert_eq!(upload[evidence], 0x92);
    assert_eq!(picture[evidence], 0x93);
    assert_eq!(upload[evidence + 1..], picture[evidence + 1..upload.len()]);
    assert_eq!(picture[upload.len()..], [0xc3]);
}
