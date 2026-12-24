//! Handlers that convert between bytes and text (LANG-143). The executor's
//! tests run them, and the compiler's tests compile them.

/// Bodies for `handler`, each with a text of the event and what it writes to
/// `out`.
pub const CONVERSIONS: &[(&str, &str, &str)] = &[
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
    (
        "const mode: 'open' | 'closed' = text === 'a' ? 'open' : 'closed'; s.out = new TextEncoder().encode(mode).toHex();",
        "a",
        "6f70656e",
    ),
    (
        "s.out = sha256(new TextEncoder().encode(text)).toHex();",
        "abc",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    ),
    (
        "const held: { file?: Uint8Array } = { file: Uint8Array.fromHex(text) }; if (held.file) s.out = sha256(held.file).toHex();",
        "41",
        "559aead08264d5795d3909718cdd05abd49572e84fe55590eef31a88a08fdffd",
    ),
];

/// A handler that runs `body` on the event's `text`.
pub fn handler(body: &str) -> String {
    r#"
        import {handler, pattern, sha256, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, "">; size: Default<number, 0>; file?: Uint8Array };
        const load = handler<{text: string}, State>(({text}, s) => { BODY });
        export default pattern((s: PatternState<State>) => ({
            out: s.out, size: s.size, file: s.file, load: load(s),
        }));
    "#
    .replace("BODY", body)
}
