//! Stage 1b fixtures run in both compiler hosts.
#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_compiler::*;
use std::{collections::BTreeMap, time::Duration};
fn check(text: &str) -> CompileResponse {
    let req = CompileRequest {
        entry: "main.tsx".into(),
        modules: BTreeMap::from([("main.tsx".into(), text.into())]),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    };
    let local = check_types(&req);
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let remote = worker
        .check_types(&req, Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), remote.encode().unwrap());
    local
}
fn fixtures(group: &str) {
    let groups: BTreeMap<String, Vec<(String, String)>> =
        serde_json::from_str(include_str!("fixtures/typing.json")).unwrap();
    assert!(!groups[group].is_empty());
    for (rule, text) in &groups[group] {
        match check(text) {
            CompileResponse::Rejected(ds) => assert!(
                ds.iter().any(|d| &d.rule == rule),
                "{text}: expected {rule}, got {ds:?}"
            ),
            CompileResponse::Analyzed { .. } => assert_eq!(rule, "ok", "accepted {text}"),
        }
    }
}
#[test]
fn outside_language() {
    fixtures("outside_language");
}
#[test]
fn assignments() {
    fixtures("assignments");
}
#[test]
fn storage() {
    fixtures("storage");
}
#[test]
fn narrowing() {
    fixtures("narrowing");
}
#[test]
fn null_and_absence() {
    fixtures("null_and_absence");
}
#[test]
fn written_types_and_inference() {
    fixtures("written_types_and_inference");
}
#[test]
fn declaration_checks() {
    fixtures("declaration_checks");
}
#[test]
fn deferred_fields_and_hoisted_variables_report_the_unsupported_declaration() {
    for (source, message) in [
        ("class Box { weight = n } const n=1", "record or function"),
        (
            "function f(){const n=weight;var weight=1;return n}",
            "const or let",
        ),
    ] {
        let CompileResponse::Rejected(errors) = check(source) else {
            panic!("accepted {source}");
        };
        assert!(errors[0].message.contains(message), "{errors:?}");
    }
}
#[test]
fn generic_locals_are_scoped_to_each_instantiation() {
    // The two uses of Local have different concrete shapes at the same
    // source offset. Check both results instead of comparing one shape.
    let source = "function copy<T>(x:T):T{type Local=T; const y:Local=x; return y}
        const a:number=copy(1); const b:string=copy('cake')";
    let result = check(source);
    assert!(
        matches!(result, CompileResponse::Analyzed { .. }),
        "{result:?}"
    );
    assert!(matches!(
        check("function outer<T>(x:T){function inner<U>(y:U):T{return x} return inner(1)}"),
        CompileResponse::Rejected(ds) if ds[0].message.contains("module scope")
    ));
}
#[test]
fn rows_references_handlers_and_templates() {
    fixtures("rows_references_handlers_and_templates");
}
#[test]
fn substitutions_and_guards() {
    fixtures("substitutions_and_guards");
}
#[test]
fn typing_consumes_the_remaining_work_budget() {
    let source = "interface R {a:number; b:string} const r:R={a:1,b:'ok'};";
    let mut req = CompileRequest {
        entry: "main.ts".into(),
        modules: BTreeMap::from([("main.ts".into(), source.into())]),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    };
    req.limits.work_budget = (source.len()..source.len() + 256)
        .find(|&work_budget| {
            let mut r = req.clone();
            r.limits.work_budget = work_budget;
            resolve_bindings(&r).is_ok()
        })
        .unwrap();
    let CompileResponse::Rejected(d) = compile_in_process(&req) else {
        panic!("typing ran without budget")
    };
    assert_eq!(d[0].rule, "D16");
    req.limits = Limits::default();
    assert!(matches!(
        compile_in_process(&req),
        CompileResponse::Analyzed { .. }
    ));
}

#[test]
fn intersection_fields_must_agree_including_wrappers() {
    let prefix = "import type {PerUser,PerSpace} from '@commonfabric/pattern-language'; interface A { id:number; name?:string } ";
    for text in [
        "type Both=A & {id:number; active:boolean}; const b:Both={id:1,active:true}",
        "type Both=Pick<A,'id'> & Pick<A,'name'>; const b:Both={id:1}",
        "type Both={n:PerUser<number>} & {n:PerUser<number>}",
    ] {
        let response = check(&format!("{prefix}{text}"));
        assert!(
            matches!(response, CompileResponse::Analyzed { .. }),
            "{response:?}"
        );
    }
    for text in [
        "type Bad=A & {id:string}",
        "type Bad=A & {name:string}",
        "type Bad={n:PerUser<number>} & {n:PerSpace<number>}",
        "type Bad=A & number",
        "type Bad=A & ({kind:'open'} | {kind:'closed'})",
        "type U={kind:'open'} | {kind:'closed'}; type Bad=A & U",
    ] {
        let CompileResponse::Rejected(ds) = check(&format!("{prefix}{text}")) else {
            panic!("{text}")
        };
        assert_eq!(ds[0].rule, "Unresolved type", "{text}");
        assert!(ds[0].message.contains("intersection"), "{ds:?}");
    }
}

#[test]
fn pattern_state_requires_an_authoring_type_and_satisfies_checks_the_result() {
    let api = "import {pattern,type PatternState as State} from '@commonfabric/pattern-language'; type Input={n:number};";
    for text in [
        "pattern<Input>(s=>({n:s.n}))",
        "pattern(s=>({n:1}))",
        "pattern((s:Input)=>({n:s.n}))",
        "type PatternState<T>=T;pattern((s:PatternState<Input>)=>({n:s.n}))",
        "pattern<Input,{n:string}>(s=>({n:s.n}))",
        "pattern((s:State<Input>)=>({n:s.n} satisfies {n:string}))",
    ] {
        let response = check(&format!("{api}{text}"));
        assert!(matches!(response, CompileResponse::Rejected(_)), "{text}");
    }
    let result = check(&format!(
        "{api} const result={{kind:'open'}} satisfies {{kind:'open'|'closed'}}; const tag:'open'=result.kind; pattern((s:State<Input>)=>({{n:s.n}} satisfies {{n:number}}))"
    ));
    assert!(
        matches!(result, CompileResponse::Analyzed { .. }),
        "{result:?}"
    );
}

#[test]
fn closures_only_keep_narrowing_for_stable_bindings() {
    let src = r#"
    function size(name:string|undefined):number {
        if (name===undefined) return 0;
        const read=()=>name.length;
        return read();
    }
    "#;
    let ok = check(src);
    assert!(matches!(ok, CompileResponse::Analyzed { .. }), "{ok:?}");
    let reassigned = src.replace("return read()", "name=undefined;return read()");
    let response = check(&reassigned);
    assert!(
        matches!(response, CompileResponse::Rejected(_)),
        "{response:?}"
    );
}

#[test]
fn a_loop_ends_the_narrowing_of_what_it_assigns() {
    let source = |body: &str| {
        format!(
            r#"
            type Mode = "first" | "rest";
            function use(x: string): string {{ return x; }}
            function next(x: string): string | undefined {{ return x === "" ? undefined : x.slice(1); }}
            function run(given: string | undefined, list: string[]): string {{
                let out = "";
                {body}
                return out;
            }}
            "#
        )
    };
    let start = "let x = given; if (x === undefined) return out;";
    for (body, accepted) in [
        // The next round starts with the assigned value.
        (
            "for (const s of list) { out += use(x) + s; x = undefined; }",
            false,
        ),
        (
            "for (let i = 0; i < 2; i += 1) { out += use(x); x = undefined; }",
            false,
        ),
        (
            "for (let i = 0; i < 2; x = undefined) { out += use(x); i += 1; }",
            false,
        ),
        (
            "for (let i = 0; use(x) === out; i += 1) { x = undefined; }",
            false,
        ),
        (
            "while (out === '') { out += use(x); x = undefined; }",
            false,
        ),
        (
            "do { out += use(x); x = undefined; } while (out === '');",
            false,
        ),
        (
            "for (const s of list) { for (const t of list) { out += use(x); } x = next(s); }",
            false,
        ),
        (
            "for (const s of list) { for (const t of list) { x = next(t); } out += use(x) + s; }",
            false,
        ),
        // What the loop does not assign stays narrowed, also after it.
        (
            "for (const s of list) { out += use(x) + s; } out += use(x);",
            true,
        ),
        (
            "for (const s of list) { if (s === '') { x = undefined; } } out += use(x);",
            false,
        ),
        // Every assigned value has the narrowed type.
        (
            "for (const s of list) { if (s.length > x.length) x = s; } out += use(x);",
            true,
        ),
        (
            "for (const s of list) { x = s.length > x.length ? s : x; }",
            true,
        ),
        (
            "for (const s of list) { out += use(x) + s; x = s === '' ? undefined : s; }",
            false,
        ),
        // A callback assigns the variable.
        (
            "const any = list.some((s) => { x = undefined; return s === ''; }); out += any ? '' : use(x);",
            false,
        ),
        (
            "list.forEach((s) => { x = next(s); }); out += use(x);",
            false,
        ),
        (
            "for (const s of list) { out += use(x); list.forEach((t) => { x = next(t); }); }",
            false,
        ),
        (
            "x = next(x); if (x === undefined) return out; for (const s of list) { out += use(x) + s; }",
            true,
        ),
        // A test in the loop narrows again.
        (
            "for (const s of list) { if (x === undefined) break; out += use(x) + s; x = next(x); }",
            true,
        ),
        (
            "while (x !== undefined) { out += use(x); x = next(x); }",
            true,
        ),
        (
            "for (; x !== undefined; x = next(x)) { out += use(x); }",
            true,
        ),
        (
            "do { out += use(x); x = next(x); } while (x !== undefined);",
            true,
        ),
        (
            "for (const s of list) { if (!x) { x = s; } else { out += use(x); x = next(x); } }",
            true,
        ),
        // A `continue` skips a test that comes after it.
        (
            "for (let i = 0; i < 2; out += use(x)) { i += 1; x = next(out); if (i === 1) continue; if (x === undefined) break; }",
            false,
        ),
        (
            "do { x = next(out); if (out === '') continue; if (x === undefined) break; } while (use(x) === '');",
            false,
        ),
        (
            "do { x = next(out); if (x === undefined) break; } while (use(x) === '');",
            true,
        ),
    ] {
        let source = source(&format!("{start} {body}"));
        for (missing, source) in [
            ("null", source.replace("undefined", "null")),
            ("undefined", source),
        ] {
            let result = check(&source);
            assert_eq!(
                matches!(result, CompileResponse::Analyzed { .. }),
                accepted,
                "{body} with {missing}: {result:?}"
            );
        }
    }
    for (body, accepted) in [
        // The first value of a union narrows it, up to a loop that assigns it.
        (
            "let mode: Mode = 'first'; for (const s of list) { out += mode === 'rest' ? s : ''; mode = 'rest'; }",
            true,
        ),
        (
            "let mode: Mode = 'first'; for (const s of list) { switch (mode) { case 'first': mode = 'rest'; break; case 'rest': out += s; break; } }",
            true,
        ),
        // A callback replaces the record.
        (
            "let row: { x?: string } = { x: given }; if (row.x === undefined) return out; const any = list.some((s) => { row = {}; return s === ''; }); out += any ? '' : use(row.x);",
            false,
        ),
        (
            "const row: { x?: string } = { x: given }; if (row.x === undefined) return out; for (const s of list) { out += use(row.x) + s; }",
            true,
        ),
        (
            "const row: { x?: string } = { x: given }; if (row.x === undefined) return out; for (const s of list) { out += use(row.x); row.x = next(s); }",
            false,
        ),
        (
            "const row: { x?: string } = { x: given }; if (row.x === undefined) return out; for (const s of list) { if (row.x === undefined) break; out += use(row.x); row.x = next(s); }",
            true,
        ),
    ] {
        let result = check(&source(body));
        assert_eq!(
            matches!(result, CompileResponse::Analyzed { .. }),
            accepted,
            "{body}: {result:?}"
        );
    }
}

#[test]
fn a_write_in_a_loop_ends_the_narrowing_of_a_field_for_the_next_round() {
    let start = r#"
        import { handler, type PatternState } from "@commonfabric/pattern-language";
        type Item = { name: string; note?: string };
        type State = { note?: string; items: Item[]; mode: "first" | "rest" };
        type List = { list: string[]; note?: string; item: { note?: string } };
        const use = (text: string): string => text;
        const clear = (s: PatternState<State>): string => { s.note = undefined; return ""; };
        const go = handler<List, PatternState<State>>((e, s) => {
          const list = e.list;
          if (s.note === undefined) return;
    "#;
    for (body, message) in [
        ("for (const t of list) { use(s.note + t); }", None),
        (
            "for (const t of list) { use(s.note); s.items.push({ name: t }); }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { s.items.push({ name: t }); use(s.note); }",
            Some("Optional is not assignable to String"),
        ),
        (
            "const note = s.note; for (const t of list) { use(note); s.items.push({ name: t }); }",
            None,
        ),
        (
            "for (const t of list) { for (const u of list) { use(s.note); } s.items.push({ name: t }); }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { use(s.note); for (const u of list) { s.items.push({ name: u }); } }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { use(s.note); list.forEach((u) => { s.items.push({ name: u }); }); }",
            Some("The loop changes `s.note`"),
        ),
        // A change to a variable or an array of the handler changes no field.
        (
            "let out = ''; for (const t of list) { out += s.note + t; use(s.note); }",
            None,
        ),
        (
            "const out: string[] = []; for (const t of list) { out.push(s.note); use(s.note + t); }",
            None,
        ),
        (
            "const out: string[] = []; for (const t of list) { use(s.note); list.forEach((u) => { out.push(u); }); }",
            None,
        ),
        (
            "const a: { x?: string } = { x: list[0] }; const b = a; if (b.x === undefined) return; for (const t of list) { use(b.x); a.x = undefined; }",
            Some("The loop changes `b.x`"),
        ),
        // No round follows the write.
        (
            "for (const t of list) { if (t === use(s.note)) { s.items.push({ name: t }); return; } }",
            None,
        ),
        (
            "for (const t of list) { if (t === use(s.note)) { s.items.push({ name: t }); break; } }",
            None,
        ),
        (
            "for (const t of list) { if (t === use(s.note)) { s.items.push({ name: t }); continue; } }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { use(s.note); s.items.push({ name: t }); break; }",
            None,
        ),
        (
            "for (const t of list) { use(s.note); s.items.push({ name: t }); if (t === '') continue; break; }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { for (const u of list) { if (u === use(s.note)) { s.items.push({ name: t }); break; } } }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { for (const u of list) { if (u === use(s.note)) { s.items.push({ name: t }); return; } } }",
            None,
        ),
        (
            "for (const t of list) { if (t === use(s.note)) { s.items.push({ name: t }); return; } for (const u of list) { use(u); } }",
            None,
        ),
        (
            "for (const t of list) { switch (s.mode) { case 'first': s.items.push({ name: use(s.note) }); return; case 'rest': break; } }",
            None,
        ),
        // Only one of two ways through a round writes.
        (
            "for (const t of list) { use(t === '' ? clear(s) : s.note); }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { use(t === '' ? s.note : clear(s)); }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { switch (s.mode) { case 'first': clear(s); break; case 'rest': use(s.note); break; } }",
            Some("The loop changes `s.note`"),
        ),
        (
            "for (const t of list) { switch (s.mode) { case 'first': use(s.note); break; case 'rest': clear(s); break; } }",
            Some("The loop changes `s.note`"),
        ),
        // The place takes an absent value too, or a callback makes its own test.
        (
            "for (const t of list) { s.items.push({ name: t, note: s.note }); }",
            None,
        ),
        (
            "for (const t of list) { const notes = list.map((u) => s.note === undefined ? u : use(s.note)); s.items.push({ name: notes.join(t) }); }",
            None,
        ),
        // Nothing can change the event.
        (
            "if (e.note === undefined || e.item.note === undefined) return; for (const t of list) { s.items.push({ name: use(e.note) + use(e.item.note) + t }); }",
            None,
        ),
        // The end of a round comes after a new test.
        (
            "for (const t of list) { s.items.push({ name: t }); if (s.note === undefined) return; use(s.note); }",
            None,
        ),
        (
            "for (const t of list) { use(s.note); switch (s.mode) { case 'first': s.mode = 'rest'; break; case 'rest': break; } }",
            Some("The loop changes `s.note`"),
        ),
    ] {
        match (check(&format!("{start} {body} }});")), message) {
            (CompileResponse::Analyzed { .. }, None) => {}
            (CompileResponse::Rejected(errors), Some(message)) => {
                assert!(errors[0].message.contains(message), "{body}: {errors:?}")
            }
            (response, _) => panic!("{body}: {response:?}"),
        }
    }
}

#[test]
fn a_call_ends_the_narrowing_of_what_the_function_can_change() {
    let source = |body: &str| {
        format!(
            "function run(given: string | undefined, list: string[]): number {{
                let x = given;
                let y = given;
                const a: {{ x?: string }} = {{ x: given }};
                const clear = (): void => {{ x = undefined; }};
                const each = (s: string): void => {{ x = undefined; }};
                const empty = (): void => {{ a.x = undefined; }};
                const read = (): string => a.x ?? '';
                if (x === undefined || y === undefined || a.x === undefined) return 0;
                {body}
            }}"
        )
    };
    for (body, accepted) in [
        ("return x.length + y.length + a.x.length;", true),
        ("read(); return x.length + a.x.length;", true),
        ("clear(); return y.length;", true),
        ("clear(); return x.length;", false),
        ("list.forEach(each); return x.length;", false),
        ("list.forEach((s) => { clear(); }); return x.length;", false),
        ("list.forEach((s) => { x = s; }); return y.length;", true),
        ("const g = clear; g(); return x.length;", false),
        ("if (list.length > 1) { clear(); } return x.length;", false),
        ("for (const s of list) { clear(); } return x.length;", false),
        ("empty(); return a.x.length;", false),
        ("list.forEach((s) => empty()); return a.x.length;", false),
        (
            "list.forEach((s) => { a.x = undefined; }); return a.x.length;",
            false,
        ),
        (
            "list.map((s) => { y = s; return s; }); return a.x.length;",
            true,
        ),
    ] {
        let response = check(&source(body));
        assert_eq!(
            matches!(response, CompileResponse::Analyzed { .. }),
            accepted,
            "{body}: {response:?}"
        );
    }
    // A function at module scope cannot assign a variable of its caller, and
    // one that changes both does.
    let writes = |inner: &str| {
        format!(
            "import {{ handler, type PatternState }} from '@commonfabric/pattern-language';
             type State = {{ count: number }};
             const bump = (s: PatternState<State>): void => {{ s.count = 1; }};
             const go = handler<{{ given?: string }}, PatternState<State>>((e, s) => {{
                let x = e.given;
                const clear = (): void => {{ {inner} x = undefined; }};
                if (x === undefined) return;
                CALL
                s.count = x.length;
                clear();
             }});"
        )
    };
    for (inner, call, accepted) in [
        ("", "bump(s);", true),
        ("bump(s);", "bump(s);", true),
        ("", "clear();", false),
        ("bump(s);", "clear();", false),
    ] {
        let response = check(&writes(inner).replace("CALL", call));
        assert_eq!(
            matches!(response, CompileResponse::Analyzed { .. }),
            accepted,
            "{inner} {call}: {response:?}"
        );
    }
    // The error says that the call in the loop is the reason.
    let CompileResponse::Rejected(errors) = check(&source(
        "let n = 0; for (const s of list) { n += x.length; clear(); } return n;",
    )) else {
        panic!("the loop reads what the call has changed");
    };
    assert!(
        errors[0].message.contains("The loop changes `x`"),
        "{errors:?}"
    );
}

#[test]
fn a_helper_first_checked_inside_a_loop_reports_only_its_own_errors() {
    let main = r#"
        const run = (list: string[]): string => {
          let mode: "first" | "rest" = "first";
          let out = "";
          for (const t of list) {
            if (mode === "rest") out += ",";
            out += join([t, t]);
            mode = "rest";
          }
          return out;
        };
        export const text = run(["a"]);
    "#;
    let join = r#"export function join(list: string[]): string {
          let out = "";
          for (const t of list) { out += TEXT; }
          return out;
        }"#;
    // Files are checked in the order of their names.
    let imported = format!("import {{ join }} from \"./z.ts\"; {main}");
    let below = |join: &str| BTreeMap::from([("main.tsx".into(), format!("{main} {join}"))]);
    let beside = |join: &str| {
        BTreeMap::from([
            ("main.tsx".into(), imported.clone()),
            ("z.ts".into(), join.into()),
        ])
    };
    let check = |modules| {
        check_types(&CompileRequest {
            entry: "main.tsx".into(),
            modules,
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Limits::default(),
        })
    };
    let (good, bad) = (join.replace("TEXT", "t"), join.replace("TEXT", "1"));
    for modules in [below(&good), beside(&good)] {
        let response = check(modules);
        assert!(
            matches!(response, CompileResponse::Analyzed { .. }),
            "{response:?}"
        );
    }
    for modules in [below(&bad), beside(&bad)] {
        let CompileResponse::Rejected(errors) = check(modules) else {
            panic!("the helper adds a number to a text");
        };
        let [error] = &errors[..] else {
            panic!("expected one error: {errors:?}");
        };
        assert_eq!(error.message, "Number is not assignable to String");
    }
}

#[test]
fn a_loop_uses_the_declared_type_of_what_it_changes() {
    let start = r#"
        import { handler, isReady, isUnavailable, type Available, type PatternState } from "@commonfabric/pattern-language";
        type Item = { name: string; note?: string };
        type Shape = { kind: "a"; a: string } | { kind: "b"; b: string };
        type State = { note?: string; title: string; count: number; items: Item[]; out: string; live: Available<string> };
        type Go = { given?: string; list: string[]; maybe?: { note?: string } };
        const use = (text: string): string => text;
        const opt = (text: string | undefined): string => text ?? "";
        const next = (text: string): string | undefined => text === "" ? undefined : text.slice(1);
        const clears = (s: PatternState<State>): boolean => { s.note = undefined; return true; };
        const go = handler<Go, PatternState<State>>(EVENT => {
          const list = e.list;
          let out = "";
          BODY
          s.out = out;
        });
    "#;
    let variable = "let x = e.given; if (x === undefined) return;";
    let constant = "const x = e.given; if (x === undefined) return;";
    let field = "if (s.note === undefined) return;";
    let shape = "let shape: Shape = { kind: 'a', a: '' };";
    let changed = |name: &str| format!("The loop changes `{name}`, so what the code before");
    for (before, body, message) in [
        // The first value of a union is known only in the first round.
        (
            "let mode: 'first' | 'rest' = 'first';",
            "for (const t of list) { if (mode === 'first') { mode = 'rest'; } else { out += ','; } out += t; }",
            None,
        ),
        (
            "let mode: 'first' | 'rest' = 'first';",
            "for (const t of list) { if (mode === 'rest') { out += ','; } mode = 'rest'; out += t; }",
            None,
        ),
        (
            "let mode: 'first' | 'rest' = 'first';",
            "for (const t of list) { if (mode === 'last') { out += ','; } mode = 'rest'; }",
            Some("invalid operands for ==="),
        ),
        (
            "let mode: 'first' | 'rest' = 'first';",
            "for (const t of list) { for (const u of list) { if (mode === 'rest') { out += u; } } mode = 'rest'; }",
            None,
        ),
        (
            shape,
            "for (const t of list) { if (shape.kind === 'a') { out += shape.a; } else { out += shape.b; } shape = { kind: 'b', b: t }; }",
            None,
        ),
        (
            shape,
            "for (const t of list) { if (shape.kind === 'b') { out += shape.b; } shape = { kind: 'b', b: t }; }",
            None,
        ),
        (
            shape,
            "for (const t of list) { switch (shape.kind) { case 'a': out += shape.a; break; case 'b': out += shape.b; break; } shape = { kind: 'b', b: t }; }",
            None,
        ),
        // The truth of a plain value narrows nothing.
        (
            "if (!s.title) return;",
            "for (const t of list) { s.items.push({ name: s.title + t }); }",
            None,
        ),
        (
            "if (!s.count) return;",
            "for (const t of list) { s.count = s.count - 1; }",
            None,
        ),
        // These take the declared type.
        (
            field,
            "for (const t of list) { s.note = (s.note ?? '') + t; }",
            None,
        ),
        (
            field,
            "for (const t of list) { if (s.note === t) { s.count += 1; } }",
            None,
        ),
        (
            variable,
            "for (const t of list) { out += x ?? '-'; x = next(t); }",
            None,
        ),
        (
            variable,
            "for (const t of list) { out += opt(x); x = next(t); }",
            None,
        ),
        (
            variable,
            "for (const t of list) { out += (x?.length ?? 0) > 1 ? t : ''; x = next(t); }",
            None,
        ),
        // A variable of the loop has the type that the last check gives.
        (
            variable,
            "for (const t of list) { const y = x; if (y !== undefined) { out += use(y); } x = next(t); }",
            None,
        ),
        (
            variable,
            "for (const t of list) { const y = x; out += use(y); x = next(t); }",
            Some("Optional is not assignable to String"),
        ),
        // A test in the loop repeats what is already known.
        (
            constant,
            "for (const t of list) { if (x) { out += '.'; } out += use(x); }",
            None,
        ),
        (
            constant,
            "for (const t of list) { out += x ? x + t : t; out += use(x); }",
            None,
        ),
        // The inner loop ends with what the outer one needs.
        (
            variable,
            "for (const t of list) { for (const u of list) { x = next(u); } if (x === undefined) return; } out += use(x);",
            None,
        ),
        (
            variable,
            "for (const t of list) { for (const u of list) { out += use(x); } x = next(t); }",
            Some(&changed("x")),
        ),
        (
            field,
            "for (const t of list) { out += use(s.note); s.items.push({ name: t }); }",
            Some(&changed("s.note")),
        ),
        // The error does not depend on what the loop changes.
        (
            field,
            "for (const t of list) { out += use(t.length); s.items.push({ name: opt(s.note) }); }",
            Some("Number is not assignable to String"),
        ),
        // The right side of a condition changes what the left side tested.
        (
            "",
            "if (s.note !== undefined && clears(s)) { out += use(s.note); }",
            Some("Optional"),
        ),
        (
            "",
            "if (s.note === undefined || !clears(s)) return; out += use(s.note);",
            Some("Optional"),
        ),
        (
            "",
            "out += s.note !== undefined && clears(s) ? use(s.note) : '';",
            Some("Optional"),
        ),
        (
            "",
            "for (const t of list) { if (s.note !== undefined && clears(s)) { out += use(s.note); } }",
            Some("Optional"),
        ),
        (
            "let x = e.given;",
            "if (x !== undefined && list.some((t) => { x = undefined; return t === 'x'; })) { out += use(x); }",
            Some("Optional"),
        ),
        (
            "",
            "if (clears(s) && s.note !== undefined) { out += use(s.note); }",
            None,
        ),
        // A guard of the authoring module can find the opposite in a later round.
        (
            "let y: Available<string> = s.live; if (!isReady(y)) return;",
            "for (const t of list) { if (isReady(y)) { out += use(y); } y = s.live; }",
            None,
        ),
        (
            "let y: Available<string> = s.live; if (!isReady(y)) return;",
            "for (const t of list) { out += use(y); y = s.live; }",
            Some(&changed("y")),
        ),
        (
            "let y: Available<string> | undefined = s.live;",
            "if (y === undefined || isUnavailable(y) || y === '') return; out += use(y);",
            None,
        ),
        // The message names the variable in the refused expression.
        (
            "let last: string | undefined = undefined; let word = e.given; if (word === undefined) return;",
            "for (const t of list) { out += (last ?? '') + use(word); last = next(t); word = next(t); }",
            Some(&changed("word")),
        ),
        // The first round knows more than the others.
        (
            "let last: string | undefined = undefined;",
            "for (const t of list) { if ((last?.length ?? 0) > 1) out += t; last = t; }",
            None,
        ),
        // The loop changes nothing, so each comparison has one result. Only
        // the test for absence is accepted then.
        (
            constant,
            "for (const t of list) { out += use(x) + (x === undefined ? 'a' : t); }",
            None,
        ),
        (
            "let mode: 'first' | 'rest' = 'first';",
            "for (const t of list) { out += mode === 'rest' ? 'a' : t; }",
            Some("compared literals have no overlap"),
        ),
        // A function declaration can be called before the test too.
        (
            "const x = e.given;",
            "if (x !== undefined) { out += f(); } out += f(); function f(): string { return use(x); }",
            Some("Optional is not assignable to String"),
        ),
        (
            "",
            "if (e.given !== undefined) { out += f(); } out += f(); function f(): string { return use(e.given); }",
            Some("Optional is not assignable to String"),
        ),
        // Nothing can change the event.
        (
            "if (e.maybe === undefined || e.maybe.note === undefined) return;",
            "for (const t of list) { s.items.push({ name: use(e.maybe.note) + t }); }",
            None,
        ),
        (
            "if (e.given === undefined) return;",
            "list.forEach((t) => { s.items.push({ name: use(e.given) + t }); });",
            None,
        ),
    ] {
        for event in ["(e, s) =>", "function (e, s)"] {
            let source = start
                .replace("EVENT =>", event)
                .replace("BODY", &format!("{before} {body}"));
            match (check(&source), message) {
                (CompileResponse::Analyzed { .. }, None) => {}
                (CompileResponse::Rejected(errors), Some(message)) => assert!(
                    errors[0].message.contains(message),
                    "{before} {body}: {errors:?}"
                ),
                (response, _) => panic!("{before} {body}: {response:?}"),
            }
        }
    }
}

#[test]
fn the_code_after_a_switch_runs_after_a_break() {
    let start = r#"
        type Mode = "first" | "rest";
        function use(x: string): string { return x; }
    "#;
    for (body, accepted) in [
        (
            "function f(x: string | undefined, m: Mode): string { if (x === undefined) { switch (m) { case 'first': break; case 'rest': break; } } return use(x); }",
            false,
        ),
        (
            "function f(x: string | undefined, m: Mode): string { if (x === undefined) { switch (m) { case 'first': return ''; case 'rest': return 'b'; } } return use(x); }",
            true,
        ),
        (
            "function f(x: string | undefined, m: Mode): string { if (x === undefined) { switch (m) { case 'first': return ''; case 'rest': break; } } return use(x); }",
            false,
        ),
        (
            "function f(x: string[], m: Mode): string { switch (m) { case 'first': for (const s of x) { break; } return 'a'; case 'rest': return 'b'; } }",
            true,
        ),
        (
            "function f(m: Mode): string { switch (m) { case 'first': return 'a'; case 'rest': break; } }",
            false,
        ),
        // A test before the `switch` holds after it.
        (
            "function f(x: string | undefined, m: Mode): string { if (x === undefined) return ''; switch (m) { case 'first': break; case 'rest': break; } return use(x); }",
            true,
        ),
        (
            "function f(x: string | undefined, m: Mode): string { let y = x; if (y === undefined) return ''; switch (m) { case 'first': y = undefined; break; case 'rest': break; } return use(y); }",
            false,
        ),
        // The value of a case is that of the variable, until a test assigns it.
        (
            "function f(x: string | undefined, all: string[]): string { let y = x; switch (y) { case all.map((t) => t).join(''): return ''; case undefined: return ''; default: return use(y); } }",
            true,
        ),
        (
            "function f(x: string | undefined, all: string[]): string { let y = x; switch (y) { case all.map((t) => { y = undefined; return t; }).join(''): return ''; case undefined: return ''; default: return use(y); } }",
            false,
        ),
    ] {
        let result = check(&format!("{start} {body}"));
        assert_eq!(
            matches!(result, CompileResponse::Analyzed { .. }),
            accepted,
            "{body}: {result:?}"
        );
    }
}

#[test]
fn template_interpolation_preserves_narrowing_and_exhaustiveness() {
    let source = r#"
        type Shape={kind:"a";x:string}|{kind:"b";y:number};
        function read(s:Shape) {
            const tag=`${s.kind}`;
            switch(s.kind) {
                case "a":return `${tag}${s.x}`;
                case "b":return `${tag}${s.y}`;
            }
        }
        function status(x:"on"|"off") {
            const label=`${x}`;
            switch(x) {case "on":return label;case "off":return "off";}
        }
    "#;
    assert!(matches!(check(source), CompileResponse::Analyzed { .. }));
    for invalid in [
        source.replace("s.x", "s.y"),
        source.replace("case \"off\":return \"off\";", ""),
    ] {
        assert!(matches!(check(&invalid), CompileResponse::Rejected(_)));
    }
}

#[test]
fn template_interpolation_rejects_nonprintable_alternatives() {
    for ty in [
        "Item",
        "Principal",
        "{x:number}",
        "number[]",
        "undefined",
        "null",
    ] {
        let source = format!(
            r#"
            import type {{Principal}} from '@commonfabric/pattern-language';
            interface Item {{ name:string }}
            function show(x:string|{ty}) {{return `${{x}}`;}}
        "#
        );
        let CompileResponse::Rejected(ds) = check(&source) else {
            panic!("accepted {ty}")
        };
        assert!(
            ds.iter().any(|d| d.message.contains("printable scalar")
                || d.message.contains("tagged record union")),
            "{ty}: {ds:?}"
        );
    }
}

fn reject_collection_key(body: &str) {
    let source = format!("function read(){{{body}}}");
    let CompileResponse::Rejected(ds) = check(&source) else {
        panic!("accepted {body}")
    };
    assert!(
        ds.iter()
            .any(|d| d.rule == "Type error" && d.message.contains("scalar key")),
        "{body}: {ds:?}"
    );
}

#[test]
fn collection_keys_reject_array_set_elements() {
    reject_collection_key("const seen = new Set<string[]>();");
}

#[test]
fn collection_keys_reject_array_map_keys() {
    reject_collection_key("const seen = new Map<string[], number>();");
}

#[test]
fn collection_keys_reject_inferred_contextual_and_nested_objects() {
    for body in [
        "const a: string[] = []; const seen = new Set([a]);",
        "const pairs: [string[], number][] = []; const seen = new Map(pairs);",
        "const seen: Set<{ name: string }> = new Set();",
        "const seen = new Map<readonly string[], number>();",
        "const seen = new Set<Map<string, number>>();",
        "const seen = new Map<Set<string>, number>();",
        "const seen = new Set<{tag:'a'} | {tag:'b'}>();",
        "const seen = new Set<[string, number]>();",
        "const seen = new Set<unknown>();",
        "const seen = new Set<Uint8Array>();",
        "const seen = new Map<string[] | undefined, boolean>();",
        "interface Local { name: string } const seen = new Set<Local>();",
    ] {
        reject_collection_key(body);
    }
}

#[test]
fn typed_map_pairs_allow_mixed_scalars_but_collections_stay_local() {
    let source = r#"function read(){const m=new Map<string,number>([["n",1]]);return m.get("n");}"#;
    assert!(matches!(check(source), CompileResponse::Analyzed { .. }));
    assert!(matches!(
        check(&source.replace("\"n\",1", "1,\"n\"")),
        CompileResponse::Rejected(_)
    ));
    for ty in ["Map<string,number>", "Set<number>"] {
        let source = format!(
            "import {{pattern}} from '@commonfabric/pattern-language'; pattern<{{data:{ty}}},{{}}>(()=>({{}}))"
        );
        let CompileResponse::Rejected(ds) = check(&source) else {
            panic!("stored {ty}")
        };
        assert!(
            ds.iter()
                .any(|d| d.message.contains("Map and Set are local")),
            "{ds:?}"
        );
    }
}

#[test]
fn inherited_fields_require_the_same_type_and_wrappers() {
    for field in [
        "'only'",
        "PerUser<string>",
        "Confidential<string,readonly []>",
        "Default<string,'x'>",
    ] {
        let source = format!(
            "import type {{PerUser,Confidential,Default}} from '@commonfabric/pattern-language'; interface Base {{name:string}} interface Child extends Base {{name:{field}}}"
        );
        assert!(
            matches!(check(&source), CompileResponse::Rejected(_)),
            "{source}"
        );
    }
}

#[test]
fn wrappers_show_the_canonical_type_in_the_diagnostic() {
    let prefix = "import type {Wish,PerSpace,PerUser,Writable,Confidential,Default} from '@commonfabric/pattern-language'; type Team=readonly []; ";
    let source = |ty: &str| format!("{prefix} type Input={{value:{ty}}}");
    let ordered = "PerUser<Confidential<Default<number, 0>, Team>>";
    assert!(matches!(
        check(&source(ordered)),
        CompileResponse::Analyzed { .. }
    ));
    assert!(matches!(
        check(&source(
            "Wish<PerSpace<Writable<Confidential<Default<number,0>,Team>>>, 'space', 'total'>"
        )),
        CompileResponse::Analyzed { .. }
    ));
    for (ty, fix) in [
        ("Confidential<PerUser<Default<number,0>>,Team>", ordered),
        ("Writable<PerUser<number>>", "PerUser<Writable<number>>"),
        (
            "PerSpace<Wish<number,'space','total'>>",
            "Wish<PerSpace<number>, 'space', 'total'>",
        ),
        (
            "Default<Confidential<number,Team>,0>",
            "Confidential<Default<number, 0>, Team>",
        ),
    ] {
        let CompileResponse::Rejected(ds) = check(&source(ty)) else {
            panic!("accepted {ty}")
        };
        assert!(ds.iter().any(|d| d.message.contains(fix)), "{ds:?}");
    }
    for ty in ["PerUser<PerSpace<number>>", "Default<Default<number,0>,0>"] {
        assert!(
            matches!(check(&source(ty)), CompileResponse::Rejected(_)),
            "{ty}"
        );
    }
}

#[test]
fn tagged_union_rejects_overlapping_tags_and_inconsistent_common_fields() {
    for second in ["'both'", "'other'"] {
        let source = format!(
            "type Item={{kind:'thread'|'both';size:number}}|{{kind:{second};size:string}};function read(i:Item){{return i.size}}"
        );
        assert!(
            matches!(check(&source), CompileResponse::Rejected(_)),
            "{source}"
        );
    }
}

#[test]
fn handler_annotation_must_match_both_state_and_event() {
    let prefix =
        "import {handler,type Verb} from '@commonfabric/pattern-language';type State={n:number};";
    for signature in [
        "(state:State)=>Verb<number>",
        "(state:{n:0})=>Verb<void>",
        "(state:{n:number;extra:string})=>Verb<void>",
    ] {
        let source =
            format!("{prefix}const act:{signature}=handler<void,State>((_,s)=>{{s.n=1}});");
        assert!(
            matches!(check(&source), CompileResponse::Rejected(_)),
            "{signature}"
        );
    }
}

#[test]
fn reordered_types_expand_scope_aliases_and_keep_generic_policy_names() {
    let prefix = "import type {PerUser,Default,Confidential} from '@commonfabric/pattern-language'; type Team=readonly []; type Private<T>=Confidential<T,Team>; type Scoped=PerUser<number>;";
    for (written, fix) in [
        ("Private<PerUser<number>>", "PerUser<Private<number>>"),
        (
            "Confidential<Scoped,Team>",
            "PerUser<Confidential<number, Team>>",
        ),
    ] {
        let src = format!("{prefix} type Input={{n:{written}}}");
        let CompileResponse::Rejected(ds) = check(&src) else {
            panic!("{src}")
        };
        assert!(ds[0].message.contains(fix), "{ds:?}");
    }
}

#[test]
fn html_to_markdown_takes_one_string() {
    for (parameter, arguments, accepted) in [
        ("string", "html", true),
        ("string", "html, {}", false),
        ("string", "", false),
        ("number", "html", false),
        ("string | undefined", "html", false),
        ("string | undefined", "html ?? ''", true),
    ] {
        let source = format!(
            "import {{htmlToMarkdown}} from '@commonfabric/pattern-language'; \
             function show(html: {parameter}): string {{ return htmlToMarkdown({arguments}) }}"
        );
        assert_eq!(
            matches!(check(&source), CompileResponse::Analyzed { .. }),
            accepted,
            "{source}"
        );
    }
}

#[test]
fn json_stringify_checks_nested_values_and_references() {
    let src = "import type {Principal} from '@commonfabric/pattern-language'; interface Item { name: string } ";
    for (ty, accepted) in [
        ("{items: {name: string}[]}", true),
        ("{items: Item[]}", false),
        ("{items: {member?: Principal}[]}", false),
    ] {
        let text = format!("{src}function show(value: {ty}) {{ return JSON.stringify(value) }}");
        assert_eq!(
            matches!(check(&text), CompileResponse::Analyzed { .. }),
            accepted,
            "{text}"
        );
    }
}

#[test]
fn json_stringify_refuses_an_absent_value() {
    for (ty, value, accepted) in [
        ("string", "value", false),
        ("string", "value ?? \"\"", true),
        ("{ name?: string }", "value ?? {}", true),
        ("string", "{ value, other: undefined }", true),
    ] {
        let source = format!("function show(value?: {ty}) {{ return JSON.stringify({value}) }}");
        match check(&source) {
            CompileResponse::Analyzed { .. } if accepted => {}
            CompileResponse::Rejected(ds) if !accepted => {
                assert!(ds[0].message.contains("Narrow the value"), "{ds:?}")
            }
            response => panic!("{source}: {response:?}"),
        }
    }
}

#[test]
fn json_parse_reads_only_types_that_json_can_write() {
    let prefix = "import type {Principal, RequiresIntegrity} from '@commonfabric/pattern-language'; \
        interface Item { name: string; done?: boolean } ";
    for (ty, accepted) in [
        ("boolean", true),
        ("(1 | 2)[]", true),
        ("readonly string[]", true),
        ("[string, { size: number }]", true),
        ("Item[]", true),
        ("{ kind: 'a'; n: number } | { kind: 'b' }", true),
        ("'all' | number", true),
        ("{ closed: string | null; left?: number | null }", true),
        ("(null | [number, null])[]", true),
        ("Principal", false),
        ("Principal | null", false),
        ("{ by?: Principal }[]", false),
        ("[string, Principal]", false),
        ("{ total: bigint }", false),
        ("Map<string, number>", false),
        (
            "{ title: RequiresIntegrity<string, readonly [{type: 'x'}]> }",
            false,
        ),
    ] {
        for source in [
            format!(
                "{prefix}function read(text: string) {{ const value: {ty} = JSON.parse(text); return value }}"
            ),
            format!("{prefix}function read(text: string) {{ return JSON.parse(text) as {ty} }}"),
        ] {
            match check(&source) {
                CompileResponse::Analyzed { .. } if accepted => {}
                CompileResponse::Rejected(ds) if !accepted => {
                    assert!(
                        ds[0].message.starts_with("JSON.parse reads"),
                        "{source}: {ds:?}"
                    )
                }
                response => panic!("{source}: {response:?}"),
            }
        }
    }
}

#[test]
fn decode_reads_an_unknown_value_as_a_written_type() {
    let prefix = "import {decode, type Principal} from '@commonfabric/pattern-language'; \
        interface Item { name: string; note?: string } ";
    let unknown = "Only a value from parsed JSON can have the type `unknown`";
    let checked = "Check a value of type `unknown` with `decode<Order>(item)`";
    let absent = "This value of type `unknown` can be absent. Compare it with `undefined` first.";
    let types = "decode reads booleans, numbers, strings, and arrays";
    for (body, message) in [
        (
            "const r = decode<Item>(x); return r.status === 'fulfilled' ? r.value.name : r.reason",
            None,
        ),
        (
            "const r = decode<string | null>(x); return r.status === 'rejected' ? r.reason : r.value ?? undefined",
            None,
        ),
        (
            "const r = decode<unknown[]>(x); if (r.status === 'rejected') return r.reason; const first = r.value[0]; return first === undefined ? 'none' : JSON.stringify(first)",
            None,
        ),
        (
            "const r = decode<[string, number]>(x); return r.status === 'rejected' ? r.reason : r.value[0]",
            None,
        ),
        (
            "const r = decode<{ at: 'home' } | { at: 'work'; floor: number }>(x); return r.status === 'rejected' ? r.reason : r.value.at",
            None,
        ),
        ("return JSON.stringify(x)", None),
        (
            "return decode(x)",
            Some("write the type of the item, as in decode<Order>(item)"),
        ),
        ("return decode<Item>('{}')", Some(unknown)),
        ("return decode<Item>([x])", Some(unknown)),
        ("return decode<Item>([x].at(0))", Some(absent)),
        (
            "const made: unknown = 1; return JSON.stringify(made)",
            Some(unknown),
        ),
        (
            "const both: unknown[] = [x, 1]; return JSON.stringify(both)",
            Some(unknown),
        ),
        // `??` replaces only an absent value, and `x` is never absent.
        ("return x ?? 1", None),
        ("return Boolean(x)", Some(checked)),
        ("return Boolean([x].at(0))", Some(checked)),
        (
            "return decode<unknown | null>(x)",
            Some("`unknown` covers every value"),
        ),
        (
            "return decode<string | unknown>(x)",
            Some("`unknown` covers every value"),
        ),
        (
            "const first = [x].at(0); return first === undefined ? 'none' : JSON.stringify(first)",
            None,
        ),
        ("return decode<Principal>(x)", Some(types)),
        ("return decode<Item | undefined>(x)", Some(types)),
        ("return decode<bigint>(x)", Some(types)),
        ("const r = decode<Item>(x); return r.value.name", Some("")),
    ] {
        let source = format!("{prefix}function read(x: unknown) {{ {body} }}");
        match (check(&source), message) {
            (CompileResponse::Analyzed { .. }, None) => {}
            (CompileResponse::Rejected(ds), Some(message)) => {
                assert!(ds[0].message.starts_with(message), "{source}: {ds:?}")
            }
            (response, _) => panic!("{source}: {response:?}"),
        }
    }
}

#[test]
fn a_test_for_the_last_case_keeps_what_is_known_about_the_records_around_it() {
    let source = |body: &str| {
        format!(
            r#"
            type Inner = {{ kind: "a"; x: number }} | {{ kind: "b"; y: string }};
            type Outer = {{ tag: "x"; inner: Inner; z: number }} | {{ tag: "y"; n: number }};
            type Nested = {{ tag: "x"; inner: Inner }} | {{ tag: "y"; inner: Inner }};
            type Partly = {{ tag: "x"; opt?: string }} | {{ tag: "y"; n: number }};
            type Maybe = {{ tag: "x"; opt?: Inner; z: number }} | {{ tag: "y"; n: number }};
            function made(s: string): Inner | undefined {{
                if (s === "") return undefined;
                return {{ kind: "a", x: 1 }};
            }}
            function run(v: Outer, p: Partly, q: Maybe, r: Inner | undefined, t: Inner | null, list: string[]): number {{
                let out = 0;
                {body}
                return out;
            }}
            "#
        )
    };
    for body in [
        "if (v.tag === 'x') { if (v.inner.kind === 'a') out = v.inner.x; else if (v.inner.kind === 'b') out = v.inner.y.length; }",
        "if (v.tag === 'x') { if (v.inner.kind !== 'a' && v.inner.kind !== 'b') out = 1; out = v.z; }",
        "out = v.tag !== 'x' ? v.n : v.inner.kind === 'a' ? v.inner.x : v.inner.kind === 'b' ? 2 : v.z;",
        "if (v.tag === 'x') { switch (v.inner.kind) { case 'a': out = v.inner.x; break; case 'b': out = v.inner.y.length; break; } out += v.z; }",
        "if (r === undefined) out = 1; else if (r.kind === 'a') out = r.x; else if (r.kind === 'b') out = r.y.length;",
        "if (t === null) out = 1; else if (t.kind === 'a') out = t.x; else if (t.kind === 'b') out = t.y.length;",
        "out = r === undefined ? 1 : r.kind === 'a' ? r.x : r.kind === 'b' ? r.y.length : 3;",
        "if (r !== undefined) { switch (r.kind) { case 'a': out = r.x; break; case 'b': out = r.y.length; break; } }",
        "if (r) { if (r.kind === 'a') { out = r.x; } else if (r.kind === 'b') { out = 2; } else { out = 3; } }",
        "if (v.tag === 'y') { const o: { m?: string } = {}; if (o.m === undefined) { if (o.m) out = v.n; } }",
        "if (p.tag === 'x') { if (p.opt === undefined) out = 1; else if (p.opt) out = 2; if (p.opt === undefined && p.opt) out = 3; }",
        // The code after the last case still knows the records around it.
        "if (v.tag === 'x') { if (v.inner.kind === 'a') {} else if (v.inner.kind === 'b') {} else { if (v.inner.kind === 'a') out = v.inner.x + v.z; } }",
        "if (v.tag === 'x') { if (v.inner.kind === 'a') return 1; else if (v.inner.kind === 'b') {} out = v.inner.y.length + v.z; }",
        "if (q.tag === 'x' && q.opt !== undefined) { if (q.opt.kind === 'a') return 1; if (q.opt.kind === 'b') return 2; out = q.z; }",
        "if (q.tag === 'x' && q.opt !== undefined) { if (q.opt.kind === 'a') {} else if (q.opt.kind === 'b') {} else { out = q.z; } out += q.z; }",
        // A later round of a loop has another value, also of the record around.
        "let i: Inner = { kind: 'a', x: 1 }; for (const s of list) { if (i.kind === 'a') { i = { kind: 'b', y: s }; } else { out = i.y.length; } }",
        "let n: Nested = { tag: 'x', inner: { kind: 'a', x: 1 } }; for (const s of list) { if (n.inner.kind === 'b') { out = n.inner.y.length; } else { n = { tag: 'y', inner: { kind: 'b', y: s } }; } }",
        "let u = made(''); if (u === undefined || u.kind !== 'b') return 0; for (const s of list) { if (u !== undefined && u.kind === 'a') { out = u.x; } u = made(s); }",
        // Every way out of the tests that goes on leaves the last case.
        "let c: Inner | undefined = r; if (c === undefined) { return 1; } else if (c.kind === 'a') { c = { kind: 'b', y: '' }; return 2; } else if (c.kind === 'b') { out = c.y.length; } out += c.y.length;",
    ] {
        let result = check(&source(body));
        assert!(
            matches!(result, CompileResponse::Analyzed { .. }),
            "{body}: {result:?}"
        );
    }
    // Each program is refused at the mark.
    for (body, message) in [
        (
            "if (v.tag === 'x') { if (v.inner.kind === 'a') {} else if (v.inner.kind === 'b') {} else { out = ^v.n; } }",
            "unknown field n",
        ),
        (
            "if (v.tag === 'x') { if (v.inner.kind === 'a') {} else if (v.inner.kind === 'b') { out = ^v.inner.x; } }",
            "unknown field x",
        ),
        (
            "if (r === undefined) {} else if (r.kind === 'a') {} else if (r.kind === 'b') out = ^r.x;",
            "unknown field x",
        ),
        (
            "if (r !== undefined) { switch (r.kind) { case 'a': break; case 'b': out = ^r.x; break; } }",
            "unknown field x",
        ),
        (
            "if (q.tag === 'x' && q.opt !== undefined) { if (q.opt.kind === 'a') {} else if (q.opt.kind === 'b') {} else { out = ^q.n; } }",
            "unknown field n",
        ),
        // What follows the tests knows no more than before them.
        (
            "if (v.tag === 'x') { if (v.inner.kind === 'a') {} else if (v.inner.kind === 'b') {} out = ^v.inner.x; }",
            "unknown field x",
        ),
        (
            "let c: Inner | undefined = r; if (c === undefined) { return 1; } else if (c.kind === 'a') { c = undefined; } else if (c.kind === 'b') { out = c.y.length; } out += ^c.y.length;",
            "narrow the receiver",
        ),
        (
            "let c: Inner | undefined = r; if (c === undefined) { return 1; } else if (c.kind === 'a') { return 2; } else if (c.kind === 'b') { c = { kind: 'a', x: 1 }; } out += ^c.y.length;",
            "unknown field y",
        ),
    ] {
        let marked = source(body);
        let place = marked
            .lines()
            .enumerate()
            .find_map(|(line, text)| Some((line + 1, text.find('^')? + 1)))
            .unwrap();
        let CompileResponse::Rejected(ds) = check(&marked.replace('^', "")) else {
            panic!("accepted {body}")
        };
        assert!(ds[0].message.contains(message), "{body}: {ds:?}");
        assert_eq!((ds[0].line, ds[0].column), place, "{body}: {ds:?}");
    }
}

#[test]
fn mixed_optional_chain() {
    let source = r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
type State = { a?: { b: { c: string } } };
export default pattern((s: PatternState<State>) => ({ value: s.a?.b.c ?? "absent" }));"#;
    for invalid in [
        source.replace("s.a?.b", "(s.a?.b)"),
        source.replace("b:", "b?:"),
    ] {
        let CompileResponse::Rejected(ds) = check(&invalid) else {
            panic!("accepted {invalid}")
        };
        assert!(
            ds.iter().any(|d| d.message.contains("narrow the receiver")),
            "{ds:?}"
        );
    }
    assert!(matches!(check(source), CompileResponse::Analyzed { .. }));
}

const STEP: &str = r#"
    type Kind = "a" | "b" | "c";
    type Step = { kind: "add"; by: number } | { kind: "take"; by: number } | { kind: "stop"; why: string };
"#;

#[test]
fn a_case_narrows_the_value_and_the_record_that_holds_it() {
    for body in [
        "switch (s.kind) { case 'add': case 'take': return s.by; case 'stop': return s.why.length; }",
        "switch (s.kind) { case 'stop': return s.why.length; default: return s.by; }",
        "switch (s.kind) { default: return s.by; case 'stop': return s.why.length; }",
        "switch (s.kind) { case 'stop': return 0; case 'add': default: return s.by; }",
        // A case that ends elsewhere leaves out its variant after the `switch`.
        "switch (s.kind) { case 'stop': return 0; case 'add': case 'take': break; } return s.by;",
    ] {
        let result = check(&format!(
            "{STEP} export function f(s: Step): number {{ {body} }}"
        ));
        assert!(
            matches!(result, CompileResponse::Analyzed { .. }),
            "{body}: {result:?}"
        );
    }
    for body in [
        "switch (s.kind) { case 'add': case 'stop': return s.by; case 'take': return 1; }",
        "switch (s.kind) { case 'add': return 1; default: return s.by; }",
        "switch (s.kind) { case 'add': break; default: } return s.by;",
    ] {
        let result = check(&format!(
            "{STEP} export function f(s: Step): number {{ {body} }}"
        ));
        assert!(
            matches!(result, CompileResponse::Rejected(_)),
            "accepted {body}"
        );
    }
}

#[test]
fn a_switch_over_every_case_keeps_what_is_known_around_its_value() {
    for (body, accepted) in [
        (
            "if (o.tag === 'x') { switch (o.step.kind) { case 'add': return o.step.by; case 'take': return 2; case 'stop': return 3; } } return o.n;",
            true,
        ),
        (
            "switch (o.tag) { case 'x': switch (o.step.kind) { case 'stop': return 1; case 'add': case 'take': return o.step.by; } case 'y': return o.n; }",
            true,
        ),
        (
            "if (s === undefined) { return 0; } else { switch (s.kind) { case 'add': case 'take': return s.by; case 'stop': return 1; } }",
            true,
        ),
        // After the `switch`, what its cases exclude is excluded.
        (
            "if (o.tag === 'y') return o.n; switch (o.step.kind) { case 'stop': return 1; case 'add': case 'take': break; } return o.step.by;",
            true,
        ),
        (
            "if (o.tag === 'y') return o.n; switch (o.step.kind) { case 'stop': break; case 'add': case 'take': return 1; } return o.step.by;",
            false,
        ),
        // A test that changes the state ends what the tests show about a field.
        (
            "switch (p.at) { case undefined: return 1; default: return p.at; }",
            true,
        ),
        (
            "switch (p.at) { case clear(p): return 1; case undefined: return 2; default: return p.at; }",
            false,
        ),
    ] {
        let result = check(&format!(
            "import type {{ PatternState }} from '@commonfabric/pattern-language';
            {STEP}
            type Outer = {{ tag: 'x'; step: Step }} | {{ tag: 'y'; n: number }};
            function clear(p: PatternState<{{ at?: number }}>): number {{ p.at = undefined; return 1; }}
            export function f(o: Outer, s: Step | undefined, p: PatternState<{{ at?: number }}>): number {{ {body} }}"
        ));
        assert_eq!(
            matches!(result, CompileResponse::Analyzed { .. }),
            accepted,
            "{body}: {result:?}"
        );
    }
}

#[test]
fn a_switch_names_a_case_that_is_missing_repeated_or_impossible() {
    for (parameter, cases, message) in [
        (
            "Kind",
            "case 'a': break; case 'b': break;",
            "non-exhaustive",
        ),
        (
            "Kind | undefined",
            "case 'a': case 'b': case 'c': break;",
            "non-exhaustive",
        ),
        ("boolean", "case true: break;", "non-exhaustive"),
        (
            "Kind",
            "case 'a': break; case 'z': break; default:",
            "invalid operands",
        ),
        ("string", "case 1: break;", "invalid operands"),
        (
            "string",
            "case 'a': break; case 'a': break;",
            "duplicate case",
        ),
        ("number", "case 1: x + 1; case 2: break;", "end each case"),
        (
            "string",
            "case 'a': if (x === 'a') break; default:",
            "end each case",
        ),
    ] {
        let source = format!(
            "{STEP} export function f(x: {parameter}): void {{ switch (x) {{ {cases} }} }}"
        );
        let CompileResponse::Rejected(errors) = check(&source) else {
            panic!("accepted {cases}");
        };
        assert!(errors[0].message.contains(message), "{cases}: {errors:?}");
    }
    for (parameter, cases) in [
        ("string", "case 'a': break;"),
        ("number", "case 1: case 2: break;"),
        (
            "string | undefined",
            "case 'a': break; case undefined: break;",
        ),
        (
            "Kind | undefined",
            "case 'a': case 'b': case 'c': case undefined: break;",
        ),
        ("boolean", "case true: break; case false: break;"),
    ] {
        let source = format!(
            "{STEP} export function f(x: {parameter}): void {{ switch (x) {{ {cases} }} }}"
        );
        let result = check(&source);
        assert!(
            matches!(result, CompileResponse::Analyzed { .. }),
            "{cases}: {result:?}"
        );
    }
}

#[test]
fn a_function_needs_a_return_where_its_end_can_be_reached() {
    for (body, accepted) in [
        ("while (true) { if (x === 'a') return 1; }", true),
        ("for (;;) { if (x === 'a') return 1; }", true),
        ("do { if (x === 'a') return 1; } while (true);", true),
        ("while (true) { for (;;) { break; } }", true),
        (
            "while (true) { switch (x) { case 'a': break; default: return 1; } }",
            true,
        ),
        ("while (true) { if (x === 'a') break; }", false),
        ("while (x === 'a') { return 1; }", false),
        ("for (; x === 'a';) { return 1; }", false),
        ("for (const y of [1]) { return y; }", false),
        ("do { if (x === 'a') return 1; } while (x === 'b');", false),
        ("switch (x) { case 'a': return 1; }", false),
        ("switch (x) { case 'a': break; default: return 1; }", false),
        ("switch (x) { case 'a': return 1; default: }", false),
        ("if (x === 'a') { return 1; }", false),
    ] {
        let result = check(&format!(
            "export function f(x: string): number {{ {body} }}"
        ));
        assert_eq!(
            matches!(result, CompileResponse::Analyzed { .. }),
            accepted,
            "{body}: {result:?}"
        );
        if let CompileResponse::Rejected(errors) = result {
            assert!(
                errors[0].message.contains("can end without a `return`"),
                "{body}: {errors:?}"
            );
        }
    }
    let generic = "export function f<T extends 'a' | 'b'>(x: T): number { switch (x) { case 'a': return 1; case 'b': return 2; } }";
    let result = check(generic);
    assert!(
        matches!(result, CompileResponse::Analyzed { .. }),
        "{result:?}"
    );
}

#[test]
fn a_comma_separates_steps_and_not_values() {
    let source =
        |body: &str| format!("export function f(x: number): number {{ {body} return x; }}");
    let result = check(&source("for (let i = 0, j = x; i < j; i++, j--) {}"));
    assert!(
        matches!(result, CompileResponse::Analyzed { .. }),
        "{result:?}"
    );
    assert!(matches!(
        check(&source("const y = (x, 2);")),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn a_case_keeps_what_an_assignment_in_it_changed() {
    let source = |cases: &str, rest: &str| {
        check(&format!(
            "export function f(k: string, y: string | undefined): string {{
                let x: string | undefined = y;
                if (x === undefined) return '';
                switch (k) {{ {cases} }}
                {rest}
            }}"
        ))
    };
    for (cases, rest) in [
        (
            "case 'a': x = undefined; break; case 'b': return x;",
            "return '';",
        ),
        ("case 'a': x = undefined; return ''; default:", "return x;"),
        ("case 'a': case 'b': return x; default:", "return x;"),
    ] {
        let result = source(cases, rest);
        assert!(
            matches!(result, CompileResponse::Analyzed { .. }),
            "{cases}: {result:?}"
        );
    }
    for (cases, rest) in [
        // Without `break` the second case would run after the assignment.
        ("case 'a': x = undefined; case 'b': return x;", "return '';"),
        (
            "case 'a': x = undefined; break; case 'b': break;",
            "return x;",
        ),
        ("case 'a': break; case 'b': x = undefined;", "return x;"),
        (
            "case 'a': case 'b': x = undefined; break; default:",
            "return x;",
        ),
    ] {
        let result = source(cases, rest);
        assert!(
            matches!(result, CompileResponse::Rejected(_)),
            "accepted {cases}"
        );
    }
}

#[test]
fn a_byte_conversion_writes_its_options_in_the_call() {
    let options = "write the options of toBase64 in the call, as constants: \
                   alphabet: \"base64\" or \"base64url\", omitPadding: true or false";
    for (body, refusal) in [
        ("bytes.toBase64({ alphabet: 'base64url' })", None),
        (
            "bytes.toBase64({ omitPadding: true, alphabet: 'base64' })",
            None,
        ),
        (
            "new TextDecoder('UTF-8', { fatal: true }).decode(bytes)",
            None,
        ),
        (
            "new TextDecoder().decode(new TextEncoder().encode('a'))",
            None,
        ),
        ("bytes.toBase64({ alphabet: 'base32' })", Some(options)),
        ("bytes.toBase64({ omitPadding: 'yes' })", Some(options)),
        ("bytes.toBase64({ padding: false })", Some(options)),
        (
            "bytes.toBase64({ ...{ omitPadding: true } })",
            Some(options),
        ),
        (
            "bytes.toBase64({ omitPadding: bytes.length > 3 })",
            Some(options),
        ),
        (
            "Uint8Array.fromBase64('AA', { lastChunkHandling: 'strict' }).toHex()",
            Some(
                "write the options of fromBase64 in the call, as constants: \
                 alphabet: \"base64\" or \"base64url\"",
            ),
        ),
        (
            "new TextDecoder('utf-8', { stream: true }).decode(bytes)",
            Some(
                "write the options of TextDecoder in the call, as constants: \
                 fatal: true or false, ignoreBOM: true or false",
            ),
        ),
        (
            "new TextDecoder('latin1').decode(bytes)",
            Some("TextDecoder reads \"utf-8\" only"),
        ),
        (
            "new TextEncoder('utf-8').encode('a').toHex()",
            Some("wrong constructor arity"),
        ),
        (
            "new TextEncoder<string>().encode('a').toHex()",
            Some("TextEncoder takes no type argument"),
        ),
        ("sha256(bytes).toHex()", None),
        (
            "sha256('a').toHex()",
            Some("String is not assignable to Bytes"),
        ),
        (
            "Uint8Array.fromHex(bytes).toHex()",
            Some("Bytes is not assignable to String"),
        ),
        (
            "new TextDecoder().decode('a')",
            Some("String is not assignable to Bytes"),
        ),
    ] {
        let source = format!(
            "import {{sha256}} from '@commonfabric/pattern-language'; \
             function read(bytes: Uint8Array): string {{ return {body} }}"
        );
        match (check(&source), refusal) {
            (CompileResponse::Analyzed { .. }, None) => {}
            (CompileResponse::Rejected(ds), Some(refusal)) => {
                assert_eq!(ds[0].message, refusal, "{body}")
            }
            (response, _) => panic!("{body}: {response:?}"),
        }
    }
}

#[test]
fn a_value_that_can_be_null_says_how_to_check_it() {
    let read = |body| {
        format!(
            "type Note = {{ text?: string }};
             function text(x: string | null): string {{ return {body} }}
             function note(x: string | null): Note {{ return {{ text: 'a' }} }}"
        )
    };
    let check_first = "The value can be `null`, and this type does not allow it. Check the value \
                       with `=== null` first. `??` replaces an absent value and keeps `null`.";
    for (body, refusal) in [
        ("x", check_first),
        ("x ?? 'none'", check_first),
        ("null", "This type does not allow `null`."),
    ] {
        let CompileResponse::Rejected(ds) = check(&read(body)) else {
            panic!("accepted {body}")
        };
        assert_eq!(ds[0].message, refusal, "{body}");
    }
    let absent = read("x || 'none'").replace("{ text: 'a' }", "{ text: null }");
    let CompileResponse::Rejected(ds) = check(&absent) else {
        panic!("accepted {absent}")
    };
    assert_eq!(
        ds[0].message,
        "This type allows an absent value and not `null`. Write `undefined`, or leave the field \
         out."
    );
    let keep = "function keep(x: string | null): string | null { return x ?? undefined }";
    let response = check(keep);
    assert!(
        matches!(response, CompileResponse::Analyzed { .. }),
        "{response:?}"
    );
    for body in ["x === null ? 'none' : x", "x || 'none'"] {
        let response = check(&read(body));
        assert!(
            matches!(response, CompileResponse::Analyzed { .. }),
            "{body}: {response:?}"
        );
    }
}
