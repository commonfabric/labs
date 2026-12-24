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
        (
            "Wed, 23 Dec 2026 10:00:00 +0100 (a (b (c (d (e)))))",
            "2026-12-23T09:00:00Z",
        ),
        (
            r"(a) Wed (b), 23 (\)) Dec 2026 10:00:00 +0100 (\()",
            "2026-12-23T09:00:00Z",
        ),
        ("Wed, 23 Dec 2026 10:00:00 +0100 (CET", NO_DATE),
        ("Wed, 23 Dec 2026 10:00:00 +0100 CET)", NO_DATE),
        ("Wed, 23 Dec 2026 10:00:00 +0100) (CET", NO_DATE),
        ("Wed), 23 Dec 2026 10:00:00 +0100 (CET)", NO_DATE),
        (r"Wed, 23 Dec 2026 10:00:00 \+0100", NO_DATE),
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

// A loop that changes an outer value is lowered until its facts are stable.
#[test]
fn a_date_is_read_first_inside_a_loop() {
    let mut app = pattern(
        r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
        type State = { last: Default<number, 0>; latest: Default<number, 0>; year: Default<number, 0>; next: Default<number, 0> };
        const next = (year: number): number => year + 1;
        const read = handler<{ texts: string[]; days: Temporal.PlainDate[] }, State>(({ texts, days }, s) => {
            let last = 0;
            for (const text of texts) last = Date.parse(text);
            s.last = last;
            s.latest = texts.reduce((most, text) => Math.max(most, Temporal.Instant.from(text).epochMilliseconds), 0);
            let year = 0;
            for (const day of days) year = Math.max(year, day.year);
            s.year = year;
            s.next = next(year);
        });
        export default pattern((s: PatternState<State>) => ({ read: read(s), last: s.last, latest: s.latest, year: s.year, next: s.next }));"#,
    );
    let texts = ["1970-01-01T00:00:02Z", "1970-01-01T00:00:01Z"].map(text);
    let days = [366.0, 0.0].map(number);
    let texts = Value::Array(texts.into_iter().map(|t| app.value(t)).collect());
    let days = Value::Array(days.into_iter().map(|day| app.value(day)).collect());
    app.send("read", vec![days, texts]);
    for (name, value) in [
        ("last", 1e3),
        ("latest", 2e3),
        ("year", 1971.0),
        ("next", 1972.0),
    ] {
        assert_eq!(app.output(name), number(value), "{name}");
    }
}

#[test]
fn a_duration_can_be_a_result_or_a_stored_row() {
    let mut app = pattern(
        r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
        interface Step { days: number; months: number }
        type State = { day: Temporal.PlainDate; steps: Default<Step[], []> };
        const move = handler<{ to: Temporal.PlainDate }, State>(({ to }, s) => {
            for (const days of [1, 2]) s.steps.push({ days, months: days - 1 });
            s.day = s.day.add(s.day.until(to));
            for (const step of s.steps) s.day = s.day.add(step);
        });
        export default pattern((s: PatternState<State>) => ({ move: move(s), day: s.day.toString() }));"#,
    );
    app.set_input("day", number(5.0));
    app.send("move", vec![number(31.0)]);
    assert_eq!(app.output("day"), text("1970-03-04"));
}

/// Each type has its own range, and its numbers are whole.
#[test]
fn a_number_from_outside_that_is_no_date_ends_the_event() {
    let mut app = pattern(
        r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
        type Written = { instant?: Temporal.Instant; day?: Temporal.PlainDate; local?: Temporal.PlainDateTime };
        type State = { text: Default<string, ""> };
        const write = handler<Written, State>(({ instant, day, local }, s) => {
            if (instant !== undefined) s.text = instant.toString();
            if (day !== undefined) s.text = day.toString();
            if (local !== undefined) s.text = local.toString();
        });
        export default pattern((s: PatternState<State>) => ({ write: write(s), text: s.text }));"#,
    );
    // The fields of the event are in the order of their names.
    for (field, last, written) in [
        (0, 100_000_000.0, "+275760-09-13"),
        (1, 8_640_000_000_000_000.0, "+275760-09-13T00:00:00Z"),
        (2, 8_640_000_086_399_999.0, "+275760-09-13T23:59:59.999"),
    ] {
        let event = |app: &Survey, value: f64| {
            let mut fields = vec![Value::Undefined; 3];
            fields[field] = number(value);
            let fields = fields.into_iter().enumerate();
            Value::Record(fields.map(|(at, v)| (at as u32, app.value(v))).collect())
        };
        let good = event(&app, last);
        app.invoke("write", good, app.labels.public()).unwrap();
        assert_eq!(app.output("text"), text(written));
        for value in [last + 1.0, 0.5, f64::NAN] {
            let bad = event(&app, value);
            assert!(
                app.invoke("write", bad, app.labels.public()).is_err(),
                "{field} {value}"
            );
        }
        assert_eq!(app.output("text"), text(written));
    }
}
