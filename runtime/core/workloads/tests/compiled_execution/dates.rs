//! `Temporal` in a pattern gives what the standard gives.

use super::*;

const USES: &str = include_str!("../dates/uses.ts");
const VECTORS: &str = include_str!("../../../oplib/vectors/temporal.json");

fn plain(text: &Text) -> String {
    String::from_utf16(&text.to_utf16()).unwrap()
}

fn pattern(source: &str) -> Survey {
    Survey::compile(CompileRequest {
        entry: "entry.tsx".into(),
        // The compiler refuses a module that nothing imports.
        modules: [("entry.tsx", source), ("uses.ts", USES)]
            .into_iter()
            .filter(|(name, _)| *name == "entry.tsx" || source.contains(name))
            .map(|(name, source)| (name.into(), source.into()))
            .collect(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    })
}

fn cases(operations: &[&str]) -> Vec<serde_json::Value> {
    let vectors: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
    let cases = vectors["cases"].as_array().unwrap().iter();
    let of = |case: &&serde_json::Value| operations.contains(&case["operation"].as_str().unwrap());
    cases.filter(of).cloned().collect()
}

#[test]
fn each_member_of_temporal_gives_what_the_standard_gives() {
    let mut app = pattern(
        r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
        import {dates, instants, localTimes, zonedTimes} from "./uses.ts";
        export const Dates = pattern((s: PatternState<{ms: number; zone: string; count: number}>) => ({
            instants: instants(s.ms, s.zone, s.count).join("\n"),
            dates: dates(s.ms, s.zone, s.count).join("\n"),
            localTimes: localTimes(s.ms, s.zone, s.count).join("\n"),
            zonedTimes: zonedTimes(s.ms, s.zone, s.count).join("\n"),
        }));"#,
    );
    let operations = ["instants", "dates", "localTimes", "zonedTimes"];
    let cases = cases(&operations);
    assert_eq!(cases.len(), 60);
    for case in cases {
        let bits = |value: &serde_json::Value| {
            let bits = value["f64"].as_str().unwrap();
            number(f64::from_bits(u64::from_str_radix(bits, 16).unwrap()))
        };
        let inputs = &case["inputs"];
        app.set_input("ms", bits(&inputs[0]));
        app.set_input("zone", text(inputs[1].as_str().unwrap()));
        app.set_input("count", bits(&inputs[2]));
        let lines = case["output"].as_array().unwrap().iter();
        let lines: Vec<_> = lines.map(|line| line.as_str().unwrap()).collect();
        let operation = case["operation"].as_str().unwrap();
        let Value::Text(found) = app.output(operation) else {
            panic!("expected a text");
        };
        let found = plain(&found);
        assert_eq!(found.split('\n').collect::<Vec<_>>(), lines, "{case}");
    }
}

const DECODE: &str = r#"import {decode, pattern, type PatternState} from "@commonfabric/pattern-language";
    export const Dates = pattern((s: PatternState<{text: string}>) => {
        const instant = decode<Temporal.Instant>(s.text);
        const date = decode<Temporal.PlainDate>(s.text);
        const time = decode<Temporal.PlainDateTime>(s.text);
        const zoned = decode<Temporal.ZonedDateTime>(s.text);
        return {
            Instant: instant.status === "fulfilled" ? instant.value.toString() : instant.reason,
            PlainDate: date.status === "fulfilled" ? date.value.toString() : date.reason,
            PlainDateTime: time.status === "fulfilled" ? time.value.toString() : time.reason,
            ZonedDateTime: zoned.status === "fulfilled" ? zoned.value.toString() : zoned.reason,
        };
    });"#;

const NO_DATE: &str = "decode: the text is not a date of the declared type";

#[test]
fn decode_reads_the_texts_that_the_standard_reads() {
    let mut app = pattern(DECODE);
    let cases = cases(&["Instant", "PlainDate", "PlainDateTime", "ZonedDateTime"]);
    assert_eq!(cases.len(), 152);
    for case in cases {
        let written = case["inputs"][0].as_str().unwrap();
        app.set_input("text", text(written));
        let Value::Text(found) = app.output(case["operation"].as_str().unwrap()) else {
            panic!("expected a text");
        };
        match case["output"].as_str() {
            Some(expected) => assert_eq!(plain(&found), expected, "{case}"),
            None => assert!(plain(&found).starts_with("decode: "), "{found:?} {case}"),
        }
    }
    for (written, reason) in [
        ("yesterday", NO_DATE),
        ("2026-12-23T10:00", NO_DATE),
        ("2026-12-23T10:00[u-ca=hebrew]", NO_DATE),
        (
            "2026-12-23T10:00[Europe/Nowhere]",
            "decode: the text names an unknown time zone",
        ),
        (
            "2026-12-23T10:00+02:00[Europe/Zurich]",
            "decode: the time zone does not have the offset of the text at that time",
        ),
    ] {
        app.set_input("text", text(written));
        assert_eq!(app.output("ZonedDateTime"), text(reason), "{written}");
    }
}

#[test]
fn decode_reads_the_dates_of_mail_as_instants() {
    let mut app = pattern(DECODE);
    for (written, instant) in [
        ("Wed, 23 Dec 2026 10:00:00 +0100", "2026-12-23T09:00:00Z"),
        (
            "Wed, 23 Dec 2026 10:00:00 +0100 (CET)",
            "2026-12-23T09:00:00Z",
        ),
        ("23 Dec 2026 10:00:00 +0100", "2026-12-23T09:00:00Z"),
        ("Wed, 23 Dec 2026 10:00 +0100", "2026-12-23T09:00:00Z"),
        ("Tue, 1 Dec 2026 10:00:00 GMT", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 2026 10:00:00 UT", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 2026 10:00:00 EST", "2026-12-01T15:00:00Z"),
        ("Wed, 1 Jul 2026 10:00:00 PDT", "2026-07-01T17:00:00Z"),
        // RFC 5322 reads these as a time in UTC whose zone is not known.
        ("Tue, 1 Dec 2026 10:00:00 -0000", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 2026 10:00:00 CET", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 2026 10:00:00 Q", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 98 10:00:00 GMT", "1998-12-01T10:00:00Z"),
        ("Tue, 1 Dec 26 10:00:00 GMT", "2026-12-01T10:00:00Z"),
        ("Tue, 1 Dec 126 10:00:00 GMT", "2026-12-01T10:00:00Z"),
        (
            "Wed,\r\n 23 Dec 2026\r\n\t10:00:00 +0100",
            "2026-12-23T09:00:00Z",
        ),
        ("Wed, 23 Dec 2026 23:59:60 +0000", "2026-12-23T23:59:59Z"),
        ("Wed, 31 Feb 2026 10:00:00 +0100", NO_DATE),
        ("Wed, 23 Dez 2026 10:00:00 +0100", NO_DATE),
        ("Wed, 23 Dec 2026 10:00:00", NO_DATE),
        ("Wed, 23 Dec 2026 10:00:00 AM", NO_DATE),
        (
            "Wed, 23 Dec 2026 10:00:00 +0100 (Zurich (winter))",
            "2026-12-23T09:00:00Z",
        ),
        ("Dec 23, 2026 10:00", NO_DATE),
        ("23/12/2026", NO_DATE),
    ] {
        app.set_input("text", text(written));
        assert_eq!(app.output("Instant"), text(instant), "{written}");
        // Only an instant has a mail form.
        assert_eq!(app.output("PlainDate"), text(NO_DATE), "{written}");
    }
}

/// Mail can carry any text in place of a date, of any length.
#[test]
fn decode_refuses_a_long_text_and_keeps_the_event() {
    let mut app = pattern(DECODE);
    for long in [
        "1".repeat(100_000),
        " ".repeat(100_000),
        "(".repeat(100_000),
        format!("2026-12-23T10:00Z{}", "[a=b]".repeat(20_000)),
    ] {
        app.set_input("text", text(&long));
        for kind in ["Instant", "PlainDate", "PlainDateTime", "ZonedDateTime"] {
            assert_eq!(app.output(kind), text(NO_DATE), "{kind}");
        }
    }
}

const IMPORT: &str = r#"import {decode, handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
    type State = { last?: Temporal.Instant; reason: Default<string, ""> };
    const read = handler<{ texts: string[] }, State>(({ texts }, s) => {
        for (const text of texts) {
            const at = decode<Temporal.Instant>(text);
            if (at.status === "fulfilled") s.last = at.value; else s.reason = at.reason;
        }
    });
    export default pattern((s: PatternState<State>) => ({ read: read(s), last: s.last === undefined ? "" : s.last.toString(), reason: s.reason }));"#;

#[test]
fn one_event_reads_the_dates_of_a_hundred_mails() {
    let mut app = pattern(IMPORT);
    let mail = "Wed, 23 Dec 2026 10:00:00 +0100 (CET)";
    let texts = (0..100).map(|_| app.value(text(mail))).collect();
    app.send("read", vec![Value::Array(texts)]);
    assert_eq!(app.output("last"), text("2026-12-23T09:00:00Z"));
}

/// Both the date and the reason tell something about the text.
#[test]
fn what_decode_gives_is_as_private_as_the_text() {
    let mut app = pattern(IMPORT);
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Label::default()
        })
        .unwrap();
    for written in ["2026-12-23T10:00Z", "tomorrow"] {
        let mail = Datum::new(text(written), private.clone());
        let mails = app.value(Value::Array(vec![mail]));
        let event = Value::Record([(0, mails)].into());
        assert!(matches!(
            app.invoke("read", event, app.labels.public()),
            Err(RunFault::WriteRefused(_))
        ));
        let mail = app.value(text(written));
        app.send("read", vec![Value::Array(vec![mail])]);
    }
    assert_eq!(app.output("last"), text("2026-12-23T10:00:00Z"));
    assert_eq!(app.output("reason"), text(NO_DATE));
}
