//! Converts between bytes and text in compiled handlers, and stores bytes.

use super::json::{App, text};
use super::*;
use commonfabric_core_exec::runtime::Run;

#[path = "../../../compiler/tests/fixtures/bytes.rs"]
mod sources;
use sources::CONVERSIONS;

/// Runs a handler whose body is `body`, for one event text.
fn handled(body: &str, source: &str) -> (App, Run) {
    let mut app = App::new(&sources::handler(body));
    let run = app.load(source);
    (app, run)
}

#[track_caller]
fn written(body: &str, source: &str) -> Value {
    let (app, run) = handled(body, source);
    assert!(run.result.is_ok(), "{body}: {:?}", run.result);
    app.written(&run, "out")
}

#[test]
fn text_converts_to_bytes_and_back() {
    for (body, source, expected) in CONVERSIONS {
        assert_eq!(written(body, source), text(expected), "{body}");
    }
}

#[test]
fn a_text_that_does_not_fit_refuses_the_event_with_the_reason() {
    for (body, source, reason) in [
        (
            "s.out = 'started'; s.size = Uint8Array.fromBase64(text).length;",
            "a-b_",
            "Uint8Array.fromBase64 expects base64 text in the given alphabet",
        ),
        (
            "s.size = Uint8Array.fromHex(text).length;",
            "abc",
            "Uint8Array.fromHex expects two hexadecimal digits for each byte",
        ),
        (
            "s.out = new TextDecoder('utf-8', { fatal: true }).decode(Uint8Array.fromHex(text));",
            "ff",
            "TextDecoder with fatal: true expects UTF-8 text",
        ),
    ] {
        let (_, run) = handled(body, source);
        assert_eq!(
            run.result.unwrap_err().fault,
            RunFault::FailedAssertion(reason.into()),
            "{body}"
        );
        assert!(run.changes.is_empty(), "{body}");
    }
}

#[test]
fn a_field_stores_bytes() {
    let body = r#"
        const file = Uint8Array.fromHex(text);
        s.file = file;
        s.size = file.length;
    "#;
    let (app, run) = handled(body, "00ff");
    assert!(run.result.is_ok(), "{:?}", run.result);
    let Value::Some(stored) = app.written(&run, "file") else {
        panic!("no file was written");
    };
    assert_eq!(*stored.value, Value::Bytes(Bytes(vec![0, 255])));
    assert_eq!(app.written(&run, "size"), Value::Number(Number::new(2.)));
}

#[test]
fn an_event_pays_for_decoding_the_text_that_it_carries() {
    // A handler has 1,000,000 units of its own.
    for (call, piece, length) in [
        ("Uint8Array.fromBase64(text)", "AAAA", 786_432.),
        ("Uint8Array.fromHex(text)", "00ff", 524_288.),
        ("new TextEncoder().encode(text)", "abcd", 1_048_576.),
    ] {
        let source = piece.repeat(1_048_576 / 4);
        let (app, run) = handled(&format!("s.size = {call}.length;"), &source);
        assert!(run.result.is_ok(), "{call}: {:?}", run.result);
        assert_eq!(
            app.written(&run, "size"),
            Value::Number(Number::new(length))
        );
    }
    // It pays for the further work on the bytes itself.
    let body = r#"
        const bytes = Uint8Array.fromBase64(text);
        s.out = new TextDecoder().decode(bytes);
        s.size = bytes.length;
    "#;
    for (length, fits) in [(400_000, true), (1_048_576, false)] {
        let (_, run) = handled(body, &"YWJj".repeat(length / 4));
        assert_eq!(run.result.is_ok(), fits, "{length}: {}", run.fuel_used);
    }
    let body = "s.out = sha256(new TextEncoder().encode(text)).toHex();";
    let hash = "6f176bee58a3fa43c9f55469b8d40a70b5c835b79222c446580161d1ee53d76c";
    assert_eq!(written(body, &"abcd".repeat(120_000)), text(hash));
    let (_, run) = handled(body, &"abcd".repeat(130_000));
    assert_eq!(run.result.unwrap_err().fault, RunFault::FuelExhausted);
}

#[test]
fn both_executors_give_a_conversion_the_label_of_its_source() {
    let mut app = App::new(
        r#"
        import {handler, pattern, sha256, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const file = (text: string) => ({ name: "a", content: Uint8Array.fromHex(text) });
        const read = (text: string) => {
            const bytes = Uint8Array.fromHex(text);
            const all = new TextDecoder().decode(bytes) + bytes.toBase64() + bytes.toHex();
            return { all, size: bytes.length };
        };
        const hashed = (text: string): Uint8Array => sha256(Uint8Array.fromHex(text));
        const strict = (text: string): string =>
            new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.fromHex(text));
        const encoded = (text: string): Uint8Array => new TextEncoder().encode(text);
        const load = handler<{text: string}, State>(({text}, s) => {
            const made = file(text);
            s.out = made.name + made.content.toHex() + read(text).all + strict(text) +
                encoded(text).toHex() + hashed(text).toHex();
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    let private = vec![vec![Atom::User("alice".into())]];
    // The least number of functions that take the text, and that refuse it. The
    // compiler can add functions to the five above.
    for (source, taken, refused) in [("41", 5, 0), ("ff", 4, 1), ("4", 1, 4)] {
        let found = app.compare_executors(source);
        let failed = found.iter().filter(|result| result.is_err()).count();
        assert!(failed >= refused, "{source}: {found:?}");
        assert!(found.len() - failed >= taken, "{source}: {found:?}");
        assert!(refused > 0 || failed == 0, "{source}: {found:?}");
        for datum in found.into_iter().flatten() {
            // The label is on each value that comes from the text, and not on
            // the record or the list around it.
            let mut parts = vec![&datum];
            while let Some(part) = parts.pop() {
                match &*part.value {
                    Value::Record(fields) => parts.extend(fields.values()),
                    Value::Array(items) => parts.extend(items.iter()),
                    value if *value == text("a") => {}
                    _ => {
                        let label = app.labels.resolve(&part.label).unwrap();
                        assert_eq!(label.confidentiality(), private, "{source}: {part:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_reason_of_a_refused_conversion_carries_the_label_of_the_source() {
    let mut app = App::new(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { raw: Default<string, "">; size: Default<number, 0> };
        const load = handler<void, State>((_, s) => { s.size = Uint8Array.fromHex(s.raw).length; });
        export default pattern((s: PatternState<State>) => ({size: s.size, load: load(s)}));
    "#,
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    let raw = app.field("raw");
    let row = app.world.rows.get_mut(&app.row).unwrap();
    row.fields
        .insert(raw, Datum::new(text("4"), private.clone()));
    let (run, _) = app.send("load", Value::Record(BTreeMap::new()), "alice");
    let refused = run.result.unwrap_err();
    assert!(
        matches!(refused.fault, RunFault::FailedAssertion(_)),
        "{refused:?}"
    );
    assert_eq!(refused.label, private);
}
