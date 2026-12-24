//! Matches of regular expressions, and the methods of texts and numbers.

use super::*;

fn source(module: &str, body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ text: Default<string, "">; size: Default<number, 0>; texts: Default<string[], []> }};
type Note = {{ a?: string | null; b: number }}; type Shape = {{ kind: "a"; x: string }} | {{ kind: "b"; y: number }};
{module}
const load = handler<{{ text: string; n: number; r?: Note; q: Note | null; l?: number[]; k: "x" | "yy"; u?: Shape }}, State>(({{ text, n, r, q, l, k, u }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ text: s.text, size: s.size, texts: s.texts, load: load(s) }}));"#
    ))
}

#[test]
fn a_match_is_read_by_number_by_name_and_by_destructuring() {
    let module = r#"
const DAY = /^(\d+)-(\d+)(?:T(\d+))?/;
const YEAR = 1;
const HOUR = 3;
const WORDS = new RegExp("[a-z]+", "gi");
function day(text: string): string {
    const found = text.match(DAY);
    if (!found) return "none";
    const [whole, year, month, hour] = found;
    return whole + year + month + (hour ?? "") + found[1] + (found[3] ?? "") + found.at(2);
}
function twice(n: number): number { return n * 2; }
function size(note?: Note): number { return note && note.b ? note.b : 0; }"#;
    for body in [
        "s.text = day(text);",
        r#"s.text = DAY.exec(text)?.[1] ?? "";"#,
        r#"s.text = text.match(DAY)?.at(3) ?? "";"#,
        r#"s.text = text.match(DAY)?.at(HOUR) ?? DAY.exec(text)?.[HOUR] ?? "";"#,
        "const found = text.match(DAY); if (found) s.text = found[HOUR] ?? found[YEAR];",
        "const found = text.match(DAY); if (found && found[HOUR]) s.text = found[HOUR];",
        "const found = text.match(DAY); if (found?.[HOUR]) s.text = found[HOUR] + found[3];",
        "const found = DAY.exec(text); if (found !== null) s.size = found.index + found.length;",
        r#"const found = text.match(/(?<key>a)=(?<value>b)?/);
           s.text = (found?.groups?.key ?? "") + (found?.groups?.value ?? "") + (found?.input ?? "");"#,
        "const found = text.match(/(?<key>a)/); if (found?.groups) s.text = found.groups.key;",
        "const found = text.match(/(a)?b/); if (found?.[1] === \"a\") s.text = found[0];",
        "const found = text.match(/(a)?b/); if (found?.at(1)) s.size = found.index ?? 0;",
        // TypeScript narrows what an optional chain read, and its receiver.
        "const found = text.match(/(a)?b/); if (!found?.[1]) return; s.text = found[1] + found[0];",
        "const found = text.match(/(a)?b/); if (found?.[1] !== undefined) s.text = found[1] + found[0];",
        r#"const found = text.match(/(a)?b/); s.text = found?.[1] ? found[1] + found[0] : "none";"#,
        "if (r?.a === \"a\") s.text = r.a + String(r.b);",
        "if (r?.a !== undefined) s.size = r.b;",
        "if (r?.a === null) { const none: null = r.a; s.size = none === null ? r.b : 0; }",
        "s.text = String(Boolean(undefined)) + String(Boolean(r?.a));",
        "if (q?.b === 1) s.size = q.b;",
        r#"if (u?.kind === "a") s.text = u.x; else if (u?.kind === "b") s.size = u.y;"#,
        "const found = text.match(/(a)?b/); if (found && found[1]) { s.size = 1; s.text = found[1]; }",
        "const found = text.match(/(a)?b/); if (found) { if (found[1]) s.text = found[1]; }",
        r#"const found = text.match(/(a)?b/); if (found?.[1]) s.text = found?.[1];"#,
        "const pair: [string | undefined, number] = [text.at(1), n]; if (pair[0]) s.text = pair[0];",
        "if (l?.length) s.size = l.length;",
        "s.size = (l?.length ?? 0) + (text.match(/a/g)?.length ?? 0) + (r?.a?.length ?? 0) + k.length;",
        "if (undefined !== r && null !== r.a) s.size = r.b;",
        "s.size = size(undefined) + size(r) + size({ b: n });",
        "const found = text.match(DAY); s.size = found && found.length ? found.length : 0;",
        "s.texts = text.match(WORDS) || [];",
        "s.texts = [...(text.match(WORDS) || []), text];",
        // A test of a value that is always there, and a field named `length`.
        "const found = text.match(DAY); if (found && found.index !== undefined) s.size = found.index;",
        "if (n === undefined) return; s.size = n;",
        "const part = { length: text.length }; s.size = part.length;",
        "s.texts = [...text.matchAll(/(a)(b)?/g)].map((found) => found[1] + (found[2] ?? found[0]));",
        "for (const found of text.matchAll(/(a)/g)) s.text += found[1];",
        "s.texts = text.split(/(,) */, 3);",
        r#"s.texts = text.split(/a|(b)/).map((part) => part ?? "none");"#,
        r#"s.text = text.replace(DAY, "$2").replaceAll(WORDS, "x"); s.size = text.search(DAY);"#,
        "const local = /a/; if (local.test(text)) s.size = 1;",
        "s.text = text.charAt(n) + text.substring(1, n).concat(text, text) + (text.at(-1) ?? text.concat());",
        "s.size = text.charCodeAt(n); s.text = text[n] ?? text[0] ?? \"\";",
        "for (const character of text) s.text += character;",
        "s.texts = [...text]; s.size = Array.from(text, (c) => c.length).length;",
        "s.size = Math.sign(n) + Math.sqrt(n) + Math.pow(n, 2) + Math.hypot(n, 3) + n ** 2;",
        "s.size = Math.exp(n) + Math.log(n) + Math.log2(n) + Math.log10(n);",
        "s.size = Number.parseInt(text, 16) + Number.parseFloat(text); s.text = n.toString(2);",
        "if (Boolean(text) && Boolean(n)) s.text = String(BigInt.asIntN(64, BigInt(text)));",
        "s.size = twice(twice(twice(n)) + twice(n));",
        "let big = 1n; big++; big += 2n; big <<= 1n; big **= 2n; s.text = String(big); s.size **= 2;",
        "const big = 2n ** 40n; s.text = String((big + 3n - 1n) * 2n / 4n % 7n + (1n << 3n) + (16n >> 1n) - -big);",
    ] {
        accepted(&source(module, body));
    }
}

/// Only the truth of the operands counts, so they have no type in common.
#[test]
fn a_condition_takes_operands_of_any_type() {
    for condition in [
        "found && found[1]",
        "found && n > 1",
        "found && text",
        "found !== null && text",
        "found && found.index > 1 && l",
        "r && r.b",
        "l && l.length",
        "(n || r) && (text || q)",
        "!(l && n) || k",
        "(found && undefined) || n",
    ] {
        let condition = format!("const found = /(a)?b/.exec(text); if ({condition}) s.size = 1;");
        accepted(&source("", &condition));
    }
    for body in [
        "s.size = l && n ? l.length : 0;",
        // The value of `&&` is the right side, or what the left side lacks.
        r#"const found = text.match(/(a)?b/); s.text = (found && found[1]) || "none";"#,
        "const size = l && l.length; s.size = size ?? 0;",
        "const size = l && l.length; if (size) s.size = size;",
    ] {
        accepted(&source("", body));
    }
}

#[test]
fn what_a_match_shows_about_a_private_text_stays_private() {
    for read in [
        "s.secret.match(/(a)/)?.length ?? 0",
        "s.secret.match(/(a)/)?.index ?? 0",
        "s.secret.match(/(a)/)?.[1] ? 1 : 0",
        "s.secret.match(/(a)/) && s.items.length ? 1 : 0",
        "s.secret.split(/(a)/).length",
        "s.secret.search(/a/)",
        "s.secret?.length ?? 0",
    ] {
        let source = TEAM_ROWS
            .replace("HELPER\n", "")
            .replace("Confidential<number, Team>", "Confidential<string, Team>")
            .replace("LIST", &format!("s.items.map(i => i.n + ({read}))"));
        let d = refused(&request(&source), "D18");
        assert!(d.message.contains("reads secret"), "{read} {d:?}");
        accepted(&request(
            &source.replace("Confidential<string, Team>", "string"),
        ));
    }
}

/// The checker reads each argument once. If it read them twice, each level
/// would double the work.
#[test]
fn nested_splits_and_replacements_compile_in_time_that_follows_their_length() {
    let mut split = "text".to_owned();
    let mut replaced = "text".to_owned();
    for _ in 0..30 {
        split = format!(r#"text.split({split}).join("b")"#);
        replaced = format!(r#"text.replaceAll({replaced}, "b")"#);
    }
    accepted(&source("", &format!("s.text = {split} + {replaced};")));
}

#[test]
fn a_read_that_no_match_can_answer_is_refused_with_its_reason() {
    for (body, reason) in [
        (
            r#"s.text = text.match(/(a)/)?.[2] ?? "";"#,
            "the regular expression has no group 2",
        ),
        (
            r#"s.text = text.match(/(a)/)?.at(-1) ?? "";"#,
            "the regular expression has no group -1",
        ),
        (
            r#"s.text = text.match(/(a)/)?.[n] ?? "";"#,
            "read a group of a match by a constant number",
        ),
        (
            r#"s.text = text.match(/(a)/)?.groups?.key ?? "";"#,
            "the regular expression has no group with a name",
        ),
        (
            r#"s.text = text.match(/(?<name>a)/)?.groups?.key ?? "";"#,
            "unknown field key",
        ),
        (
            "const found = text.match(/(a)?/); if (found) s.text = found[1];",
            "",
        ),
        (
            "s.text = text.match(/(a)/)[1];",
            "the value can be null here",
        ),
        ("s.texts = text.match(/a/g) ?? [];", ""),
        (
            "const found = text.match(/a/); if (found) s.texts = found.slice(1);",
            "a match has no `slice` here",
        ),
        (
            r#"s.texts = text.match("a") || [];"#,
            "`match` takes a regular expression",
        ),
        (
            "s.size = [...text.matchAll(/a/)].length;",
            "`matchAll` needs a regular expression with the flag g",
        ),
        (
            r#"s.text = text.replaceAll(/a/, "b");"#,
            "`replaceAll` needs a regular expression with the flag g",
        ),
        (
            "const all = /a/g; if (all.test(text)) s.size = 1;",
            "a named regular expression with the flag g keeps a position",
        ),
        ("s.size = Number(BigInt.asIntN(32, 1n));", ""),
        (
            "s.size = /(?=x)(a)/.exec(text)?.index ?? 0;",
            "no lookahead",
        ),
        (
            "s.text = text.match(/(a)\\1/)?.[1] ?? \"\";",
            "not a regular expression that a pattern can use",
        ),
        (
            "s.text = text.match(/(a)/y)?.[1] ?? \"\";",
            "the flags g, i, m, s, u and v",
        ),
        (
            "s.text = text.match(/(é)/i)?.[1] ?? \"\";",
            "only ASCII letters",
        ),
        (
            "s.size = text.search(new RegExp(\"(a\"));",
            "not a regular expression that a pattern can use",
        ),
        ("s.size = text.search(/(?:a{1000}){1000}/);", "too large"),
    ] {
        let CompileResponse::Rejected(found) = parity(&source("", body)) else {
            panic!("compiled: {body}");
        };
        assert!(found[0].message.contains(reason), "{body}: {found:?}");
        assert_eq!(found[0].line, 5, "{body}: {found:?}");
    }
    // A test that also holds for an absent receiver says nothing about it.
    for body in [
        "const found = text.match(/(a)?b/); if (found?.[1] === undefined) s.text = found[0];",
        "const found = text.match(/(a)?b/); if (found?.[1]) return; s.text = found[0];",
        "if (r?.a === undefined) s.size = r.b;",
        "if (r?.a === text || r?.b) s.size = r.b; else s.size = r.b;",
        "if (r?.a !== text) s.size = r.b;",
        // The value can still be `null`.
        "if (r?.a !== undefined) s.text = r.a;",
    ] {
        let found = parity(&source("", body));
        assert!(matches!(found, CompileResponse::Rejected(_)), "{body}");
    }
    let held = source("interface Held { found: RegExpMatchArray }", "");
    assert!(matches!(parity(&held), CompileResponse::Rejected(_)));
}

/// A vector is an object, so `&&` gives the right side.
#[test]
fn a_vector_is_true_in_a_condition() {
    accepted(&request(
        r#"import { pattern, type PatternState, toVector } from '@commonfabric/pattern-language';
export default pattern((s: PatternState<{ n: number }>) => ({ size: toVector([1, 2.1]) && s.n }));"#,
    ));
}
