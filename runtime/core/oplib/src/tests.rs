mod portable;

use std::{cmp::Ordering, collections::BTreeSet};

use serde_json::{Value, json};

use super::{
    Fault, Fuel,
    numeric::{self, Arithmetic, Predicate, Relation, Unary},
    text::Text,
};

#[test]
fn only_a_text_without_the_spaces_around_it_keeps_its_writer() {
    use crate::profile::{BootstrapLibraryOp, OPERATIONS};
    let keeping: Vec<_> = OPERATIONS
        .iter()
        .map(|operation| operation.id)
        .filter(|id| BootstrapLibraryOp::keeps_writer(*id as u32))
        .collect();
    assert_eq!(
        keeping,
        [
            BootstrapLibraryOp::StringTrim,
            BootstrapLibraryOp::StringTrimStart,
            BootstrapLibraryOp::StringTrimEnd,
        ]
    );
}

pub(crate) fn cases(data: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(data).unwrap()["cases"]
        .as_array()
        .unwrap()
        .clone()
}

pub(crate) fn text(input: &Value) -> Text {
    if let Some(input) = input.as_str() {
        Text::from(input)
    } else {
        let units: Vec<u16> = serde_json::from_value(input["utf16"].clone()).unwrap();
        Text::from_utf16(&units)
    }
}

fn text_out(value: Text) -> Value {
    let units = value.to_utf16();
    match String::from_utf16(&units) {
        Ok(value) => json!(value),
        Err(_) => json!({"utf16":units}),
    }
}

fn undefined() -> Value {
    json!({"kind":"undefined"})
}

fn number(input: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(input["f64"].as_str().unwrap(), 16).unwrap())
}

fn number_out(value: f64) -> Value {
    json!({"f64":format!("{:016x}",value.to_bits())})
}

fn bigint(input: &Value) -> i64 {
    input["bigint"].as_str().unwrap().parse().unwrap()
}

fn fault(error: Fault) -> Value {
    json!({"fault": match error {
        Fault::Range => "RangeError",
        Fault::Syntax => "SyntaxError",
        Fault::Fuel => panic!("fixture consumed its entire fuel"),
    }})
}

fn arithmetic(name: &str) -> Option<Arithmetic> {
    Some(match name {
        "+" => Arithmetic::Add,
        "-" => Arithmetic::Subtract,
        "*" => Arithmetic::Multiply,
        "/" => Arithmetic::Divide,
        "%" => Arithmetic::Remainder,
        _ => return None,
    })
}

fn relation(name: &str) -> Option<Relation> {
    Some(match name {
        "===" => Relation::Equal,
        "!==" => Relation::NotEqual,
        "<" => Relation::Less,
        "<=" => Relation::LessEqual,
        ">" => Relation::Greater,
        ">=" => Relation::GreaterEqual,
        _ => return None,
    })
}

fn unary(name: &str) -> Option<Unary> {
    Some(match name {
        "unaryMinus" => Unary::Negate,
        "abs" => Unary::Abs,
        "ceil" => Unary::Ceil,
        "floor" => Unary::Floor,
        "round" => Unary::Round,
        "trunc" => Unary::Trunc,
        "sign" => Unary::Sign,
        "sqrt" => Unary::Sqrt,
        _ => return None,
    })
}

#[test]
fn bounded_integers_match_every_bigint_vector() {
    let vectors = cases(include_str!("../vectors/bigint.json"));
    assert_eq!(vectors.len(), 72);
    for case in vectors {
        let name = case["operation"].as_str().unwrap();
        let input = &case["inputs"];
        let mut fuel = Fuel::new(10_000);
        let output = if let Some(op) = arithmetic(name) {
            op.integer(bigint(&input[0]), bigint(&input[1]), &mut fuel)
                .map(|n| json!({"bigint":n.to_string()}))
                .unwrap_or_else(fault)
        } else if let Some(op) = relation(name) {
            json!(
                op.integer(bigint(&input[0]), bigint(&input[1]), &mut fuel)
                    .unwrap()
            )
        } else {
            match name {
                "BigInt(x)" => numeric::parse_integer(input[0].as_str().unwrap(), &mut fuel)
                    .map(|n| json!({"bigint":n.to_string()}))
                    .unwrap_or_else(fault),
                "BigInt(scalar)" => {
                    numeric::integer_from_scalar(&portable::scalar(&input[0]), &mut fuel)
                        .map(|n| json!({"bigint":n.to_string()}))
                        .unwrap_or_else(fault)
                }
                "BigInt(number)" => numeric::integer_from_number(number(&input[0]), &mut fuel)
                    .map(|n| json!({"bigint":n.to_string()}))
                    .unwrap_or_else(fault),
                "**" | "<<" | ">>" => {
                    let (left, right) = (bigint(&input[0]), bigint(&input[1]));
                    let result = if name == "**" {
                        numeric::integer_power(left, right, &mut fuel)
                    } else {
                        numeric::integer_shift(left, right, name == "<<", &mut fuel)
                    };
                    result
                        .map(|n| json!({"bigint":n.to_string()}))
                        .unwrap_or_else(fault)
                }
                "String" => json!(numeric::format_integer(bigint(&input[0]), &mut fuel).unwrap()),
                "asIntN" => {
                    assert_eq!(number(&input[0]), 64.0);
                    let n = numeric::as_int64(bigint(&input[1]), &mut fuel).unwrap();
                    json!({"bigint":n.to_string()})
                }
                _ => panic!("missing bigint operation {name}"),
            }
        };
        assert_eq!(output, case["output"], "{name} {input}");
        assert!(fuel.remaining() < 10_000);
    }
}

#[test]
fn binary64_subset_matches_number_and_math_vectors() {
    let mut count = 0;
    for data in [
        include_str!("../vectors/number.json"),
        include_str!("../vectors/math.json"),
    ] {
        for case in cases(data) {
            let name = case["operation"].as_str().unwrap();
            let input = &case["inputs"];
            let mut fuel = Fuel::new(10_000);
            let output = if let Some(op) = arithmetic(name) {
                number_out(
                    op.number(number(&input[0]), number(&input[1]), &mut fuel)
                        .unwrap(),
                )
            } else if let Some(op) = relation(name) {
                json!(
                    op.number(number(&input[0]), number(&input[1]), &mut fuel)
                        .unwrap()
                )
            } else if let Some(op) = unary(name) {
                number_out(op.apply(number(&input[0]), &mut fuel).unwrap())
            } else if matches!(name, "min" | "max") {
                let args: Vec<_> = input.as_array().unwrap().iter().map(number).collect();
                number_out(numeric::extremum(&args, name == "max", &mut fuel).unwrap())
            } else if name == "Number(scalar)" {
                numeric::number_from_scalar(&portable::scalar(&input[0]), &mut fuel)
                    .map(number_out)
                    .unwrap_or_else(fault)
            } else if name == "Number(x)" {
                if input[0].get("f64").is_some() {
                    number_out(numeric::number_from_number(number(&input[0]), &mut fuel).unwrap())
                } else {
                    number_out(numeric::number_from_text(&text(&input[0]), &mut fuel).unwrap())
                }
            } else if name == "parseFloat" {
                number_out(numeric::parse_float(&text(&input[0]), &mut fuel).unwrap())
            } else if name == "parseInt" {
                number_out(
                    numeric::parse_int(&text(&input[0]), number(&input[1]), &mut fuel).unwrap(),
                )
            } else if name == "String" || name == "toString" && input[1].is_null() {
                text_out(numeric::to_decimal(number(&input[0]), &mut fuel).unwrap())
            } else if name == "toString" {
                text_out(
                    numeric::to_radix(number(&input[0]), number(&input[1]), &mut fuel)
                        .unwrap()
                        .unwrap(),
                )
            } else if name == "toFixed" {
                numeric::to_fixed(number(&input[0]), number(&input[1]), &mut fuel)
                    .map(text_out)
                    .unwrap_or_else(fault)
            } else if matches!(name, "exp" | "log" | "log2" | "log10") {
                let operation = match name {
                    "exp" => numeric::Approximation::Exp,
                    "log" => numeric::Approximation::Log,
                    "log2" => numeric::Approximation::Log2,
                    _ => numeric::Approximation::Log10,
                };
                number_out(operation.apply(number(&input[0]), &mut fuel).unwrap())
            } else if matches!(name, "**" | "pow") {
                number_out(numeric::power(number(&input[0]), number(&input[1]), &mut fuel).unwrap())
            } else if name == "hypot" {
                let args: Vec<_> = input.as_array().unwrap().iter().map(number).collect();
                number_out(numeric::hypot(&args, &mut fuel).unwrap())
            } else {
                let predicate = match name {
                    "isFinite" => Predicate::Finite,
                    "isInteger" => Predicate::Integer,
                    "isNaN" => Predicate::Nan,
                    "isSafeInteger" => Predicate::SafeInteger,
                    _ => panic!("unexpected binary64 operation {name}"),
                };
                json!(predicate.test(number(&input[0]), &mut fuel).unwrap())
            };
            assert_eq!(output, case["output"], "{name} {input}");
            assert!(fuel.remaining() < 10_000);
            count += 1;
        }
    }
    assert_eq!(count, 297);
}

#[test]
fn text_operations_match_code_unit_and_code_point_vectors() {
    let mut count = 0;
    for case in cases(include_str!("../vectors/string.json")) {
        let name = case["operation"].as_str().unwrap();
        let input = &case["inputs"];
        let value = text(&input[0]);
        let numeric = |position| number(&input[position]);
        let mut fuel = Fuel::new(10_000);
        let output = match name {
            "length" => number_out(value.length(&mut fuel).unwrap() as f64),
            "index" => value
                .index(numeric(1), &mut fuel)
                .unwrap()
                .map_or_else(undefined, text_out),
            "at" => value
                .at(numeric(1), &mut fuel)
                .unwrap()
                .map_or_else(undefined, text_out),
            "charAt" => text_out(value.char_at(numeric(1), &mut fuel).unwrap()),
            "charCodeAt" => number_out(
                value
                    .char_code_at(numeric(1), &mut fuel)
                    .unwrap()
                    .map_or(f64::NAN, f64::from),
            ),
            "codePointAt" => value
                .code_point_at(numeric(1), &mut fuel)
                .unwrap()
                .map_or_else(undefined, |point| number_out(f64::from(point))),
            "slice" => text_out(
                value
                    .slice(numeric(1), Some(numeric(2)), &mut fuel)
                    .unwrap(),
            ),
            "substring" => text_out(
                value
                    .substring(numeric(1), Some(numeric(2)), &mut fuel)
                    .unwrap(),
            ),
            "code-point iteration" => Value::Array(
                value
                    .characters(&mut fuel)
                    .unwrap()
                    .into_iter()
                    .map(text_out)
                    .collect(),
            ),
            "trim" | "trimStart" | "trimEnd" => text_out(
                value
                    .trim(name != "trimEnd", name != "trimStart", &mut fuel)
                    .unwrap(),
            ),
            "concat" | "+" | "template literal" => {
                text_out(value.concat(&text(&input[1]), &mut fuel).unwrap())
            }
            "repeat" => value
                .repeat(numeric(1), &mut fuel)
                .map(text_out)
                .unwrap_or_else(fault),
            "compare" | "<" | ">" => {
                let ordering = value.compare(&text(&input[1]), &mut fuel).unwrap();
                match name {
                    "<" => json!(ordering == Ordering::Less),
                    ">" => json!(ordering == Ordering::Greater),
                    _ => number_out(match ordering {
                        Ordering::Less => -1.0,
                        Ordering::Equal => 0.0,
                        Ordering::Greater => 1.0,
                    }),
                }
            }
            "indexOf" | "lastIndexOf" | "includes" | "startsWith" | "endsWith" => {
                let needle = text(&input[1]);
                match name {
                    "indexOf" => number_out(
                        value
                            .index_of(&needle, 0.0, &mut fuel)
                            .unwrap()
                            .map_or(-1.0, |i| i as f64),
                    ),
                    "lastIndexOf" => number_out(
                        value
                            .last_index_of(&needle, None, &mut fuel)
                            .unwrap()
                            .map_or(-1.0, |i| i as f64),
                    ),
                    "includes" => json!(value.index_of(&needle, 0.0, &mut fuel).unwrap().is_some()),
                    "startsWith" => json!(value.starts_with(&needle, 0.0, &mut fuel).unwrap()),
                    _ => json!(value.ends_with(&needle, None, &mut fuel).unwrap()),
                }
            }
            "padStart" | "padEnd" => text_out(
                value
                    .pad(
                        numeric(1),
                        Some(&text(&input[2])),
                        name == "padStart",
                        &mut fuel,
                    )
                    .unwrap(),
            ),
            "split" => Value::Array(
                value
                    .split(Some(&text(&input[1])), None, &mut fuel)
                    .unwrap()
                    .into_iter()
                    .map(text_out)
                    .collect(),
            ),
            "replace" | "replaceAll" => text_out(
                value
                    .replace(
                        &text(&input[1]),
                        &text(&input[2]),
                        name == "replaceAll",
                        &mut fuel,
                    )
                    .unwrap(),
            ),
            "toLowerCase" | "toUpperCase" => {
                text_out(value.case(name == "toUpperCase", &mut fuel).unwrap())
            }
            "replace callback" => text_out(
                value
                    .replace_with(
                        &text(&input[1]),
                        false,
                        &mut fuel,
                        |matched, index, _, fuel| {
                            fuel.charge(matched.len() as u64)?;
                            Ok(Text::from(
                                format!("${index}:{}", String::from_utf16(matched).unwrap())
                                    .as_str(),
                            ))
                        },
                    )
                    .unwrap(),
            ),
            "sort" => portable::sort_text(input, &mut fuel),
            #[cfg(feature = "text")]
            "normalize" => portable::normalize(input, &mut fuel),
            #[cfg(not(feature = "text"))]
            "normalize" => continue,
            _ => panic!("unexpected text operation {name}"),
        };
        assert_eq!(output, case["output"], "{name} {input}");
        assert!(fuel.remaining() < 10_000);
        count += 1;
    }
    assert_eq!(count, if cfg!(feature = "text") { 287 } else { 279 });
}

#[test]
fn storage_keys_sort_exactly_as_the_code_point_comparator() {
    let values = [
        Text::from(""),
        Text::from("ordinary ASCII"),
        Text::from_utf16(&[0xd800]),
        Text::from_utf16(&[0xdc00]),
        Text::from("\u{e000}"),
        Text::from("\u{ffff}"),
        Text::from("\u{10000}"),
        Text::from("\u{10ffff}"),
        Text::from_utf16(&[0x00ff, 0xd800, 0x0000]),
    ];
    let points = |value: &Text| {
        char::decode_utf16(value.to_utf16())
            .map(|point| {
                point.map_or_else(
                    |unpaired| u32::from(unpaired.unpaired_surrogate()),
                    u32::from,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut fuel = Fuel::new(10_000);
    for a in &values {
        for b in &values {
            let expected = points(a).cmp(&points(b));
            assert_eq!(a.compare(b, &mut fuel).unwrap(), expected);
            assert_eq!(a.index_key().cmp(b.index_key()), expected);
        }
    }
    let keys: BTreeSet<_> = values.iter().map(Text::index_key).collect();
    let indexed: Vec<_> = keys
        .into_iter()
        .map(|key| Text::from_index_key(key).unwrap())
        .collect();
    let mut expected = values.to_vec();
    expected.sort_by_key(points);
    assert_eq!(indexed, expected);
    let mut utf16_mutant = values.to_vec();
    utf16_mutant.sort_by_key(Text::to_utf16);
    assert_ne!(indexed, utf16_mutant);
    let high = Text::from_utf16(&[0xd800]);
    let low = Text::from_utf16(&[0xdc00]);
    assert_eq!(
        high.concat(&low, &mut fuel).unwrap(),
        Text::from("\u{10000}")
    );
}

#[test]
fn charges_numeric_operands_and_rejects_excessive_expansion_before_work() {
    assert_eq!(
        Unary::Negate
            .apply(f64::from_bits(0xfff8_0000_0000_0001), &mut Fuel::new(8))
            .unwrap()
            .to_bits(),
        0x7ff8_0000_0000_0000,
    );
    let mut tiny = Fuel::new(15);
    assert_eq!(Arithmetic::Add.integer(2, 3, &mut tiny), Err(Fault::Fuel));
    assert_eq!(tiny.remaining(), 0);
    let mut enough = Fuel::new(16);
    assert_eq!(Arithmetic::Add.integer(2, 3, &mut enough), Ok(5));
    assert_eq!(enough.remaining(), 0);
    let text = Text::from("word");
    let mut tiny = Fuel::new(100);
    assert_eq!(text.repeat(25.0, &mut tiny), Err(Fault::Fuel));
    assert_eq!(tiny.remaining(), 0);
    assert_eq!(
        text.repeat(1e12, &mut Fuel::new(u64::MAX)),
        Err(Fault::Range)
    );
    assert_eq!(
        Arithmetic::Remainder.integer(i64::MIN, -1, &mut Fuel::new(16)),
        Ok(0)
    );
    assert_eq!(
        Arithmetic::Divide.integer(i64::MIN, -1, &mut Fuel::new(16)),
        Err(Fault::Range)
    );
    assert_eq!(
        numeric::compare_number(-0.0, 0.0, &mut Fuel::new(16)),
        Ok(Ordering::Equal)
    );
    assert_eq!(
        numeric::compare_number(f64::NAN, f64::INFINITY, &mut Fuel::new(16)),
        Ok(Ordering::Greater)
    );
}

#[test]
fn searches_by_code_unit_and_respects_boundaries_for_overlapping_matches() {
    let mut fuel = Fuel::new(1_000);
    let repetitive = Text::from("aaaa");
    let needle = Text::from("aa");
    assert_eq!(repetitive.index_of(&needle, 1.0, &mut fuel), Ok(Some(1)));
    assert_eq!(
        repetitive.last_index_of(&needle, Some(f64::NAN), &mut fuel),
        Ok(Some(2))
    );
    assert_eq!(
        repetitive.last_index_of(&needle, Some(1.0), &mut fuel),
        Ok(Some(1))
    );
    assert_eq!(
        repetitive.index_of(&Text::from(""), 42.0, &mut fuel),
        Ok(Some(4))
    );
    // ECMAScript clamps negative lastIndexOf positions to zero.
    let letters = Text::from("abc");
    for position in [-1.0, -0.5, f64::NEG_INFINITY] {
        assert_eq!(
            letters.last_index_of(&Text::from("a"), Some(position), &mut fuel),
            Ok(Some(0))
        );
        assert_eq!(
            letters.last_index_of(&Text::from("b"), Some(position), &mut fuel),
            Ok(None)
        );
        assert_eq!(
            letters.last_index_of(&Text::from(""), Some(position), &mut fuel),
            Ok(Some(0))
        );
    }
    let paired = Text::from("\u{10000}");
    let unpaired = Text::from_utf16(&[0xdc00]);
    assert_eq!(paired.index_of(&unpaired, 0.0, &mut fuel), Ok(Some(1)));
    assert_eq!(paired.starts_with(&unpaired, 1.0, &mut fuel), Ok(true));
    assert_eq!(paired.ends_with(&unpaired, None, &mut fuel), Ok(true));
}

/// The results are those of a JavaScript engine for texts with accents, emoji
/// and joined emoji, also at positions inside an emoji.
#[test]
fn reads_by_position_match_javascript() {
    let texts = cases(include_str!("../vectors/position.json"));
    let fuel = &mut Fuel::new(u64::MAX);
    let mut count = 0;
    for case in &texts {
        let value = text(&case["inputs"][0]);
        for read in case["output"].as_array().unwrap() {
            let read = read.as_array().unwrap();
            let part = || text(&read[1]);
            let at = |place: usize| number(&read[place]);
            let one = |found: Option<Text>| found.map_or_else(undefined, text_out);
            let place = |found: Option<usize>| number_out(found.map_or(-1.0, |at| at as f64));
            let found = match read[0].as_str().unwrap() {
                "index" => one(value.index(at(1), fuel).unwrap()),
                "at" => one(value.at(at(1), fuel).unwrap()),
                "charAt" => text_out(value.char_at(at(1), fuel).unwrap()),
                "charCodeAt" => {
                    let unit = value.char_code_at(at(1), fuel).unwrap();
                    number_out(unit.map_or(f64::NAN, f64::from))
                }
                "codePointAt" => {
                    let point = value.code_point_at(at(1), fuel).unwrap();
                    point.map_or_else(undefined, |point| number_out(point.into()))
                }
                "slice" => text_out(value.slice(at(1), Some(at(2)), fuel).unwrap()),
                "substring" => text_out(value.substring(at(1), Some(at(2)), fuel).unwrap()),
                "indexOf" => place(value.index_of(&part(), at(2), fuel).unwrap()),
                "lastIndexOf" => place(value.last_index_of(&part(), Some(at(2)), fuel).unwrap()),
                "startsWith" => json!(value.starts_with(&part(), at(2), fuel).unwrap()),
                "endsWith" => json!(value.ends_with(&part(), Some(at(2)), fuel).unwrap()),
                name => panic!("unexpected read {name}"),
            };
            assert_eq!(found, *read.last().unwrap(), "{read:?} of {value:?}");
            count += 1;
        }
    }
    assert_eq!(count, 4 * 10 * 11);
}

/// Texts of several blocks: ASCII, accents, pairs, and surrogates without a
/// partner, each also at the end of a block.
fn long_texts() -> Vec<Vec<u16>> {
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let mut texts = vec![
        Vec::new(),
        units("word"),
        units(&"0123456789".repeat(40)),
        units(&"año €uro ".repeat(40)),
        units(&"x\u{1f600}é".repeat(60)),
        [&[0xdc01, 0x61, 0xd801, 0x62, 0xd83d, 0xde00, 0xd800][..]; 40].concat(),
    ];
    for filler in 124..132 {
        let mut text = vec![0x61; filler];
        text.extend(units("\u{1f600}€é"));
        text.extend([0x62; 130]);
        text.extend(units("\u{1f600}"));
        texts.push(text);
    }
    texts
}

#[test]
fn a_read_by_position_equals_a_read_of_the_code_units() {
    let fuel = &mut Fuel::new(u64::MAX);
    for units in long_texts() {
        let text = Text::from_utf16(&units);
        let len = units.len();
        assert_eq!(text.length(fuel), Ok(len));
        assert_eq!(text.to_utf16(), units);
        assert_eq!(Text::from_index_key(text.index_key()), Ok(text.clone()));
        let one = |unit: Option<&u16>| unit.map(|&unit| Text::from_utf16(&[unit]));
        for at in 0..len + 2 {
            let (index, unit) = (at as f64, units.get(at));
            assert_eq!(text.index(index, fuel), Ok(one(unit)));
            assert_eq!(text.at(index, fuel), Ok(one(unit)));
            assert_eq!(text.char_code_at(index + 0.5, fuel), Ok(unit.copied()));
            assert_eq!(
                text.char_at(index, fuel),
                Ok(one(unit).unwrap_or("".into()))
            );
            let last = (1..=len).contains(&at).then(|| &units[len - at]);
            assert_eq!(
                text.at(-index, fuel),
                Ok(one(if at == 0 { units.first() } else { last }))
            );
            let point = units.get(at..).and_then(|rest| {
                let point = char::decode_utf16(rest.iter().copied()).next()?;
                Some(point.map_or_else(|unit| unit.unpaired_surrogate().into(), u32::from))
            });
            assert_eq!(text.code_point_at(index, fuel), Ok(point));
        }
        for from in (0..=len).step_by(3) {
            for to in [from, from + 1, from + 2, from + 5, from + 131, len] {
                let (start, end) = (from as f64, Some(to as f64));
                let part = Text::from_utf16(&units[from..to.clamp(from, len)]);
                assert_eq!(text.slice(start, end, fuel), Ok(part.clone()));
                assert_eq!(text.substring(to as f64, Some(start), fuel), Ok(part));
            }
            let end = Text::from_utf16(&units[len - from..]);
            if from != 0 {
                assert_eq!(text.slice(-(from as f64), None, fuel), Ok(end));
            }
        }
        for from in [-1.0, f64::NAN, 0.5, len as f64, f64::INFINITY] {
            assert_eq!(text.index(from, fuel), Ok(None));
        }
    }
}

#[test]
fn a_search_equals_a_search_of_the_code_units() {
    let fuel = &mut Fuel::new(u64::MAX);
    for units in long_texts() {
        let text = Text::from_utf16(&units);
        let len = units.len();
        let mut needles = vec![
            vec![],
            vec![0xde00],
            vec![0xd83d],
            vec![0x7a],
            vec![0x61; 90],
        ];
        for at in (0..len).step_by(37) {
            for size in [1, 2, 3, 140] {
                needles.push(units[at..len.min(at + size)].to_vec());
            }
        }
        for needle in needles {
            let part = Text::from_utf16(&needle);
            let matches = |at: usize| units[at..].starts_with(&needle);
            for from in (0..=len).step_by(11).chain([len, len + 9]) {
                let start = from.min(len);
                let position = from as f64;
                assert_eq!(
                    text.index_of(&part, position, fuel),
                    Ok((start..=len).find(|&at| matches(at)))
                );
                assert_eq!(
                    text.last_index_of(&part, Some(position), fuel),
                    Ok((0..=start).rev().find(|&at| matches(at)))
                );
                assert_eq!(text.starts_with(&part, position, fuel), Ok(matches(start)));
                assert_eq!(
                    text.ends_with(&part, Some(position), fuel),
                    Ok(units[..start].ends_with(&needle))
                );
            }
        }
    }
}

#[test]
fn a_join_equals_a_join_of_the_code_units() {
    let texts = long_texts();
    for left in &texts {
        for right in &texts {
            let parts = [left, right, left].map(|units| Text::from_utf16(units));
            assert_eq!(
                Text::join(&parts.each_ref(), &mut Fuel::new(1_000)),
                Ok(Text::from_utf16(&[&left[..], right, left].concat()))
            );
        }
    }
}

#[test]
fn a_text_operation_charges_for_the_part_that_it_reads() {
    let cost = |run: &dyn Fn(&mut Fuel)| {
        let mut fuel = Fuel::new(1 << 40);
        run(&mut fuel);
        let used = (1 << 40) - fuel.remaining();
        // The same work succeeds with exactly that fuel.
        run(&mut Fuel::new(used));
        used
    };
    let needle = Text::from("needle");
    for (letter, position) in [("a", 1), ("é", 4), ("\u{1f600}", 4)] {
        for size in [1_000, 100_000] {
            let text = Text::from(format!("{}needle", letter.repeat(size)).as_str());
            let len = text.units();
            let end = (len - 6) as f64;
            assert_eq!(cost(&|fuel| assert_eq!(text.length(fuel), Ok(len))), 1);
            for at in [0.0, end / 2.0, end] {
                assert_eq!(
                    cost(&|fuel| _ = text.index(at.floor(), fuel).unwrap()),
                    position
                );
                assert_eq!(
                    cost(&|fuel| _ = text.char_code_at(at, fuel).unwrap()),
                    position
                );
                assert_eq!(
                    cost(&|fuel| _ = text.slice(at, Some(at + 9.0), fuel).unwrap()),
                    position
                );
                assert_eq!(
                    cost(&|fuel| _ = text.starts_with(&needle, at, fuel).unwrap()),
                    position
                );
            }
            // A search pays for the distance to the match, in either direction.
            let near = |fuel: &mut Fuel| text.index_of(&needle, end - 2.0, fuel);
            assert_eq!(
                cost(&|fuel| assert_eq!(near(fuel), Ok(Some(len - 6)))),
                position + 1
            );
            let bytes = text.index_key().len() as u64;
            assert_eq!(
                cost(&|fuel| assert_eq!(text.index_of(&needle, 0.0, fuel), Ok(Some(len - 6)))),
                position + bytes / 8
            );
            assert_eq!(
                cost(&|fuel| assert_eq!(
                    text.last_index_of(&needle, None, fuel),
                    Ok(Some(len - 6))
                )),
                position
            );
            assert_eq!(
                text.index_of(
                    &Text::from("none"),
                    0.0,
                    &mut Fuel::new(position + bytes / 8 - 1)
                ),
                Err(Fault::Fuel)
            );
            assert_eq!(
                cost(&|fuel| _ = text.concat(&needle, fuel).unwrap()),
                1 + (bytes + 6) / 64
            );
            // A copy and a comparison pay for their own length.
            let body = bytes - 6;
            assert_eq!(
                cost(&|fuel| _ = text.slice(0.0, Some(end), fuel).unwrap()),
                position + body / 64
            );
            let whole = Text::from(letter.repeat(size).as_str());
            assert_eq!(
                cost(&|fuel| assert_eq!(text.starts_with(&whole, 0.0, fuel), Ok(true))),
                position + body / 64
            );
            assert_eq!(
                cost(&|fuel| assert_eq!(whole.index_of(&text, 0.0, fuel), Ok(None))),
                position + bytes / 8 + body / 8
            );
            // Backward, the distance counts from the end.
            let first = Text::from(format!("needle{}", letter.repeat(size)).as_str());
            let backward = |fuel: &mut Fuel| first.last_index_of(&needle, None, fuel);
            let distance = position + bytes / 8;
            assert_eq!(
                cost(&|fuel| assert_eq!(backward(fuel), Ok(Some(0)))),
                distance
            );
            assert_eq!(backward(&mut Fuel::new(distance - 1)), Err(Fault::Fuel));
            // Half of a pair can be anywhere, so the search reads the text.
            let half = Text::from_utf16(&[0xde01]);
            assert_eq!(
                cost(&|fuel| assert_eq!(text.index_of(&half, 0.0, fuel), Ok(None))),
                position + bytes
            );
        }
    }
    // A joined text has the limit of any value, and a longer one costs nothing
    // but its charge.
    let half = Text::from("é".repeat(crate::text::MAX_STRING_UNITS / 2).as_str());
    let fuel = &mut Fuel::new(1 << 20);
    assert!(
        Text::join(&[&half, &half], fuel)
            .unwrap()
            .fits_value_limit()
    );
    assert_eq!(
        Text::join(&[&half, &half, &needle], fuel),
        Err(Fault::Range)
    );
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn search_arithmetic_and_tokens_match_shared_reference_vectors() {
    use crate::{search, tokenize, vector};
    let vectors = cases(include_str!("../vectors/search.json"));
    assert_eq!(vectors.len(), 30);
    for case in vectors {
        let input = case["inputs"].as_array().unwrap();
        let operation = case["operation"].as_str().unwrap();
        let mut fuel = Fuel::new(1_000_000);
        fn as_vector(value: &Value, fuel: &mut Fuel) -> Option<vector::Vector> {
            let values = value.as_array()?.iter().map(number).collect::<Vec<_>>();
            Some(vector::Vector::new("numbers", &values, fuel).unwrap())
        }
        let actual = match operation {
            "tokenize" => {
                let encode_token = |token: tokenize::Token| {
                    json!({
                        "term": token.term,
                        "start": number_out(token.start as f64),
                        "end": number_out(token.end as f64),
                    })
                };
                if let Some(source) = input[0].as_str() {
                    let tokens = tokenize::utf8(source, &mut fuel).unwrap();
                    assert_eq!(
                        json!(tokens.into_iter().map(encode_token).collect::<Vec<_>>()),
                        case["output"],
                        "UTF-8 input {source:?}"
                    );
                }
                json!(
                    tokenize::tokenize(&text(&input[0]), &mut fuel)
                        .unwrap()
                        .into_iter()
                        .map(encode_token)
                        .collect::<Vec<_>>()
                )
            }
            "searchText" => {
                let records = input[0].as_array().unwrap();
                let rows = records
                    .iter()
                    .map(|row| row["fields"].as_array().unwrap().iter().map(text).collect())
                    .collect::<Vec<_>>();
                let query = text(&input[1]);
                let options = search::Options {
                    weights: input[2]["weights"]
                        .as_array()
                        .map(|weights| weights.iter().map(number).collect()),
                    any: input[2]["match"] == "any",
                    prefix: input[2]["prefix"] == true,
                };
                match search::search_text(&rows, &query, &options, &mut fuel) {
                    Ok(hits) => json!(
                        hits.into_iter()
                            .map(|hit| json!({
                                "row": records[hit.position]["id"],
                                "score": number_out(hit.score),
                                "spans": hit.spans.into_iter().map(|span| json!({
                                    "field": number_out(span.field as f64),
                                    "start": number_out(span.start as f64),
                                    "end": number_out(span.end as f64),
                                })).collect::<Vec<_>>(),
                            }))
                            .collect::<Vec<_>>()
                    ),
                    Err(error) => fault(error),
                }
            }
            "nearest" => {
                let target = as_vector(&input[1], &mut fuel);
                let metric = if input[2]["metric"] == "euclidean" {
                    vector::Metric::Euclidean
                } else {
                    vector::Metric::Cosine
                };
                let mut matches = Vec::new();
                if let Some(target) = target {
                    for (position, row) in input[0].as_array().unwrap().iter().enumerate() {
                        if let Some(values) = as_vector(row, &mut fuel)
                            && let Some(distance) =
                                vector::distance(&values, &target, metric, &mut fuel).unwrap()
                        {
                            matches.push((position, distance));
                        }
                    }
                }
                matches.sort_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap());
                json!(
                    matches
                        .into_iter()
                        .map(|(position, distance)| json!({
                            "row":number_out(position as f64), "distance":number_out(distance)
                        }))
                        .collect::<Vec<_>>()
                )
            }
            "toVector" => {
                let values = input[0]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(number)
                    .collect::<Vec<_>>();
                match vector::Vector::new("numbers", &values, &mut fuel) {
                    Ok(values) => json!(
                        values
                            .components()
                            .iter()
                            .map(|value| number_out(f64::from(*value)))
                            .collect::<Vec<_>>()
                    ),
                    Err(error) => fault(error),
                }
            }
            _ => panic!("unknown search fixture {operation}"),
        };
        assert_eq!(actual, case["output"], "{operation} with {input:?}");
    }
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn canonically_ordered_marks_cover_the_full_original_utf8_span() {
    let tokens = crate::tokenize::utf8("🧪ก\u{e49}\u{e38}ข", &mut Fuel::new(100)).unwrap();
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].term, "ก\u{e38}\u{e49}");
    assert_eq!((tokens[0].start, tokens[0].end), (2, 5));
    assert_eq!((tokens[0].start_byte, tokens[0].end_byte), (4, 13));
    assert_eq!(tokens[1].start_byte, 13);
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn search_reserves_fuel_for_the_count_matrix_before_scanning_fields() {
    use crate::search::{Options, search_text};

    const TERMS: u64 = 256;
    const FIELDS: u64 = 4096;
    let query: String = (0..TERMS)
        .map(|index| char::from_u32(0x4e00 + index as u32).unwrap())
        .collect();
    let query = Text::from(query.as_str());
    let rows = [vec![Text::from(""); FIELDS as usize]];
    // Each distinct Han token takes three bytes and compares with every
    // preceding term. The empty fields never enter the scoring pass.
    let before_counts = TERMS * 3 + TERMS + 3 * (TERMS * (TERMS - 1) / 2) + FIELDS + 1;
    let counts = TERMS * FIELDS;
    let search = |budget| search_text(&rows, &query, &Options::default(), &mut Fuel::new(budget));
    assert!(matches!(
        search(before_counts + counts - 1),
        Err(Fault::Fuel)
    ));
    assert!(
        search(before_counts + counts + FIELDS + TERMS)
            .unwrap()
            .is_empty()
    );
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn search_utf8_token_offsets_and_vector_types_are_distinct() {
    use crate::{tokenize, vector};
    let mut fuel = Fuel::new(1_000);
    let tokens = tokenize::utf8("🧪 Café '猫'", &mut fuel).unwrap();
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].term, "cafe");
    assert_eq!((tokens[0].start, tokens[0].end), (3, 7));
    assert_eq!((tokens[0].start_byte, tokens[0].end_byte), (5, 10));
    assert_eq!(tokens[1].term, "猫");
    let a = vector::Vector::new("public", &[1.0], &mut fuel).unwrap();
    let b = vector::Vector::new("private", &[1.0], &mut fuel).unwrap();
    assert_eq!(
        vector::distance(&a, &b, vector::Metric::Euclidean, &mut fuel),
        Ok(None)
    );
}

#[test]
fn empty_vectors_and_skipped_distances_consume_fuel() {
    use crate::vector::{Metric, Prepared, Vector};

    assert!(matches!(
        Vector::new("public", &[], &mut Fuel::new(0)),
        Err(Fault::Fuel)
    ));
    let empty = Vector::new("public", &[], &mut Fuel::new(6)).unwrap();
    for metric in [Metric::Euclidean, Metric::Cosine] {
        assert!(matches!(
            Prepared::new(&empty, metric, &mut Fuel::new(0)),
            Err(Fault::Fuel)
        ));
        let prepared = Prepared::new(&empty, metric, &mut Fuel::new(1)).unwrap();
        assert_eq!(
            prepared.distance("public", [].into_iter(), &mut Fuel::new(0)),
            Err(Fault::Fuel),
        );
        assert_eq!(
            prepared.distance("another-source", [].into_iter(), &mut Fuel::new(0)),
            Err(Fault::Fuel),
        );
    }
}

#[test]
fn literal_string_transforms_preserve_units_and_bound_expansion() {
    let mut fuel = Fuel::new(1024);
    let astral = Text::from("🙂");
    assert_eq!(
        astral
            .split(Some(&Text::from("")), Some(1), &mut fuel)
            .unwrap(),
        vec![Text::from_utf16(&[0xd83d])],
    );
    assert_eq!(
        Text::from("aaaa")
            .split(Some(&Text::from("aa")), None, &mut fuel)
            .unwrap(),
        vec![Text::from(""); 3],
    );
    assert_eq!(
        Text::from("aba")
            .replace(
                &Text::from("b"),
                &Text::from("$$/$&/$`/$'/$1"),
                true,
                &mut fuel
            )
            .unwrap(),
        Text::from("a$/b/a/a/$1a"),
    );
    assert_eq!(
        Text::from("xy")
            .replace(&Text::from(""), &Text::from("-"), true, &mut fuel)
            .unwrap(),
        Text::from("-x-y-"),
    );
    assert_eq!(
        Text::from("").pad(f64::INFINITY, None, true, &mut fuel),
        Err(Fault::Range),
    );
    assert_eq!(
        Text::from("a".repeat(100).as_str()).replace(
            &Text::from("a"),
            &Text::from("$'"),
            true,
            &mut Fuel::new(250),
        ),
        Err(Fault::Fuel),
    );
}

#[test]
fn number_text_grammar_and_radix_rounding_match_binary64_boundaries() {
    let mut fuel = Fuel::new(200_000);
    let mut number =
        |input: &str| numeric::number_from_text(&Text::from(input), &mut fuel).unwrap();
    assert!(number("-0xF").is_nan());
    assert!(number("infinity").is_nan());
    assert!(number("1\u{0085}").is_nan());
    assert_eq!(
        number("\u{feff}-0e+10\u{2028}").to_bits(),
        (-0.0f64).to_bits()
    );
    assert_eq!(number("0x20000000000001"), 9_007_199_254_740_992.0);
    assert_eq!(number("0x20000000000003"), 9_007_199_254_740_996.0);
    // The largest finite magnitude consists of 53 ones followed by 971 zeros.
    assert_eq!(
        number(&format!(
            "0x{:x}{}",
            ((1u64 << 53) - 1) << 3,
            "0".repeat(242)
        )),
        f64::MAX
    );

    let mut float = |input: &str| numeric::parse_float(&Text::from(input), &mut fuel).unwrap();
    assert_eq!(float("1.25e+oops"), 1.25);
    assert_eq!(float("+Infinity?"), f64::INFINITY);
    assert!(float(".e1").is_nan());
    assert_eq!(float("-.0e99slash").to_bits(), (-0.0f64).to_bits());

    let mut int =
        |input: &str, radix| numeric::parse_int(&Text::from(input), radix, &mut fuel).unwrap();
    assert_eq!(int(" -0Xaf!", 4_294_967_296.0), -175.0);
    assert_eq!(int("0xbb", 8.0), 0.0);
    assert_eq!(int("z!", 36.9), 35.0);
    assert!(int("10", -1.0).is_nan());
    assert_eq!(int(&"f".repeat(257), 16.0), f64::INFINITY);
}

#[test]
fn unicode_case_preserves_lone_surrogates_and_context_sensitive_sigma() {
    let mut fuel = Fuel::new(1000);
    let text = Text::from_utf16(&[0x391, 0x3a3, 0xd800, 0x3a3, 0x301, 0x391]);
    let lower = text.case(false, &mut fuel).unwrap();
    assert_eq!(
        lower.to_utf16(),
        [0x3b1, 0x3c2, 0xd800, 0x3c3, 0x301, 0x3b1]
    );
    assert_eq!(
        Text::from("İßﬃ").case(true, &mut fuel).unwrap(),
        Text::from("İSSFFI"),
    );
    assert_eq!(
        Text::from("İ").case(false, &mut fuel).unwrap(),
        Text::from("i\u{307}"),
    );
}

#[test]
fn decimal_format_uses_even_shortest_ties_and_half_up_fixed_ties() {
    let mut fuel = Fuel::new(20_000);
    for (value, expected) in [
        (f64::from_bits(0xc2e7_31bc_dae9_d854), "-204019114397378.62"),
        (1e-6, "0.000001"),
        (1e-7, "1e-7"),
        (1e20, "100000000000000000000"),
        (1e21, "1e+21"),
        (f64::from_bits(1), "5e-324"),
        (f64::MAX, "1.7976931348623157e+308"),
    ] {
        assert_eq!(
            numeric::to_decimal(value, &mut fuel).unwrap(),
            Text::from(expected)
        );
    }
    for (value, digits, expected) in [
        (2.5, 0.0, "3"),
        (-2.5, 0.0, "-3"),
        (0.125, 2.0, "0.13"),
        (1.005, 2.0, "1.00"),
        (-f64::from_bits(1), 2.0, "-0.00"),
        (-0.0, 2.0, "0.00"),
        (1e21, 3.0, "1e+21"),
    ] {
        assert_eq!(
            numeric::to_fixed(value, digits, &mut fuel).unwrap(),
            Text::from(expected)
        );
    }
    assert_eq!(
        numeric::to_fixed(f64::NAN, 101.0, &mut fuel),
        Err(Fault::Range)
    );
    assert_eq!(
        numeric::to_fixed(0.125, 100.0, &mut fuel).unwrap(),
        Text::from(format!("0.125{}", "0".repeat(97)).as_str()),
    );
    assert_eq!(
        numeric::to_fixed(0.125, 100.0, &mut Fuel::new(16)),
        Err(Fault::Fuel)
    );
}

#[test]
fn radix_formatting_preserves_exact_power_of_two_digits_and_formats_other_bases() {
    let mut fuel = Fuel::new(10_000);
    assert_eq!(
        numeric::to_radix(0.1, 16.0, &mut fuel).unwrap(),
        Some(Text::from("0.1999999999999a"))
    );
    assert_eq!(
        numeric::to_radix(f64::MAX, 2.0, &mut fuel).unwrap(),
        Some(Text::from(
            format!("{}{}", "1".repeat(53), "0".repeat(971)).as_str()
        )),
    );
    assert_eq!(
        numeric::to_radix(f64::from_bits(1), 32.0, &mut fuel).unwrap(),
        Some(Text::from(format!("0.{}2", "0".repeat(214)).as_str())),
    );
    assert_eq!(
        numeric::to_radix(-35.0, 36.9, &mut fuel).unwrap(),
        Some(Text::from("-z"))
    );
    assert_eq!(
        numeric::to_radix(-0.0, 16.0, &mut fuel).unwrap(),
        Some(Text::from("0"))
    );
    assert_eq!(
        numeric::to_radix(1.25, 3.0, &mut fuel).unwrap(),
        Some(Text::from("1.020202020202020202020202020202021"))
    );
    assert_eq!(
        numeric::to_radix(2.0f64.powi(60), 3.0, &mut fuel).unwrap(),
        Some(Text::from("21200101122222021102111220121112210000"))
    );
    assert_eq!(
        numeric::to_radix(f64::NAN, 37.0, &mut fuel),
        Err(Fault::Range)
    );
    assert_eq!(
        numeric::to_radix(f64::from_bits(1), 2.0, &mut Fuel::new(100)),
        Err(Fault::Fuel)
    );
}

#[test]
fn software_math_pins_regular_results_and_ecmascript_exceptional_cases() {
    use numeric::Approximation;
    let mut fuel = Fuel::new(1024);
    let bits = |result: Result<f64, Fault>| result.unwrap().to_bits();
    assert_eq!(
        bits(Approximation::Exp.apply(1.0, &mut fuel)),
        0x4005_bf0a_8b14_576a
    );
    assert_eq!(
        bits(Approximation::Log.apply(2.0, &mut fuel)),
        0x3fe6_2e42_fefa_39ef
    );
    assert_eq!(
        bits(Approximation::Log10.apply(2.0, &mut fuel)),
        0x3fd3_4413_509f_79ff
    );
    assert_eq!(
        bits(Approximation::Log2.apply(f64::from_bits(1), &mut fuel)),
        (-1074.0f64).to_bits()
    );
    assert_eq!(
        bits(Approximation::Log.apply(-0.0, &mut fuel)),
        f64::NEG_INFINITY.to_bits()
    );
    assert_eq!(
        bits(numeric::power(2.0, 0.5, &mut fuel)),
        0x3ff6_a09e_667f_3bcd
    );
    for (arg, exponent) in [(1.0, f64::NAN), (-1.0, f64::NEG_INFINITY), (-2.0, 0.5)] {
        assert_eq!(
            bits(numeric::power(arg, exponent, &mut fuel)),
            0x7ff8_0000_0000_0000
        );
    }
    assert_eq!(
        bits(numeric::power(-0.0, 3.0, &mut fuel)),
        (-0.0f64).to_bits()
    );
    assert_eq!(numeric::hypot(&[-0.0, 3.0, 4.0], &mut fuel).unwrap(), 5.0);
    assert_eq!(
        numeric::hypot(&[1e300, 1e300], &mut fuel)
            .unwrap()
            .to_bits(),
        0x7e40_e4d5_0f99_b211
    );
    assert_eq!(numeric::hypot(&[], &mut fuel).unwrap().to_bits(), 0);
}
