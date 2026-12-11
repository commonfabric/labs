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
