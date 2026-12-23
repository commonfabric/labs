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
            "Uint8Array.fromHex(bytes).toHex()",
            Some("Bytes is not assignable to String"),
        ),
        (
            "new TextDecoder().decode('a')",
            Some("String is not assignable to Bytes"),
        ),
    ] {
        let source = format!("function read(bytes: Uint8Array): string {{ return {body} }}");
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
