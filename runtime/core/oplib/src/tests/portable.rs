//! Shared fixture replay for the portable operation entry points.

use super::{bigint, cases, fault, number, number_out, text, text_out, undefined};
use crate::{
    Fault, Fuel,
    collections::{self, Data, Error, Family, UNDEFINED},
    text::Text,
    value::ScalarValue,
};
use serde_json::{Value, json};

fn decode(value: &Value) -> Data {
    match value {
        Value::Null => Data::Null,
        Value::Bool(value) => Data::Scalar(ScalarValue::Bool(*value)),
        Value::String(_) => Data::text(value.as_str().unwrap()),
        Value::Array(items) => Data::Array(items.iter().map(decode).collect()),
        Value::Object(_) if value.get("f64").is_some() => Data::number(number(value)),
        Value::Object(_) if value.get("bigint").is_some() => {
            Data::Scalar(ScalarValue::Int(bigint(value)))
        }
        Value::Object(_) if value.get("utf16").is_some() => {
            Data::Scalar(ScalarValue::String(text(value).to_utf16()))
        }
        Value::Object(_) if *value == undefined() => UNDEFINED,
        Value::Object(_) if value.get("record").is_some() => Data::Record(
            value["record"]
                .as_array()
                .unwrap()
                .iter()
                .map(|field| (text(&field[0]).to_utf16(), decode(&field[1])))
                .collect(),
        ),
        Value::Object(fields) => Data::Record(
            fields
                .iter()
                .map(|(key, value)| (key.encode_utf16().collect(), decode(value)))
                .collect(),
        ),
        Value::Number(_) => panic!("fixture numbers must carry binary64 bits"),
    }
}

pub(super) fn scalar(value: &Value) -> ScalarValue {
    let Data::Scalar(scalar) = decode(value) else {
        panic!("fixture must be scalar");
    };
    scalar
}

fn encode(data: Data) -> Value {
    match data {
        Data::Null => Value::Null,
        Data::Bytes(_) => panic!("no fixture holds bytes"),
        UNDEFINED => undefined(),
        Data::Scalar(ScalarValue::Bool(value)) => json!(value),
        Data::Scalar(ScalarValue::Number(bits)) => number_out(f64::from_bits(bits)),
        Data::Scalar(ScalarValue::Int(integer)) => json!({ "bigint": integer.to_string() }),
        Data::Scalar(ScalarValue::String(units)) => text_out(Text::from_utf16(&units)),
        Data::Array(items) => Value::Array(items.into_iter().map(encode).collect()),
        Data::Record(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (String::from_utf16(&key).unwrap(), encode(value)))
                .collect(),
        ),
    }
}

fn outcome(result: Result<Data, Error>) -> Value {
    match result {
        Ok(data) => encode(data),
        Err(Error::Fault(failure)) => fault(failure),
        Err(other) => panic!("unexpected operation error: {other:?}"),
    }
}

fn run_callback(op: &str, mut args: Vec<Data>, fuel: &mut Fuel) -> Result<Data, Error> {
    if op == "for of" {
        args.push(Data::text("sum"));
        args.push(Data::number(0.0));
    }
    let Data::Scalar(ScalarValue::String(rule)) = args.remove(1) else {
        panic!("callback selector");
    };
    let rule = String::from_utf16(&rule).unwrap();
    let numeric = |value: &Data| match value {
        Data::Scalar(ScalarValue::Number(bits)) => f64::from_bits(*bits),
        _ => panic!("numeric callback input"),
    };
    let mut sum = 0.0;
    if matches!(op, "forEach" | "for of") {
        sum = numeric(&args.pop().unwrap());
    }
    let result = collections::run_array_with_callback(op, args, fuel, |params, fuel| {
        fuel.charge(8)?;
        let first = numeric(params[0]);
        Ok(match rule.as_str() {
            "even" => Data::Scalar(ScalarValue::Bool(first % 2.0 == 0.0)),
            "ascending numbers" => Data::number(first - numeric(params[1])),
            "times two" => Data::number(first * 2.0),
            "duplicate" => Data::Array(vec![Data::number(first), Data::number(first)]),
            "sum" if matches!(op, "forEach" | "for of") => {
                sum += first;
                UNDEFINED
            }
            "sum" => Data::number(first + numeric(params[1])),
            _ => panic!("unrecognized fixture callback {rule}"),
        })
    })?;
    Ok(if matches!(op, "forEach" | "for of") {
        Data::number(sum)
    } else {
        result
    })
}

#[test]
fn truth_operations_match_all_boolean_vectors() {
    let vectors = cases(include_str!("../../vectors/boolean.json"));
    assert_eq!(vectors.len(), 40);
    for case in vectors {
        let op = case["operation"].as_str().unwrap();
        let args: Vec<_> = case["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(decode)
            .collect();
        let run =
            |args, budget| collections::run(Family::Boolean, op, args, &mut Fuel::new(budget));
        assert_eq!(run(args.clone(), 0), Err(Error::Fault(Fault::Fuel)));
        assert_eq!(
            outcome(run(args, 1_000)),
            case["output"],
            "{op}: {}",
            case["inputs"]
        );
    }
}

#[test]
fn collection_membership_rejects_compound_keys() {
    for key in [Data::Record(vec![]), Data::Array(vec![])] {
        for (family, op) in [
            (Family::Map, "has"),
            (Family::Set, "has"),
            (Family::Array, "includes"),
        ] {
            assert_eq!(
                collections::run(
                    family,
                    op,
                    vec![Data::Array(vec![]), key.clone()],
                    &mut Fuel::new(100_000)
                ),
                Err(Error::InvalidOperands)
            );
        }
    }
}

#[test]
fn local_operations_match_reference_vectors() {
    let suites = [
        (Family::Array, include_str!("../../vectors/array.json")),
        (Family::Rows, include_str!("../../vectors/collection.json")),
        (Family::Json, include_str!("../../vectors/json.json")),
        (Family::Map, include_str!("../../vectors/map.json")),
        (Family::Record, include_str!("../../vectors/record.json")),
        (Family::Set, include_str!("../../vectors/set.json")),
    ];
    let mut count = 0;
    for (family, suite) in suites {
        for case in cases(suite) {
            let op = case["operation"].as_str().unwrap();
            let args: Vec<_> = case["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .map(decode)
                .collect();
            assert_eq!(
                collections::run(family, op, args.clone(), &mut Fuel::new(0)),
                Err(Error::Fault(Fault::Fuel))
            );
            let mut fuel = Fuel::new(1_000_000);
            let result = match (family, op) {
                (Family::Array, "Array.from") if args.len() == 1 => {
                    collections::run(family, op, args, &mut fuel)
                }
                (Family::Array, "sort default") => {
                    collections::run(family, "sort", args, &mut fuel)
                }
                (
                    Family::Array,
                    "find" | "findLast" | "findIndex" | "findLastIndex" | "some" | "every"
                    | "filter" | "map" | "flatMap" | "reduce" | "reduceRight" | "forEach" | "sort"
                    | "toSorted" | "Array.from" | "for of",
                ) => run_callback(op, args, &mut fuel),
                (Family::Json, "parse typed") => {
                    let units = text(&case["inputs"][0]).to_utf16();
                    collections::parse_json(&units, &mut fuel, |value, fuel| {
                        fuel.charge(1)?;
                        Ok(match args[1] {
                            Data::Scalar(ScalarValue::Bool(true)) => {
                                matches!(value, Data::Record(_))
                            }
                            _ => matches!(value, Data::Array(_)),
                        })
                    })
                }
                _ => collections::run(family, op, args, &mut fuel),
            };
            assert_eq!(outcome(result), case["output"], "{op}: {}", case["inputs"]);
            assert!(fuel.remaining() < 1_000_000);
            count += 1;
        }
    }
    assert_eq!(count, 150);
}

#[test]
fn time_zones_match_reference_vectors() {
    use crate::profile::{BootstrapLibraryOp as Op, operation};
    let mut count = 0;
    for case in cases(include_str!("../../vectors/time-zone.json")) {
        let id = match case["operation"].as_str().unwrap() {
            "name" => Op::TimeZoneName,
            "offset" => Op::TimeZoneOffset,
            "instant" => Op::TimeZoneInstant,
            other => panic!("unknown operation {other}"),
        };
        let args: Vec<_> = case["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(decode)
            .collect();
        let run = |fuel| {
            operation(id as u32)
                .unwrap()
                .run(args.clone(), None, &mut Fuel::new(fuel))
        };
        assert_eq!(run(500), Err(Error::Fault(Fault::Fuel)));
        assert_eq!(
            outcome(run(20_000)),
            case["output"],
            "{} {}",
            case["operation"],
            case["inputs"]
        );
        count += 1;
    }
    assert_eq!(count, 68);
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn nearest_rejects_null_keys_and_targets() {
    let vector = Data::Array(vec![Data::number(1.0)]);
    let run = |key, target| {
        collections::run_search(
            "nearest",
            vec![Data::Array(vec![key]), target, Data::Record(vec![])],
            &mut Fuel::new(1_000),
        )
    };
    assert_eq!(run(Data::Null, vector.clone()), Err(Error::InvalidOperands));
    assert_eq!(run(vector.clone(), Data::Null), Err(Error::InvalidOperands));
    assert_eq!(run(UNDEFINED, vector.clone()), Ok(Data::Array(vec![])));
    assert_eq!(run(vector, UNDEFINED), Ok(Data::Array(vec![])));
}

#[cfg(feature = "text")]
#[test]
fn regular_expressions_match_reference_vectors() {
    let vectors = cases(include_str!("../../vectors/regexp.json"));
    assert_eq!(vectors.len(), 107);
    for case in vectors {
        let op = case["operation"].as_str().unwrap();
        let inputs = case["inputs"].as_array().unwrap();
        let source = text(&inputs[0]).to_utf16();
        let flags = text(&inputs[1]).to_utf16();
        assert_eq!(collections::validate_regexp(&source, &flags), Ok(()));
        if op == "replacement callback" {
            let input = text(&inputs[2]).to_utf16();
            let mut fuel = Fuel::new(1_000_000);
            let result = collections::replace_regexp_with(
                &source,
                &flags,
                &input,
                true,
                &mut fuel,
                |entry, fuel| {
                    let (start, end) = entry.captures[0].unwrap();
                    assert_eq!(entry.names[0], Some("digit".encode_utf16().collect()));
                    assert_eq!(&input[start..end], entry.matched);
                    fuel.charge((end - start) as u64)?;
                    let digit = String::from_utf16(&input[start..end]).unwrap();
                    Ok(Text::from(format!("${}:{digit}", entry.index).as_str()))
                },
            )
            .unwrap();
            assert_eq!(text_out(result), case["output"]);
            continue;
        }
        let args: Vec<_> = inputs.iter().map(decode).collect();
        assert_eq!(
            collections::run_text(op, args.clone(), &mut Fuel::new(0)),
            Err(Error::Fault(Fault::Fuel))
        );
        let mut fuel = Fuel::new(1_000_000);
        assert_eq!(
            outcome(collections::run_text(op, args, &mut fuel)),
            case["output"],
            "{op}: {inputs:?}"
        );
        assert!(fuel.remaining() < 1_000_000);
    }
}

#[cfg(feature = "text")]
#[test]
fn regexp_match_all_faults_before_copying_an_oversized_result() {
    const FUEL: u64 = 1 << 26;
    let run = |pattern: &str, input: &str| {
        let args = vec![Data::text(pattern), Data::text("g"), Data::text(input)];
        let mut fuel = Fuel::new(FUEL);
        let found = collections::run_text("matchAll", args, &mut fuel);
        (found, FUEL - fuel.remaining())
    };
    // A result has at most as many matches as an array has elements.
    let (found, _) = run("a", &"a".repeat(collections::MAX_ELEMENTS));
    assert!(matches!(found, Ok(Data::Array(found)) if found.len() == collections::MAX_ELEMENTS));
    let (found, _) = run("a", &"a".repeat(collections::MAX_ELEMENTS + 1));
    assert_eq!(found, Err(Error::Fault(Fault::Range)));
    // Each group captures the whole word, and has a name, so it counts twice.
    let nested = |groups: usize| {
        (0..groups).fold("a+".to_owned(), |inner, group| {
            format!("(?<g{group}>{inner})")
        })
    };
    let word = format!("{} ", "a".repeat(1_000));
    let words = |count: usize| run(&nested(8), &word.repeat(count));
    let array = |found| match found {
        Ok(Data::Array(found)) => found,
        found => panic!("{found:?}"),
    };
    let bytes = array(words(1).0)[0].weight().unwrap();
    let most = (collections::MAX_VALUE_BYTES - 32) / bytes;
    let (fitting, copied) = words(most);
    assert_eq!(array(fitting).len(), most);
    let (oversized, refused) = words(most + 1);
    assert_eq!(oversized, Err(Error::Fault(Fault::Range)));
    // It searched one word more, and copied nothing of it.
    assert!(refused < copied + bytes as u64 / 2, "{refused} {copied}");
}

/// A mail reader looks for these in a long text. The cost for each code unit
/// does not grow with the text, and it is the same if nothing matches.
#[cfg(feature = "text")]
#[test]
fn regexp_costs_the_same_for_each_unit_of_a_long_text() {
    let mail = "Date: Tue, 12 May 2026 10:41:00 +0200\r\n\
                On 12 May 2026 at 10:41, Ada <ada@example.org> wrote:\r\n\
                > see https://example.org/a?b=1 for more\r\n";
    for (pattern, flags, matches) in [
        (r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+", "g", 1),
        (r"^([\w-]+):[ \t]*(.*)$", "gm", 1),
        (r"\b(\d{1,2}) (\w{3}) (\d{4})\b", "g", 2),
        (r"^On (.*) wrote:$", "gm", 1),
        (r#"https?://[^\s<>"]+"#, "g", 1),
        ("x{3,9}y", "g", 0),
        ("(?:a|ab|abc)*!", "g", 0),
    ] {
        let cost = |mails: usize| {
            let text = mail.repeat(mails);
            let args = vec![Data::text(pattern), Data::text(flags), Data::text(&text)];
            let mut fuel = Fuel::new(1 << 25);
            let found = collections::run_text("matchAll", args, &mut fuel).unwrap();
            let Data::Array(found) = found else {
                panic!("{found:?}")
            };
            assert_eq!(found.len(), matches * mails, "{pattern}");
            ((1 << 25) - fuel.remaining()) as f64 / text.len() as f64
        };
        let (short, long) = (cost(40), cost(2_000));
        assert!(long < short * 1.05, "{pattern}: {short} {long}");
        assert!(long < 13., "{pattern}: {long}");
    }
}

/// The worst text has a row of its own at each position, and each row costs
/// four for each of its 121 states.
#[cfg(feature = "text")]
#[test]
fn regexp_pays_for_each_different_row() {
    let mut state = 1_u32;
    let letters: String = (0..6_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if state & (1 << 16) == 0 { 'a' } else { 'b' }
        })
        .collect();
    let args = || {
        vec![
            Data::text("(?:a|b){40}a"),
            Data::text(""),
            Data::text(&letters),
        ]
    };
    let mut fuel = Fuel::new(1 << 22);
    collections::run_text("test", args(), &mut fuel).unwrap();
    let used = (1 << 22) - fuel.remaining();
    assert!(used > 4 * 121 * 6_000, "{used}");
    assert_eq!(
        collections::run_text("test", args(), &mut Fuel::new(1 << 20)),
        Err(Error::Fault(Fault::Fuel))
    );
}

#[cfg(feature = "text")]
#[test]
fn regexp_split_stops_when_a_capture_fills_the_limit() {
    let args = vec![
        Data::text("()"),
        Data::text(""),
        Data::text(&"a".repeat(collections::MAX_ELEMENTS)),
        Data::number(2.0),
    ];
    assert_eq!(
        collections::run_text("split", args, &mut Fuel::new(1_000_000)),
        Ok(Data::Array(vec![Data::text("a"), Data::text("")]))
    );
}

#[cfg(feature = "text")]
#[test]
fn regexp_groups_are_certain_when_every_match_has_them() {
    for (source, expected) in [
        ("a", ""),
        ("(a)", "1+"),
        ("(a)?", "1-"),
        ("(a)*(b)+", "1- 2+"),
        ("(a){0,3}(b){2}(c){0}", "1- 2+ 3-"),
        ("(a)|(b)", "1- 2-"),
        // Every alternative has a group of its own number.
        ("(?:(a)|(b))(c)", "1- 2- 3+"),
        ("((a)|b)", "1+ 2-"),
        ("((a)(b)?)?", "1- 2- 3-"),
        (r"(?<year>\d+)(?:-(?<month>\d+))?", "year+ month-"),
        ("^(?:(a))$", "1+"),
        ("(?:|(a))", "1-"),
        ("()", "1+"),
    ] {
        let units: Vec<_> = source.encode_utf16().collect();
        let groups: Vec<_> = collections::regexp_groups(&units, &[])
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(index, group)| {
                let name = group.name.map(|name| String::from_utf16(&name).unwrap());
                let mark = if group.certain { "+" } else { "-" };
                name.unwrap_or_else(|| (index + 1).to_string()) + mark
            })
            .collect();
        assert_eq!(groups.join(" "), expected, "{source}");
    }
    let broken: Vec<_> = "(a".encode_utf16().collect();
    assert_eq!(
        collections::regexp_groups(&broken, &[]).err(),
        Some(Fault::Syntax)
    );
}

#[cfg(feature = "text")]
#[test]
fn regular_expression_validation_rejects_unsupported_syntax() {
    for source in [
        r"(a)\1",
        r"(?<name>a)\k<name>",
        r"(?<=a)b",
        r"(?<!a)b",
        r"a(?=b)",
        r"a(?!b)",
        r"\p{Script=Greek}",
        r"[z-a]",
        r"a{3,2}",
        r"\u{110000}",
    ] {
        let source: Vec<_> = source.encode_utf16().collect();
        assert_eq!(
            collections::validate_regexp(&source, &[117]),
            Err(Fault::Syntax)
        );
    }
    for flags in ["gg", "y", "uv", "vu", "vv", "d"] {
        assert_eq!(
            collections::validate_regexp(&[97], &flags.encode_utf16().collect::<Vec<_>>()),
            Err(Fault::Syntax)
        );
    }
    let source: Vec<_> = "(?:a{64}){64}".encode_utf16().collect();
    assert_eq!(
        collections::validate_regexp(&source, &[]),
        Err(Fault::Range)
    );
}

#[test]
fn operations_refuse_to_examine_or_expand_values_with_insufficient_fuel() {
    let many = Text::from("1".repeat(100).as_str());
    assert_eq!(numeric_parse_with_fuel(&many, 99), Err(Fault::Fuel));
    let short = Text::from("1");
    assert!(numeric_parse_with_fuel(&short, 99).is_ok());
    let nested = Data::Array(vec![Data::text("x"); 256]);
    let args = vec![nested, Data::text("long output")];
    assert_eq!(
        collections::run(Family::Array, "fill", args.clone(), &mut Fuel::new(10_000)),
        Err(Error::Fault(Fault::Fuel))
    );
    assert!(collections::run(Family::Array, "fill", args, &mut Fuel::new(50_000)).is_ok());
    #[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
    {
        let rows = vec![vec![Text::from("match")]; 256];
        let query = Text::from("match");
        assert!(matches!(
            crate::search::search_text(&rows, &query, &Default::default(), &mut Fuel::new(100)),
            Err(Fault::Fuel)
        ));
    }
    let input: Vec<_> = "[0]".encode_utf16().collect();
    assert_eq!(
        collections::parse_json(&input, &mut Fuel::new(1), |_, _| panic!("ran validator")),
        Err(Error::Fault(Fault::Fuel))
    );
}

/// Gives numbers that look random and are the same in each run.
struct Pseudorandom(u64);

impl Pseudorandom {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        choices[self.below(choices.len())]
    }
}

fn append_json(random: &mut Pseudorandom, depth: usize, out: &mut String) {
    const STRINGS: &[&str] = &[
        r#""""#,
        r#""a""#,
        r#""b\u0061c""#,
        r#""10""#,
        r#""9""#,
        r#""01""#,
        r#""4294967295""#,
        r#""é✓🎈""#,
        r#""\n\t\b\f\r\"\\\/""#,
        r#""\u0001\u001f\u007f""#,
        r#""\ud83c\udf88""#,
        r#""\ud83c""#,
        r#""\udf88 \ud83c""#,
        r#""a rather long name for a field""#,
    ];
    const SCALARS: &[&str] = &[
        "null",
        "true",
        "false",
        "0",
        "-0",
        "1.0",
        "-12.50",
        "1e3",
        "1E+400",
        "-1e400",
        "1e-400",
        "0.1e1",
        "123456789012345678901",
        "5e-324",
    ];
    out.push_str(random.pick(&["", "", " ", "\n\t"]));
    match random.below(if depth < 5 { 6 } else { 2 }) {
        0 => out.push_str(random.pick(SCALARS)),
        1 => out.push_str(random.pick(STRINGS)),
        kind => {
            let (open, close) = if kind < 4 { ('[', ']') } else { ('{', '}') };
            out.push(open);
            for index in 0..random.below(6) {
                if index > 0 {
                    out.push(',');
                }
                if open == '{' {
                    out.push_str(random.pick(STRINGS));
                    out.push_str(random.pick(&[":", " : "]));
                }
                append_json(random, depth + 1, out);
            }
            out.push(close);
        }
    }
    out.push_str(random.pick(&["", "", "\r\n"]));
}

/// Names a whole document as text.
struct WholeText;

impl collections::Forms for WholeText {
    fn is_text(&self, _: u32) -> bool {
        true
    }
    fn element(&self, _: u32, _: usize) -> Option<u32> {
        None
    }
    fn field(&self, _: u32, _: &[u16], _: &mut Fuel) -> Result<Option<u32>, Error> {
        Ok(None)
    }
}

#[test]
fn json_read_as_text_has_one_form_for_each_value() {
    for (source, expected) in [
        (
            r#" { "b" : 2, "a" : 1, "10" : 3, "9" : 4, "01": 5 } "#,
            r#"{"9":4,"10":3,"01":5,"a":1,"b":2}"#,
        ),
        (
            r#"{"a":1,"b":[],"a":{"d":null,"c":{}}}"#,
            r#"{"a":{"c":{},"d":null},"b":[]}"#,
        ),
        // The order of the characters, and not of their UTF-16 code units.
        (
            "{\"\u{1f600}\":1,\"\u{e000}\":2,\"\\ud800\":3}",
            "{\"\\ud800\":3,\"\u{e000}\":2,\"\u{1f600}\":1}",
        ),
        ("[-0, 1.0, 1E3, 0.10, 1e400]", "[0,1,1000,0.1,null]"),
        (
            r#"["\u0061\/\n", "\ud83d\ude00"]"#,
            "[\"a/\\n\",\"\u{1f600}\"]",
        ),
    ] {
        let units: Vec<_> = source.encode_utf16().collect();
        let mut fuel = Fuel::new(10_000);
        let document = collections::read_json_as(&units, Some((&WholeText, 0)), &mut fuel);
        let text = String::from_utf16(&document.ok().unwrap().texts[0]).unwrap();
        assert_eq!(text, expected);
    }
}

#[test]
fn json_read_as_text_is_what_the_writer_gives_for_the_value() {
    // Both readers accept the same texts, and refuse the others at the same place.
    fn compare(source: &[u16]) -> bool {
        let (mut read, mut rewritten) = (Fuel::new(1 << 30), Fuel::new(1 << 30));
        let expected = collections::read_json(source, &mut read)
            .map(|data| collections::canonical_json(data, &mut read).unwrap());
        let actual = collections::read_json_as(source, Some((&WholeText, 0)), &mut rewritten)
            .map(|document| document.texts);
        let accepted = expected.is_ok();
        assert_eq!(
            actual,
            expected.map(|text| vec![text]),
            "{}",
            String::from_utf16_lossy(source)
        );
        accepted
    }
    let mut random = Pseudorandom(0x9e37_79b9_7f4a_7c15);
    let mut accepted = [0; 2];
    for _ in 0..20_000 {
        let mut source = String::new();
        append_json(&mut random, 0, &mut source);
        let mut units: Vec<_> = source.encode_utf16().collect();
        accepted[0] += usize::from(compare(&units));
        // Damage one place. Unpaired surrogates and control characters are among
        // the replacements.
        let at = random.below(units.len());
        match random.below(3) {
            0 => drop(units.remove(at)),
            1 => units.truncate(at),
            _ => {
                let unit = [34, 44, 45, 46, 48, 58, 91, 92, 93, 101, 123, 125, 1, 0xd83c];
                units[at] = unit[random.below(unit.len())];
            }
        }
        accepted[1] += usize::from(compare(&units));
    }
    assert_eq!(accepted[0], 20_000);
    assert!((2_000..15_000).contains(&accepted[1]), "{accepted:?}");

    let nested = |depth| format!("{}1{}", r#"[{"a":"#.repeat(depth), "}]".repeat(depth));
    let array = |length| format!("[{}1]", "1,".repeat(length - 1));
    let object = |length| {
        let fields: Vec<_> = (0..length).map(|n| format!(r#""{n}":{n}"#)).collect();
        format!("{{{}}}", fields.join(","))
    };
    let repeated = format!(
        "{{{}\"a\":1}}",
        r#""a":[],"#.repeat(collections::MAX_ELEMENTS)
    );
    for (source, expected) in [
        (nested(collections::MAX_DEPTH / 2), true),
        (nested(collections::MAX_DEPTH / 2 + 1), false),
        (array(collections::MAX_ELEMENTS), true),
        (array(collections::MAX_ELEMENTS + 1), false),
        (object(collections::MAX_ELEMENTS), true),
        (object(collections::MAX_ELEMENTS + 1), false),
        (repeated, true),
    ] {
        let units: Vec<_> = source.encode_utf16().collect();
        assert_eq!(compare(&units), expected, "{source:.60}");
    }
}

#[cfg(all(feature = "browser", not(feature = "server")))]
#[test]
fn browser_leaves_search_to_the_confirmed_window() {
    let query = Text::from("match");
    let rows = [vec![query.clone()]];
    let mut fuel = Fuel::new(10_000);
    assert!(matches!(
        crate::search::search_text(&rows, &query, &Default::default(), &mut fuel),
        Err(Fault::Range)
    ));
    assert_eq!(fuel.remaining(), 10_000);
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn search_all_distinguishes_a_repeated_final_prefix_from_the_exact_term() {
    let rows = vec![vec![Text::from("teapot")], vec![Text::from("tea teapot")]];
    let options = crate::search::Options {
        prefix: true,
        any: false,
        weights: None,
    };
    let hits = crate::search::search_text(
        &rows,
        &Text::from("tea tea"),
        &options,
        &mut Fuel::new(1_000),
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].position, 1);
    assert_eq!(hits[0].spans.len(), 2);
}

fn numeric_parse_with_fuel(input: &Text, fuel: u64) -> Result<f64, Fault> {
    crate::numeric::number_from_text(input, &mut Fuel::new(fuel))
}

pub(super) fn sort_text(input: &Value, fuel: &mut Fuel) -> Value {
    let args = vec![decode(input)];
    outcome(collections::run(Family::Array, "sortText", args, fuel))
}

#[cfg(feature = "text")]
pub(super) fn normalize(input: &Value, fuel: &mut Fuel) -> Value {
    let args = input.as_array().unwrap().iter().map(decode).collect();
    outcome(collections::run_text("normalize", args, fuel))
}

#[test]
fn array_callbacks_receive_indices_and_stop_on_the_first_fault() {
    let args = || vec![Data::Array(vec![Data::number(10.0), Data::number(20.0)])];
    let mut fuel = Fuel::new(1_000);
    assert_eq!(
        collections::run_array_with_callback("map", args(), &mut fuel, |params, _| {
            assert_eq!(params.len(), 3);
            assert_eq!(params[2], &args()[0]);
            Ok(params[1].clone())
        }),
        Ok(Data::Array(vec![Data::number(0.0), Data::number(1.0)]))
    );
    let mut calls = 0;
    assert_eq!(
        collections::run_array_with_callback("map", args(), &mut fuel, |_, fuel| {
            calls += 1;
            fuel.charge(u64::MAX)?;
            unreachable!()
        }),
        Err(Error::Fault(Fault::Fuel))
    );
    assert_eq!(calls, 1);
    assert_eq!(fuel.remaining(), 0);
}

#[cfg(feature = "text")]
#[test]
fn regexp_exhausts_fuel_before_building_the_match_table() {
    let args = || {
        vec![
            Data::text("a{32}"),
            Data::text(""),
            Data::text(&"a".repeat(512)),
        ]
    };
    let mut fuel = Fuel::new(2_000);
    assert_eq!(
        collections::run_text("test", args(), &mut fuel),
        Err(Error::Fault(Fault::Fuel))
    );
    assert_eq!(fuel.remaining(), 0);
    assert_eq!(
        collections::run_text("test", args(), &mut Fuel::new(200_000)),
        Ok(Data::Scalar(ScalarValue::Bool(true)))
    );
}

#[test]
fn profile_collections_preserve_results_and_fuel_at_the_boundary() {
    use crate::profile::{BootstrapLibraryOp, operation};

    for (id, family, name, input) in [
        (
            BootstrapLibraryOp::ArrayReverse,
            Family::Array,
            "reverse",
            Data::Array(vec![Data::number(1.0), Data::number(2.0)]),
        ),
        (
            BootstrapLibraryOp::RecordKeys,
            Family::Record,
            "Object.keys",
            Data::Record(vec![(vec![65], Data::Null), (vec![49], Data::number(3.0))]),
        ),
    ] {
        let op = operation(id as u32).unwrap();
        let mut full = Fuel::new(10_000);
        let result = collections::run(family, name, vec![input.clone()], &mut full).unwrap();
        let cost = 10_000 - full.remaining();
        for budget in [cost - 1, cost, cost + 1] {
            let mut actual = Fuel::new(budget);
            let value = op.run(vec![input.clone()], None, &mut actual);
            if budget < cost {
                assert_eq!(value, Err(Error::Fault(Fault::Fuel)));
                assert_eq!(actual.remaining(), 0);
            } else {
                assert_eq!(value.as_ref(), Ok(&result));
                assert_eq!(actual.remaining(), budget - cost);
            }
        }
    }
}

#[cfg(feature = "text")]
#[test]
fn profile_string_operations_preserve_utf16_and_compose_nfc() {
    use crate::profile::{BootstrapLibraryOp::*, operation};
    let run = |op, args| {
        operation(op as u32)
            .unwrap()
            .run(args, None, &mut Fuel::new(10000))
            .unwrap()
    };
    assert_eq!(
        run(
            StringNormalize,
            vec![Data::text("e\u{301}"), Data::text("NFC")]
        ),
        Data::text("é")
    );
    let emoji = Data::text("😀");
    assert_eq!(
        run(StringSplit, vec![emoji.clone(), Data::text("")]),
        Data::Array(
            [0xd83d, 0xde00]
                .map(|unit| Data::Scalar(ScalarValue::String(vec![unit])))
                .to_vec()
        )
    );
    for (index, expected) in [
        (0., Data::number(128512.)),
        (1., Data::number(56832.)),
        (2., UNDEFINED),
    ] {
        assert_eq!(
            run(StringCodePointAt, vec![emoji.clone(), Data::number(index)]),
            expected
        );
    }
}

#[test]
fn t_lang_3_unicode_sets_match_complete_sequences_and_prefer_longest() {
    let test = |pattern: &str, input: &str| {
        collections::run_text(
            "test",
            vec![Data::text(pattern), Data::text("v"), Data::text(input)],
            &mut Fuel::new(2_000_000),
        )
        .unwrap()
            == Data::Scalar(ScalarValue::Bool(true))
    };
    for (name, input) in [
        ("Basic_Emoji", "😀"),
        ("Emoji_Keycap_Sequence", "1️⃣"),
        ("RGI_Emoji_Flag_Sequence", "🇨🇭"),
        ("RGI_Emoji_ZWJ_Sequence", "👨‍👩‍👧‍👦"),
        ("RGI_Emoji_Modifier_Sequence", "👍🏾"),
        (
            "RGI_Emoji_Tag_Sequence",
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
        ),
    ] {
        assert!(test(&format!(r"^\p{{{name}}}$"), input), "{name}");
        assert!(test(r"^\p{RGI_Emoji}$", input));
        assert_eq!(
            test(r"^[\p{RGI_Emoji}--\p{Basic_Emoji}]$", input),
            name != "Basic_Emoji"
        );
    }
    for input in ["😀😀", "🇨", "a", ""] {
        assert!(!test(r"^\p{RGI_Emoji}$", input));
    }
    assert!(test(r"^[[a-z]--[aeiou]]+$", "bcd"));
    assert!(!test(r"^[[a-z]--[aeiou]]+$", "bad"));
    assert!(test(r"^[[a-z]&&[def]]+$", "fed"));
    assert!(!test(r"^[[a-z]&&[def]]+$", "fex"));
    assert!(test(r"^[\q{ab|a}]b$", "ab"));
    assert!(test(r"^[\q{foo|bar}&&\q{bar|baz}]$", "bar"));
    assert!(test(r"^[\q{|a}]$", ""));
    assert!(!test(r"^[\q{a|aa}]+b$", &"a".repeat(4096)));
    for (pattern, input, output) in [
        (r"[\q{a|ab}]", "abc", "!c"),
        (r"\p{RGI_Emoji}", "👍🏾!", "!!"),
    ] {
        assert_eq!(
            collections::run_text(
                "replace",
                vec![
                    Data::text(pattern),
                    Data::text("v"),
                    Data::text(input),
                    Data::text("!")
                ],
                &mut Fuel::new(10000)
            )
            .unwrap(),
            Data::text(output)
        );
    }
    for source in [
        r"\P{RGI_Emoji}",
        r"[^\q{ab}]",
        r"[a&&b--c]",
        r"[a--]",
        r"[a&&&b]",
        r"\p{Unknown}",
    ] {
        assert_eq!(
            collections::validate_regexp(&source.encode_utf16().collect::<Vec<_>>(), &[118]),
            Err(Fault::Syntax),
            "{source}"
        );
    }
}

#[test]
fn collection_limits_apply_to_each_string_and_record_key() {
    let units = vec![0xd800; crate::text::MAX_STRING_UNITS];
    let text = Data::Scalar(ScalarValue::String(units.clone()));
    assert!(Data::Record(vec![(units.clone(), text)]).weight().is_ok());

    let mut long = units;
    long.push(0);
    for value in [
        Data::Record(vec![(long.clone(), Data::Null)]),
        Data::Array(vec![Data::Scalar(ScalarValue::String(long))]),
    ] {
        assert_eq!(value.weight(), Err(Error::Fault(Fault::Range)));
    }
}

#[test]
fn text_limit_counts_units_in_the_stored_representation() {
    let mut units = vec![0xd800; crate::text::MAX_STRING_UNITS];
    let text = Text::from_utf16(&units);
    assert_eq!(text.index_key().len(), 3 * units.len());
    assert!(text.fits_value_limit());
    units.push(0);
    assert!(!Text::from_utf16(&units).fits_value_limit());
}

#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
#[test]
fn oversized_search_terms_follow_plain_evaluation() {
    let query = Text::from("a".repeat(32_751).as_str());
    let rows = [vec![Text::from("short")]];
    for input in [&[][..], &rows[..]] {
        assert!(
            crate::search::search_text(
                input,
                &query,
                &Default::default(),
                &mut Fuel::new(u64::MAX)
            )
            .unwrap()
            .is_empty()
        );
    }
    assert_eq!(
        crate::search::search_text(
            &[vec![query.clone()]],
            &query,
            &Default::default(),
            &mut Fuel::new(u64::MAX)
        )
        .unwrap()
        .len(),
        1
    );
}
