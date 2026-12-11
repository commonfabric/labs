use std::collections::BTreeMap;

use super::{
    Value,
    key::{Kind, encode},
    packed::Layout,
};
use commonfabric_core_oplib::text::Text;

#[test]
fn t_store_17_packed_codec_rejects_wrong_fields_and_corrupt_offsets() {
    let layout = Layout::new(
        7,
        BTreeMap::from([(9, Kind::Int), (12, Kind::Bool), (21, Kind::Text)]),
    );
    for value in [i64::MIN, -1, 0, 1, i64::MAX] {
        let fields = BTreeMap::from([(9, Value::Int(value)), (21, Value::text(&Text::from("x")))]);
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
            .encode(&BTreeMap::from([(10, Value::Bool(true))]), |_| None)
            .is_err()
    );
    assert!(
        layout
            .encode(&BTreeMap::from([(9, Value::Bool(true))]), |_| None)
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
    let layout = Layout::new(7, BTreeMap::from([(9, Kind::Compound)]));
    let fields = BTreeMap::from([(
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
            .encode(&BTreeMap::from([(9, Value::Unit)]), |_| None)
            .is_err()
    );
}

#[test]
fn packed_decimal_slots_round_trip_their_declared_scale() {
    let layout = Layout::new(7, BTreeMap::from([(9, Kind::Decimal(2))]));
    let fields = BTreeMap::from([(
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
                &BTreeMap::from([(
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
