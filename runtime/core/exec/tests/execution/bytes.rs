//! Converts between bytes and text in compiled handlers, and stores bytes.

use super::json::{App, text};
use super::*;
use commonfabric_core_exec::runtime::Run;

/// Runs a handler whose body is `body`, for one event text.
fn handled(body: &str, source: &str) -> (App, Run) {
    let pattern = r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, "">; size: Default<number, 0>; file?: Uint8Array };
        const load = handler<{text: string}, State>(({text}, s) => { BODY });
        export default pattern((s: PatternState<State>) => ({
            out: s.out, size: s.size, file: s.file, load: load(s),
        }));
    "#;
    let mut app = App::new(&pattern.replace("BODY", body));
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
    for (body, source, expected) in [
        (
            "s.out = Uint8Array.fromBase64(text).toHex();",
            "+/8A\r\nEA",
            "fbff0010",
        ),
        (
            "s.out = Uint8Array.fromBase64(text, { alphabet: 'base64url' }).toBase64({ alphabet: 'base64' });",
            "-_8AEA",
            "+/8AEA==",
        ),
        (
            "s.out = Uint8Array.fromHex(text).toBase64({ alphabet: 'base64url', omitPadding: true });",
            "FBff0010",
            "-_8AEA",
        ),
        (
            "s.out = new TextEncoder().encode(text).toHex();",
            "é😀",
            "c3a9f09f9880",
        ),
        (
            "s.out = new TextDecoder().decode(Uint8Array.fromHex(text));",
            "efbbbf41ff",
            "A\u{fffd}",
        ),
        (
            "const bytes = Uint8Array.fromHex(text); s.out = new TextDecoder('UTF-8', { fatal: true, ignoreBOM: true }).decode(bytes);",
            "efbbbf41",
            "\u{feff}A",
        ),
        (
            "s.out = String(new TextEncoder().encode(text).length);",
            "é😀",
            "6",
        ),
        (
            "const parts = text.split(',').map((part) => Uint8Array.fromHex(part)); s.out = parts.map((part) => part.toHex()).join('-');",
            "00FF,,0A",
            "00ff--0a",
        ),
    ] {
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
    assert_eq!(app.written(&run, "file"), Value::Bytes(Bytes(vec![0, 255])));
    assert_eq!(app.written(&run, "size"), Value::Number(Number::new(2.)));
}

#[test]
fn converted_bytes_and_text_carry_the_label_of_their_source() {
    let mut app = App::new(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { raw: Default<string, "">; out: Default<string, "">; file?: Uint8Array };
        const load = handler<void, State>((_, s) => {
            const file = Uint8Array.fromHex(s.raw);
            s.file = file;
            s.out = new TextDecoder().decode(file) + file.toBase64();
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, file: s.file, load: load(s)}));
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
        .insert(raw, Datum::new(text("41"), private.clone()));
    let (run, _) = app.send("load", Value::Record(BTreeMap::new()), "alice");
    // The fields are public, so the first write is refused.
    let refused = run.result.unwrap_err();
    assert!(
        matches!(refused.fault, RunFault::WriteRefused(_)),
        "{refused:?}"
    );
    assert_eq!(refused.label, private);
}
