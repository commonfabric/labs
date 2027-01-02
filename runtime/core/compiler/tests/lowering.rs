#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::*;
use commonfabric_core_ir::plan::{
    Attribute, Block, Cardinality, Constant, ConstantId, EventArgument, ExecutablePlan, Exit,
    ExportName, ExportQuery, ExportQueryId, FieldId, FieldType, FunctionKind, Instruction,
    JsonShape, Literal, Operation, Operator, Prediction, QueryArgument, QueryId, RefKind,
    RelationId, Scope, SubPlanUseId, TemplateNode, Text, TypeDef, TypeId, ValueId, ValueShape,
    WorkCounts, decode_hashed_executable,
};
use commonfabric_core_verify::{PlanRejection, verify_plan};
use std::time::Duration;

#[path = "lowering/lists.rs"]
mod lists;

const COUNTER: &str = r#"
import {handler,pattern,type PatternState,UI,type Default,type PerSpace,type PerUser,type PerSession,type Verb} from '@commonfabric/pattern-language';
interface State { count:PerSpace<Default<number,0>>; step:PerUser<Default<number,1>>; seen:PerSession<Default<boolean,false>> }
const increment=handler<void,State>((_,s)=>{
    const step=s.step;
    const plus=(n:number)=>n+step;
    s.count=plus(s.count);
    s.seen=true;
});
const reset=handler<void,State>((_,s)=>{s.count=0;});
export const Counter=pattern<State,{increment:Verb<void>; reset:Verb<void>; doubled:number}>(s=>{
    const doubled=s.count*2;
    const add=increment(s);
    return {increment:add,reset:reset(s),doubled,[UI]:<div><span>{doubled}</span><button onClick={add}>Add</button><cf-button onClick={reset(s)}>Reset</cf-button></div>};
});
"#;

fn request(src: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), src.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    }
}
fn parity(r: &CompileRequest) -> CompileResponse {
    let local = compile_in_process(r);
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let child = worker
        .compile_isolated(r, Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), child.encode().unwrap());
    local
}
fn accepted(r: &CompileRequest) -> (Box<CompiledPlan>, ExecutablePlan) {
    let response = parity(r);
    let CompileResponse::Analyzed {
        executable: Some(a),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, hash) = decode_hashed_executable(&a.plan_bytes).unwrap();
    let full = commonfabric_core_ir::plan::decode_plan(&a.with_debug()).unwrap();
    assert_eq!(full.executable, plan);
    assert_eq!(full.debug.unwrap().influences.len(), a.flows.len());
    assert_eq!(hash.0, a.plan_hash);
    assert_eq!(verify_plan(&plan).unwrap().hash(), hash);
    for v in &a.flows {
        if v.sink.starts_with("output ") {
            let block = &plan.functions[v.function as usize].body;
            assert!(matches!(
                block.instructions[v.instruction as usize].operation,
                Operation::RecordNew { .. }
            ));
        }
    }
    (a, plan)
}
fn refused(r: &CompileRequest, rule: &str) -> Diagnostic {
    let CompileResponse::Rejected(ds) = parity(r) else {
        panic!("expected {rule}")
    };
    assert_eq!(ds[0].rule, rule, "{ds:?}");
    ds.into_iter().next().unwrap()
}

/// The flow of an output that reads the private `read` and whose type declares
/// no readers. The kernel decides about it where somebody reads the output.
#[track_caller]
fn private_output(r: &CompileRequest, read: &str) -> flow::Verdict {
    let response = parity(r);
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = &response
    else {
        panic!("{response:?}")
    };
    let links = plan.links.iter().map(|l| (&l.plan_bytes, &l.flows));
    let plans: Vec<_> = links.chain([(&plan.plan_bytes, &plan.flows)]).collect();
    // A flow can read a field of another plan of the bundle.
    let executables = plans.iter().map(|(bytes, _)| {
        let (executable, _) = decode_hashed_executable(bytes).unwrap();
        executable
    });
    let executables: Vec<_> = executables.collect();
    let private = |read: &&flow::Influence| {
        let policy = read.policy.map(commonfabric_core_ir::plan::PolicyId);
        let mut policies = executables
            .iter()
            .filter_map(|plan| plan.policies.get(&policy?));
        policies.any(|policy| !policy.confidentiality.clauses.is_empty())
    };
    for (_, flows) in plans {
        for flow in flows {
            let reads = flow.value.iter().chain(&flow.branch);
            if flow.sink.starts_with("output ")
                && flow.decision == flow::Decision::DecidedAtRunTime
                && reads.filter(private).any(|found| found.read == read)
            {
                return flow.clone();
            }
        }
    }
    panic!("no output reads {read}: {:?}", plan.flows)
}

#[test]
fn an_output_may_have_fewer_readers_than_its_space() {
    let source = |readers: &str, output: &str| {
        request(&format!(
            r#"import {{pattern, type AnyOf, type Confidential, type CurrentPrincipal, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Person<Did> = {{ type: 'https://commonfabric.org/cfc/atom/User'; subject: Did }};
type Pair = readonly [AnyOf<readonly [Person<'alice'>, Person<'bob'>]>];
type Alice = readonly [Person<'alice'>];
type Readers = {readers};
type State = {{ prices: Confidential<Default<number[], []>, Readers>; open: Default<number, 1> }};
export default pattern((s: PatternState<State>){output} => ({{ best: s.prices.at(0) ?? 0, open: s.open }}));"#
        ))
    };
    for readers in ["Pair", "Alice", "readonly [Person<CurrentPrincipal>]"] {
        for output in ["", ": { best: number; open: number }"] {
            let (compiled, plan) = accepted(&source(readers, output));
            let decision = |name: &str| {
                let sink = format!("output {name}");
                let flow = compiled.flows.iter().find(|flow| flow.sink == sink);
                &flow.expect("the flow of the output").decision
            };
            assert_eq!(decision("best"), &flow::Decision::DecidedAtRunTime);
            assert_eq!(decision("open"), &flow::Decision::Allowed);
            // Nothing in the plan claims readers for the output.
            assert!(
                plan.views
                    .values()
                    .all(|view| view.label == commonfabric_core_ir::plan::LabelExpr::Dynamic)
            );
        }
    }
    // The type of the output declares its readers, and Bob may read the prices.
    let output =
        |readers: &str| format!(": {{ best: Confidential<number, {readers}>; open: number }}");
    accepted(&source("Pair", &output("Pair")));
    accepted(&source("Pair", &output("Alice")));
    let error = refused(&source("Alice", &output("Pair")), "D18");
    assert!(error.message.contains("output best"), "{error:?}");
    // So do a count, a filter and an order over them (T-PLAN-22).
    for query in [
        "s.prices.length",
        "s.prices.filter((n) => n > 1).map((n) => 1).at(0) ?? 0",
        "s.prices.toSorted((a, b) => a - b).map((n) => 1).at(0) ?? 0",
    ] {
        let source = |readers: &str| {
            let mut source = source(readers, &output("Pair"));
            let main = source.modules.get_mut("main.tsx").unwrap();
            assert!(main.contains("s.prices.at(0) ?? 0"));
            *main = main.replace("s.prices.at(0) ?? 0", query);
            source
        };
        accepted(&source("Pair"));
        let error = refused(&source("Alice"), "D18");
        assert!(error.message.contains("output best"), "{query}: {error:?}");
    }
}

#[test]
fn a_tagged_union_converts_to_a_record_only_after_a_guard() {
    let source = |body: &str| {
        request(&format!(
            r#"
import {{handler,pattern,type PatternState,type Default}} from '@commonfabric/pattern-language';
type Shape = {{ kind: "round"; size: number }} | {{ kind: "named"; name: string; size: number }};
type State = {{ text: Default<string, ""> }};
const load = handler<{{ shape: Shape }}, State>(({{ shape }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ text: s.text, load: load(s) }}));"#
        ))
    };
    let read =
        "const plain: { kind: string; size: number } = shape; s.text = JSON.stringify(plain);";
    let wide = refused(&source(read), "PLAN-61");
    assert!(wide.message.starts_with("Incompatible values"), "{wide:?}");
    let guarded = format!("if (shape.kind === 'round') {{ {read} }}");
    let compiled = parity(&source(&guarded));
    assert!(
        !matches!(compiled, CompileResponse::Rejected(_)),
        "{compiled:?}"
    );
    // Only the case with the same fields is the wider record.
    let guarded = format!("if (shape.kind === 'named') {{ {read} }}");
    refused(&source(&guarded), "PLAN-61");
}

#[test]
fn an_unknown_value_is_only_decoded_or_written_as_json() {
    let source = |fields: &str, event: &str, body: &str| {
        request(&format!(
            r#"
import {{decode,handler,pattern,type PatternState,type Default}} from '@commonfabric/pattern-language';
type State = {{ text: Default<string, "">; {fields} }};
type Page = {{ items: unknown[]; next?: unknown }};
const read = (item: unknown): string => {{
    const order = decode<{{ id: string }}>(item);
    return order.status === "fulfilled" ? order.value.id : order.reason;
}};
const load = handler<{{ text: string; {event} }}, State>((event, s) => {{
    const page: Page = JSON.parse(event.text);
    const item = page.items.at(0);
    if (item === undefined) throw new Error("There is no item.");
    {body}
}});
export default pattern((s: PatternState<State>) => ({{ text: s.text, load: load(s) }}));"#
        ))
    };
    for body in [
        "s.text = page.items.map((entry) => read(entry)).join(' ');",
        "for (const entry of page.items) s.text += read(entry);",
        "s.text = page.next === undefined ? 'last' : read(page.next);",
        "s.text = JSON.stringify([page.next, item]) + JSON.stringify({ item, page });",
        "const last = page.items.at(-1); s.text = last === undefined ? 'none' : read(last);",
        "const found = page.items.find((entry) => read(entry) === 'a'); if (found !== undefined) s.text = read(found);",
        "const whole: unknown = JSON.parse(event.text); s.text = read(whole);",
    ] {
        let compiled = parity(&source("", "", body));
        assert!(
            !matches!(compiled, CompileResponse::Rejected(_)),
            "{body}: {compiled:?}"
        );
    }
    let check = "Check a value of type `unknown` with `decode<Order>(item)`";
    let made = "Only a value from parsed JSON can have the type `unknown`";
    for body in [
        "if (item === page.next) s.text = 'same';",
        "if (item === 'a') s.text = 'a';",
        "if (page.items.includes(item)) s.text = 'in';",
        "if (item) s.text = 'some';",
        "if (page.next) s.text = 'some';",
        "s.text = `${item}`;",
        "s.text = String(item);",
        "s.text = item;",
        "s.text = page.items.join(' ');",
    ] {
        refused_with(&source("", "", body), check, body);
    }
    for (body, message) in [
        ("const made: unknown = 1; s.text = read(made);", made),
        ("s.text = read('a');", made),
        ("s.text = read(page.next);", "can be absent"),
        (
            "s.text = JSON.stringify([item, page]);",
            "`unknown` covers every value",
        ),
        (
            "const seen = new Set<unknown>(); s.text = String(seen.size);",
            "Map and Set require a scalar key",
        ),
    ] {
        refused_with(&source("", "", body), message, body);
    }
    for (fields, event) in [
        ("raw?: unknown", ""),
        ("raw: unknown[]", ""),
        ("", "raw: unknown"),
    ] {
        let stored = "`unknown` in raw cannot be stored, sent or shown";
        refused_with(&source(fields, event, ""), stored, fields);
    }
}

#[test]
fn an_unknown_value_is_not_shown_exported_or_requested() {
    let source = |types: &str, body: &str| {
        request(&format!(
            r#"
import {{decode,fetchJson,pattern,type PatternState,UI}} from '@commonfabric/pattern-language';
type State = {{ text: string }};
{types}
export default pattern((s: PatternState<State>) => {{
    const page: Page = JSON.parse(s.text);
    return {{ {body} }};
}});"#
        ))
    };
    let page = "type Page = { items: unknown[]; first: unknown; table: unknown[][] };";
    let check = "Check a value of type `unknown` with `decode<Order>(item)`";
    for body in [
        "[UI]: <p>{page.first}</p>",
        "[UI]: <p>{page.items}</p>",
        "[UI]: <p>{page.items.at(0)}</p>",
        "[UI]: <p>{page.table}</p>",
        "[UI]: <p title={page.first}>a</p>",
        "[UI]: <ul>{page.items.map((item) => <li>{item}</li>)}</ul>",
        "first: page.first",
        "items: page.items",
        "answer: fetchJson<unknown>({ url: '/a' }).error ?? ''",
        "answer: fetchJson<{ items: unknown[] }>({ url: '/a' }).error ?? ''",
    ] {
        refused_with(&source(page, body), check, body);
    }
    let shown = "[UI]: <p>{page.items.map((item) => {
        const read = decode<{ id: string }>(item);
        return read.status === 'fulfilled' ? read.value.id : read.reason;
    }).join(', ')}</p>";
    let compiled = parity(&source(page, shown));
    assert!(
        !matches!(compiled, CompileResponse::Rejected(_)),
        "{compiled:?}"
    );
    // An interface declares a row, whose fields are stored.
    let row = page.replace("type Page =", "interface Page");
    refused_with(
        &source(&row, "count: page.items.length"),
        "with `type`",
        "interface",
    );
}

#[track_caller]
fn refused_with(request: &CompileRequest, message: &str, case: &str) {
    let CompileResponse::Rejected(errors) = parity(request) else {
        panic!("accepted {case}")
    };
    assert!(errors[0].message.contains(message), "{case}: {errors:?}");
}

/// Two lists of one type, or a type that is written at the list. The checked type then
/// does not say which list a row is from.
#[test]
fn a_choice_gives_a_row_or_nothing_where_the_type_does_not_name_the_list() {
    let declared = "interface Task {title:string;done:Default<boolean,false>}\n\
                    type State={open:Default<Task[],[]>;closed:Default<Task[],[]>};";
    let plain = "interface Task {title:string;done:boolean}\n\
                 type State={open:Default<Task[],[]>;closed:Default<Task[],[]>};";
    let inline = "type State={open:Default<{title:string;done:boolean}[],[]>;\
                  closed:Default<{title:string;done:boolean}[],[]>};";
    let source = |state: &str, body: &str| {
        request(&format!(
            r#"
import {{pattern,UI,type Default,type PatternState}} from '@commonfabric/pattern-language';
{state}
export default pattern((s:PatternState<State>)=>({{[UI]:<ul>{{s.open.map(task=>{{
    {body}
}})}}</ul>}}));
"#
        ))
    };
    let title = |chosen: &str| format!("const c={chosen};return <li>{{c?c.title:'none'}}</li>;");
    for (name, state) in [("declared", declared), ("plain", plain), ("inline", inline)] {
        for chosen in [
            "task.done?task:undefined",
            "task.done?undefined:task",
            "task.done?task:null",
            "task.done?null:task",
            "task.done?undefined:task.title===''?null:task",
            "task.done?(task.title===''?null:undefined):task",
            "task.done?task:(task.title===''?null:undefined)",
            "task.done?s.open.at(0):undefined",
            "task.done?undefined:s.open.find(other=>other.done)",
            "task.done?task:s.open.find(other=>other.done)",
            "s.open.find(other=>other.done)??null",
            "s.open.find(other=>other.done)??undefined",
        ] {
            let request = source(state, &title(chosen));
            let CompileResponse::Analyzed { .. } = parity(&request) else {
                panic!("{name}: {chosen}: {:?}", parity(&request))
            };
        }
        for chosen in [
            "task.done?s.open.at(0):s.closed.at(0)",
            "task.done?task:s.closed.at(0)",
        ] {
            let request = source(state, &title(chosen));
            refused_with(&request, "rows of two lists", &format!("{name}: {chosen}"));
        }
    }
    // A new record in a branch is a record as before.
    for chosen in ["undefined", "null"] {
        for state in [plain, inline] {
            accepted(&source(
                state,
                &title(&format!("task.done?{chosen}:{{title:'new',done:true}}")),
            ));
        }
    }
    // A record can hold the row that a variable has.
    accepted(&source(
        plain,
        "const chosen=task.done?task:undefined;const r={chosen};return <li>{r.chosen?.title??'none'}</li>;",
    ));
}

#[test]
fn a_default_is_a_literal_value_of_a_required_field() {
    for (field, message) in [
        (
            r#"note?: Default<string, "x">"#,
            "optional fields cannot also have defaults",
        ),
        ("count: Default<number, number>", "write a literal default"),
        (
            "items: Default<{ title: string }[], { title: string }[]>",
            "write a literal default",
        ),
        (
            "items: Default<{ title: string }[], [null]>",
            "write a tuple of literal records for a collection default",
        ),
    ] {
        let source = format!(
            r#"
import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
type State = {{ {field} }};
export default pattern((s: PatternState<State>) => ({{ title: "Page" }}));"#
        );
        refused_with(&request(&source), message, field);
    }
}

#[test]
fn a_handler_adds_rows_through_a_name_that_it_takes_from_the_state() {
    let source = |state: &str, body: &str| {
        request(&format!(
            r#"
import {{handler,pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
type State = {{ items: Default<{{ title: string }}[], []>; more: Default<{{ title: string }}[], []> }};
const add = handler<{{ title: string }}, State>(({{ title }}, {state}) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ items: s.items.length, add: add(s) }}));"#
        ))
    };
    // The site of the rows says which list gets them.
    let sites = |state: &str, body: &str| {
        let (_, plan) = accepted(&source(state, body));
        let mut sites = std::collections::BTreeSet::new();
        for function in &plan.functions {
            function.body.operations(&mut |operation| {
                if let Operation::RowCreate { site, .. } = operation {
                    sites.insert(*site);
                }
            });
        }
        sites
    };
    let items = sites("s", "s.items.push({ title })");
    let more = sites("s", "s.more.push({ title })");
    assert_eq!((items.len(), more.len()), (1, 1));
    assert_ne!(items, more);
    for (state, body) in [
        ("s", "(s.items).push({ title })"),
        ("{ items }", "items.push({ title })"),
        ("{ items: more }", "more.push({ title })"),
        ("s", "const { items } = s; items.push({ title })"),
        (
            "s",
            "const { items: more } = s; more.push({ title }); s.items.push({ title })",
        ),
    ] {
        assert_eq!(sites(state, body), items, "{state} {body}");
    }
    for (state, body) in [
        ("{ more }", "more.push({ title })"),
        ("{ items, more }", "if (!items.length) more.push({ title })"),
        (
            "s",
            "const { items, more } = s; if (!items.length) more.push({ title })",
        ),
    ] {
        assert_eq!(sites(state, body), more, "{state} {body}");
    }
    for list in ["const items = s.items", "let { items } = s"] {
        let source = source("s", &format!("{list}; items.push({{ title }})"));
        refused_with(&source, "as in `s.items.push(...)`", "a constant");
    }
}

/// The label of a replaced value is known only at run time, and it counts only
/// where the value can belong to somebody else.
#[test]
fn a_public_write_depends_on_a_replaced_value_of_another_person_only() {
    use flow::Decision::{Allowed, DecidedAtRunTime};

    for (mine, decision) in [
        ("Private<Default<string, \"\">>", DecidedAtRunTime),
        ("PerUser<Private<Default<string, \"\">>>", Allowed),
        ("MaxConfidentiality<Default<string, \"\">, Me>", Allowed),
    ] {
        let source = format!(
            r#"
import {{handler,pattern,type Confidential,type CurrentPrincipal,type Default,type MaxConfidentiality,type PatternState,type PerUser}} from '@commonfabric/pattern-language';
type Me=readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}];
type Private<T>=Confidential<T,Me>;
interface State {{ title: Default<string, "">; mine: {mine} }}
const save=handler<void, State>((_, s) => {{ s.title = "a"; s.mine = "b"; }});
export default pattern((s: PatternState<State>) => ({{ save: save(s) }}));"#
        );
        let (compiled, _) = accepted(&request(&source));
        let title = compiled
            .flows
            .iter()
            .find(|flow| flow.sink == "write to title")
            .unwrap();
        assert_eq!(title.decision, decision, "{mine}");
    }
}

#[test]
fn a_private_text_is_shown_only_by_the_control_that_edits_it() {
    let source = |fields: &str, body: &str, view: &str| {
        request(&format!(
            r#"
import {{handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState,type PerSession,type PerUser}} from '@commonfabric/pattern-language';
type Private<T>=Confidential<T,readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}]>;
interface State {{ {fields}; title: PerSession<Default<string, "">>; all: PerSession<Default<boolean, false>> }}
type Typed={{ detail: {{ value: string }} }};
const set=handler<Typed, State>((event, s) => {{ s.query = event.detail.value; }});
const both=handler<Typed, State>((event, s) => {{ s.query = event.detail.value; s.all = false; }});
const reset=handler<void, State>((_, s) => {{ s.query = ""; s.all = false; }});
const name=handler<Typed, State>((event, s) => {{ s.title = event.detail.value; s.all = false; }});
export default pattern((s: PatternState<State>) => {{ {body} return {{ [UI]: <div>
  {view}
</div> }}; }});"#
        ))
    };
    let private = |scope: &str| format!("query: {scope}<Private<Default<string, \"\">>>");
    let shown = |fields: &str, body: &str, view: &str| {
        for tag in ["cf-input", "cf-textarea"] {
            let request = source(fields, body, &view.replace("TAG", tag));
            assert!(
                !matches!(parity(&request), CompileResponse::Rejected(_)),
                "{fields} {body} {view}"
            );
        }
    };
    let blank = |fields: &str, view: &str, advice: &str| {
        for tag in ["cf-input", "cf-textarea"] {
            let error = refused(&source(fields, "", &view.replace("TAG", tag)), "CLIENT-62");
            assert_eq!(error.line, 11, "{view}: {error:?}");
            assert!(error.message.contains(advice), "{view}: {error:?}");
        }
    };
    let one = "one edit handler that writes its text to `query`";
    let draft = "in a `PerUser` or `PerSession` field";
    for scope in ["PerSession", "PerUser"] {
        let fields = private(scope);
        for view in [
            "<TAG value={s.query} oncf-input={set(s)} />",
            "<TAG value={s.query} oncf-change={set(s)} />",
            "<TAG value={s.query ?? ''} oncf-input={set(s)} />",
            "<TAG value={s.query} oncf-input={s.all ? undefined : set(s)} />",
            "<div onClick={s.all ? undefined : reset(s)}><TAG value={s.query} oncf-input={set(s)} /></div>",
            // A public field, and values that can hold public text.
            "<TAG value={s.title} oncf-input={name(s)} />",
            "<TAG value={s.all ? s.query : s.title} oncf-input={name(s)} />",
            "<p title={s.title}>{s.query}<TAG /></p>",
        ] {
            shown(&fields, "", view);
        }
        shown(
            &fields,
            "const form = { query: s.query, title: s.title };",
            "<TAG value={form.title} oncf-input={name(s)} />",
        );
        for view in [
            "<TAG value={s.query} />",
            "<TAG value={s.query} oncf-input={both(s)} />",
            "<TAG value={s.query || 'none'} oncf-input={both(s)} />",
            "<TAG value={s.query ?? ``} oncf-input={both(s)} />",
            "<TAG value={s.query} oncf-input={name(s)} />",
            "<TAG value={s.query} oncf-input={set(s)} oncf-change={set(s)} />",
            "<TAG value={s.query} oncf-input={s.all ? undefined : both(s)} />",
            "<div onClick={s.all ? undefined : reset(s)}><TAG value={s.query} /></div>",
        ] {
            blank(&fields, view, one);
        }
    }
    let control = "<TAG value={s.query} oncf-input={set(s)} />";
    let shared = "query: Private<Default<string, \"\">>";
    blank(shared, control, draft);
    let public = "query: PerSession<Default<string, \"\">>";
    shown(public, "", "<TAG value={s.query} oncf-input={both(s)} />");
    // The first control in the source is reported, also inside a branch.
    let view =
        "{s.all ? <cf-input value={s.query} /> : null}<b />\n<cf-textarea value={s.query} />";
    let error = refused(&source(&private("PerUser"), "", view), "CLIENT-62");
    assert_eq!(error.line, 11, "{error:?}");
}

#[test]
fn a_listing_that_omits_rows_needs_the_permission_of_their_collection() {
    let source = |names: &str, list: &str| {
        request(&format!(
            r#"
import {{listWithSkip,pattern,UI,type AllowListingSkip,type Default,type PatternState}} from '@commonfabric/pattern-language';
interface Other {{ rank: number }}
interface Row {{ rank: number; next: Other }}
type Rows = Default<Row[], []>;
type State = {{ names: {names}; other: Default<Other[], []> }};
export default pattern((s: PatternState<State>) => ({{ [UI]: <ul>{{
  {list}.map(n => <li>{{n.rank}}</li>)
}}</ul> }}));"#
        ))
    };
    let sorted = "listWithSkip(s.names).toSorted((a, b) => a.rank - b.rank)";
    let allowed = "AllowListingSkip<Rows>";
    for (names, list, expected) in [
        ("Rows", sorted, "declare `names`"),
        (
            allowed,
            "listWithSkip(s.names).filter(n => s.other.some(o => o.rank === n.rank))",
            "declare `other`",
        ),
        (
            allowed,
            "listWithSkip(s.names).filter(n => n.next.rank === 1)",
            "declare `other`",
        ),
        (
            allowed,
            "[...listWithSkip(s.names), ...s.names]",
            "combine listWithSkip only with",
        ),
    ] {
        let error = refused(&source(names, list), "PLAN-61");
        assert!(error.message.contains(expected), "{error:?}");
        assert_eq!(error.line, 8, "{error:?}");
    }
    let compiled = parity(&source(allowed, sorted));
    assert!(
        !matches!(compiled, CompileResponse::Rejected(_)),
        "{compiled:?}"
    );
}

#[test]
fn no_function_receives_the_shortened_rows_of_a_listing() {
    let (_, plan) = accepted(&request(
        r#"
import {listWithSkip,pattern,UI,type AllowListingSkip,type Default,type PatternState} from '@commonfabric/pattern-language';
type State = { names: AllowListingSkip<Default<{ rank: number }[], []>> };
export default pattern((s: PatternState<State>) => ({ [UI]: <div>
  {listWithSkip(s.names).map(n => <p>{n.rank} of {s.names.length}</p>)}
  {s.names.map(n => <b>{n.rank}</b>)}
</div> }));"#,
    ));
    let (&listing, &omits) = plan.interface.listing_reads.first_key_value().unwrap();

    let mut captured = plan.clone();
    let sources = captured
        .queries
        .get_mut(&listing)
        .unwrap()
        .nodes
        .iter_mut()
        .find_map(|node| match &mut node.operator {
            Operator::Project { sources, .. } if !sources.is_empty() => Some(sources),
            _ => None,
        })
        .unwrap();
    assert_ne!(sources[0].node, omits);
    sources[0].node = omits;
    assert_eq!(
        verify_plan(&captured).unwrap_err(),
        PlanRejection::QueryRowSetMode
    );

    // A function may run the strict list and not the listing.
    let run = |query: QueryId| {
        let mut plan = plan.clone();
        let array = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Array {
            element: plan.queries[&query].output.row_type,
        });
        plan.types.push(TypeDef::Signature {
            parameters: vec![],
            result: array,
        });
        let mut reader = plan.functions[0].clone();
        reader.signature = TypeId(array.0 + 1);
        reader.kind = FunctionKind::Pure;
        reader.locals.clear();
        reader.calls = Default::default();
        reader.effects = Default::default();
        reader.effects.reads.queries.insert(query);
        reader.body = Block {
            parameters: vec![],
            result: None,
            instructions: vec![Instruction {
                result: Some(array),
                operation: Operation::Query {
                    query,
                    arguments: vec![],
                    cardinality: Cardinality::Many,
                },
            }],
            exit: Exit::Return {
                value: Some(ValueId(0)),
            },
        };
        plan.functions.push(reader);
        verify_plan(&plan).map(|_| ())
    };
    let strict = plan.queries.keys().find(|id| **id != listing).unwrap();
    assert_eq!(run(*strict), Ok(()));
    assert_eq!(run(listing), Err(PlanRejection::QueryRowSetMode));

    // Another pattern could count the rows of an exported query.
    let export = |query: QueryId| {
        let mut plan = plan.clone();
        let def = &plan.queries[&query];
        let export = ExportQuery {
            name: ExportName {
                current: "rows".into(),
                former: Default::default(),
            },
            query,
            parameters: def.parameters.clone(),
            row_type: def.output.row_type,
            work: WorkCounts {
                rows_returned: true,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        };
        plan.interface.queries.insert(ExportQueryId(999), export);
        verify_plan(&plan).map(|_| ())
    };
    assert_eq!(export(*strict), Ok(()));
    assert_eq!(export(listing), Err(PlanRejection::QueryRowSetMode));
}

/// How the browser predicts each event of the plan's templates.
fn predictions(plan: &ExecutablePlan) -> Vec<Prediction> {
    fn visit(node: &TemplateNode, out: &mut Vec<Prediction>) {
        match node {
            TemplateNode::Element {
                events, children, ..
            } => {
                out.extend(events.values().map(|event| event.prediction.clone()));
                children.iter().for_each(|child| visit(child, out));
            }
            TemplateNode::Fragment { children } => {
                children.iter().for_each(|child| visit(child, out));
            }
            _ => {}
        }
    }
    let mut out = vec![];
    for template in plan.templates.values() {
        visit(&template.root, &mut out);
    }
    out
}

#[test]
fn bytes_and_their_converters_say_how_to_use_them() {
    let direct = "call encode or decode on the new object directly";
    for (outside, inside, message) in [
        (
            "",
            "s.same = Uint8Array.fromHex(text) === Uint8Array.fromHex('00');",
            "a.toHex() === b.toHex()",
        ),
        (
            "",
            "s.same = JSON.stringify({ file: Uint8Array.fromHex(text) }) === '';",
            "write bytes as text with toBase64()",
        ),
        (
            "",
            "const c = new TextEncoder(); s.same = c.encode(text).length === 1;",
            direct,
        ),
        (
            "",
            "const c = new TextDecoder(); s.same = c.decode(Uint8Array.fromHex(text)) === '';",
            direct,
        ),
        (
            "const c = new TextEncoder();",
            "s.same = c.encode(text).length === 1;",
            direct,
        ),
        (
            "const c = new TextDecoder();",
            "s.same = c.decode(Uint8Array.fromHex(text)) === '';",
            direct,
        ),
    ] {
        let source = r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = { same: Default<boolean, false> };
OUTSIDE
const load = handler<{ text: string }, State>(({ text }, s) => { INSIDE });
export default pattern((s: PatternState<State>) => ({ same: s.same, load: load(s) }));"#
            .replace("OUTSIDE", outside)
            .replace("INSIDE", inside);
        refused_with(&request(&source), message, inside);
    }
}

#[test]
fn a_press_can_predict_a_row_edit_using_the_event_clock() {
    let source = r#"
import { handler, pattern, type Default, type PatternState, UI } from "@commonfabric/pattern-language";
interface Item { count: number }
interface State { items: Default<Item[], []> }
const change = handler<{item: Item}, State>(({item}, s, ctx) => { CHANGE });
export default pattern((s: PatternState<State>) => {
  const update = change(s);
  return { [UI]: <div>{s.items.map(item =>
    <button onClick={() => update({item})}>{item.count}</button>)}</div> };
});
"#;
    for (change, local) in [
        (
            "if (s.items.includes(item)) item.count = item.count + 1;",
            true,
        ),
        ("s.items.push({count: item.count});", true),
        ("if (s.items.includes(item)) s.items.remove(item);", true),
        ("item.count = s.items.length;", true),
        ("for (const row of s.items) row.count += 1;", true),
        (
            "for (const row of s.items.filter(r => r.count === 1)) s.items.remove(row);",
            true,
        ),
        ("item.count = ctx.time;", true),
        ("s.items.push({count: Date.now()});", true),
        ("item.count = ctx.utcDay;", true),
        ("item.count = Date.now() + ctx.random();", false),
        ("item.count = ctx.random();", false),
    ] {
        let (_, plan) = accepted(&request(&source.replace("CHANGE", change)));
        let events = predictions(&plan);
        assert_eq!(events.len(), 1);
        assert_eq!(
            matches!(events[0], Prediction::Predict { .. }),
            local,
            "{change}"
        );
    }
    let personal = source
        .replace("type Default,", "type Default, type PerUser,")
        .replace(
            "items: Default<Item[], []>",
            "items: PerUser<Default<Item[], []>>",
        )
        .replace("CHANGE", "item.count = s.items.length;");
    let (_, plan) = accepted(&request(&personal));
    assert!(matches!(
        predictions(&plan)[..],
        [Prediction::Predict { .. }]
    ));
}

#[test]
fn a_write_through_a_bound_input_respects_the_columns_policy() {
    let source = r#"
import {handler, pattern, type AuthoredByCurrentUser, type Confidential, type Default, type MaxConfidentiality, type PatternState, UI} from '@commonfabric/pattern-language';
type Alice = readonly [{type:'https://commonfabric.org/cfc/atom/User'; subject:'alice'}];
type State = { size: TYPE };
const change = handler<void, State>((_, s) => { s.size = 2; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <button onClick={change(s)}>{s.size}</button>
}));
"#;
    // The browser can check who may read the value, and the server must check
    // who wrote it.
    for (ty, local) in [
        ("Confidential<Default<number, 1>, Alice>", true),
        ("MaxConfidentiality<Default<number, 1>, Alice>", true),
        ("AuthoredByCurrentUser<Default<number, 1>>", false),
        (
            "MaxConfidentiality<AuthoredByCurrentUser<Default<number, 1>>, Alice>",
            false,
        ),
        (
            "Confidential<AuthoredByCurrentUser<Default<number, 1>>, Alice>",
            false,
        ),
    ] {
        let (_, plan) = accepted(&request(&source.replace("TYPE", ty)));
        let [prediction] = &predictions(&plan)[..] else {
            panic!("{ty}")
        };
        let predicted = matches!(prediction, Prediction::Predict { .. });
        assert_eq!(predicted, local, "{ty}");
    }
}

#[test]
fn only_the_server_runs_a_handler_that_reads_mail() {
    let source = r#"
import {handler,parseMail,pattern,UI,type Mail,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = { raw?: Uint8Array; subject: Default<string, "">; count: Default<number, 0> };
const read = (raw: Uint8Array): Mail => parseMail(raw);
const add = handler<void, State>((_, s) => { s.count = s.count + 1; });
const load = handler<void, State>((_, s) => {
    BODY
});
export default pattern((s: PatternState<State>) => ({
    subject: SHOWN,
    load: load(s),
    [UI]: <div><button onClick={add(s)}>Add</button><button onClick={load(s)}>Load</button></div>,
}));"#;
    let filled =
        |body: &str, shown: &str| request(&source.replace("BODY", body).replace("SHOWN", shown));
    let confirmed = |body: &str| {
        let (_, plan) = accepted(&filled(body, "s.subject"));
        let found = predictions(&plan);
        assert_eq!(found.len(), 2);
        found
            .iter()
            .filter(|one| **one == Prediction::ConfirmedOnly)
            .count()
    };
    let raw = "if (s.raw === undefined) return;";
    let read = "s.subject = read(s.raw).subject ?? '';";
    assert_eq!(confirmed("s.count = s.count + 2;"), 0);
    assert_eq!(confirmed(&format!("{raw} {read}")), 1);
    for (shown, message) in [
        (
            "parseMail(Uint8Array.fromHex('')).subject ?? ''",
            "parseMail runs only on the server. Call it in a handler, and store what the view shows.",
        ),
        (
            "read(Uint8Array.fromHex('')).subject ?? ''",
            "cannot call a function that uses htmlToMarkdown or parseMail, which run only on the server",
        ),
    ] {
        refused_with(&filled(raw, shown), message, shown);
    }
    let session = source
        .replace("type Default}", "type Default,type PerSession}")
        .replace("raw?:", "draft: PerSession<Default<string, \"\">>; raw?:")
        .replace("SHOWN", "s.subject");
    let draft = read.replace("s.subject", "s.draft");
    refused_with(
        &request(&session.replace("BODY", &format!("{raw} {draft}"))),
        "the server does not keep changes to `PerSession` state",
        &draft,
    );
    let sent = "read(Uint8Array.fromHex('')).subject ?? ''";
    let source = format!(
        r#"
import {{handler,parseMail,pattern,UI,type Mail,type PatternState,type Default}} from '@commonfabric/pattern-language';
type State = {{ subject: Default<string, ""> }};
const read = (raw: Uint8Array): Mail => parseMail(raw);
const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{ s.subject = text; }});
export default pattern((s: PatternState<State>) => {{
    const send = load(s);
    return {{ [UI]: <button onClick={{() => send({{ text: {sent} }})}}>Load</button> }};
}});"#
    );
    let message = "The browser computes what this event sends";
    refused_with(&request(&source), message, sent);
}

#[test]
fn only_the_server_runs_a_handler_that_converts_html() {
    let source = r#"
import {handler,htmlToMarkdown,pattern,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = { html: Default<string, "">; text: Default<string, ""> };
const short = (html: string): string => { let out = ""; out += htmlToMarkdown(html); return out; };
const add = handler<void, State>((_, s) => { s.html = s.html + "a"; });
const load = handler<void, State>((_, s) => { s.text = LOADED; });
export default pattern((s: PatternState<State>) => ({
    text: SHOWN,
    load: load(s),
    [UI]: <div><button onClick={add(s)}>Add</button><button onClick={load(s)}>Load</button></div>,
}));"#;
    let filled = |loaded: &str, shown: &str| {
        request(&source.replace("LOADED", loaded).replace("SHOWN", shown))
    };
    let confirmed = |loaded: &str| {
        let (_, plan) = accepted(&filled(loaded, "s.text"));
        let found = predictions(&plan);
        assert_eq!(found.len(), 2);
        found
            .iter()
            .filter(|one| **one == Prediction::ConfirmedOnly)
            .count()
    };
    for (loaded, count) in [
        ("s.html", 0),
        ("htmlToMarkdown(s.html)", 1),
        ("short(s.html)", 1),
        ("[s.html].map((html) => short(html)).join('')", 1),
        ("[s.html].map(short).join('')", 1),
        (
            "[s.html].toSorted((a, b) => short(a) < short(b) ? -1 : 1).join('')",
            1,
        ),
    ] {
        assert_eq!(confirmed(loaded), count, "{loaded}");
    }
    // The server discards the changes of session state that such a handler makes.
    let session = |body: &str| {
        let source = source
            .replace("type Default}", "type Default,type PerSession}")
            .replace(
                "html: Default<string, \"\">;",
                "html: Default<string, \"\">; draft: PerSession<Default<string, \"\">>; \
                 drafts: PerSession<Default<{ text: string }[], []>>;",
            )
            .replace("s.text = LOADED;", body)
            .replace("SHOWN", "s.text");
        request(&source)
    };
    let discarded = "the server does not keep changes to `PerSession` state";
    accepted(&session("s.text = htmlToMarkdown(s.html);"));
    accepted(&session("s.text = s.html; s.draft = \"\";"));
    for body in [
        "s.draft = htmlToMarkdown(s.html);",
        "s.text = htmlToMarkdown(s.html); s.draft = \"\";",
        "s.drafts.push({ text: short(s.html) });",
        "s.text = short(s.html); const draft = s.drafts.at(0); if (draft !== undefined) s.drafts.remove(draft);",
    ] {
        refused_with(&session(body), discarded, body);
    }
    // A child pattern writes the field that its parent gives it.
    let child = r#"
import {handler,htmlToMarkdown,pattern,UI,type PatternState,type Default,type PerSession} from '@commonfabric/pattern-language';
type Inner = { html: string; draft: PerSession<Default<string, "">> };
const load = handler<void, Inner>((_, s) => { s.draft = htmlToMarkdown(s.html); });
const Child = pattern((s: PatternState<Inner>) => ({ [UI]: <button onClick={load(s)}>{s.draft}</button> }));
type State = { html: Default<string, "">; draft: PerSession<Default<string, "">> };
export default pattern((s: PatternState<State>) => ({
    [UI]: <div><Child html={s.html} draft={s.draft} /></div>,
}));"#;
    refused_with(&request(child), discarded, "child");
    // The browser computes the data that an inline function sends.
    for sent in ["htmlToMarkdown(s.html)", "short(s.html)"] {
        for tag in ["button", "cf-button"] {
            let source = format!(
                r#"
import {{handler,htmlToMarkdown,pattern,UI,type PatternState,type Default}} from '@commonfabric/pattern-language';
type State = {{ html: Default<string, "">; text: Default<string, ""> }};
const short = (html: string): string => htmlToMarkdown(html);
const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{ s.text = text; }});
export default pattern((s: PatternState<State>) => {{
    const send = load(s);
    return {{ [UI]: <{tag} onClick={{() => send({{ text: {sent} }})}}>Load</{tag}> }};
}});"#
            );
            accepted(&request(&source.replace(sent, "s.html")));
            let message = "The browser computes what this event sends";
            refused_with(&request(&source), message, sent);
        }
    }
    let helper = "cannot call a function that uses htmlToMarkdown";
    for (shown, message) in [
        (
            "htmlToMarkdown(s.html)",
            "htmlToMarkdown runs only on the server. Call it in a handler, and store what the \
             view shows.",
        ),
        ("short(s.html)", helper),
        ("[s.html].map(short).join('')", helper),
    ] {
        refused_with(&filled("s.html", shown), message, shown);
    }
}

#[test]
fn a_union_that_can_be_absent_takes_a_value_of_one_of_its_types() {
    let source = |body: &str| {
        request(&format!(
            r#"import {{ handler, pattern, type Confidential, type Default, type PatternState }} from '@commonfabric/pattern-language';
type Color = "green" | "yellow";
type State = {{ on: Default<boolean, false>; count: Default<number, 3>; color: Default<Color, "green">; spare?: Color; maybe?: number; limit?: number | string; mixed?: boolean | number | string; must: number | string; all: boolean | number | string; secret: Confidential<number, readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}]> }};
function pick(flag: boolean): number | string | undefined {{ if (flag) return 1.5; return "few"; }}
function maybe(flag: boolean): number | undefined {{ if (flag) return 2; return undefined; }}
const run = handler<{{ given?: number }}, State>(({{ given }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ limit: s.limit, run: run(s) }}));"#
        ))
    };
    for value in [
        "1.5",
        "s.count",
        "s.maybe",
        "given",
        "s.color",
        "s.spare",
        "s.on ? 1.5 : 'few'",
        "s.on ? 1.5 : 2",
        "s.on ? 1.5 : undefined",
        "s.on ? undefined : 'few'",
        "s.on ? s.maybe : s.color",
        "s.maybe && 3",
        "s.maybe ?? s.limit",
        "maybe(s.on)",
        "pick(s.on)",
    ] {
        accepted(&source(&format!("s.limit = {value};")));
        accepted(&source(&format!(
            "let value: number | string | undefined = undefined; value = {value}; s.limit = value;"
        )));
        accepted(&source(&format!(
            "const held: {{ value?: number | string }} = {{ value: {value} }}; s.limit = held.value;"
        )));
    }
    // A union with more types takes one with fewer.
    accepted(&source("s.mixed = s.limit;"));
    accepted(&source("s.mixed = s.on;"));
    // A test shows that the value is there for a union that cannot be absent.
    for (field, value) in [
        ("must", "maybe"),
        ("must", "spare"),
        ("must", "limit"),
        ("all", "spare"),
        ("all", "limit"),
        ("all", "mixed"),
    ] {
        accepted(&source(&format!(
            "s.{field} = s.{value} !== undefined ? s.{value} : 2;"
        )));
        accepted(&source(&format!(
            "if (s.{value} !== undefined) s.{field} = s.{value};"
        )));
    }
    // Without the test, the value can be absent.
    for value in ["maybe", "spare", "limit"] {
        let refused = refused(&source(&format!("s.must = s.{value};")), "Type error");
        assert!(refused.message.contains("not assignable"), "{refused:?}");
    }
    // The converted value keeps its readers.
    for value in [
        "s.secret",
        "s.on ? s.secret : 'few'",
        "s.secret > 0 ? 1.5 : 2",
    ] {
        let refused = refused(&source(&format!("s.limit = {value};")), "D18");
        assert!(refused.message.contains("secret"), "{refused:?}");
    }
}

#[test]
fn json_names_the_way_to_declare_a_union_of_records() {
    for ty in ["Round | Named", "Round | { kind: 'other' }"] {
        let error = refused(
            &request(&format!(
                r#"
import {{handler,pattern,type PatternState,type Default}} from '@commonfabric/pattern-language';
interface Round {{ kind: "round"; size: number }}
interface Named {{ kind: "named"; size: number }}
type State = {{ text: Default<string, ""> }};
const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{
    const value: {ty} = JSON.parse(text);
    s.text = [value].length === 1 ? "read" : "";
}});
export default pattern((s: PatternState<State>) => ({{ text: s.text, load: load(s) }}));"#
            )),
            "PLAN-61",
        );
        assert!(
            error.message.contains("Declare each record with `type`"),
            "{ty}: {error:?}"
        );
    }
}

/// Writes a JSON shape as a type. `_` stands for a scalar of any value.
fn json_shape(plan: &ExecutablePlan, id: ConstantId) -> String {
    let Constant::Json { shape, .. } = &plan.constants[id.0 as usize] else {
        panic!("{id:?} has no JSON shape")
    };
    let text = |text: &Text| String::from_utf16(&text.to_utf16()).unwrap();
    let all = |ids: &[ConstantId], between: &str| {
        let shapes = ids.iter().map(|&id| json_shape(plan, id));
        shapes.collect::<Vec<_>>().join(between)
    };
    match shape {
        JsonShape::Scalar => "_".into(),
        JsonShape::Literals { values } => {
            let values = values.iter().map(|value| match value {
                Literal::String { value } => format!("'{}'", text(value)),
                Literal::Number { value } => f64::from_bits(value.bits()).to_string(),
                Literal::Bool { value } => value.to_string(),
                value => panic!("{value:?}"),
            });
            values.collect::<Vec<_>>().join("|")
        }
        JsonShape::Array { element } => format!("{}[]", json_shape(plan, *element)),
        JsonShape::Tuple { elements } => format!("[{}]", all(elements, ", ")),
        JsonShape::Optional { value } => format!("{}?", json_shape(plan, *value)),
        JsonShape::Nullable { value } => format!("{} or null", json_shape(plan, *value)),
        JsonShape::Record { fields } => {
            let fields = fields
                .iter()
                .map(|field| format!("{}: {}", text(&field.name), json_shape(plan, field.shape)));
            format!("{{{}}}", fields.collect::<Vec<_>>().join(", "))
        }
        JsonShape::Union { cases } => all(cases, " or "),
        JsonShape::Tagged { tag, cases } => format!("by {}: {}", text(tag), all(cases, " or ")),
    }
}

#[test]
fn json_keeps_the_literals_and_the_tag_of_a_declared_type() {
    for (ty, expected) in [
        ("number[]", "_[]"),
        ("[number, boolean]", "[_, _]"),
        ("string | null", "_ or null"),
        ("'all'", "'all'"),
        ("10 | 20", "10|20"),
        ("true", "true"),
        // Literals of one primitive are one case. Any other value of that
        // primitive makes the case accept all of its values.
        ("'all' | number", "'all' or _"),
        ("'all' | 1 | 'none' | 2", "'all'|'none' or 1|2"),
        (
            "Note",
            "by type: {body: _, type: 'text'} or {type: 'image', width: _}",
        ),
    ] {
        let (_, plan) = accepted(&request(&format!(
            r#"
import {{handler,pattern,type PatternState,type Default}} from '@commonfabric/pattern-language';
type Note = {{ type: "text"; body: string }} | {{ type: "image"; width: number }};
type Held = {{ value: {ty} }};
type State = {{ text: Default<string, ""> }};
const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{
    const held: Held = JSON.parse(text);
    s.text = JSON.stringify(held);
}});
export default pattern((s: PatternState<State>) => ({{ text: s.text, load: load(s) }}));"#
        )));
        // The shape of the whole value follows the shapes of its parts.
        let whole = ConstantId(plan.constants.len() as u32 - 1);
        let expected = format!("{{value: {expected}}}");
        assert_eq!(json_shape(&plan, whole), expected, "{ty}");
    }
}

#[test]
fn event_names_belong_to_the_verb_even_when_the_row_type_is_shared() {
    let mut req = request(
        r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {text:Default<string,"">};
const add = handler<{title:string},State>(({title},s)=>{s.text=title;});
const edit = handler<{label:string},State>(({label},s)=>{s.text=label;});
export const List = pattern((s:PatternState<State>)=>({add:add(s),edit:edit(s)}));
"#,
    );
    let (compiled, plan) = accepted(&req);
    let mut lock = compiled.updated_lock;
    let names = lock.verb_fields();
    let add = lock.exports.active["verb:entry#List.add"];
    let edit = lock.exports.active["verb:entry#List.edit"];
    assert_eq!(names[&add], ["title"]);
    assert_eq!(names[&edit], ["label"]);
    let mut verbs = plan.interface.verbs.values();
    assert_eq!(
        verbs.next().unwrap().argument_row_type,
        verbs.next().unwrap().argument_row_type
    );
    req.lock_mode = LockMode::Check;
    req.lock = Some(lock.clone());
    assert_eq!(accepted(&req).0.updated_lock, lock);
    let exports = &mut req.lock.as_mut().unwrap().exports.active;
    let key = exports
        .keys()
        .find(|k| k.starts_with("event:") && k.contains("title"))
        .unwrap()
        .clone();
    let id = exports.remove(&key).unwrap();
    exports.insert(key.replace("title", "wrong"), id);
    refused(&req, "PLAN-11");
    lock.exports
        .active
        .retain(|key, _| !key.starts_with("event:"));
    req.lock = Some(lock.clone());
    assert_eq!(accepted(&req).0.updated_lock, lock);
}

// T-SHARE-13
#[test]
fn ownership_follows_the_imported_event_wrapper_only() {
    let source = COUNTER.replacen("handler<void", "handler<Restricted<void>", 1);
    for declaration in [
        "import type { RequiresOwner as Restricted } from '@commonfabric/pattern-language';",
        "import type { RequiresOwner } from '@commonfabric/pattern-language'; type Restricted<T> = RequiresOwner<T>;",
    ] {
        let (compiled, plan) = accepted(&request(&format!("{declaration}\n{source}")));
        let handler = commonfabric_core_ir::plan::HandlerId(
            compiled.updated_lock.handlers.active["entry#increment"],
        );
        assert!(plan.interface.owner_handlers.contains(&handler));
        assert_eq!(plan.interface.owner_handlers.len(), 1);
    }
    let local = source.replace("Restricted", "RequiresOwner");
    assert!(
        accepted(&request(&format!("type RequiresOwner<T> = T;\n{local}")))
            .1
            .interface
            .owner_handlers
            .is_empty()
    );
    for (event, code) in [
        ("RequiresOwner<AdmitsSender<void>>", "SHARE-22"),
        ("AdmitsSender<RequiresOwner<void>>", "SHARE-23"),
    ] {
        let body = source.replace("Restricted<void>", event);
        refused(
            &request(&format!(
                "import type {{ RequiresOwner, AdmitsSender }} from '@commonfabric/pattern-language';\n{body}"
            )),
            code,
        );
    }
}

#[test]
fn sender_admission_follows_the_declaration_and_changes_only_the_interface() {
    let (writer, mut expected) = accepted(&request(COUNTER));
    assert!(expected.interface.sender_handlers.is_empty());
    let id = commonfabric_core_ir::plan::HandlerId(
        writer.updated_lock.handlers.active["entry#increment"],
    );
    let verb = expected.handlers[&id].exported_verb.unwrap();
    assert_eq!(expected.interface.verbs[&verb].handler, id);
    expected.interface.sender_handlers.insert(id);
    for (declaration, event) in [
        (
            "import type { AdmitsSender } from '@commonfabric/pattern-language';",
            "AdmitsSender<void>",
        ),
        (
            "import { AdmitsSender as Open } from '@commonfabric/pattern-language';",
            "Open<void>",
        ),
        (
            "import type { AdmitsSender } from '@commonfabric/pattern-language'; type PublicEvent = AdmitsSender<void>;",
            "PublicEvent",
        ),
        (
            "import type { AdmitsSender } from '@commonfabric/pattern-language'; type OpenEvent<T> = AdmitsSender<T>;",
            "OpenEvent<void>",
        ),
    ] {
        let source = COUNTER.replacen("handler<void", &format!("handler<{event}"), 1);
        let mut req = request(&format!("{declaration}\n{source}"));
        req.lock = Some(writer.updated_lock.clone());
        req.lock_mode = LockMode::Check;
        let (compiled, plan) = accepted(&req);
        assert_eq!(plan, expected, "{event}");
        assert_ne!(compiled.plan_hash, writer.plan_hash);
    }
}

#[test]
fn a_pattern_states_that_no_runtime_update_loosens_it() {
    let page = |options: &str| {
        let render = "(s: PatternState<{ title: string }>) => ({ [UI]: <p>{s.title}</p> })";
        format!(
            "import {{ pattern, type PatternOptions, type PatternState, UI }} from '@commonfabric/pattern-language';\n\
             const render = {render};\n\
             const stated: PatternOptions = {{ runtimeUpdates: 'never-relax' }} as const;\n\
             export const Page = pattern({options});"
        )
    };
    let (plain, mut expected) = accepted(&request(&page("render")));
    assert!(!expected.interface.never_relax);
    expected.interface.never_relax = true;
    let mut stated = request(&page(
        "render, { runtimeUpdates: 'never-relax' } satisfies PatternOptions",
    ));
    stated.lock = Some(plain.updated_lock.clone());
    stated.lock_mode = LockMode::Check;
    let (compiled, plan) = accepted(&stated);
    assert_eq!(plan, expected);
    assert_ne!(compiled.plan_hash, plain.plan_hash);

    for options in [
        "{}",
        "{ runtimeUpdates: 'allow' }",
        "{ updates: 'never-relax' }",
        "stated",
    ] {
        let source = page(&format!("render, {options}"));
        let CompileResponse::Rejected(errors) = parity(&request(&source)) else {
            panic!("accepted {options}")
        };
        assert!(!errors.is_empty(), "{options}");
    }
}

#[test]
fn local_names_and_verb_roles_outputs_leave_writer_admission_unchanged() {
    let local = COUNTER.replacen("handler<void", "handler<AdmitsSender<void>", 1);
    let (_, plan) = accepted(&request(&format!("type AdmitsSender<T> = T;\n{local}")));
    assert!(plan.interface.sender_handlers.is_empty());
    let roles = COUNTER
        .replace(
            "doubled:number",
            "doubled:number; verbRoles:{increment:string; reset:string}",
        )
        .replace(
            "doubled,[UI]",
            "doubled,verbRoles:{increment:'sender',reset:'sender'},[UI]",
        );
    let (_, plan) = accepted(&request(&roles));
    assert!(plan.interface.sender_handlers.is_empty());
}

#[test]
fn sender_admission_is_only_valid_on_the_outer_handler_event() {
    for invalid in [
        "interface Row { a: AdmitsSender<string> }",
        "handler<void, AdmitsSender<State>>(() => {});",
        "handler<void, { a: AdmitsSender<string> }>(() => {});",
        "pattern<{ a: AdmitsSender<string> }, {}>(() => ({}));",
        "pattern<{}, { a: AdmitsSender<string> }>(() => ({ a: 'x' }));",
        "handler<{ a: AdmitsSender<string> }, State>(() => {});",
        "handler<Confidential<AdmitsSender<State>, readonly []>, State>(() => {});",
        "handler<AdmitsSender<AdmitsSender<State>>, State>(() => {});",
        "handler<AdmitsSender<State>[], State>(() => {});",
        "handler<AdmitsSender<State> | undefined, State>(() => {});",
        "type Open = AdmitsSender<State>; handler<AdmitsSender<Open>, State>(() => {});",
        "type Open<T> = AdmitsSender<T>; handler<void, Open<State>>(() => {});",
        "type Event = AdmitsSender<State>; type Output = { send: Verb<Event> };",
        "type Open = AdmitsSender<State>; interface Row extends Open {}",
    ] {
        let source = format!(
            "import {{handler, pattern, type AdmitsSender, type Confidential, type Verb}} from '@commonfabric/pattern-language';
             type State = {{ a: string }};
             {invalid}"
        );
        let error = refused(&request(&source), "SHARE-22");
        assert!(error.message.contains("outermost"), "{invalid}: {error:?}");
    }
}

#[test]
fn event_bindings_and_exports_are_independent() {
    let source = COUNTER
        .replace("increment:Verb<void>;", "")
        .replace("increment:add,", "")
        .replace("<cf-button onClick={reset(s)}>Reset</cf-button>", "");
    let (compiled, plan) = accepted(&request(&source));
    let id = |name: &str| {
        commonfabric_core_ir::plan::HandlerId(compiled.updated_lock.handlers.active[name])
    };
    let increment = &plan.handlers[&id("entry#increment")];
    assert!(increment.bound);
    assert_eq!(increment.exported_verb, None);
    let reset = &plan.handlers[&id("entry#reset")];
    assert!(!reset.bound);
    assert_eq!(plan.interface.verbs.len(), 1);
    assert_eq!(
        plan.interface.verbs[&reset.exported_verb.unwrap()].handler,
        id("entry#reset")
    );
}

#[test]
fn interactive_counter_has_verifiable_identical_bytes_in_both_hosts() {
    let (a, p) = accepted(&request(COUNTER));
    assert_eq!(p.handlers.len(), 2);
    assert!(
        p.handlers
            .values()
            .all(|h| h.bound && h.exported_verb.is_some())
    );
    assert_eq!(p.interface.verbs.len(), 2);
    assert_eq!(p.templates.len(), 1);
    assert_eq!(p.views.len(), 2);
    assert_eq!(p.interface.outputs.len(), 1);
    assert!(
        a.flows
            .iter()
            .any(|v| v.decision == flow::Decision::Allowed)
    );
    for scope in [Scope::PerUser, Scope::PerSpace, Scope::PerSession] {
        assert!(
            p.relations
                .values()
                .any(|r| r.scope == scope && r.fields.values().all(|f| f.default.is_some()))
        );
    }
    assert!(p.functions.iter().any(|f| {
        f.kind == FunctionKind::Pure
            && f.body.parameters.len() == 2
            && f.body
                .instructions
                .iter()
                .any(|i| matches!(i.operation, Operation::NumberArithmetic { .. }))
    }));
    let mut r = request(COUNTER);
    r.lock = Some(a.updated_lock.clone());
    r.lock_mode = LockMode::Check;
    assert_eq!(accepted(&r).0.plan_bytes, a.plan_bytes);
}

const SECRET: &str = r#"
import {handler,pattern,type PatternState,type Confidential,type MaxConfidentiality} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State = { secret:Confidential<number,Team>; visible:number }
function lookup(s:State):number{return s.secret;}
function read(s:State):number{return lookup(s);}
const copy=handler<void,State>((_,s)=>{if(read(s)>0){s.visible=1;}});
export const App=pattern((s:PatternState<State>)=>({copy:copy(s)}));
"#;
#[test]
fn flow_error_traces_branch_through_two_helpers() {
    let d = refused(&request(SECRET), "D18");
    assert!(
        d.message.contains("visible")
            && d.message.contains("secret")
            && d.message.contains("alice")
            && d.message.contains("main.tsx:5:")
            && d.message.contains("main.tsx:6:"),
        "{d:?}"
    );
    assert_eq!(d.line, 7);
}
#[test]
fn ceiling_allows_a_team_write() {
    let (a, p) = accepted(&request(
        &SECRET.replace("visible:number", "visible:MaxConfidentiality<number,Team>"),
    ));
    assert_eq!(p.policies.len(), 2);
    assert_eq!(a.flows[0].decision, flow::Decision::Allowed);
}
#[test]
fn debug_frame_tracks_helper_instructions_without_affecting_identity() {
    let source = SECRET.replace("visible:number", "visible:MaxConfidentiality<number,Team>");
    let (a, p) = accepted(&request(&source));
    let full = commonfabric_core_ir::plan::decode_plan(&a.with_debug()).unwrap();
    let debug = full.debug.unwrap();
    let read = &debug.influences.values().next().unwrap()[0];
    let span = &debug.spans[read.span as usize];
    assert_eq!(
        &source[span.start as usize..(span.start + span.length) as usize],
        "s.secret"
    );
    assert_eq!(read.call_chain.len(), 2);
    for site in &read.call_chain {
        let block = &p.functions[site.function.0 as usize].body;
        assert!(matches!(
            block.instructions[site.instruction as usize].operation,
            Operation::Call { .. }
        ));
    }
    let mut moved = request(&format!("\n{source}"));
    moved.lock = Some(a.updated_lock);
    moved.lock_mode = LockMode::Check;
    let (b, _) = accepted(&moved);
    assert_ne!(b.debug_frame, a.debug_frame);
    assert_eq!(b.plan_hash, a.plan_hash);
    assert_eq!(b.plan_bytes, a.plan_bytes);
}

#[test]
fn event_dependent_flows_keep_the_commit_check() {
    let src = SECRET.replace(
        "void,State>((_,s)=>{if(read(s)>0){s.visible=1;}",
        "{n:number},State>(({n},s)=>{s.visible=n;",
    );
    let (a, _) = accepted(&request(&src));
    assert_eq!(a.flows[0].decision, flow::Decision::DecidedAtRunTime);
}
#[test]
fn record_policies_cannot_be_erased_by_type_resolution() {
    refused(
        &request(&SECRET.replace(
            "PatternState<State>",
            "PatternState<Confidential<State,Team>>",
        )),
        "PLAN-50",
    );
}

#[test]
fn unknown_space_roles_cannot_become_public_labels() {
    for atom in ["PersonalSpace", "Member", "Admin", "Owner"] {
        refused(
            &request(&SECRET.replace("/atom/User", &format!("/atom/{atom}"))),
            "PLAN-50",
        );
    }
}

/// The people of a role are a list of its instance. A part that gets only a copy
/// of the list, or a pattern that reads it from another instance, cannot write it.
#[test]
fn a_list_can_be_written_only_where_its_field_is_lent() {
    let part = r#"
import {handler, pattern, UI, type PatternState, type Principal} from "@commonfabric/pattern-language";
type PartState = {people: Principal[]};
const take = handler<void, PartState>((_, s, {issuer}) => { s.people = [issuer]; });
export const Part = pattern((s: PatternState<PartState>) => ({
    [UI]: <button onClick={take(s)}>Take</button>
}));
export default pattern((s: PatternState<{bakers: Principal[]}>) => ({
    [UI]: <div><Part people={LIST}/></div>
}));
"#;
    for copy in ["[...s.bakers]", "s.bakers.filter(() => true)"] {
        let source = part.replace("LIST", copy);
        let message = "pass a stored field of this page";
        refused_with(&request(&source), message, copy);
    }
    let other = r#"
import {handler, pattern, UI, type InstanceRef, type PatternState, type Principal} from "@commonfabric/pattern-language";
type State = {card: InstanceRef<{bakers: Principal[]}>};
const take = handler<void, State>((_, s, {issuer}) => { s.card.bakers = [issuer]; });
export default pattern((s: PatternState<State>) => ({
    take: take(s), [UI]: <p>{s.card.bakers.length}</p>
}));
"#;
    refused_with(&request(other), "expected a stored row", "another instance");
}

#[test]
fn errors_publish_no_artifact() {
    refused(&request("export const x = ;"), "parse");
    refused(
        &request(&COUNTER.replace("s.count=0", "s.count=false")),
        "Type error",
    );
    refused(
        &request(&SECRET.replace("/atom/User", "/atom/Unknown")),
        "PLAN-50",
    );
    refused(
        &request(&COUNTER.replace("const doubled=", "s.count=1;const doubled=")),
        "Type error",
    );
}

const LIST: &str = r#"
import {handler,pattern,type PatternState,UI,type Default,type PerSpace} from '@commonfabric/pattern-language';
type Item={title:string;priority:Default<number,1>};
type State={items:PerSpace<Default<Item[],[]>>};
const add=handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List=pattern((s:PatternState<State>)=>({add:add(s),count:s.items.length,[UI]:<div>{s.items.length}</div>}));
"#;

#[test]
fn collection_allocations_survive_local_renaming_and_report_scans() {
    let (a, p) = accepted(&request(LIST));
    let site = |p: &ExecutablePlan| {
        p.functions
            .iter()
            .flat_map(|f| &f.body.instructions)
            .find_map(|i| {
                if let Operation::RowCreate { site, .. } = i.operation {
                    Some(site)
                } else {
                    None
                }
            })
            .unwrap()
    };
    assert!(a.diagnostics.iter().any(|d| d.rule == "VIEW-11"));
    assert_eq!(p.interface.relation_work.len(), 1);
    let mut r = request(&LIST.replace("title},s)=>{s.", "title},state)=>{\n state."));
    r.lock = Some(a.updated_lock);
    r.lock_mode = LockMode::Check;
    let (b, q) = accepted(&r);
    assert_eq!(site(&p), site(&q));
    assert_eq!(a.plan_hash, b.plan_hash);
    // A second row takes the same site.
    let twice = "s.items.push({title});s.items.push({title});";
    let (_, two) = accepted(&request(&LIST.replace("s.items.push({title});", twice)));
    assert_eq!(site(&p), site(&two));
}

#[test]
fn checked_lock_rejects_changes_and_update_retires_without_reuse() {
    let (a, _) = accepted(&request(LIST));
    let rel = a.updated_lock.relations.active["entry#List.items"];
    let old = a.updated_lock.fields[&rel].active["priority"];
    let mut r = request(&LIST.replace(";priority:Default<number,1>", ""));
    r.lock = Some(a.updated_lock);
    r.lock_mode = LockMode::Check;
    refused(&r, "PLAN-11");
    r.lock_mode = LockMode::Update;
    let (b, _) = accepted(&r);
    assert!(b.updated_lock.fields[&rel].retired.contains(&old));
    r.lock = Some(b.updated_lock);
    r.modules.insert(r.entry.clone(), LIST.into());
    let (c, _) = accepted(&r);
    assert_ne!(c.updated_lock.fields[&rel].active["priority"], old);
}

#[test]
fn imports_and_helper_effects_are_resolved_through_symbols() {
    let src = r#"
import {pattern as start,type PatternState,handler,type Writable} from './api';
import {inc} from './lib';
type State={count:Writable<number>};
function step(x:Writable<number>):void {inc(x);}
const add=handler<void,State>((_,s)=>{step(s.count)});
export default start((s:PatternState<State>)=>({add:add(s),count:s.count.get()}));
"#;
    let mut r = request(src);
    r.modules.insert(
        "api.ts".into(),
        "export * from '@commonfabric/pattern-language';".into(),
    );
    r.modules.insert("lib.ts".into(),"import type {Writable} from './api';export function inc(x:Writable<number>):void{x.set(x.get()+1)}".into());
    let (_, p) = accepted(&r);
    let h = p.handlers.values().next().unwrap();
    assert_eq!(h.effects.writes_through_parameters.len(), 1);
    assert_eq!(h.effects.reads.through_parameters.len(), 1);
    r.modules.insert(
        r.entry.clone(),
        src.replace(
            "(s:PatternState<State>)=>({add:add(s),count:s.count.get()})",
            "(s:PatternState<State>)=>{step(s.count);return {}}",
        ),
    );
    refused(&r, "Type error");
}

#[test]
fn a_build_returns_each_plan_notice_once() {
    let notices = |source: &str| {
        let response = parity(&request(source));
        let CompileResponse::Analyzed {
            executable: Some(plan),
            diagnostics,
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        for notice in plan
            .links
            .iter()
            .flat_map(|link| &link.diagnostics)
            .chain(&plan.diagnostics)
        {
            assert_eq!(notice.severity, Severity::Notice);
            assert_eq!(diagnostics.iter().filter(|d| *d == notice).count(), 1);
        }
        diagnostics
            .into_iter()
            .map(|d| (d.rule, d.line))
            .collect::<Vec<_>>()
    };
    let at = |line| ("CLIENT-50".to_string(), line);
    assert_eq!(notices(COUNTER), []);
    // The child supplies a handler, a verb input and a member's verb.
    let source = r#"import {UI,pattern,handler,type PatternState,type Default,type InstanceRef,type Verb} from '@commonfabric/pattern-language';
type Lamp={toggle:Verb<void>;dim:Verb<{by:number}>};
type State={items:Default<{title:string}[],[]>};
const add=handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const Controls=pattern((s:PatternState<{lamp:InstanceRef<Lamp>;add:Verb<{title:string}>}>)=>({[UI]:<div>
<button onClick={()=>s.add({title:"One"})}>Add</button>
<button onClick={()=>s.lamp.toggle()}>Toggle</button>
<button onClick={()=>s.lamp.dim({by:1})}>Dim</button>
</div>}));
export const App=pattern((s:PatternState<State&{lamp:InstanceRef<Lamp>}>)=>({[UI]:<div>
<button onClick={()=>add(s)({title:"Two"})}>Add</button>
<Controls lamp={s.lamp} add={add(s)}/>
</div>}));"#;
    assert_eq!(notices(source), [at(7), at(8)]);
    // A scan can run from the page's list in either binding.
    let counted = source.replace("s.items.push", "if(s.items.length===0)s.items.push");
    assert_eq!(notices(&counted), [at(7), at(8)]);

    // Only a direct child can use the root's handler for a verb with no data.
    let direct = r#"import {UI,pattern,handler,type PatternState,type Default,type Verb} from '@commonfabric/pattern-language';
type State={n:Default<number,0>};
const next=handler<void,State>((_,s)=>{s.n=s.n+1;});
export const Button=pattern((s:PatternState<{next:Verb<void>}>)=>({[UI]:<button onClick={()=>s.next()}>Next</button>}));
export const Panel=pattern((s:PatternState<State>)=>({[UI]:<Button next={next(s)}/>}));"#;
    assert_eq!(notices(direct), []);
    let nested = format!(
        "{direct}\nexport const App=pattern((s:PatternState<State>)=>({{[UI]:<Panel n={{s.n}}/>}}));"
    );
    // The page can supply the field that Panel writes. Only the nested
    // verb lacks a prediction. Without that binding Panel keeps its own field.
    assert_eq!(notices(&nested), [at(4)]);
    let own = nested.replace("<Panel n={s.n}/>", "<Panel/>");
    assert_eq!(notices(&own), [at(4)]);
}

/// The part sends the event of the verb, so the handler can ask for less than the
/// part gives, but not for more.
#[test]
fn a_part_can_send_an_instance_that_gives_more_than_the_handler_asks_for() {
    let source = r#"import {UI,pattern,handler,type PatternState,type Default,type InstanceRef,type Verb} from '@commonfabric/pattern-language';
type Thin={name:string};
type Full={name:string;age:string};
type State={who:InstanceRef<Full>;picked:Default<{name:string}[],[]>};
const pick=handler<{peer:InstanceRef<ASKED>},State>(({peer},s)=>{s.picked.push({name:peer.name});});
const Picker=pattern((s:PatternState<{who:InstanceRef<GIVEN>;pick:Verb<{peer:InstanceRef<GIVEN>}>}>)=>({[UI]:<button onClick={()=>s.pick({peer:s.who})}>{s.who.name}</button>}));
export const App=pattern((s:PatternState<State>)=>({[UI]:<div><Picker who={s.who} pick={pick(s)}/></div>}));"#;
    let source = |asked, given| source.replace("ASKED", asked).replace("GIVEN", given);
    let compiled = |asked, given| match parity(&request(&source(asked, given))) {
        CompileResponse::Analyzed { executable, .. } => executable.is_some(),
        CompileResponse::Rejected(_) => false,
    };
    assert!(compiled("Thin", "Full"));
    assert!(!compiled("Full", "Thin"));
}

#[test]
fn output_derivations_do_not_export_unrelated_template_columns() {
    let (a, p) = accepted(&request(COUNTER));
    assert!(!a.diagnostics.iter().any(|d| d.rule == "CLIENT-50"));
    let (list, _) = accepted(&request(&LIST.replace(
        "<div>",
        r#"<div><button onClick={() => add(s)({title:"New"})}>Add</button>"#,
    )));
    assert!(!list.diagnostics.iter().any(|d| d.rule == "CLIENT-50"));
    for output in p.interface.outputs.values() {
        let commonfabric_core_ir::plan::TypeDef::Row { fields } =
            &p.types[output.row_type.0 as usize]
        else {
            panic!()
        };
        assert_eq!(fields.len(), 1);
    }
    assert!(p.queries.values().all(|q| q.parameters.len() == 1));
}

#[test]
fn predicate_and_projection_read_distinct_fields_and_preserve_identity() {
    use commonfabric_core_ir::plan::{ElementIdentity, Operator};
    let source = LIST.replace(
        "count:s.items.length",
        "titles:s.items.filter(item=>item.priority>0).map(item=>item.title)",
    );
    let (_, p) = accepted(&request(&source));
    let q = p.queries.values().find(|q| q.nodes.len() == 3).unwrap();
    assert!(matches!(q.identity, ElementIdentity::Input { .. }));
    let Operator::Filter { predicate, .. } = q.nodes[1].operator else {
        panic!()
    };
    let Operator::Map { function, .. } = q.nodes[2].operator else {
        panic!()
    };
    let reads =
        |f: commonfabric_core_ir::plan::FunctionId| &p.functions[f.0 as usize].effects.reads.fields;
    assert_eq!(reads(predicate).len(), 1);
    assert_eq!(reads(function).len(), 1);
    assert_ne!(reads(predicate), reads(function));
    use commonfabric_core_ir::plan::{LabelExpr, LabelTarget};
    let query = p
        .queries
        .iter()
        .find(|(_, query)| query.nodes.len() == 3)
        .unwrap()
        .0;
    let label = &p.labels[&LabelTarget::ElementExistence {
        query: *query,
        node: q.output.node,
    }];
    let LabelExpr::Join { terms } = label else {
        panic!()
    };
    assert!(
        terms
            .iter()
            .any(|t| matches!(t,LabelExpr::Field{field} if reads(predicate).contains(field)))
    );
    assert!(
        !terms
            .iter()
            .any(|t| matches!(t,LabelExpr::Field{field} if reads(function).contains(field)))
    );
}

#[test]
fn indexed_confidential_type_and_unused_read_still_contribute_to_admission() {
    let src = SECRET
        .replace(
            "type State = { secret:Confidential<number,Team>",
            "type Source={secret:Confidential<number,Team>};type State = { secret:Source['secret']",
        )
        .replace(
            "if(read(s)>0){s.visible=1;}",
            "const hidden=s.secret;s.visible=1;",
        );
    let d = refused(&request(&src), "D18");
    assert!(
        d.message.contains("secret") && d.message.contains("branch"),
        "{d:?}"
    );
}

#[test]
fn an_output_carries_a_private_predicate() {
    let src=LIST.replace("type Item=", "type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];type Item=").replace("handler,pattern,", "handler,pattern,type Confidential,").replace("priority:Default<number,1>","priority:Confidential<number,Team>").replace("const add=handler<{title:string},State>(({title},s)=>{s.items.push({title});});","").replace("add:add(s),count:s.items.length","titles:s.items.filter(item=>item.priority>0).map(item=>item.title)");
    let flow = private_output(&request(&src), "priority");
    assert_eq!(flow.sink, "output titles");
}

#[test]
fn captured_event_columns_are_not_rendered_as_text() {
    let source = r#"
    import {handler,pattern,type PatternState,UI} from '@commonfabric/pattern-language';
    type State={count:number};
    const set=handler<{n:number},State>(({n},s)=>{s.count=n;});
    export default pattern((s:PatternState<State>)=>{const change=set(s);return {[UI]:<button onClick={()=>change({n:s.count})}>Save</button>}});
    "#;
    let (_, p) = accepted(&request(source));
    let template = p.templates.values().next().unwrap();
    assert!(template.holes.is_empty());
    let commonfabric_core_ir::plan::TemplateNode::Element { events, .. } = &template.root else {
        panic!()
    };
    assert_eq!(events.values().next().unwrap().arguments.len(), 1);
}

#[test]
fn unsupported_syntax_cannot_publish_partial_handlers() {
    refused(
        &request(&COUNTER.replace("s.count=0;", "if(s.seen){return;s.count=42;}")),
        "PLAN-61",
    );
}

#[test]
fn mutable_locals_keep_their_control_dependencies() {
    let (_, plan) = accepted(&request(
        &COUNTER.replace("s.count=0;", "let x=0;x+=1;s.count=x;"),
    ));
    assert!(plan.functions.iter().any(|f| {
        f.locals.len() == 1
            && f.body
                .instructions
                .iter()
                .any(|i| matches!(i.operation, Operation::LocalGet { .. }))
    }));
    refused(
        &request(&SECRET.replace(
            "if(read(s)>0){s.visible=1;}",
            "let x=0;if(read(s)>0){x=1;}s.visible=x;",
        )),
        "D18",
    );
}

#[test]
fn ballot_uses_the_voter_flag_to_guard_the_shared_total() {
    let src = r#"
import {pattern,handler,type PatternState,UI,type PerUser,type PerSpace,type Default} from '@commonfabric/pattern-language';
type Ballot={voted:PerUser<Default<boolean,false>>;total:PerSpace<Default<number,0>>};
const vote=handler<void,Ballot>((_,s)=>{if(s.voted){return;} s.total+=1;s.voted=true;});
export const Poll=pattern((s:PatternState<Ballot>)=>({vote:vote(s),total:s.total,[UI]:<button disabled={s.voted} onClick={vote(s)}>Vote</button>}));
"#;
    let (a, p) = accepted(&request(src));
    let h = p.handlers.values().next().unwrap();
    assert_eq!(h.effects.writes_through_parameters.len(), 2);
    assert!(
        a.flows
            .iter()
            .any(|v| v.sink == "write to total" && v.branch.iter().any(|i| i.read == "voted"))
    );
}

#[test]
fn exported_prefixes_keep_row_order_and_fuse_numeric_sort_keys() {
    use commonfabric_core_ir::plan::{
        Direction, Operator, OrderColumn, OrderKey, QueryArgument, QueryId,
    };
    let source = r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Item {title:string; rank:number}
        interface State {items:Item[]; shown:number; enabled:boolean}
        export const Board=pattern((state:PatternState<State>)=>{
            const cards=state.items.map(item=>({title:item.title,rank:item.rank}));
            const best=state.enabled ? cards.toSorted((a,b)=>b.rank-a.rank).slice(0,state.shown) : [];
            return {page:state.items.slice(0,50),best,first:state.items.toSorted((a,b)=>a.rank-b.rank).slice(0,10)};
        });
    "#;
    let (compiled, plan) = accepted(&request(source));
    for (name, direction) in [
        ("page", None),
        ("best", Some(Direction::Descending)),
        ("first", Some(Direction::Ascending)),
    ] {
        let id = compiled.updated_lock.exports.active[&format!("output:entry#Board.{name}")];
        let query = &plan.queries[&QueryId(id)];
        let Operator::Window { spec, .. } = &query.nodes[query.output.node.0 as usize].operator
        else {
            panic!("missing window on {name}")
        };
        assert!(
            !query
                .nodes
                .iter()
                .any(|node| matches!(node.operator, Operator::Sort { .. }))
        );
        let mut order = Vec::new();
        if let Some(direction) = direction {
            order.push(OrderKey {
                column: OrderColumn::Field {
                    field: commonfabric_core_ir::plan::FieldId(0),
                },
                direction,
            });
        }
        for column in [OrderColumn::InputOrder, OrderColumn::RowIdentity] {
            order.push(OrderKey {
                column,
                direction: Direction::Ascending,
            });
        }
        assert_eq!(spec.order, order);
        assert_eq!(
            matches!(spec.count, QueryArgument::Parameter { .. }),
            name == "best"
        );
    }
}

#[test]
fn sorted_window_keeps_both_rows_and_its_input_limit() {
    use commonfabric_core_ir::plan::{Operator, QueryArgument, WindowAnchor};
    let src=LIST.replace("type State={items","type State={limit:number;items")
        .replace("count:s.items.length", "titles:s.items.filter(item=>item.priority>0).toSorted(compare).slice(0,s.limit).map(({title})=>title)");
    let mut req = request(&src);
    req.modules
        .get_mut("main.tsx")
        .unwrap()
        .push_str("import {compare} from './api';");
    req.modules.insert(
        "api.ts".into(),
        "export {byRank as compare} from './rank'".into(),
    );
    req.modules.insert("rank.ts".into(),"export function byRank(a:{priority:number},b:{priority:number}) {return b.priority-a.priority}".into());
    let (a, p) = accepted(&req);
    let q = p.queries.values().find(|q| q.nodes.len() == 5).unwrap();
    let Operator::Sort { compare, .. } = q.nodes[2].operator else {
        panic!()
    };
    let cmp = &p.functions[compare.0 as usize].body;
    assert!(matches!(cmp.instructions[0].operation,Operation::RowGet{row,..} if row.0==1));
    assert!(matches!(cmp.instructions[1].operation,Operation::RowGet{row,..} if row.0==0));
    let Operator::Window { spec, .. } = &q.nodes[3].operator else {
        panic!()
    };
    assert_eq!(spec.anchor, WindowAnchor::Slice);
    assert!(matches!(spec.count, QueryArgument::Parameter { .. }));
    assert_eq!(q.parameters.len(), 1);
    req.lock = Some(a.updated_lock);
    req.lock_mode = LockMode::Check;
    assert_eq!(accepted(&req).0.plan_bytes, a.plan_bytes);
}

#[test]
fn policies_link_to_the_locked_writer_and_current_principal() {
    use commonfabric_core_ir::plan::{AtomParameter, ContextValue, IntegrityExpr, atom_kind};
    let src = r#"
    import {handler,pattern,type PatternState,type WriteAuthorizedBy,type AuthoredByCurrentUser,type RequiresIntegrity,type CurrentPrincipal} from '@commonfabric/pattern-language';
    const set=handler<void,{n:number}>((_,s)=>{s.n=2});
    type State={n:WriteAuthorizedBy<AuthoredByCurrentUser<number>,typeof set>;other:RequiresIntegrity<number,readonly [{kind:"authored-by";subject:CurrentPrincipal}]>};
    export const App=pattern((s:PatternState<State>)=>({set:set(s)}));
    "#;
    let (a, p) = accepted(&request(src));
    let rel = p.relations.values().next().unwrap();
    let field = rel.fields.values().find(|f| f.floor.is_some()).unwrap();
    let claim = p.policies[&field.floor.unwrap()]
        .authorship
        .as_ref()
        .unwrap();
    assert_eq!(claim.kind, atom_kind::AUTHORED_BY);
    assert_eq!(
        claim.parameters,
        [AtomParameter::Context {
            value: ContextValue::Principal
        }]
    );
    let writers = p.policies[&field.write_ceiling.unwrap()]
        .authorized_writers
        .as_ref()
        .unwrap();
    let atom = writers
        .clauses
        .iter()
        .next()
        .unwrap()
        .alternatives
        .iter()
        .next()
        .unwrap();
    assert_eq!(atom.kind, atom_kind::HANDLER);
    assert_eq!(
        atom.parameters,
        [AtomParameter::Int {
            value: i64::from(a.updated_lock.handlers.active["entry#set"])
        }]
    );
    let req = rel
        .fields
        .values()
        .find_map(|f| f.ty.requires_integrity)
        .unwrap();
    assert_eq!(
        p.policies[&req].integrity,
        IntegrityExpr::Atom {
            atom: claim.clone()
        }
    );
    refused(&request(&src.replace("typeof set", "string")), "PLAN-50");
}

#[test]
fn optional_fields_and_enums_keep_their_plan_types() {
    let src = r#"
    import {pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
    interface State{ title?:string; mode:Default<"title"|"date","date"> }
    export const List=pattern((s:PatternState<State>)=>({has:s.title!==undefined,byDate:s.mode==="date"}));
    "#;
    let (_, p) = accepted(&request(src));
    let instructions = p
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .collect::<Vec<_>>();
    assert!(
        instructions
            .iter()
            .any(|i| matches!(i.operation, Operation::OptionalIsSome { .. }))
    );
    assert!(
        instructions
            .iter()
            .any(|i| matches!(i.operation, Operation::EnumEq { .. }))
    );
    assert!(
        p.relations
            .values()
            .any(|r| r.fields.values().any(|f| f.ty.optional))
    );
}

#[test]
fn handler_context_reads_are_declared_and_integrity_requires_runtime_evidence() {
    use commonfabric_core_ir::plan::ContextValue;
    let src = r#"
    import {handler,pattern,type PatternState,type Principal,type RequiresIntegrity,type CurrentPrincipal} from '@commonfabric/pattern-language';
    type State={n:RequiresIntegrity<number,readonly [{kind:"authored-by";subject:CurrentPrincipal}]>; day:number;user:Principal};
    const set=handler<void,State>((_,s,{issuer,utcDay})=>{s.n=1;s.day=utcDay;s.user=issuer;});
    export const App=pattern((s:PatternState<State>)=>({set:set(s)}));
    "#;
    let (a, p) = accepted(&request(src));
    let h = p.handlers.values().next().unwrap();
    assert_eq!(
        h.effects.context,
        [ContextValue::Principal, ContextValue::Time].into()
    );
    assert_eq!(a.flows.len(), 3);
    assert!(
        a.flows
            .iter()
            .all(|v| v.decision == flow::Decision::DecidedAtRunTime)
    );
}

#[test]
fn reductions_keep_predicate_influences_and_return_a_single_row() {
    use commonfabric_core_ir::plan::{ElementIdentity, Operator};
    let src=LIST.replace("count:s.items.length","n:s.items.filter(i=>i.priority>0).length,any:s.items.some(i=>i.priority>0),all:s.items.every(i=>i.priority>0)");
    let (a, p) = accepted(&request(&src));
    for (id, output) in &p.interface.outputs {
        let q = &p.queries[&p.views[id].query];
        assert_eq!(q.identity, ElementIdentity::Untraced);
        assert!(matches!(q.nodes[2].operator, Operator::Apply { .. }));
        let Operator::Filter { predicate, .. } = q.nodes[1].operator else {
            panic!()
        };
        let reversed = p.functions[predicate.0 as usize]
            .body
            .instructions
            .iter()
            .any(|i| matches!(i.operation, Operation::Not { .. }));
        assert_eq!(reversed, output.name.current.index_key() == b"all");
    }
    assert_eq!(
        a.flows
            .iter()
            .filter(|v| v.branch.iter().any(|i| i.read == "priority"))
            .count(),
        3
    );
}

#[test]
fn an_output_carries_a_private_order_and_a_private_bound() {
    let src = r#"import {pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
    type Team=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"alice"}];
    type State={items:{title:string;priority:Confidential<number,Team>}[];limit:Confidential<number,Team>};
    export const List=pattern((s:PatternState<State>)=>({names:s.items.slice(0,s.limit).map(i=>i.title)}))"#;
    private_output(&request(src), "limit");
    private_output(
        &request(&src.replace("slice(0,s.limit)", "toSorted((a,b)=>a.priority-b.priority)")),
        "priority",
    );
}

#[test]
fn subset_update_preserves_ids_from_the_full_lock() {
    let mut r = request(
        r#"
    import {handler,pattern,type PatternState,type PerSession,type Confidential,type CurrentPrincipal,type Default} from '@commonfabric/pattern-language';
    type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
    type State={confirmReset:PerSession<Private<Default<boolean,false>>>};
    const reset=handler<void,State>((_,s)=>{s.confirmReset=false});
    export const LunchPoll=pattern((s:PatternState<State>)=>({reset:reset(s)}));
    "#,
    );
    let full = PlanLock::parse(include_str!("fixtures/lunch-poll.plan.lock")).unwrap();
    r.lock = Some(full.clone());
    r.lock_mode = LockMode::Update;
    let (a, _) = accepted(&r);
    let updated = &a.updated_lock;
    assert_eq!(updated.lineage, full.lineage);
    for (now, old) in [
        (&updated.handlers, &full.handlers),
        (&updated.relations, &full.relations),
        (&updated.exports, &full.exports),
        (&updated.policies, &full.policies),
    ] {
        assert!(!now.active.is_empty());
        for (name, id) in &now.active {
            assert_eq!(old.active[name], *id);
        }
        assert!(
            old.active
                .values()
                .all(|id| now.active.values().any(|other| other == id) || now.retired.contains(id))
        );
    }
    r.lock = Some(updated.clone());
    r.lock_mode = LockMode::Check;
    assert_eq!(accepted(&r).0, a);
}

#[test]
fn pattern_function_resolves_through_reexports() {
    let mut r = request(
        "import {pattern} from '@commonfabric/pattern-language'; import {render} from './api'; export const App=pattern(render)",
    );
    r.modules.insert(
        "api.ts".into(),
        "export {body as render} from './body'".into(),
    );
    r.modules.insert(
        "body.tsx".into(),
        r#"
        import {type PatternState,UI} from '@commonfabric/pattern-language';
        export function body(state:PatternState<{n:number}>) {
            return {count:state.n,[UI]:<span>{state.n}</span>} satisfies {count:number};
        }"#
        .into(),
    );
    let (_, p) = accepted(&r);
    assert_eq!(p.templates.len(), 1);
    assert_eq!(p.interface.outputs.len(), 1);
}

#[test]
fn conditional_children_select_templates_on_the_same_view() {
    use commonfabric_core_ir::plan::TemplateNode;
    let src = r#"
    import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
    export const App=pattern((s:PatternState<{visible:boolean; title:string; detail:string}>)=>({
        [UI]:<section>{s.visible ? <span>{s.title}</span> : <span>{s.detail}</span>}{s.visible && <cf-button>Save</cf-button>}</section>
    }));
    "#;
    let (a, p) = accepted(&request(src));
    assert!(a.diagnostics.is_empty());
    assert_eq!(p.templates.len(), 5);
    let root = p
        .templates
        .values()
        .find(|t| matches!(&t.root,TemplateNode::Element{tag,..} if tag == &commonfabric_core_ir::plan::Text::from("section")))
        .unwrap();
    let TemplateNode::Element { children, .. } = &root.root else {
        unreachable!()
    };
    assert_eq!(children.len(), 2);
    for node in children {
        let TemplateNode::Region { arms, selector, .. } = node else {
            panic!()
        };
        assert_eq!(arms.len(), 2);
        assert!(root.holes.contains_key(selector));
        assert!(arms.values().all(|id| p.templates[id].view == root.view));
    }
}

#[test]
fn only_an_explicit_throw_supplies_the_handler_message() {
    use commonfabric_core_ir::plan::Exit;
    let (_, plan) = accepted(&request(
        r#"
        import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
        type State = { draft?: string; title: string };
        const save = handler<void, State>((_, s) => {
            const draft = s.draft;
            if (draft === undefined) throw new Error("Draft required");
            s.title = draft;
        });
        export const App = pattern((s: PatternState<State>) => ({save: save(s)}));
    "#,
    ));
    let mut exits = vec![];
    for function in &plan.functions {
        for instruction in &function.body.instructions {
            if let Operation::If { yes, no, .. } = &instruction.operation {
                exits.extend([&yes.body.exit, &no.body.exit]);
            }
        }
    }
    assert_eq!(
        exits
            .iter()
            .filter(|exit| matches!(exit, Exit::Fault { .. }))
            .count(),
        1
    );
    assert!(exits.contains(&&Exit::InvalidValue));
}

#[test]
fn text_validation_faults_before_the_write() {
    use commonfabric_core_ir::plan::Exit;
    let src = r#"
    import {pattern,handler,type PatternState} from '@commonfabric/pattern-language';
    type State={title:string};
    const set=handler<{title:string},State>(({title},state)=>{
        const value=title.trim();
        if (value==="") throw new Error("Empty title");
        state.title=value;
    });
    export const Title=pattern((s:PatternState<State>)=>({
        set:set(s), length:s.title.length, matches:s.title.toLowerCase().includes("abc")
    }));
    "#;
    let (_, p) = accepted(&request(src));
    assert!(p.functions.iter().flat_map(|f| &f.body.instructions).any(
        |i| matches!(&i.operation, Operation::If{yes,..} if matches!(yes.body.exit,Exit::Fault{..}))
    ));
}

#[test]
fn value_branches_are_lazy_and_retain_only_live_inputs() {
    let src = r#"
    import {pattern,type PatternState} from '@commonfabric/pattern-language';
    type State={unused:number;shown:boolean; enabled:boolean; count:number};
    export const App=pattern((s:PatternState<State>)=>({
        count:s.shown && s.enabled ? s.count : 0
    }));
    "#;
    let (_, p) = accepted(&request(src));
    let query = p.queries.values().next().unwrap();
    assert_eq!(query.parameters.len(), 3);
    let guarded=src.replace("type PatternState","type PatternState,type Confidential")
      .replace("shown:boolean", "shown:Confidential<boolean,readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}]>");
    private_output(&request(&guarded), "shown");
}

#[test]
fn context_inputs_are_separate_for_each_output() {
    use commonfabric_core_ir::plan::ViewInput;
    let src = r#"
    import {pattern,type PatternState} from '@commonfabric/pattern-language';
    export const App=pattern((s:PatternState<{count:number}>,{viewer,utcDay})=>({
        who:viewer, day:utcDay, count:s.count
    }));
    "#;
    let (_, p) = accepted(&request(src));
    assert_eq!(p.queries.len(), 3);
    assert_eq!(p.queries.values().filter(|q| q.viewer_dependent).count(), 1);
    for (id, output) in &p.interface.outputs {
        let query = &p.queries[&p.views[id].query];
        assert_eq!(query.parameters.len(), 1);
        assert_eq!(
            query.inputs.contains(&ViewInput::Viewer),
            output.name.current == "who".into()
        );
        assert_eq!(
            query.inputs.contains(&ViewInput::CurrentDate),
            output.name.current == "day".into()
        );
    }
}

#[test]
fn each_output_reads_the_context_that_it_uses() {
    use commonfabric_core_ir::plan::{QueryId, ViewInput};
    use std::collections::{BTreeMap, BTreeSet};
    let src = r#"
    import {pattern,UI,type PatternState,type Principal} from '@commonfabric/pattern-language';
    type State={count:number; owner:Principal; slots:{start:number; label:string}[]};
    const late=(now:number)=>now%86400>=64800;
    export const App=pattern((s:PatternState<State>,context)=>{
        const now=context.time({minutes:15});
        const mine=(person:Principal)=>person===context.viewer;
        const later=(seconds:number)=>context.time({hours:1})+seconds;
        const today=()=>context.utcDay;
        const both=(seconds:number)=>later(seconds)-now;
        return {
            quarter:now, hour:context.time({hours:1}), same:context.time({minutes:60}),
            difference:now-context.time({hours:1}), evening:late(now), count:s.count,
            mine:mine(s.owner), later:later(60), today:today(), both:both(s.count),
            next:s.slots.find((slot)=>slot.start>context.time({minutes:15}))?.label,
            [UI]:<ul>{s.slots.filter((slot)=>slot.start>now).map((slot)=><li>{slot.label}</li>)}</ul>
        };
    });
    "#;
    let (_, p) = accepted(&request(src));
    let context = |query: QueryId| {
        let inputs = p.queries[&query].inputs.iter();
        let context = inputs.filter(|input| {
            matches!(
                input,
                ViewInput::Viewer | ViewInput::CurrentDate | ViewInput::TimeBucket { .. }
            )
        });
        context.cloned().collect::<BTreeSet<_>>()
    };
    let bucket = |seconds| ViewInput::TimeBucket { seconds };
    let mut expected = BTreeMap::from([
        ("quarter", vec![bucket(900)]),
        ("hour", vec![bucket(3600)]),
        ("same", vec![bucket(3600)]),
        ("difference", vec![bucket(900), bucket(3600)]),
        ("evening", vec![bucket(900)]),
        ("count", vec![]),
        ("mine", vec![ViewInput::Viewer]),
        ("later", vec![bucket(3600)]),
        ("today", vec![ViewInput::CurrentDate]),
        ("both", vec![bucket(900), bucket(3600)]),
        ("next", vec![bucket(900)]),
        // The list in the page is a view of its own.
        ("[UI]", vec![]),
    ]);
    let outputs = p.interface.outputs.iter();
    let outputs = outputs.map(|(id, output)| (p.views[id].query, &output.name));
    let views = p.interface.queries.values();
    let views = views.map(|view| (view.query, &view.name));
    let mut exported = BTreeSet::new();
    for (query, name) in outputs.chain(views) {
        let name = std::str::from_utf8(name.current.index_key()).unwrap();
        let inputs = expected.remove(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(context(query), inputs.into_iter().collect(), "{name}");
        exported.insert(query);
    }
    assert!(expected.is_empty(), "{expected:?}");
    let views = p.views.values().map(|view| view.query);
    let lists: Vec<_> = views.filter(|query| !exported.contains(query)).collect();
    let [list] = lists[..] else {
        panic!("expected one list: {lists:?}")
    };
    assert_eq!(context(list), [bucket(900)].into());
}

#[test]
fn a_period_is_a_literal_that_divides_a_day_evenly() {
    let source = |period: &str| {
        format!(
            "import {{pattern,type PatternState}} from '@commonfabric/pattern-language';
export const App=pattern((s:PatternState<{{count:number}}>,{{time}})=>({{
    now:time({period})
}}));"
        )
    };
    for period in ["{minutes:1}", "{minutes:1440}", "{hours:8}", "({hours:24})"] {
        accepted(&request(&source(period)));
    }
    for period in [
        "{minutes:7}",
        "{minutes:0}",
        "{minutes:0.5}",
        "{minutes:2880}",
        "{hours:5}",
        "{minutes:s.count}",
        "{minutes:15,hours:1}",
        "{days:1}",
        "{}",
        "s.count",
    ] {
        let CompileResponse::Rejected(errors) = compile_in_process(&request(&source(period)))
        else {
            panic!("admitted {period}")
        };
        assert_eq!(errors[0].rule, "LANG-47", "{period}: {errors:?}");
        assert_eq!((errors[0].line, errors[0].column), (3, 9), "{period}");
    }
}

#[test]
fn time_is_called_where_a_pattern_needs_it() {
    let source = |body: &str| {
        request(&format!(
            "import {{pattern,UI,type PatternContext,type PatternState}} from '@commonfabric/pattern-language';
const soon=(clock:PatternContext['time'])=>clock({{minutes:15}});
const Part=pattern((s:PatternState<{{now:number}}>)=>({{[UI]:<b>{{s.now}}</b>}}));
export default pattern((s:PatternState<{{count:number}}>,{{time}})=>{body});"
        ))
    };
    for body in [
        "({now:time({minutes:15})})",
        "{const later=(n:number)=>time({minutes:15})+n; return {now:later(60)};}",
        "({now:time({minutes:15})>s.count?time({hours:1}):0})",
        "{const later=(time:number)=>time+1; return {now:later(s.count)};}",
    ] {
        accepted(&source(body));
    }
    // A plan with a child pattern is verified together with the child's plan.
    let response = parity(&source("({[UI]:<Part now={time({minutes:15})}/>})"));
    let CompileResponse::Analyzed {
        executable: Some(page),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    assert_eq!(page.links.len(), 1);
    for body in [
        "({now:time})",
        "({now:time?1:2})",
        "{const clock=time; return {now:clock({minutes:15})};}",
        "({now:soon(time)})",
    ] {
        let error = refused(&source(body), "LANG-47");
        assert!(
            error.message.starts_with("Call `time`"),
            "{body}: {error:?}"
        );
        assert_eq!(error.line, 4, "{body}");
    }
    for body in [
        "({now:s.count>time})",
        "({now:time-60})",
        "({now:time===s.count})",
        "({now:time===time})",
        "({now:time!==time})",
        "({now:`${time}`})",
    ] {
        refused_with(&source(body), "Call `time`", body);
    }
    accepted(&request(
        "import {pattern,type PatternState} from '@commonfabric/pattern-language';
export const App=pattern((s:PatternState<{count:number}>,{time:clock})=>({now:clock({hours:1})}));",
    ));
}

#[test]
fn a_reference_and_its_collection_share_one_row_type() {
    use commonfabric_core_ir::plan::{RefKind, TypeDef};
    let src = r#"
    import {pattern,type PatternState} from '@commonfabric/pattern-language';
    interface Item {title:string}
    interface State {selected?:Item; items:Item[]}
    export const List=pattern((s:PatternState<State>)=>({has:s.selected!==undefined}));
    "#;
    let (a, p) = accepted(&request(src));
    let items =
        commonfabric_core_ir::plan::RelationId(a.updated_lock.relations.active["entry#List.items"]);
    assert_eq!(p.relations.len(), 2);
    assert!(p.types.iter().any(|ty|matches!(ty,TypeDef::Reference{kind:RefKind::RowRef{row_type}} if *row_type==p.relations[&items].row_type)));
}

#[test]
fn private_map_aggregation_only_affects_its_consumers() {
    let source = r#"
        import {pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
        type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
        interface Row {name:string; amount:Confidential<number,Team>}
        export const App=pattern((s:PatternState<{rows:Row[];visible:number}>)=>{
            const totals=new Map<string,number>();
            for(const row of s.rows){totals.set(row.name,row.amount);}
            return {total:s.visible};
        });
    "#;
    let (_, plan) = accepted(&request(source));
    assert!(
        !plan
            .views
            .values()
            .next()
            .unwrap()
            .inputs
            .iter()
            .any(|v| matches!(v, commonfabric_core_ir::plan::ViewInput::Relation { .. }))
    );
    private_output(
        &request(&source.replace("total:s.visible", "total:totals.get('subtotal') ?? 0")),
        "amount",
    );
}

#[path = "fixtures/bytes.rs"]
mod bytes;

/// The executor's tests run the same patterns.
#[test]
fn a_handler_converts_between_bytes_and_text() {
    for (body, ..) in bytes::CONVERSIONS {
        accepted(&request(&bytes::handler(body)));
    }
}

#[path = "fixtures/null.rs"]
mod null;

/// The executor's tests run the same patterns.
#[test]
fn a_function_computes_with_null() {
    let operators = null::OPERATORS.iter();
    let sources = operators
        .map(|(body, _)| null::operator(body))
        .chain(null::CHOICES.iter().map(|body| null::choice(body)))
        .chain(null::PARSED.iter().map(|body| null::parsed(body)));
    for source in sources {
        let response = compile_in_process(&request(&source));
        let CompileResponse::Analyzed {
            executable: Some(executable),
            ..
        } = response
        else {
            panic!("{source}: {response:?}")
        };
        let (plan, _) = decode_hashed_executable(&executable.plan_bytes).unwrap();
        // No pattern here stores a `null`.
        let mut stored = plan.relations.values().flat_map(|row| row.fields.values());
        assert!(stored.all(|field| plan.types[field.ty.ty.0 as usize] == TypeDef::String));
    }
}

/// LANG-96. `undefined` in the type of a `Writable` field makes the stored field
/// optional, as `?` does. The type of a handle in a contract keeps it.
#[test]
fn undefined_in_a_writable_field_makes_the_stored_field_optional() {
    let page = |fields: &str, body: &str| {
        request(&format!(
            r#"import {{handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerUser,type Writable}} from "@commonfabric/pattern-language";
    type State = {{{fields}}};
    const go = handler<void,State>((_,s)=>{{ {body} }});
    export default pattern((s:PatternState<State>)=>({{go:go(s),[UI]:<p>text</p>}}));"#
        ))
    };
    for (field, body) in [
        ("x:Writable<number|undefined>", "s.x.set(undefined);"),
        (
            "x:PerUser<Writable<number|undefined>>",
            "s.x.set(undefined);",
        ),
        (
            "x?:Writable<number>",
            "const x=s.x; if(x!==undefined) x.set(5);",
        ),
        (
            "x?:Writable<number|undefined>",
            "const x=s.x; if(x!==undefined) x.set(5);",
        ),
    ] {
        let (_, plan) = accepted(&page(field, body));
        let stored = plan.relations.values().flat_map(|row| row.fields.values());
        let stored: Vec<_> = stored.map(|field| &field.ty).collect();
        let [ty] = stored[..] else {
            panic!("{field}: {stored:?}")
        };
        assert!(ty.optional, "{field}");
        assert_eq!(plan.types[ty.ty.0 as usize], TypeDef::Number, "{field}");
    }
    // The same for a field of a list item and of a record that is stored as a row.
    for list in [
        "type State = {rows:Default<{FIELD}[],[]>}",
        "interface Line {FIELD} type State = {rows:Default<Line[],[]>}",
        "interface Line {FIELD} type State = {rows?:Line}",
    ] {
        for (field, number) in [
            ("mark:Writable<number|undefined>", true),
            ("mark:PerUser<Writable<number|undefined>>", true),
            // The field has the type of a handle here, and that type keeps `undefined`.
            ("mark?:Writable<number>", false),
            ("mark?:Writable<number|undefined>", false),
            ("mark?:PerUser<Writable<number|undefined>>", false),
        ] {
            // Such a record takes its scope from the field that holds it.
            if list.contains("rows?:") && field.contains("PerUser") {
                continue;
            }
            let source = format!(
                r#"import {{pattern,UI,type Default,type PatternState,type PerUser,type Writable}} from "@commonfabric/pattern-language";
    {};
    export default pattern((s:PatternState<State>)=>({{[UI]:<p>text</p>}}));"#,
                list.replace("FIELD", field)
            );
            let (compiled, plan) = accepted(&request(&source));
            let lock = &compiled.updated_lock;
            let marks = lock.fields.iter().filter_map(|(row, fields)| {
                let mark = FieldId(*fields.active.get("mark")?);
                Some(&plan.relations.get(&RelationId(*row))?.fields[&mark].ty)
            });
            let marks: Vec<_> = marks.collect();
            let [ty] = marks[..] else {
                panic!("{field} in {list}: {marks:?}")
            };
            assert!(ty.optional, "{field} in {list}");
            let stored = &plan.types[ty.ty.0 as usize];
            if number {
                assert_eq!(*stored, TypeDef::Number, "{field} in {list}");
            }
            assert!(
                !matches!(stored, TypeDef::Optional { .. }),
                "{field} in {list}"
            );
        }
    }
    let other = "other:InstanceRef<{draft:Writable<number|undefined>}>";
    accepted(&page(other, "s.other.draft.set(undefined);"));
    let required = page("x:Writable<number>", "s.x.set(undefined);");
    refused(&required, "Type error");
    let defaulted = page("x:Writable<Default<number|undefined,5>>", "s.x.set(5);");
    let refused = refused(&defaulted, "PLAN-50");
    assert!(
        refused.message.contains("cannot also have defaults"),
        "{refused:?}"
    );
}

/// A chosen pattern gets such a field as a handle if its contract admits `undefined`.
#[test]
fn a_chosen_pattern_gets_a_writable_field_of_the_type_that_it_asks_for() {
    let source = |asked: &str, held: &str| {
        request(&format!(
            r#"import {{pattern,UI,type CurrentPrincipal,type PatternRef,type PatternState,type RequiresIntegrity,type Writable}} from "@commonfabric/pattern-language";
    type Editor = PatternRef<{{text:Writable<{asked}>}},{{title:string}}>;
    type Author = readonly [{{kind:"authored-by";subject:CurrentPrincipal}}];
    type State = {{editor:Editor;draft:{held};count:RequiresIntegrity<number,Author>}};
    export default pattern((s:PatternState<State>)=>({{[UI]:<div><s.editor text={{s.draft}}/></div>}}));"#
        ))
    };
    accepted(&source("string", "Writable<string>"));
    let (_, plan) = accepted(&source("string|undefined", "Writable<string|undefined>"));
    let stored = plan.relations.values().flat_map(|row| row.fields.values());
    let policy = stored
        .filter_map(|field| field.ty.requires_integrity)
        .next();
    assert!(policy.is_some());
    let changed = |change: &dyn Fn(&mut FieldType)| {
        let mut plan = plan.clone();
        let ExecutablePlan {
            relations, types, ..
        } = &mut plan;
        for relation in relations.values_mut() {
            for (id, field) in relation.fields.iter_mut() {
                if field.ty.optional && types[field.ty.ty.0 as usize] == TypeDef::String {
                    change(&mut field.ty);
                    let TypeDef::Row { fields } = &mut types[relation.row_type.0 as usize] else {
                        panic!("{relation:?}")
                    };
                    fields.insert(*id, field.ty.clone());
                }
            }
        }
        verify_plan(&plan).map(|_| ())
    };
    assert_eq!(changed(&|_| {}), Ok(()));
    let required = changed(&|field| field.optional = false);
    assert_eq!(required, Err(PlanRejection::InvalidBinding));
    let demanding = changed(&|field| field.requires_integrity = policy);
    assert_eq!(demanding, Err(PlanRejection::InvalidBinding));
}

#[test]
fn a_view_shows_no_text_for_null_also_in_a_list() {
    let source = |shown: &str| {
        request(&format!(
            r#"
import {{pattern,UI,type PatternState,type Default}} from '@commonfabric/pattern-language';
type State = {{ text: Default<string, ""> }};
const known = (text: string): string | null => text === "" ? null : text;
const nothing = (text: string): null | undefined => text === "" ? null : undefined;
export default pattern((s: PatternState<State>) => ({{ [UI]: <p>{{{shown}}}</p> }}));"#
        ))
    };
    for shown in [
        "known(s.text) ?? 'a' ? 'some' : 'none'",
        "known(s.text) === null ? 'none' : known(s.text) || ''",
        "nothing(s.text) === null ? 'none' : 'absent'",
        "[known(s.text)].map((x) => x === null ? '' : x)",
        "s.text === '' ? null : <b>some</b>",
        "known(s.text)",
        "nothing(s.text)",
        "[known(s.text)]",
        "[nothing(s.text), nothing(s.text)]",
        "null",
    ] {
        accepted(&source(shown));
    }
}

#[path = "fixtures/composites.rs"]
mod composites;

fn linked(req: &CompileRequest) -> (Box<CompiledPlan>, ExecutablePlan) {
    use commonfabric_core_ir::plan::*;
    use commonfabric_core_verify::{InstalledPlan, verify_plan_with_imports};
    let response = parity(req);
    let CompileResponse::Analyzed {
        executable: Some(a),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let mut library = vec![];
    for link in &a.links {
        let plan = decode_plan(&[link.plan_bytes.as_slice(), &link.debug_frame].concat()).unwrap();
        assert_eq!(plan.debug.unwrap().influences.len(), link.flows.len());
        assert!(!link.flows.is_empty());
        let imports = library.iter().collect::<Vec<_>>();
        let hash = PlanHash(link.plan_hash);
        assert_eq!(
            verify_plan_with_imports(&plan.executable, &imports)
                .unwrap()
                .hash(),
            hash
        );
        library
            .push(InstalledPlan::install_with_imports(&link.plan_bytes, hash, &imports).unwrap());
    }
    let plan = decode_plan(&a.with_debug()).unwrap();
    assert_eq!(plan.debug.unwrap().influences.len(), a.flows.len());
    let imports = library.iter().collect::<Vec<_>>();
    let verified = verify_plan_with_imports(&plan.executable, &imports).unwrap();
    assert_eq!(verified.hash().0, a.plan_hash);
    (a, plan.executable)
}

#[test]
fn unknown_child_input_produces_a_diagnostic() {
    let mut request = composites::home();
    let source = request.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("Summary({items:", "Summary({unknown:");
    assert!(
        matches!(compile_in_process(&request), CompileResponse::Rejected(errors) if !errors.is_empty())
    );
}

#[test]
fn home_links_calls_and_imported_row_slots_under_one_lock() {
    use commonfabric_core_ir::plan::*;
    let mut req = composites::home();
    let (a, plan) = linked(&req);
    assert_eq!(a.links.len(), 2);
    assert_eq!(plan.sub_plans.len(), 2);
    assert!(plan.sub_plans.values().any(|s| s.mode == SubPlanMode::Once));
    assert!(
        plan.sub_plans
            .values()
            .any(|s| matches!(s.mode, SubPlanMode::PerRow { .. }) && s.bindings.len() == 1)
    );
    req.lock = Some(a.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(linked(&req).0, a);
}

#[test]
fn fabrichat_links_the_thread_editor_separately_from_the_room() {
    let mut req = composites::fabrichat();
    let (a, plan) = linked(&req);
    assert_eq!(a.links.len(), 2);
    assert_eq!(plan.handlers.len(), 3);
    assert_eq!(plan.sub_plans.len(), 2);
    let editor = a
        .links
        .iter()
        .find(|l| l.root == "library.tsx#Thread")
        .unwrap();
    let (editor, _) = decode_hashed_executable(&editor.plan_bytes).unwrap();
    assert_eq!(editor.handlers.len(), 1);
    for p in [&plan, &editor] {
        assert!(
            p.relations
                .values()
                .any(|r| r.scope == Scope::PerUser && r.fields.values().all(|f| f.floor.is_some()))
        );
    }
    req.lock = Some(a.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(linked(&req).0, a);
}

/// A required scoped field needs a notice when its readers can lack a value.
#[test]
fn a_scoped_field_of_a_row_without_a_default_gets_a_notice() {
    let notices = |request: &CompileRequest| {
        let notices = accepted(request).0.diagnostics.into_iter();
        let notices = notices.filter(|d| d.rule == "DATA-23");
        notices.map(|d| d.message).collect::<Vec<_>>()
    };
    let source = |field: &str| {
        request(&format!(
            r#"
import {{pattern,type Default,type PatternState,type PerSession,type PerUser}} from '@commonfabric/pattern-language';
type Item={{title:string;{field}}};
export default pattern((s:PatternState<{{items:Default<Item[],[]>}}>)=>({{tags:s.items.map(i=>({{tag:i.tag}}))}}));
"#
        ))
    };
    for field in [
        "tag:string",
        "tag?:PerUser<string>",
        "tag:PerSession<string|undefined>",
        "tag:PerUser<Default<string,''>>",
    ] {
        assert!(notices(&source(field)).is_empty(), "{field}");
    }
    // An installation gives the state of an instance its values.
    let state = request(
        r#"
import {pattern,type PatternState,type PerUser} from '@commonfabric/pattern-language';
export default pattern((s:PatternState<{tag:PerUser<string>}>)=>({tag:s.tag}));
"#,
    );
    assert!(notices(&state).is_empty());
    for field in [
        "tag:PerUser<string>",
        "tag:PerSession<number|null>",
        "tag:PerUser<{x:number}>",
    ] {
        let notices = notices(&source(field));
        let [message] = notices.as_slice() else {
            panic!("{field}: {notices:?}")
        };
        assert!(
            message.contains("`tag` of the rows of `items`"),
            "{message}"
        );
    }
    // The provider of a wished list stores its rows.
    let wished = request(
        r#"
import {pattern,UI,isReady,type PatternState,type PerUser,type Wish} from '@commonfabric/pattern-language';
type Item={title:string;tag:PerUser<string>};
export default pattern((s:PatternState<{items:Wish<Item[],'space','items'>}>)=>({[UI]:isReady(s.items)?<ul>{s.items.map(i=><li>{i.tag}</li>)}</ul>:<p>none</p>}));
"#,
    );
    assert!(notices(&wished).is_empty());
}

/// A pattern whose handler `sort` has this body.
fn sorts(body: &str) -> CompileRequest {
    request(&format!(
        r#"
import {{handler,pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
const Scale=pattern((s:PatternState<{{by:number}}>)=>({{result:s.by*2}}));
type State={{ns:Default<number[],[]>;first:Default<number,0>}};
const sort=handler<void,State>((_,s)=>{{ {body} }});
export default pattern((s:PatternState<State>)=>({{sort:sort(s),first:s.first}}));
"#
    ))
}

/// Sorts by the result of a value library.
fn sorted_by(factor: &str) -> String {
    let scaled = format!("(b-a)*Scale({{by:{factor}}}).result");
    format!("s.first=s.ns.toSorted((a,b)=>{scaled}).at(0)??0;")
}

#[test]
fn several_places_in_a_handler_can_use_one_value_library() {
    let (one, plan) = linked(&sorts(&sorted_by("3")));
    let inputs = |plan: &ExecutablePlan| {
        let mut entries = plan.sub_plans.values();
        let entry = entries.next().unwrap();
        assert!(entries.next().is_none());
        entry.bindings.len()
    };
    assert_eq!(inputs(&plan), 1);
    for (second, bound) in [("3", 1), ("4", 0)] {
        let (two, plan) = linked(&sorts(&[sorted_by("3"), sorted_by(second)].concat()));
        assert_eq!(two.updated_lock, one.updated_lock);
        assert_eq!(inputs(&plan), bound, "{second}");
    }
}

/// Each call has its own code, and the plan has one entry for the library.
#[test]
fn a_function_with_a_value_library_can_be_called_again() {
    let function = format!("const first=()=>{{ {} }};", sorted_by("3"));
    let handler =
        ["first();", "first();first();"].map(|calls| linked(&sorts(&[&*function, calls].concat())));
    let by = "const by=(a:number,b:number)=>(b-a)*Scale({by:3}).result;";
    let shared = ["s.first=s.ns.toSorted(by).at(0)??0;"; 2];
    let comparator = [1, 2].map(|n| linked(&sorts(&[by, &shared[..n].concat()].concat())));
    let pattern = ["{one:first()}", "{one:first(),two:first()}"].map(|result| {
        linked(&request(&format!(
            r#"
import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
const Scale=pattern((s:PatternState<{{by:number}}>)=>({{result:s.by*2}}));
export default pattern((s:PatternState<{{by:Default<number,1>}}>)=>{{
    const first=()=>Scale({{by:s.by}}).result;
    return {result};
}});
"#
        )))
    });
    for [one, two] in [handler, comparator, pattern] {
        let [first, second] = [&one, &two].map(|(build, _)| {
            let sites = &build.updated_lock.derived_sites.active;
            let sites = sites.iter().filter(|(name, _)| name.contains("Scale"));
            sites.collect::<Vec<_>>()
        });
        assert!(!first.is_empty());
        assert_eq!(second, first);
        assert_eq!(two.1.sub_plans, one.1.sub_plans);
    }
}

/// The instance has neither a view nor a title. The part allows for that.
#[test]
fn a_part_takes_an_instance_that_only_gives_values() {
    let (app, plan) = linked(&request(
        r#"
import {pattern,UI,type InstanceRef,type JSX,type PatternState} from '@commonfabric/pattern-language';
const Scale=pattern((s:PatternState<{by:number}>)=>({result:s.by*2}));
const Shown=pattern((s:PatternState<{scale:InstanceRef<{result:number;[UI]?:JSX.Element}>}>)=>({[UI]:<p>{s.scale.result}</p>}));
export default pattern((s:PatternState<{}>)=>{
    const scale=Scale({by:3});
    return {[UI]:<Shown scale={scale}/>};
});
"#,
    ));
    assert_eq!(plan.sub_plans.len(), 2);
    assert!(!app.diagnostics.iter().any(|d| d.rule == "LANG-59"));
}

#[test]
fn an_instance_that_only_gives_values_goes_to_one_part() {
    let source = request(
        r#"
import {pattern,UI,type InstanceRef,type JSX,type PatternState} from '@commonfabric/pattern-language';
type Given={scale:InstanceRef<{result:number;[UI]?:JSX.Element}>};
const Scale=pattern((s:PatternState<{by:number}>)=>({result:s.by*2}));
const Shown=pattern((s:PatternState<Given>)=>({[UI]:<p>{s.scale.result}</p>}));
const Other=pattern((s:PatternState<Given>)=>({[UI]:<b>{s.scale.result}</b>}));
export default pattern((s:PatternState<{}>)=>{
    const scale=Scale({by:3});
    return {[UI]:<div><Shown scale={scale}/><Other scale={scale}/></div>};
});
"#,
    );
    refused_with(
        &source,
        "Create another instance for another part",
        "two parts",
    );
}

#[test]
fn a_value_library_is_refused_in_an_outside_function_and_in_another_library() {
    let function = "function other(by:number):number{ return Scale({by}).result; }";
    let library =
        "const Other=pattern((s:PatternState<{by:number}>)=>({result:Scale({by:s.by}).result+1}));";
    for (other, used) in [
        (function, "other(s.by)"),
        (library, "Other({by:s.by}).result"),
    ] {
        let source = request(&format!(
            r#"
import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
const Scale=pattern((s:PatternState<{{by:number}}>)=>({{result:s.by*2}}));
{other}
export default pattern((s:PatternState<{{by:Default<number,1>}}>)=>({{one:{used}}}));
"#
        ));
        refused_with(&source, "in a function declared there", used);
    }
}

#[test]
fn value_library_carries_caller_influences_into_outputs() {
    let mut req = request(
        r#"
import {pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
import {Twice} from './math';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
export const Total=pattern((s:PatternState<{n:number}>)=>{
    const value=Twice({n:s.n});
    return {total:value.result};
});
"#,
    );
    req.modules.insert(
        "math.ts".into(),
        r#"
import {pattern,type PatternState} from '@commonfabric/pattern-language';
export const Twice=pattern((s:PatternState<{n:number}>)=>({result:s.n*2}));
"#
        .into(),
    );
    let (app, plan) = linked(&req);
    assert_eq!(app.links.len(), 1);
    assert_eq!(plan.sub_plans.len(), 1);
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("{n:number}", "{n:Confidential<number,Team>}");
    private_output(&req, "n");
}

#[test]
fn nested_slots_reconcile_library_changes_atomically() {
    let mut req = request(
        r#"
import {UI,pattern,type PatternState} from '@commonfabric/pattern-language';
import * as Library from './library';
export const App=pattern((s:PatternState<{visible:boolean;title:string}>)=>({
  [UI]:s.visible ? <Library.Panel title={s.title}/> : <p>Hidden</p>
}));
"#,
    );
    req.modules.insert("library.tsx".into(),r#"
import {UI,pattern,type PatternState} from '@commonfabric/pattern-language';
export const Heading=pattern((s:PatternState<{title:string}>)=>({[UI]:<h2>{s.title}</h2>}));
export const Panel=pattern((s:PatternState<{title:string}>)=>({[UI]:<div><Heading title={s.title}/></div>}));
"#.into());
    let (before, plan) = linked(&req);
    assert_eq!(before.links.len(), 2);
    assert_eq!(before.links[0].root, "library.tsx#Heading");
    assert!(verify_plan(&plan).is_err());
    req.lock = Some(before.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    let source = req.modules.get_mut("library.tsx").unwrap();
    *source = source.replace("[UI]:<h2>", "title:s.title,[UI]:<h2>");
    refused(&req, "PLAN-11");
    req.lock_mode = LockMode::Update;
    let (after, changed) = linked(&req);
    assert_ne!(after.plan_hash, before.plan_hash);
    for (id, app) in plan.sub_plans {
        assert_eq!(changed.sub_plans[&id].site, app.site);
    }
    req.lock = Some(after.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(linked(&req).0, after);
}

#[test]
fn an_output_of_a_nested_child_carries_a_confidential_argument() {
    let req = request(
        r#"
import {UI,pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
export const Leaf=pattern((s:PatternState<{value:string}>)=>({copy:s.value,[UI]:<span>{s.value}</span>}));
export const Panel=pattern((s:PatternState<{title:string}>)=>({[UI]:<Leaf value={s.title}/>}));
export const App=pattern((s:PatternState<{secret:Confidential<string,Team>}>)=>({
    [UI]:<Panel title={s.secret}/>
}));
"#,
    );
    let flow = private_output(&req, "secret");
    assert_eq!(flow.sink, "output [UI]");
}

#[test]
fn duplicate_unnamed_child_sites_need_distinct_declarations() {
    let req = request(
        r#"
import {UI,pattern,type PatternState} from '@commonfabric/pattern-language';
export const Leaf=pattern((s:PatternState<{value:string}>)=>({[UI]:<span>{s.value}</span>}));
export const App=pattern((s:PatternState<{title:string}>)=>({
    [UI]:<div><Leaf value={s.title}/><Leaf value="other"/></div>
}));
"#,
    );
    refused(&req, "PLAN-12");
}

#[test]
fn child_handler_binds_the_parents_writable_field() {
    use commonfabric_core_ir::plan::*;
    let req = request(
        r#"
import {UI,pattern,handler,type PatternState} from '@commonfabric/pattern-language';
interface Counter {count:number}
const increment=handler<void,Counter>((_,s)=>{s.count=s.count+1;});
export const Button=pattern((s:PatternState<Counter>)=>({
    [UI]:<button onClick={increment(s)}>{s.count}</button>
}));
export const App=pattern((s:PatternState<Counter>)=>({[UI]:<Button count={s.count}/>}));
"#,
    );
    let (app, plan) = linked(&req);
    let child = decode_hashed_executable(&app.links[0].plan_bytes)
        .unwrap()
        .0;
    let state = child
        .handlers
        .values()
        .next()
        .unwrap()
        .state
        .values()
        .next()
        .unwrap();
    let TemplateNode::Application { bindings, .. } = &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    assert_eq!(
        bindings[state],
        Binding::Input {
            input: InputId(app.updated_lock.exports.active["state:entry#App.count"])
        }
    );
}

/// The page alone may write its title. Its child reads the title in the view and
/// in a handler, and writes it only through a verb of the page.
#[test]
fn a_child_reads_a_field_that_only_its_page_writes() {
    let source = |policy: &str, body: &str| {
        request(
            &r#"
import {UI,pattern,handler,type Default,type PatternState,type PerSession,type Verb,type WriteAuthorizedBy} from '@commonfabric/pattern-language';
interface Row {name:WriteAuthorizedBy<string,typeof add>}
interface Plain {name:string}
interface State {title:POLICY; rows:Default<Row[],[]>; list:WriteAuthorizedBy<Default<Plain[],[]>,typeof add>}
const add=handler<void,State>((_,s)=>{s.title="Pear";s.rows.push({name:"Pear"});s.list.push({name:"Pear"});});
interface Part {text:string; rows:Row[]; list:Plain[]; save:Verb<void>; presses:PerSession<Default<number,0>>}
const use=handler<void,Part>((_,s)=>{BODY});
const Memo=pattern((s:PatternState<Part>)=>({
    [UI]:<button onClick={use(s)}>{s.text} {s.rows.length} {s.list.length} {s.presses}</button>
}));
export const App=pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<div><Memo text={s.title} rows={s.rows} list={s.list} save={add(s)}/></div>
}));
"#
            .replace("POLICY", policy)
            .replace("BODY", body),
        )
    };
    let one = r#"WriteAuthorizedBy<Default<string,"">,typeof add>"#;
    let several = r#"WriteAuthorizedBy<Default<string,"">,readonly [typeof add]>"#;
    for policy in [one, several] {
        linked(&source(policy, r#"if(s.text==="Pear") s.presses+=1;"#));
        linked(&source(policy, r#"if(s.text==="") s.save();"#));
        // The list says who adds and removes its rows, and not who changes a field.
        linked(&source(
            policy,
            r#"for(const row of s.list) row.name="Plum";"#,
        ));
        for (body, field) in [
            (r#"s.text="Plum";"#, "text"),
            (r#"for(const row of s.rows) row.name="Plum";"#, "name"),
            (r#"s.list.push({name:"Plum"});"#, "list"),
        ] {
            let request = source(policy, body);
            let message = format!("`use` may not write `{field}`. Only `add` may write");
            refused_with(&request, &message, body);
        }
    }
}

#[test]
fn a_child_writes_only_the_title_that_the_page_allows() {
    let page = |field: &str| {
        request(&r#"
import {handler,pattern,UI,type Default,type PatternState,type WriteAuthorizedBy} from '@commonfabric/pattern-language';
type State = {title:WriteAuthorizedBy<Default<string,"">,typeof save>;draft:Default<string,"">};
const save = handler<void,State>((_,s)=>{s.title=s.draft;});
type Part = {title:string};
const write = handler<void,Part>((_,s)=>{s.title="part";});
const Editor = pattern((s:PatternState<Part>)=>({[UI]:<button onClick={write(s)}>Write</button>}));
export const Page = pattern((s:PatternState<State>)=>({
    save:save(s), [UI]:<Editor title={s.FIELD}/>
}));
"#.replace("FIELD", field))
    };
    linked(&page("draft"));
    refused_with(
        &page("title"),
        "`write` may not write `title`. Only `save` may write",
        "the saved title",
    );
}

#[test]
fn child_handler_omits_a_field_it_does_not_use() {
    use commonfabric_core_ir::plan::{Binding, InputId, TemplateNode};
    let (app, plan) = linked(&request(
        r#"
        import {UI,pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
        interface Counter {count:Default<number,0>; other:Default<number,1>}
        const increment=handler<void,Counter>((_,s)=>{s.count+=1;});
        export const Button=pattern((s:PatternState<Counter>)=>({
            [UI]:<button onClick={increment(s)}>{s.count}</button>
        }));
        export const App=pattern((s:PatternState<Counter>)=>({[UI]:<Button count={s.count} other={s.other}/>}));
    "#,
    ));
    let child = child_plan(&app, "Button");
    let TemplateNode::Application { bindings, .. } = &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    let handler = child.handlers.values().next().unwrap();
    let state =
        |name: &str| InputId(app.updated_lock.exports.active[&format!("state:entry#{name}.other")]);
    assert!(!handler.state.values().any(|&id| id == state("Button")));
    assert_eq!(handler.state.len(), 1);
    // The parent's binding belongs to the child and not to the handler.
    assert_eq!(
        bindings[&state("Button")],
        Binding::Input {
            input: state("App")
        }
    );
}

#[test]
fn child_verb_accepts_an_absent_or_supplied_note_and_checks_each_field() {
    let source = r#"
        import {UI,pattern,handler,type PatternState,type Verb} from '@commonfabric/pattern-language';
        type Change = { stepId:string; status:"open"|"done"; note?:string };
        type State = { message:string };
        const change = handler<Change,State>(({note},s)=>{s.message=note??"none";});
        export const Controls = pattern((s:PatternState<{set:Verb<Change>;draft?:string}>)=>({
            [UI]:<div>
                <button onClick={()=>s.set({stepId:"s1",status:"open"})}>Open</button>
                <button onClick={()=>s.set({stepId:"s2",status:"done",note:s.draft})}>Done</button>
            </div>
        }));
        export const App = pattern((s:PatternState<State>)=>({
            [UI]:<Controls set={change(s)} draft={s.message}/>
        }));
    "#;
    linked(&request(source));
    for invalid in [
        source.replace(r#"stepId:"s1","#, ""),
        source.replace("note:s.draft", "note:42"),
    ] {
        refused(&request(&invalid), "Type error");
    }
}

#[test]
fn member_verb_accepts_the_same_optional_arguments_from_ui_and_handler() {
    accepted(&request(
        r#"
        import {UI,pattern,handler,type PatternState,type InstanceRef,type Verb} from '@commonfabric/pattern-language';
        type Board = {set:Verb<{id:string;note?:string}>};
        type State = {board:InstanceRef<Board>; draft?:string};
        const send = handler<void,State>((_,s)=>{s.board.set({id:"a",note:s.draft});});
        export const App = pattern((s:PatternState<State>)=>({
            send:send(s),
            [UI]:<button onClick={()=>s.board.set({id:"a"})}>Clear</button>
        }));
    "#,
    ));
}

#[test]
fn a_part_calls_a_verb_with_no_data_or_with_one_value() {
    let source = |props: &str, body: &str| {
        format!(
            r#"import {{UI,pattern,handler,type Default,type PatternState,type Verb}} from '@commonfabric/pattern-language';
type State = {{ n:Default<number,0>; label:Default<string,""> }};
type Props = {{ next:Verb<void>; name:Verb<string>; note:Verb<{{text:string}}>; typed:Verb<{{detail:{{value:string}}}}> }};
const next = handler<void,State>((_,s)=>{{s.n=s.n+1;}});
const name = handler<string,State>((text,s)=>{{s.label=text;}});
const typed = handler<{{detail:{{value:string}}}},State>(({{detail}},s)=>{{s.label=detail.value;}});
const note = handler<{{text:string}},State>(({{text}},s)=>{{s.label=text;}});
export const Part = pattern((s:PatternState<Props>)=>({{[UI]:
  {body}
}}));
export const App = pattern((s:PatternState<State>)=>({{[UI]:<Part {props}/>}}));"#
        )
    };
    let props = "next={next(s)} name={name(s)} note={note(s)} typed={typed(s)}";
    let button = |event: &str| source(props, &format!("<button onClick={{{event}}}>Go</button>"));
    for event in [
        "s.next",
        "()=>s.next()",
        "(at)=>s.next()",
        r#"()=>s.name("Ada")"#,
        r#"()=>s.note({text:"Ada"})"#,
    ] {
        linked(&request(&button(event)));
    }
    // Each refusal names the event of the button, or a place in it.
    for (event, rule) in [
        ("s.name", "Type error"),
        ("s.note", "Type error"),
        ("()=>{s.next();}", "PLAN-61"),
        ("(at)=>s.name(at.x)", "Type error"),
        ("(at)=>s.name(at.y)", "Type error"),
        ("()=>s.name(1)", "Type error"),
        ("()=>s.next(1)", "Type error"),
    ] {
        let error = refused(&request(&button(event)), rule);
        assert_eq!(error.line, 9, "{event}: {error:?}");
        assert!(error.column >= 19, "{event}: {error:?}");
    }
    let input = "<cf-input oncf-input={s.typed}/>";
    linked(&request(&source(props, input)));
}

#[test]
fn child_verb_captures_only_the_compacted_handler_arguments() {
    use commonfabric_core_ir::plan::{Binding, InputId, ParameterId, TemplateNode};
    let (app, plan) = linked(&request(
        r#"
        import {UI,pattern,handler,type PatternState,type Default,type Verb} from '@commonfabric/pattern-language';
        interface Counter {a:Default<number,1>; count:Default<number,0>}
        const increment=handler<{n:number},Counter>(({n},s)=>{if (s.count===0) s.count=n;});
        export const Button=pattern((s:PatternState<{add:Verb<{n:number}>}>)=>({
            [UI]:<button onClick={()=>s.add({n:1})}>Add</button>
        }));
        export const App=pattern((s:PatternState<Counter>)=>({[UI]:<Button add={increment(s)}/>}));
    "#,
    ));
    let TemplateNode::Application { bindings, .. } = &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    let input = InputId(app.updated_lock.exports.active["input:entry#Button.add"]);
    let Binding::Verb { handler, state } = &bindings[&input] else {
        panic!()
    };
    let count = InputId(app.updated_lock.exports.active["state:entry#App.count"]);
    assert_eq!(
        plan.handlers[handler].state,
        [(ParameterId(1), count)].into()
    );
    assert_eq!(
        *state,
        [(ParameterId(1), Binding::Input { input: count })].into()
    );
}

/// XSPACE-56. No member is an input of a handler, so one that the handler does
/// not get to cannot refuse its event.
#[test]
fn a_handler_reads_the_members_of_an_instance_when_it_runs() {
    use commonfabric_core_ir::plan::{LibraryOpId, Operation};
    use std::collections::BTreeSet;
    let (app, plan) = linked(&request(
        r#"
        import {pattern,handler,isSyncing,isUnavailable,UI,type Default,type InstanceRef,type JSX,
            type PatternState} from '@commonfabric/pattern-language';
        type Board={note:string;count:number;[UI]:JSX.Element};
        type State={board:InstanceRef<Board>;other:InstanceRef<Board>;total:Default<number,0>;kept:Default<{board:InstanceRef<Board>}[],[]>};
        function record(s:PatternState<State>,extra:number):void { s.total=s.board.count+extra; }
        function size(board:InstanceRef<Board>):number { return board.count; }
        function hidden(board:InstanceRef<Board>):boolean { return isUnavailable(board.count); }
        function closed(board:InstanceRef<Board>):boolean { return hidden(board); }
        const touch=handler<{},State>((_,s)=>{s.total+=1;});
        const keep=handler<{},State>((_,s)=>{s.kept.push({board:s.board});});
        const copy=handler<{},State>((_,s)=>{if(s.total===0) s.total=s.board.count;});
        const add=handler<{extra:number},State>(({extra},s)=>{record(s,extra);});
        const both=handler<{},State>((_,s)=>{s.total=s.board.count+s.board.note.length;});
        const helped=handler<{},State>((_,s)=>{s.total=size(s.board);});
        const ask=handler<{},State>((_,s)=>{if(s.total===0&&isUnavailable(s.board.note)) s.total=1;});
        const waits=handler<{},State>((_,s)=>{if(!isSyncing(s.board.note)) s.total=1;});
        const asked=handler<{},State>((_,s)=>{if(closed(s.board)) s.total=1;});
        const filtered=handler<{},State>((_,s)=>{s.total=s.kept.filter(row=>row.board===s.board&&hidden(s.board)).length;});
        const each=handler<{},State>((_,s)=>{for(const row of s.kept) if(isUnavailable(row.board.count)) s.total=1;});
        const seen=handler<{},State>((_,s)=>{if(!isUnavailable(s.board[UI])) s.total=1;});
        const second=handler<{},State>((_,s)=>{const {other}=s; if(hidden(other)) s.total=1;});
        const either=handler<{},State>((_,s)=>{const chosen=s.total===0?s.board:s.other; if(isUnavailable(chosen.note)) s.total=1;});
        export const App=pattern((s:PatternState<State>)=>({
            touch:touch(s), keep:keep(s), copy:copy(s), add:add(s), both:both(s),
            helped:helped(s), ask:ask(s), waits:waits(s), asked:asked(s), filtered:filtered(s), each:each(s), seen:seen(s),
            second:second(s), either:either(s)
        }));
    "#,
    ));
    let mut inputs = app.updated_lock.exports.active.iter();
    assert!(inputs.any(|(name, _)| name == "member:entry#App.board.count"));
    for (verb, expected) in [
        ("touch", vec![]),
        ("keep", vec![]),
        ("copy", vec!["count"]),
        ("add", vec!["count"]),
        ("both", vec!["count", "note"]),
        ("helped", vec!["count"]),
        // A question about a member does not read it.
        ("ask", vec![]),
        ("waits", vec![]),
        ("asked", vec![]),
        ("filtered", vec![]),
        ("second", vec![]),
        ("either", vec![]),
        ("each", vec![]),
        ("seen", vec![]),
    ] {
        let mut verbs = plan.interface.verbs.values();
        let export = verbs.find(|v| v.name.current == verb.into()).unwrap();
        let handler = &plan.handlers[&export.handler];
        for (name, &input) in &app.updated_lock.exports.active {
            let taken = handler.state.values().any(|id| id.0 == input);
            assert!(!taken || !name.starts_with("member:"), "{verb} {name}");
        }
        let mut read = BTreeSet::new();
        let mut pending = vec![handler.function];
        while let Some(id) = pending.pop() {
            let function = &plan.functions[id.0 as usize];
            pending.extend(&function.calls);
            function.body.operations(&mut |op| {
                if let Operation::Library { op, .. } = op
                    && let Some((LibraryOpId::MEMBER_VALUE, ty, field)) = op.member_parts()
                    && let TypeDef::Reference {
                        kind: RefKind::Instance { interface },
                    } = plan.types[ty.0 as usize]
                {
                    let output = &plan.interface.requires[&interface].outputs[&field];
                    read.insert(String::from_utf16(&output.name.current.to_utf16()).unwrap());
                }
            });
        }
        assert!(read.iter().eq(&expected), "{verb}: {read:?}");
    }
}

#[test]
fn two_named_slots_keep_their_ids_when_reordered() {
    let mut req = request(
        r#"
import {UI,pattern,type PatternState} from '@commonfabric/pattern-language';
export const Leaf=pattern((s:PatternState<{text:string}>)=>({[UI]:<span>{s.text}</span>}));
export const App=pattern((s:PatternState<{a:string;b:string}>)=>{
    const first=Leaf({text:s.a});
    const second=Leaf({text:s.b});
    return {[UI]:<div>{first[UI]}{second[UI]}</div>};
});
"#,
    );
    let (before, plan) = linked(&req);
    assert_eq!(plan.sub_plans.len(), 2);
    assert_eq!(before.links.len(), 1);
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("{first[UI]}{second[UI]}", "{second[UI]}{first[UI]}");
    req.lock = Some(before.updated_lock);
    req.lock_mode = LockMode::Check;
    let (_, changed) = linked(&req);
    assert_eq!(plan.sub_plans, changed.sub_plans);
}

#[test]
fn mixed_list_links_both_renderers_and_checks_item_edits() {
    let mut req = composites::mixed_list();
    let (a, plan) = linked(&req);
    assert_eq!(a.links.len(), 2);
    assert_eq!(plan.sub_plans.len(), 2);
    assert!(plan.sub_plans.values().all(|slot| matches!(
        slot.mode,
        commonfabric_core_ir::plan::SubPlanMode::PerRow { .. }
    )));
    let edit = a.flows.iter().find(|v| v.sink == "write to seen").unwrap();
    assert_eq!(edit.decision, flow::Decision::DecidedAtRunTime);
    assert!(edit.value.iter().any(|i| i.read == "seen"));
    assert!(!edit.destination.is_empty());
    req.lock = Some(a.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(linked(&req).0, a);
}

#[test]
fn mixed_board_shares_the_card_renderer_across_ordered_columns() {
    let mut req = composites::mixed_board();
    let (a, plan) = linked(&req);
    assert_eq!(a.links.len(), 1);
    assert_eq!(plan.sub_plans.len(), 3);
    assert!(plan.sub_plans.values().all(|slot| matches!(
        slot.mode,
        commonfabric_core_ir::plan::SubPlanMode::PerRow { .. }
    )));
    let edit = a
        .flows
        .iter()
        .find(|v| v.sink == "write to status")
        .unwrap();
    assert_eq!(edit.decision, flow::Decision::DecidedAtRunTime);
    assert!(edit.value.iter().any(|i| i.read == "status"));
    assert!(!edit.destination.is_empty());
    req.lock = Some(a.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(linked(&req).0, a);
}

#[test]
fn certification_requires_an_exact_policy_and_preserves_its_identity() {
    let mut req = composites::mixed_list();
    let (a, _) = linked(&req);
    let source = req.modules["library.tsx"].clone();
    let change = |id: &str| source.replace("title-review", id);
    req.modules
        .insert("library.tsx".into(), change("different-review"));
    let (b, _) = linked(&req);
    assert_ne!(a.plan_hash, b.plan_hash);
    for malformed in [
        change(""),
        source.replace("policy:\"title-review\"", "policy:string"),
        source.replace("policy:", "extra:true;policy:"),
    ] {
        req.modules.insert("library.tsx".into(), malformed);
        refused(&req, "PLAN-50");
    }
}

#[test]
fn identity_probes_preserve_additional_predicates() {
    use commonfabric_core_ir::plan::TypeDef;
    let src = r#"
        import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Item {name:string}
        interface State {items:Item[]; present:boolean}
        const check=handler<{target:Item},State>(({target},s)=>{
            const hit=s.items.find(item=>target===item);
            s.present=hit!==undefined;
        });
        export const List=pattern((s:PatternState<State>)=>({check:check(s),present:s.present}));
    "#;
    for (predicate, point) in [
        ("target===item", true),
        ("target===item && item.name==='open'", false),
    ] {
        let (_, plan) = accepted(&request(&src.replace("target===item", predicate)));
        let mut instructions = plan.functions.iter().flat_map(|f| &f.body.instructions);
        assert_eq!(
            instructions
                .clone()
                .any(|i| matches!(i.operation, Operation::RowScan { .. })),
            !point
        );
        assert_eq!(
            instructions.any(|i| matches!(i.operation, Operation::RowResolve { .. })
                && matches!(
                    plan.types[i.result.unwrap().0 as usize],
                    TypeDef::Optional { .. }
                )),
            point
        );
    }
}

#[test]
fn a_reference_that_a_test_found_present_is_looked_up_by_itself() {
    let src = r#"
        import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Item {name:string}
        interface State {items:Item[]; chosen?:Item; present:boolean}
        const check=handler<{reset:boolean; other?:Item},State>(({reset,other},s)=>{
            const chosen=s.chosen;
            s.present=CALL;
            if(reset) s.chosen=undefined;
        });
        export const List=pattern((s:PatternState<State>)=>({check:check(s),present:s.present}));
    "#;
    for (call, point) in [
        ("chosen!==undefined && s.items.includes(chosen)", true),
        ("chosen===undefined || !s.items.includes(chosen)", true),
        (
            "chosen!==undefined && s.items.some(item=>item===chosen)",
            true,
        ),
        (
            "chosen!==undefined && s.items.find(item=>item===chosen)!==undefined",
            true,
        ),
        (
            "chosen!==undefined && s.items.findLast(item=>item===chosen)!==undefined",
            true,
        ),
        ("other!==undefined && s.items.includes(other)", true),
        // The value can be absent, so no row has to be looked up.
        ("s.items.some(item=>item===chosen)", false),
        ("s.items.some(item=>item===other)", false),
        // A field of the state is no local value.
        ("s.chosen!==undefined && s.items.includes(s.chosen)", false),
    ] {
        let (_, plan) = accepted(&request(&src.replace("CALL", call)));
        // A test and its value lie in blocks of their own.
        let code = format!("{:?}", plan.functions);
        assert_eq!(code.contains("RowResolve"), point, "{call}");
        assert_eq!(code.contains("RowScan"), !point, "{call}");
    }
}

/// A wished list holds records and no rows, so a handler cannot look in one for
/// a row that it was sent.
#[test]
fn an_optional_reference_is_not_looked_up_in_a_wished_list() {
    let src = r#"
        import {handler, pattern, type PatternState, type Wish} from '@commonfabric/pattern-language';
        interface Item {name:string}
        interface State {wished:Wish<Item[],"space","items">; present:boolean}
        const check=handler<{other?:Item},State>(({other},s)=>{
            s.present=other!==undefined && CALL;
        });
        export const List=pattern((s:PatternState<State>)=>({check:check(s),present:s.present}));
    "#;
    for call in [
        "s.wished.includes(other)",
        "s.wished.some(item=>item===other)",
        "s.wished.find(item=>item===other)!==undefined",
        "s.wished.findLast(item=>item===other)!==undefined",
    ] {
        let message = "use a numeric or boolean comparison";
        refused_with(&request(&src.replace("CALL", call)), message, call);
    }
}

#[test]
fn a_guarded_selection_cannot_narrow_a_second_use_of_the_collection() {
    use commonfabric_core_ir::plan::Operator;
    let src = r#"
        import {pattern, type PatternState} from '@commonfabric/pattern-language';
        interface Item {code:number}
        interface State {items:Item[]; current?:number}
        export const Catalog=pattern((s:PatternState<State>)=>{
            const {items,current}=s;
            const chosen=current===undefined ? undefined : items.find(item=>item.code===current);
            return {chosen, summary:{chosen,count:items.length}};
        });
    "#;
    let (_, plan) = accepted(&request(src));
    for (id, output) in &plan.interface.outputs {
        let q = &plan.queries[&plan.views[id].query];
        let narrowed = q.nodes.iter().any(|n| {
            matches!(
                n.operator,
                Operator::Project {
                    filter: true,
                    first: true,
                    ..
                }
            )
        });
        assert_eq!(narrowed, output.name.current == "chosen".into());
    }
}

#[test]
fn independent_initial_saves_replay_only_the_supplied_lineage() {
    let mut req = request(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Label=pattern((s:PatternState<{name:string}>)=>({name:s.name}));
    "#,
    );
    let legacy = req.encode().unwrap();
    assert_eq!(CompileRequest::decode(&legacy).unwrap(), req);
    let mut hashes = vec![];
    for seed in [0x17, 0xb2] {
        req.lock_mode = LockMode::InitWithLineage([seed; 32]);
        let decoded = CompileRequest::decode(&req.encode().unwrap()).unwrap();
        assert_eq!(decoded, req);
        let (a, plan) = accepted(&decoded);
        assert_eq!(plan.header.lineage.0, [seed; 32]);
        assert_eq!(a.updated_lock.lineage, format!("{seed:02x}").repeat(32));
        let CompileResponse::Analyzed {
            lineage,
            executable: Some(again),
            ..
        } = compile_in_process(&req)
        else {
            panic!()
        };
        assert_eq!(lineage, a.updated_lock.lineage);
        assert_eq!(again, a);
        hashes.push(a.plan_hash);
        req.lock = Some(a.updated_lock.clone());
        refused(&req, "PLAN-11");
        for mode in [LockMode::Check, LockMode::Update] {
            req.lock_mode = mode;
            let (replay, _) = accepted(&req);
            assert_eq!(replay.plan_bytes, a.plan_bytes);
            assert_eq!(replay.updated_lock, a.updated_lock);
        }
        req.lock = None;
    }
    assert_ne!(hashes[0], hashes[1]);
}

#[test]
fn jsx_entities_decode_once_in_text_and_quoted_attributes() {
    use commonfabric_core_ir::plan::{Attribute, Constant, Literal, TemplateNode, Text};
    let (_, plan) = accepted(&request(
        r#"
        import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        export const Copy=pattern((s:PatternState<{x:string}>)=>({
            [UI]:<div title="&quot;Tom &amp; Jerry&apos;s&#33; &amp;amp;">Tom &amp; Jerry &lt;3 &gt; &#65;&#x1F600; &amp;lt; &unknown;{"&amp;"}</div>
        }));
    "#,
    ));
    let TemplateNode::Element {
        attributes,
        children,
        ..
    } = &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    assert!(
        matches!(&children[0],TemplateNode::Text{value} if value == &Text::from("Tom & Jerry <3 > A😀 &lt; &unknown;"))
    );
    let Attribute::Constant { value } = attributes[&Text::from("title")] else {
        panic!()
    };
    assert!(
        matches!(&plan.constants[value.0 as usize],Constant::Value{value:Literal::String{value},..} if value == &Text::from("\"Tom & Jerry's! &amp;"))
    );
    assert!(plan.constants.iter().any(|c|matches!(c,Constant::Value{value:Literal::String{value},..} if value == &Text::from("&amp;"))));
}

#[path = "fixtures/vectors.rs"]
mod vectors;

#[test]
fn vector_windows_declare_a_metric_and_a_locked_index_per_call_site() {
    use commonfabric_core_ir::plan::*;
    let mut req = request(vectors::SOURCE);
    let (a, p) = accepted(&req);
    let relation = RelationId(a.updated_lock.relations.active["entry#Results.items"]);
    let key = FieldId(a.updated_lock.fields[&relation.0].active["x"]);
    let rel = &p.relations[&relation];
    assert_eq!(
        p.types[rel.fields[&key].ty.ty.0 as usize],
        TypeDef::Vector {
            source: VectorSource::Numbers
        }
    );
    assert_eq!(rel.indexes.len(), 4);
    let mut indexes = std::collections::BTreeSet::new();
    for q in p.queries.values() {
        let [scan, nearest, window, project, ..] = &q.nodes[..] else {
            continue;
        };
        assert_eq!(scan.operator, Operator::Scan { relation });
        let Operator::Nearest {
            index, ref from, ..
        } = nearest.operator
        else {
            panic!()
        };
        assert_eq!(from.node, NodeId(0));
        assert!(indexes.insert(index));
        let IndexDef::Vector {
            key: column,
            ref metric,
            site,
            ..
        } = rel.indexes[&index]
        else {
            panic!()
        };
        assert_eq!(column, key);
        let path = a
            .updated_lock
            .derived_sites
            .active
            .iter()
            .find(|(_, id)| **id == index.0)
            .unwrap()
            .0;
        assert_eq!(a.updated_lock.site_id(path).unwrap(), site);
        assert!(
            matches!(&window.operator, Operator::Window{from,spec} if from.node==NodeId(1) && spec.anchor==WindowAnchor::Slice)
        );
        let Operator::Project {
            function, ref from, ..
        } = project.operator
        else {
            panic!()
        };
        assert_eq!(from.node, NodeId(2));
        assert!(
            p.functions[function.0 as usize]
                .body
                .instructions
                .iter()
                .any(|i| matches!(&i.operation,Operation::Distance{metric:m,..} if m==metric))
        );
    }
    assert_eq!(indexes.len(), 4);
    let mut ops = p.functions.iter().flat_map(|f| &f.body.instructions);
    assert!(
        ops.clone()
            .any(|i| matches!(i.operation, Operation::ToVector { .. }))
    );
    assert!(!ops.any(|i| matches!(
        i.operation,
        Operation::SearchRanks { .. } | Operation::RowScan { .. } | Operation::ArraySlice { .. }
    )));
    req.lock = Some(a.updated_lock);
    req.lock_mode = LockMode::Check;
    assert_eq!(accepted(&req).0.plan_bytes, a.plan_bytes);
}

#[test]
fn scalar_array_calls_keep_all_operands_at_the_library_boundary() {
    use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
    let (_, plan) = accepted(&request(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Calls = pattern((s:PatternState<{n:number}>)=>({
            at:[1,2].at(-1), includes:[1,2].includes(1,s.n), nan:[0/0].includes(0/0)
        }));
    "#,
    ));
    let calls = plan
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .filter_map(|i| match &i.operation {
            Operation::Library { op, arguments, .. } => Some((op.0, arguments.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(calls.contains(&(Op::ArrayAt as u32, 2)));
    assert!(calls.contains(&(Op::ArrayIncludes as u32, 3)));
    assert!(calls.contains(&(Op::ArrayIncludes as u32, 2)));
}

#[test]
fn lone_surrogates_and_replacement_characters_have_distinct_plan_constants() {
    use commonfabric_core_ir::plan::{Constant, Literal};
    let (_, plan) = accepted(&request(
        r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Units = pattern((s:PatternState<{n:number}>)=>({
            template:`\uD803`, surrogate:'\uD800', replacement:'\uFFFD', mixed:'\uD800�\uDC00'
        }));
    "#,
    ));
    let units = plan
        .constants
        .iter()
        .filter_map(|c| match c {
            Constant::Value {
                value: Literal::String { value },
                ..
            } => Some(value.to_utf16()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for expected in [
        vec![0xd803],
        vec![0xd800],
        vec![0xfffd],
        vec![0xd800, 0xfffd, 0xdc00],
    ] {
        assert!(units.contains(&expected));
    }
}

#[test]
fn lexical_limits_ignore_css_but_bound_substitutions_and_code() {
    let css = "color:red;".repeat(3100);
    for text in [
        format!("'{css}'"),
        format!("\"{css}\""),
        format!("`{css}${{s.value}}`"),
        format!("/*{css}*/ 'color:red'"),
        format!("//{css}\n'color:red'"),
    ] {
        accepted(&request(&format!(
            r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{{value:string}}>)=>({{[UI]:<div style={{{text}}}/>}}));"#
        )));
    }
    refused(
        &request(&format!("const p=`{css}${{{}true}}`;", "!".repeat(150))),
        "D16",
    );
    refused(&request(&"const x=0;".repeat(2050)), "D16");
    for prefix in [
        "const f=<T extends {}>(x:T)=>x;",
        "const p=<p>don't</p>;",
        r#"const p=/['"]/;"#,
    ] {
        refused(
            &request(&format!("{prefix}const x={}true;", "!".repeat(150))),
            "D16",
        );
    }
}

#[test]
fn scalar_library_methods_emit_profile_operations() {
    let (_, plan) = accepted(&request(
        r#"import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
    export const App=pattern((s:PatternState<{n:number;text:string}>)=>{
        const n=s.n;
        const t=s.text;
        return {[UI]:<p>{Math.floor(n)}{Math.ceil(n)}{Math.round(n)}{Math.abs(n)}{Math.trunc(n)}{Math.min(n,2)}{Math.max(n,0)}{n.toString()}{String(n)}{t.repeat(n)}{t.padStart(4,"0")}{t.padEnd(4,".")}{t.lastIndexOf(".")}{t.trim()}{t.replace("a","b")}{t.replace(/\s+/g," ")}</p>};
    });"#,
    ));
    use commonfabric_core_oplib::profile::BootstrapLibraryOp::*;
    let ops = plan
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .filter_map(|i| {
            if let Operation::Library { op, .. } = i.operation {
                Some(op.0)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for op in [
        MathFloor,
        MathCeil,
        MathRound,
        MathAbs,
        MathTrunc,
        MathMin,
        MathMax,
        NumberToString,
        StringRepeat,
        StringPadStart,
        StringPadEnd,
        StringLastIndexOf,
        StringTrim,
        StringReplace,
        RegExpReplace,
    ] {
        assert!(ops.contains(&(op as u32)));
    }
    assert_eq!(
        ops.iter()
            .filter(|op| **op == NumberToString as u32)
            .count(),
        2
    );
}

#[test]
fn jsx_styles_and_registered_elements_use_typed_sinks() {
    use commonfabric_core_ir::plan::{Constant, Literal, SinkClass};
    let (_, plan) = accepted(&request(
        r#"import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
    export const App=pattern((s:PatternState<{css:string;n:number}>)=>{
    const badge={borderColor:s.css,opacity:s.n};
    return {[UI]:
    <cf-theme><cf-screen><cf-card style={s.css}><cf-badge style={{backgroundColor:"red",opacity:1}}/>
    <cf-avatar style={badge}/><cf-profile-badge/><cf-code-editor language="ts"/><cf-cell-link/><cf-submit-input/><cf-markdown content={s.css}/>
    <time dateTime="2026-01-01"/><progress value={s.n} max={100}/><a href="https://example.org/">Site</a>
    <svg viewBox="0 0 10 10"><g><path d="M0 0"/><circle r="2"/><rect width="2"/><line x1="1"/></g></svg>
    <div style={{fontSize:`${s.n}px`,color:s.css}}/></cf-card></cf-screen></cf-theme>}});"#,
    ));
    assert_eq!(
        plan.templates
            .values()
            .flat_map(|t| t.holes.values())
            .filter(|h| h.sink == SinkClass::Style)
            .count(),
        3
    );
    assert!(plan.constants.iter().any(|c|matches!(c,Constant::Value{value:Literal::String{value},..} if value.index_key()==b"background-color:red;opacity:1;")));
}

#[test]
fn svg_attributes_take_checked_literals() {
    use commonfabric_core_ir::plan::{Constant, Literal};
    let line = |attributes: &str| {
        request(&format!(
            r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{{n:number}}>)=>({{[UI]:<svg><line {attributes}/></svg>}}));"#,
        ))
    };
    let (_, plan) = accepted(&line(
        r#"x1={6} y1={-1.5} x2={1e-7} y2={"50%"} strokeWidth={0.25}"#,
    ));
    for text in ["6", "-1.5", "1e-7", "50%", "0.25"] {
        let written = |c: &Constant| {
            matches!(c, Constant::Value { value: Literal::String { value }, .. }
                if value.index_key() == text.as_bytes())
        };
        assert!(plan.constants.iter().any(written), "{text}");
    }
    refused(&line("strokeWidth={true}"), "Type error");
    let clicked = r#"import {handler,pattern,UI,type PatternState} from '@commonfabric/pattern-language';
type State = { n: number };
const add = handler<void, State>((_, s) => { s.n = s.n + 1; });
export const App=pattern((s:PatternState<State>)=>({[UI]:<svg><line onClick={add(s)}/></svg>}));"#;
    let diagnostic = refused(&request(clicked), "PLAN-7");
    assert_eq!(
        diagnostic.message,
        "A drawing handles no events. Put `onClick` on an element around it."
    );
    assert_eq!(diagnostic.line, 4);
    for (attributes, message) in [
        ("class={\"a\"}", "A drawing has no attribute `class`"),
        ("className=\"a\"", "A drawing has no attribute `class`"),
        (
            "transform=\"scale(2)deg\"",
            "`transform` on `line` does not accept this value",
        ),
        (
            "style={{color:\"red\"}}",
            "A drawing has no attribute `style`",
        ),
        ("fill={6}", "`fill` on `line` does not accept this value"),
        ("cx={1e309}", "`cx` on `line` does not accept this value"),
        (
            "width=\"-3.\"",
            "`width` on `line` does not accept this value",
        ),
        (
            "aria-label={\"\\uD800\"}",
            "`aria-label` on `line` does not accept this value",
        ),
        ("class={`a${s.n}`}", "A drawing has no attribute `class`"),
        (
            "fillRule={`${s.n}`}",
            "A drawing has no attribute `fill-rule`",
        ),
        (
            "stroke={s.n > 1 ? \"red\" : \"url(#a)\"}",
            "`stroke` on `line` does not accept this value",
        ),
        (
            "stroke={`url(#a)`}",
            "`stroke` on `line` does not accept this value",
        ),
        (
            "stroke={\"url(#a)\" || \"red\"}",
            "`stroke` on `line` does not accept this value",
        ),
        (
            "strokeWidth={s.n > 1 ? 1e309 : 2}",
            "`stroke-width` on `line` does not accept this value",
        ),
    ] {
        let diagnostic = refused(&line(attributes), "PLAN-7");
        assert!(diagnostic.message.starts_with(message), "{diagnostic:?}");
        assert_eq!(diagnostic.line, 2, "{attributes}");
    }
}

#[test]
fn svg_follows_data() {
    use commonfabric_core_ir::plan::{SinkClass, TemplateNode};
    let view = |content: &str| {
        request(&format!(
            r#"import {{pattern,UI,type Default,type PatternState}} from '@commonfabric/pattern-language';
        interface Line {{ path:string; color:string; width?:number }}
        type State={{n:number;open:boolean;color?:string;none:string|null;dot?:{{x:number;y:number}};lines:Default<Line[],[]>}};
        const Badge=pattern((_:PatternState<{{}}>)=>({{[UI]:<b>new</b>}}));
        export default pattern((s:PatternState<State>)=>({{[UI]:<div>{content}</div>}}));"#,
        ))
    };
    let (_, plan) = accepted(&view(
        r#"<svg viewBox={`0 0 ${s.n} 10`} aria-label={`Map of ${s.n}`} aria-hidden={s.open}>
            <ellipse cx={s.n} cy={s.lines.length} rx="4" ry={s.open ? 2 : 3} fillOpacity={s.n}/>
            <polyline points={`0,0 ${s.n},1`} fill={s.open ? "none" : "red"} stroke={s.color}/>
            <polygon points="0 0 1 1" stroke-opacity="0.5" opacity={s.n}/>
            <g transform={`translate(${s.n} 4) rotate(-45)`}/></svg>"#,
    ));
    let sinks = plan
        .templates
        .values()
        .flat_map(|t| t.holes.values())
        .map(|hole| hole.sink.clone())
        .collect::<Vec<_>>();
    assert_eq!(sinks, vec![SinkClass::Attribute; 12]);
    let (_, plan) = accepted(&view(
        r#"<svg><g>{s.lines.map((line) => <path d={line.path} stroke={line.color} strokeWidth={line.width}/>)}</g>
            {s.dot && <circle cx={s.dot.x} cy={s.dot.y} r="9"/>}
            {s.open ? <rect width={s.n}/> : <><line x2={s.n}/>{s.n > 1 && <path d="M0 0"/>}</>}
            {[1, 2].map((x) => <circle r="1" cx={x}/>)}</svg>"#,
    ));
    let mut lists = 0;
    let mut regions = 0;
    for template in plan.templates.values() {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => {
                    nodes.extend(children)
                }
                TemplateNode::List { .. } => lists += 1,
                TemplateNode::Region { .. } => regions += 1,
                _ => {}
            }
        }
    }
    assert!(lists >= 1 && regions >= 3, "{lists} {regions}");
    for (content, message) in [
        ("<svg>words</svg>", "A drawing holds only the shapes"),
        ("<svg>{s.n}</svg>", "A drawing holds only the shapes"),
        ("<svg><p/></svg>", "A drawing holds only the shapes"),
        ("<svg><cf-card/></svg>", "A drawing holds only the shapes"),
        ("<svg><Badge/></svg>", "A drawing holds only the shapes"),
        (
            "<svg>{s.open && <Badge/>}</svg>",
            "A drawing holds only the shapes",
        ),
        (
            "<svg>{s.open && <p/>}</svg>",
            "A drawing holds only the shapes",
        ),
        (
            "<svg>{s.lines.map((line) => <g>{line.path}</g>)}</svg>",
            "A drawing holds only the shapes",
        ),
        ("<path/>", "A shape belongs to a drawing"),
        ("{s.open && <path/>}", "A shape belongs to a drawing"),
    ] {
        let diagnostic = refused(&view(content), "PLAN-7");
        assert!(
            diagnostic.message.starts_with(message),
            "{content}: {diagnostic:?}"
        );
        assert_eq!(diagnostic.line, 5, "{content}");
    }
    for (content, message) in [
        ("<svg><path d={s.n}/></svg>", "is not assignable"),
        ("<svg fill={s.open}/>", "invalid attribute fill"),
        ("<svg fill={s.none}/>", "invalid attribute fill"),
        ("<svg><text/></svg>", "unregistered component"),
        ("<svg><image/></svg>", "unregistered component"),
        ("<svg><use/></svg>", "unregistered component"),
    ] {
        let diagnostic = refused(&view(content), "Type error");
        assert!(
            diagnostic.message.contains(message),
            "{content}: {diagnostic:?}"
        );
    }
}

#[test]
fn only_pending_controls_and_outputs_take_a_display_scope() {
    let view = |content: &str| {
        request(&format!(
            r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{{n:number}}>)=>({{[UI]:<div>{content}</div>}}));"#,
        ))
    };
    for tag in ["button", "cf-textarea", "span"] {
        accepted(&view(&format!(r#"<{tag} data-pending-scope="item"/>"#)));
    }
    let error = refused(&view(r#"<div data-pending-scope="item"/>"#), "Type error");
    assert!(
        error
            .message
            .contains("invalid attribute data-pending-scope")
    );
    let error = refused(&view("<span data-pending-scope={s.n}/>"), "Type error");
    assert!(error.message.contains("is not assignable"));
}

#[test]
fn native_elements_take_language_and_accessibility_attributes() {
    let view = |content: &str| {
        request(&format!(
            r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
        type State={{n:number;open:boolean;tongue:string;tab:"one"|"two"}};
        export const App=pattern((s:PatternState<State>)=>({{[UI]:<div>{content}</div>}}));"#,
        ))
    };
    for content in [
        r#"<h1 lang="pl" dir="ltr">Dzień dobry</h1>"#,
        r#"<p lang={s.tongue} dir={s.open ? "rtl" : undefined}>{s.tongue}</p>"#,
        r#"<span aria-hidden="true">*</span>"#,
        r#"<span aria-hidden>*</span>"#,
        r#"<span aria-hidden={s.open}>*</span>"#,
        r#"<button aria-expanded={s.open} aria-controls="list" aria-describedby="hint">List</button>"#,
        r#"<a href="/x" aria-current={s.tab === "one" ? "page" : undefined}>One</a>"#,
        r#"<a href="/x" aria-current={s.tab === "one" ? "page" : false}>One</a>"#,
        r#"<div role="progressbar" aria-valuemin={0} aria-valuenow={s.n} aria-valuetext={`${s.n} of 9`}/>"#,
        r#"<div role="status" aria-live="polite" aria-atomic="true">{s.n}</div>"#,
        r#"<div role="checkbox" aria-checked="mixed"/>"#,
        r#"<div role="heading" aria-level={2}>Part</div>"#,
        r#"<input aria-labelledby="name" aria-invalid={s.open} aria-required="true"/>"#,
        r#"<svg aria-hidden="true"/>"#,
        r#"<svg aria-hidden/>"#,
        r#"<svg aria-hidden={true}><path aria-hidden={false} d="M0 0"/></svg>"#,
        r#"<svg role="img" aria-label="Full moon"><circle r="4"/></svg>"#,
        r#"<svg role={"img"} aria-label={"Full moon"}/>"#,
        r#"<svg aria-hidden={"true"}/>"#,
        r#"<svg aria-hidden={s.open} aria-label={s.tongue}/>"#,
        r#"<button aria-hidden={false}>Add</button>"#,
        r#"<cf-cfc-render-boundary maxConfidentiality={[]}>
            <div role="heading" aria-level={2}>Part</div>
        </cf-cfc-render-boundary>"#,
    ] {
        accepted(&view(content));
    }
    for (content, message) in [
        (r#"<p dir="up"/>"#, "is not assignable"),
        (r#"<p lang={s.n}/>"#, "is not assignable"),
        (r#"<p aria-hidden="yes"/>"#, "is not assignable"),
        (r#"<p aria-live="loud"/>"#, "is not assignable"),
        (r#"<p aria-level="two"/>"#, "is not assignable"),
        (r#"<p aria-owns="other"/>"#, "invalid attribute aria-owns"),
        (
            r#"<div role="dialog" aria-modal="true"/>"#,
            "invalid attribute aria-modal",
        ),
        (r#"<p aria-lable="Name"/>"#, "invalid attribute aria-lable"),
        (r#"<cf-text lang="pl"/>"#, "invalid attribute lang"),
        (r#"<svg lang="pl"/>"#, "invalid attribute lang"),
        (
            r#"<button aria-hidden="true">Add</button>"#,
            "`aria-hidden` cannot hide `button`, which can take focus",
        ),
        (
            r#"<button aria-hidden={s.open}>Add</button>"#,
            "`aria-hidden` cannot hide `button`, which can take focus",
        ),
        (
            r#"<svg aria-expanded="true"/>"#,
            "invalid attribute aria-expanded",
        ),
        (
            "<svg role={s.tongue}/>",
            "write `role` on `svg` as a literal",
        ),
        (
            r#"<svg role="button"/>"#,
            "`svg` takes the role `img`, `none` or `presentation`",
        ),
    ] {
        let diagnostic = refused(&view(content), "Type error");
        assert!(
            diagnostic.message.contains(message),
            "{content}: {diagnostic:?}"
        );
    }
}

#[test]
fn svg_numbers_are_finite_decimals() {
    let svg = |content: &str| {
        request(&format!(
            r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{{n:number}}>)=>({{[UI]:{content}}}));"#,
        ))
    };
    let rect = |attributes: &str| svg(&format!("<svg><rect {attributes}/></svg>"));
    for attributes in [
        r#"width="1e2" height="+.5" x="-3.0" y="1E-2px" rx="50%""#,
        r#"opacity="0""#,
        r#"opacity="1.0""#,
    ] {
        accepted(&rect(attributes));
    }
    for attributes in [
        r#"width="""#,
        r#"width="1e""#,
        r#"width="-3.""#,
        r#"width="0x10""#,
        r#"width="inf""#,
        r#"width="Infinity""#,
        r#"width="1e309""#,
        r#"width=" 1""#,
        r#"opacity="nan""#,
        r#"opacity="1.0000000000000003""#,
        r#"opacity="-0.1""#,
    ] {
        refused(&rect(attributes), "PLAN-7");
    }
    accepted(&svg(r#"<svg viewBox="0 -1 1e2 .5"/>"#));
    for view_box in ["0 0 1e309 1", "0 0 x 1"] {
        refused(&svg(&format!(r#"<svg viewBox="{view_box}"/>"#)), "PLAN-7");
    }
}

#[test]
fn tagged_arrays_default_to_empty_values() {
    accepted(&request(
        r#"import {pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
    type Entry={kind:"one";label:string}|{kind:"two";count:number};
    export const App=pattern((s:PatternState<{items:Default<Entry[],[]>}>)=>({count:s.items.length}));"#,
    ));
}

#[test]
fn row_snapshot_helpers_can_read_through_a_captured_reference() {
    accepted(&request(
        r#"import {pattern,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
    interface Entry { text:string; parent?:Entry }
    function count(items:readonly Entry[], parent:Entry):number{return items.filter(i=>i.parent===parent).length}
    export const App=pattern((s:PatternState<{rows:Default<Entry[],[]>}>)=>({[UI]:<div>{s.rows.map(r=><p>{count(s.rows,r)}</p>)}</div>}));"#,
    ));
}

#[test]
fn a_page_shows_a_child_or_the_compiler_says_what_to_write() {
    use commonfabric_core_ir::plan::TemplateNode;
    let source = |shown: &str| {
        request(&format!(
            r#"
import {{pattern,UI,type Default,type InstanceRef,type PatternState}} from '@commonfabric/pattern-language';
type Notes = InstanceRef<{{ count: number }}>;
type Tasks = InstanceRef<{{ open: number }}>;
type One = InstanceRef<{{ kind: "one"; count: number }}>;
type Two = InstanceRef<{{ kind: "two"; count: number }}>;
type Row = {{ name: string; nick?: string; both?: string | null; notes?: Notes; sure: Notes; words: Default<string[], []> }};
type State = {{
  notes: Notes; tasks: Tasks; maybe?: Notes; other?: Tasks; empty: Notes | null; one: One; two: Two;
  rows: Default<Row[], []>; show: Default<boolean, false>; tags: Default<string[], []>;
  marks?: (string | number)[]; bytes: Uint8Array; title: Default<string, "">;
}};
export default pattern((s: PatternState<State>) => ({{ [UI]: <main>{{{shown}}}</main> }}));"#
        ))
    };
    let mut wrong = vec![];
    // How many places for an instance the page has, and how many conditions.
    for (shown, instances, regions) in [
        ("s.notes", 1, 0),
        ("s.maybe", 1, 0),
        ("s.empty", 1, 0),
        ("s.show ? s.maybe : null", 1, 0),
        ("s.show && s.maybe", 1, 1),
        ("s.show ? s.maybe : <b>closed</b>", 1, 1),
        ("s.show ? <b>closed</b> : s.empty", 1, 1),
        ("s.show ? s.notes : s.tasks", 2, 1),
        ("s.show ? s.one : s.two", 2, 1),
        ("s.maybe ?? <b>none</b>", 1, 1),
        ("s.empty || <b>none</b>", 1, 1),
        ("s.rows.map((row) => row.notes)", 1, 0),
        (
            "s.rows.map((row) => <li>{row.notes ?? <b>{row.name}</b>}</li>)",
            1,
            1,
        ),
        ("s.tags", 0, 0),
        ("s.marks", 0, 0),
        ("s.show ? s.tags : null", 0, 0),
        ("s.rows.map((row) => row.name)", 0, 0),
        ("s.rows.map((row) => row.words)", 0, 0),
        // An absent item or `null` adds nothing.
        ("s.rows.map((row) => row.nick)", 0, 0),
        ("s.rows.map((row) => row.both)", 0, 0),
        ("s.rows.map((row) => [row.name, row.nick])", 0, 0),
        // Each arm shows its own kind of value.
        ("s.show && s.title", 0, 1),
        ("s.show && s.tags", 0, 1),
        ("s.show && s.tags.length", 0, 1),
        ("s.title && s.title", 0, 0),
        ("s.show ? s.title : <b>none</b>", 0, 1),
        ("s.show ? s.tags : s.title", 0, 1),
        ("s.show ? <b>open</b> : undefined", 0, 1),
        ("s.title || <b>none</b>", 0, 1),
        ("s.rows.at(0)?.nick ?? <b>none</b>", 0, 1),
        ("s.maybe ?? \"none\"", 1, 1),
        ("s.maybe ?? (s.show ? <b>none</b> : null)", 1, 2),
        ("s.tags.length || \"none\"", 0, 1),
        ("s.title || s.tags.length", 0, 1),
        ("s.rows.at(0)?.nick ?? s.tags.length", 0, 1),
        ("s.show && s.title && <b>open</b>", 0, 1),
        ("s.title && s.tags.length && s.show", 0, 1),
        ("s.title && s.tags.length && s.show && s.show", 0, 1),
        ("s.maybe ?? (s.other ?? <b>none</b>)", 2, 2),
        ("s.rows.at(0) && (s.show ? <b>open</b> : null)", 0, 2),
        ("(s.show && s.tags) && s.notes && <b>open</b>", 0, 1),
        ("(s.title || s.tags.length) && <b>open</b>", 0, 1),
        ("s.show ? (s.title ? s.title : <b>none</b>) : null", 0, 2),
        (
            "s.show ? s.rows.map((row) => <li>{row.name}</li>) : null",
            0,
            1,
        ),
        (
            "s.show ? s.rows.map((row) => row.notes) : <b>none</b>",
            1,
            1,
        ),
        ("s.show ? s.rows.map((row) => row.notes) : []", 1, 1),
        (
            "s.show ? [] : s.rows.map((row) => <li>{row.name}</li>)",
            0,
            1,
        ),
        ("s.show && s.rows.map((row) => row.sure)", 1, 1),
        // Each row shows what the callback returns.
        ("s.rows.map((row) => row.nick ?? <b>none</b>)", 0, 1),
        ("s.rows.map((row) => s.show && row.name)", 0, 1),
        (
            "s.rows.map((row) => s.show ? <b>open</b> : undefined)",
            0,
            1,
        ),
        (
            "s.rows.map((row) => { const name = row.name; return s.show ? <b>open</b> : name; })",
            0,
            1,
        ),
        ("s.rows.map((row) => row.notes ?? <b>none</b>)", 1, 1),
        ("s.rows.map((row) => s.show && row.sure)", 1, 1),
        ("s.show && s.maybe ? s.maybe : <b>none</b>", 1, 1),
        // Only a `map` that stands as a child makes places.
        ("s.rows.map((row) => row.notes).length", 0, 0),
        ("s.rows.map((row) => row.sure).length", 0, 0),
        ("s.rows.map((row) => [row.sure]).length", 0, 0),
        ("s.rows.map((row) => [[row.sure], [row.sure]]).length", 0, 0),
        ("s.rows.flatMap((row) => [row.sure]).length", 0, 0),
        ("s.rows.flatMap((row) => [[row.sure]]).length", 0, 0),
        ("s.rows.map((row) => [row.notes]).length", 0, 0),
        (
            "s.rows.flatMap((row) => [row.sure]).map((card) => card.count).length",
            0,
            0,
        ),
        ("s.rows.map((row) => row.notes).at(0)?.count", 0, 0),
        (
            "s.rows.map((row) => row.notes).some((n) => n !== undefined) ? \"yes\" : \"no\"",
            0,
            0,
        ),
        ("(s.maybe && s.notes)?.count", 0, 0),
    ] {
        let response = parity(&source(shown));
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            wrong.push(format!("{shown}: {response:?}"));
            continue;
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let (mut places, mut conditions) = (0, 0);
        let mut nodes = plan.templates.values().map(|t| &t.root).collect::<Vec<_>>();
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::MemberView { .. } => places += 1,
                TemplateNode::Region { .. } => conditions += 1,
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => nodes.extend(children),
                _ => {}
            }
        }
        if (places, conditions) != (instances, regions) {
            wrong.push(format!("{shown}: {places} places, {conditions} conditions"));
        }
    }
    for (shown, message) in [
        ("s.rows", "items.map((item) => <li>{item.title}</li>)"),
        ("s.rows.at(0)", "Write the field to show"),
        (
            "s.rows.map((row) => row.notes).slice(1)",
            "Write where each instance goes",
        ),
        ("new Set<string>()", "[...tags].map((tag)"),
        (
            "new Map<string, number>()",
            "[...counts].map(([name, count])",
        ),
        (
            "s.maybe ?? s.other ?? <b>none</b>",
            "Put what stands after the first `??` or `||` in parentheses",
        ),
        ("s.empty ?? <b>none</b>", "Write `||` to replace both"),
        (
            "s.rows.map((row) => <li>{row.name}</li>) || <b>none</b>",
            "Ask for the length",
        ),
        (
            "s.rows.map((row) => row.sure) ?? <b>none</b>",
            "Ask for the length",
        ),
        (
            "s.show && s.rows",
            "items.map((item) => <li>{item.title}</li>)",
        ),
        (
            "s.show ? s.title : s.bytes",
            "Write a text, a number or an element",
        ),
        (
            "(s.show && s.maybe) || <b>none</b>",
            "Put the whole condition before `?`",
        ),
        (
            "s.title || s.tags.length || <b>none</b>",
            "Put what stands after the first `??` or `||` in parentheses",
        ),
        (
            "<svg>{s.title || <circle r=\"1\" />}</svg>",
            "A drawing holds only the shapes",
        ),
        ("s.bytes", "Write a text, a number or an element"),
    ] {
        match parity(&source(shown)) {
            CompileResponse::Rejected(errors) if errors[0].message.contains(message) => (),
            CompileResponse::Rejected(errors) => wrong.push(format!("{shown}: {errors:?}")),
            _ => wrong.push(format!("{shown}: accepted")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A choice between instances keeps its type where no page shows it.
#[test]
fn a_choice_between_instances_is_a_value_outside_of_a_page() {
    for body in [
        "const card = s.show ? s.maybe : s.empty; return { shown: card?.count ?? 0 };",
        "const card: Notes | null | undefined = s.show ? s.maybe : s.empty; return { shown: card?.count ?? 0 };",
        "const card = s.maybe && s.empty; return { shown: card?.count ?? 0 };",
    ] {
        accepted(&request(&format!(
            r#"
import {{pattern,type Default,type InstanceRef,type PatternState}} from '@commonfabric/pattern-language';
type Notes = InstanceRef<{{ count: number }}>;
type State = {{ maybe?: Notes; empty: Notes | null; show: Default<boolean, false> }};
export default pattern((s: PatternState<State>) => {{ {body} }});"#
        )));
    }
}

#[test]
fn open_members_mount_and_dispatch_events_by_contract() {
    use commonfabric_core_ir::plan::{Operator, TemplateNode};
    let (compiled, plan) = accepted(&request(
        r#"import {pattern,handler,type PatternState,type InstanceRef,type Members,type Verb,type PatternRef,UI} from '@commonfabric/pattern-language';
    interface Attachment { title:string; summary:string; toggle:Verb<void>; rename:Verb<string> }
    interface State { item:InstanceRef<Attachment>; items:Members<Attachment>; factory:PatternRef<{title:string},Attachment> }
    const update=handler<{title:string}, State>(({title},s)=>{s.item.toggle();s.item.rename(title)});
    export const App=pattern((s:PatternState<State>)=>({update:update(s),[UI]:<div>{s.item}
    {s.items.map(item=><article><item/>{item}{item.title}<button onClick={()=>item.toggle()}/><button onClick={()=>item.rename(item.title)}/></article>)}</div>}));"#,
    ));
    assert!(
        plan.queries
            .values()
            .flat_map(|q| &q.nodes)
            .any(|n| matches!(n.operator, Operator::Members { .. }))
    );
    assert_eq!(
        plan.templates
            .values()
            .filter_map(|t| match &t.root {
                TemplateNode::Element { children, .. } => Some(
                    children
                        .iter()
                        .filter(|c| matches!(c, TemplateNode::MemberView { .. }))
                        .count()
                ),
                _ => None,
            })
            .sum::<usize>(),
        3
    );
    assert_eq!(
        plan.functions
            .iter()
            .flat_map(|f| &f.body.instructions)
            .filter(|i| matches!(i.operation, Operation::SendMember { .. }))
            .count(),
        4
    );
    assert!(compiled.flows.iter().any(|v| v.sink.contains("member verb")
        && v.decision == flow::Decision::DecidedAtRunTime
        && !v.destination.is_empty()));
    let id = compiled.updated_lock.root_view_id().unwrap();
    assert_eq!(
        plan.views
            .iter()
            .find(|(_, v)| v.template.is_some())
            .unwrap()
            .0
            .0,
        id
    );
    assert_eq!(
        plan.interface.queries[&commonfabric_core_ir::plan::ExportQueryId(id)]
            .name
            .current
            .index_key(),
        b"[UI]"
    );
}

#[test]
fn distinct_implementations_export_the_same_mount_and_dispatch_contract() {
    use commonfabric_core_ir::plan::{ExportQueryId, Operator, ViewId};
    let source = r#"
    import {pattern,UI,handler,type Default,type Verb,type InstanceRef,type PatternState} from '@commonfabric/pattern-language';
    interface Attachment {title:string;summary:string;toggle:Verb<void>;rename:Verb<string>}
    interface State {expanded:Default<boolean,false>;title:string}
    const toggle=handler<void,State>((_,s)=>{s.expanded=!s.expanded});
    const rename=handler<string,State>((name,s)=>{s.title=name});
    export const Note=pattern((s:PatternState<State>)=>{
      const summary=s.title.trim();
      return {title:s.title,summary,toggle:toggle(s),rename:rename(s),[UI]:<article>{s.title}</article>};
    });
    interface Other extends State {count:number}
    export const Poll=pattern((s:PatternState<Other>)=>({title:s.title,summary:String(s.count),toggle:toggle(s),rename:rename(s),[UI]:<p>{s.count}</p>}));
    export const Adapter=pattern((s:PatternState<{item:InstanceRef<Attachment>}>)=>({[UI]:<section>{s.item.title}{s.item}</section>}));
    export const App=pattern((s:PatternState<{}>)=>{
      const note=Note({title:"draft"});
      const poll=Poll({title:"choice",count:2});
      return {[UI]:<div><Adapter item={note}/><Adapter item={poll}/></div>};
    });
    export default App;"#;
    let (app, plan) = linked(&request(source));
    assert_eq!(
        plan.queries
            .values()
            .flat_map(|q| &q.nodes)
            .filter(|n| matches!(n.operator, Operator::PerRow { .. }))
            .count(),
        2
    );
    // No server makes these two instances.
    let limits = app.diagnostics.iter().filter(|d| d.rule == "LANG-59");
    let limits: Vec<_> = limits.map(|d| (&d.severity, d.message.as_str())).collect();
    assert_eq!(limits.len(), 2, "{limits:?}");
    for ((severity, message), (child, pattern)) in limits
        .into_iter()
        .zip([("`note`", "`Note`"), ("`poll`", "`Poll`")])
    {
        assert_eq!(*severity, Severity::Notice);
        assert!(message.contains(child), "{message}");
        assert!(message.contains(pattern), "{message}");
        assert!(message.contains("with its required inputs"), "{message}");
    }
    let id = *plan.interface.requires.keys().next().unwrap();
    let adapter = child_plan(&app, "Adapter");
    let reader = verify_plan(&adapter).unwrap();
    let mut providers = 0;
    for link in &app.links {
        let p = decode_hashed_executable(&link.plan_bytes).unwrap().0;
        if let Some(def) = p.interface.provides.get(&id) {
            providers += 1;
            let view = ViewId(id.0);
            assert!(p.interface.outputs.contains_key(&view));
            assert_eq!(p.templates[&p.views[&view].template.unwrap()].view, view);
            assert_eq!(def.verbs.len(), 2);
            let provider = verify_plan(&p).unwrap();
            assert_eq!(reader.member_view(id, view, &provider).unwrap(), Some(view));
            for (&verb, contract) in &def.verbs {
                let handler = reader.member_verb(id, verb, &provider).unwrap();
                let local = p.handlers[&handler].exported_verb.unwrap();
                let name = String::from_utf16(&contract.name.current.to_utf16()).unwrap();
                assert_eq!(
                    local.0,
                    app.updated_lock.exports.active[&format!("verb:{}.{}", link.root, name)]
                );
                assert_eq!(p.interface.verbs[&local].name, contract.name);
                assert_eq!(
                    p.interface.verbs[&local].argument_row_type,
                    contract.argument_row_type
                );
            }
        }
    }
    assert_eq!(providers, 2);
    let web_only = source.replace("[UI]:<article>", "[UI.web]:<article>");
    let (app, _) = linked(&request(&web_only));
    let note = child_plan(&app, "Note");
    let web = note.interface.web_presentation().unwrap();
    assert!(
        !note
            .interface
            .outputs
            .values()
            .any(|o| o.name.current.index_key() == b"[UI]")
    );
    let provider = verify_plan(&note).unwrap();
    let member = reader
        .member_view(id, ViewId(id.0), &provider)
        .unwrap()
        .unwrap();
    assert_ne!(member, web);
    let contract = ExportQueryId(id.0);
    assert_eq!(
        note.views[&member].row_type,
        note.interface.provides[&id].queries[&contract].row_type
    );
    assert_eq!(
        note.web_member_template(member),
        note.views[&member].template
    );
    let mut invalid = note.clone();
    invalid
        .interface
        .provides
        .get_mut(&id)
        .unwrap()
        .queries
        .get_mut(&contract)
        .unwrap()
        .row_type = note.views[&web].row_type;
    assert!(verify_plan(&invalid).is_err());

    let both = source.replace("[UI]:<article>", "[UI]:<div/>,[UI.web]:<article>");
    let (app, _) = linked(&request(&both));
    let note = child_plan(&app, "Note");
    let provider = verify_plan(&note).unwrap();
    let member = reader
        .member_view(id, ViewId(id.0), &provider)
        .unwrap()
        .unwrap();
    assert!(note.web_member_template(member).is_some());
    assert!(
        note.interface
            .queries
            .values()
            .any(|q| q.name.current.index_key() == b"[UI]")
    );
    assert!(matches!(
        parity(&request(&source.replace("summary:String(s.count),", ""))),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn interface_identity_includes_integrity_policy_values() {
    let (_, p) = accepted(&request(
        r#"
    import {pattern,UI,type RequiresIntegrity,type InstanceRef,type PatternState} from '@commonfabric/pattern-language';
    type A=readonly [{type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"first"}];
    type B=readonly [{type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"second"}];
    interface First {title:RequiresIntegrity<string,A>}
    interface Second {title:RequiresIntegrity<string,B>}
    export const App=pattern((s:PatternState<{a:InstanceRef<First>;b:InstanceRef<Second>}>)=>({[UI]:<div>{s.a.title}{s.b.title}</div>}));
    "#,
    ));
    let ids = p
        .interface
        .requires
        .values()
        .map(|c| {
            c.outputs
                .values()
                .next()
                .unwrap()
                .ty
                .requires_integrity
                .unwrap()
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 2);
}

#[test]
fn lock_replay_keeps_the_root_independent_of_list_order() {
    use commonfabric_core_ir::plan::{TemplateNode, ViewId};
    let mut r = request(
        r#"
    import {pattern,UI,type Default,type PatternState} from '@commonfabric/pattern-language';
    interface Item {name:string}
    export const App=pattern((s:PatternState<{items:Default<Item[],[]>}>)=>({[UI]:<ul>{s.items.map(i=><li>{i.name}</li>)}</ul>}));
    "#,
    );
    let mut lock = accepted(&r).0.updated_lock;
    let root = lock.root_view_id().unwrap();
    *lock
        .views
        .active
        .iter_mut()
        .find(|(name, _)| name.contains("/list/"))
        .unwrap()
        .1 = 1;
    assert!(root > 1);
    r.lock = Some(PlanLock::parse(&lock.to_json().unwrap()).unwrap());
    r.lock_mode = LockMode::Check;
    let (compiled, plan) = accepted(&r);
    assert_eq!(compiled.updated_lock.root_view_id(), Some(root));
    assert_eq!(
        plan.views
            .iter()
            .filter(|(_, v)| v.template.is_some())
            .map(|(id, _)| id.0)
            .collect::<Vec<_>>(),
        vec![root]
    );
    let TemplateNode::Element { children, .. } =
        &plan.templates[&plan.views[&ViewId(root)].template.unwrap()].root
    else {
        panic!()
    };
    let TemplateNode::List { item, view, .. } = &children[0] else {
        panic!()
    };
    assert_eq!(view.0, 1);
    assert_eq!(plan.templates[item].view, *view);
}

#[test]
fn stored_row_references_mount_and_dispatch_from_a_list() {
    let (_, p) = accepted(&request(
        r#"
    import {pattern,UI,type Default,type PatternState,type InstanceRef,type PatternRef,type Verb} from '@commonfabric/pattern-language';
    interface Card {title:string;toggle:Verb<void>}
    interface Stored {item:InstanceRef<Card>;factory:PatternRef<{name:string},Card>}
    export const App=pattern((s:PatternState<{items:Default<Stored[],[]>}>)=>({
        [UI]:<section>{s.items.map(row=><div>{row.item}<button onClick={()=>row.item.toggle()}/></div>)}</section>
    }));"#,
    ));
    assert!(
        p.functions
            .iter()
            .flat_map(|f| &f.body.instructions)
            .any(|i| matches!(i.operation, Operation::SendMember { .. }))
    );
}

#[test]
fn a_private_field_can_be_exported_under_its_own_name() {
    let source = r#"
    import {pattern,UI,type Confidential,type Default,type PatternState} from '@commonfabric/pattern-language';
    type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    type State={title:Confidential<Default<string,''>,Team>;size:Default<number,1>};
    type Output={title:Confidential<string,Team>};
    export const Page=pattern((s:PatternState<State>):Output=>({title:s.title}));
    "#;
    for source in [
        source.to_owned(),
        source
            .replace(
                "title:Confidential<Default<string,''>,Team>",
                "title?:Confidential<string,Team>",
            )
            .replace(
                "{title:Confidential<string,Team>}",
                "{title?:Confidential<string,Team>}",
            ),
        source
            .replace("string,Team>}", "string,Team>;size:number}")
            .replace("title:s.title", "title:s.title,size:s.size"),
        source.replace("title:s.title", "title:s.title,[UI]:<p>{s.size}</p>"),
        source.replace("({title:s.title})", "({title:`${s.title}!`})"),
        source
            .replace(
                "title:Confidential<Default<string,''>,Team>",
                "title:Confidential<Default<{text:string}[],[]>,Team>",
            )
            .replace(
                "{title:Confidential<string,Team>}",
                "{title:Confidential<number,Team>}",
            )
            .replace("title:s.title", "title:s.title.length"),
    ] {
        let mut request = request(&source);
        let (compiled, _) = accepted(&request);
        let policies = &compiled.updated_lock.policies.active;
        assert_ne!(
            policies["entry#Page.title:floor"],
            policies["output:entry#Page.title:floor"]
        );
        request.lock = Some(compiled.updated_lock.clone());
        request.lock_mode = LockMode::Check;
        assert_eq!(accepted(&request).0.plan_bytes, compiled.plan_bytes);
    }
    // The field stays private to its own readers.
    refused(
        &request(&source.replace(
            "Output={title:Confidential<string,Team>}",
            "Output={title:Confidential<string,readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'bob'}]>}",
        )),
        "D18",
    );
}

#[test]
fn an_output_with_the_name_of_a_passed_list_does_not_widen_its_readers() {
    let source = r#"
    import {pattern,UI,type Confidential,type Default,type MaxConfidentiality,type PatternState} from '@commonfabric/pattern-language';
    type Alice=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    type Bob=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'bob'}];
    interface Item {name:string}
    type List=Confidential<Default<Item[],[]>,Alice>;
    export const Child=pattern((s:PatternState<{items:Item[]}>):{size:Confidential<number,Bob>}=>({size:s.items.length,[UI]:<p>x</p>}));
    export const Page=pattern((s:PatternState<{list:List}>)=>({[UI]:<Child items={s.list}/>}));
    "#;
    let named = source.replace("size:", "items:");
    for source in [source, &named] {
        let diagnostic = refused(&request(source), "D18");
        assert!(diagnostic.message.contains("alice"), "{diagnostic:?}");
        let source = source.replace("number,Bob", "number,Alice");
        linked(&request(&source));
        // The input can declare the readers itself.
        let source = source.replace("{items:Item[]}", "{items:Confidential<Item[],Alice>}");
        linked(&request(&source));
        linked(&request(&source.replace(
            "List=Confidential<Default<Item[],[]>,Alice>",
            "List=Confidential<MaxConfidentiality<Default<Item[],[]>,Alice>,Alice>",
        )));
    }
}

#[test]
fn a_grandchild_reads_a_list_with_the_readers_that_its_parent_declares() {
    let source = r#"
    import {pattern,UI,type Confidential,type PatternState} from '@commonfabric/pattern-language';
    type Alice=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    interface Item {name:string}
    export const Grand=pattern((s:PatternState<{items:Item[]}>):{size:Confidential<number,Alice>}=>({size:s.items.length,[UI]:<p>x</p>}));
    export const Child=pattern((s:PatternState<{items:Confidential<Item[],Alice>}>)=>({[UI]:<Grand items={s.items}/>}));
    export const Page=pattern((s:PatternState<{list:Item[]}>)=>({[UI]:<Child items={s.list}/>}));
    "#;
    linked(&request(source));
    let bob = "type Bob=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'bob'}];\n    interface Item";
    refused(
        &request(&source.replace("interface Item", bob).replace(
            "size:Confidential<number,Alice>",
            "size:Confidential<number,Bob>",
        )),
        "D18",
    );
    // Without declared readers the output carries those of the list.
    linked(&request(
        &source.replace(":{size:Confidential<number,Alice>}", ""),
    ));
}

#[test]
fn a_write_ceiling_does_not_take_the_readers_of_an_output() {
    let source = r#"
    import {pattern,type Confidential,type Default,type MaxConfidentiality,type PatternState} from '@commonfabric/pattern-language';
    type Alice=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    type Bob=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'bob'}];
    type State={size:MaxConfidentiality<Default<number,1>,Alice>};
    export const Page=pattern((s:PatternState<State>):{size:Confidential<number,Bob>}=>({size:s.size}));
    "#;
    let (_, plan) = accepted(&request(source));
    let field = plan
        .relations
        .values()
        .flat_map(|relation| relation.fields.values())
        .find(|field| field.write_ceiling.is_some())
        .unwrap();
    let ceiling = &plan.policies[&field.write_ceiling.unwrap()];
    assert_eq!(ceiling.confidentiality.clauses.len(), 1);
    assert_eq!(field.floor, None);
}

#[test]
fn an_output_carries_the_readers_of_a_members_output() {
    private_output(
        &request(
            r#"
    import {pattern,type Confidential,type PatternState,type InstanceRef} from '@commonfabric/pattern-language';
    type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    interface Item {label:Confidential<string,Team>}
    export const App=pattern((s:PatternState<{item:InstanceRef<Item>}>)=>({title:s.item.label}));
    "#,
        ),
        "label",
    );
}

#[test]
fn mapped_event_inside_a_region_carries_a_row_and_tagged_payload() {
    accepted(&request(
        r#"
    import {pattern,handler,UI,type Default,type PatternState} from '@commonfabric/pattern-language';
    interface Item {title:string}
    interface State {items:Default<Item[],[]>;draft:string}
    type Action={kind:"add";text:string}|{kind:"remove";target:Item};
    const send=handler<{item:Item;action:Action},State>(({item},s)=>{s.draft=item.title});
    export const App=pattern((s:PatternState<State>)=>{
        const post=send(s);
        return {[UI]:<section>{s.items.map(item=><div>{s.draft!==""&&<button onClick={()=>post({item,action:{kind:"add",text:s.draft}})}>Send</button>}</div>)}</section>};
    });"#,
    ));
}

#[test]
fn a_predicate_can_capture_state_before_an_optional_reference_write() {
    accepted(&request(
        r#"
    import {pattern,handler,UI,type Default,type PatternState} from '@commonfabric/pattern-language';
    interface Item {key:string}
    interface State {items:Default<Item[],[]>;current:string;selected?:Item;count:number}
    const select=handler<void,State>((_,s)=>{
        const item=s.items.find(r=>r.key===s.current);
        if(item===undefined){s.selected=undefined;return}
        s.selected=item;
    });
    export const App=pattern((s:PatternState<State>)=>({select:select(s),[UI]:<div>{s.items.slice(-s.count).map(i=><span>{i.key}</span>)}</div>}));
    "#,
    ));
}

#[test]
fn raw_textarea_accepts_only_numeric_rows() {
    use commonfabric_core_ir::plan::{Attribute, SinkClass, TemplateNode, Text, TypeDef};
    let source = r#"
        import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
        export const Editor = pattern((s:PatternState<{height:number}>) => ({
            [UI]:<div><textarea rows={3}/><textarea rows={s.height}/><cf-textarea rows={3}/></div>
        }));
    "#;
    let (_, plan) = accepted(&request(source));
    let template = plan.templates.values().next().unwrap();
    let TemplateNode::Element { children, .. } = &template.root else {
        panic!()
    };
    for node in &children[..2] {
        let TemplateNode::Element { attributes, .. } = node else {
            panic!()
        };
        let Attribute::Hole { hole } = attributes[&Text::from("rows")] else {
            panic!()
        };
        let field = &template.holes[&hole];
        assert_eq!(field.sink, SinkClass::Attribute);
        assert_eq!(plan.types[field.ty.0 as usize], TypeDef::Number);
    }
    for invalid in [
        "<textarea rows={true}/>",
        "<textarea rows=\"three\"/>",
        "<input rows={3}/>",
    ] {
        refused(
            &request(&source.replace("<textarea rows={3}/>", invalid)),
            "Type error",
        );
    }
}

fn child_plan(app: &CompiledPlan, name: &str) -> ExecutablePlan {
    let root = format!("entry#{name}");
    let link = app.links.iter().find(|l| l.root == root).unwrap();
    decode_hashed_executable(&link.plan_bytes).unwrap().0
}

#[test]
fn fabrichat_adapters_resolve_every_provider_view_and_verb() {
    use commonfabric_core_ir::plan::ViewId;
    let open = include_str!("../../../../base/pattern-language/fabrichat/open.tsx");
    let pieces = include_str!("../../../../base/pattern-language/fabrichat/pieces.tsx");
    for source in [open, pieces] {
        let (app, _) = linked(&request(source));
        let adapter = child_plan(&app, "Adapter");
        let reader = verify_plan(&adapter).unwrap();
        let (&id, contract) = adapter.interface.requires.first_key_value().unwrap();
        assert_eq!(contract.verbs.len(), 1);
        let verb = *contract.verbs.keys().next().unwrap();
        for name in ["Note", "Poll", "LinkCard"] {
            let plan = child_plan(&app, name);
            let provider = verify_plan(&plan).unwrap();
            let view = reader
                .member_view(id, ViewId(id.0), &provider)
                .unwrap()
                .unwrap();
            assert!(plan.views[&view].template.is_some());
            let handler = reader.member_verb(id, verb, &provider).unwrap();
            assert_eq!(plan.interface.verbs.len(), 1);
            assert_eq!(
                plan.interface.verbs.values().next().unwrap().handler,
                handler
            );
        }
    }
}

#[test]
fn catalog_and_dispatch_resolve_sends_to_the_same_provider() {
    use commonfabric_core_ir::plan::ViewId;
    let mut req = request(
        r#"
        import {pattern, handler, UI, type PatternState, type InstanceRef, type Verb} from "@commonfabric/pattern-language";
        import "./catalog.tsx";
        import "./dispatch.tsx";
        interface Room {label:string; join:Verb<void>}
        interface Card {open:Verb<{expanded:boolean}>}
        const join = handler<void, {}>(() => {});
        const open = handler<{expanded:boolean}, {}>(() => {});
        export const Provider = pattern((s: PatternState<{}>) => ({
            label: "Office", join: join(s), open: open(s), [UI]: <div>Office</div>
        }));
        export const Reader = pattern((s: PatternState<{room: InstanceRef<Room>; card: InstanceRef<Card>}>) => ({
            [UI]: <div>{s.room}{s.card}</div>
        }));
        export const App = pattern((s: PatternState<{}>) => {
            const room = Provider({});
            const card = Provider({});
            return {[UI]: <Reader room={room} card={card}/>};
        });
        export default App;
    "#,
    );
    req.modules.insert(
        "catalog.tsx".into(),
        include_str!("../../../../base/pattern-language/fabrichat/catalog.tsx").into(),
    );
    req.modules.insert(
        "dispatch.tsx".into(),
        include_str!("../../../../base/pattern-language/fabrichat/probes/dispatch.tsx").into(),
    );
    let (app, _) = linked(&req);
    let plan = child_plan(&app, "Provider");
    let provider = verify_plan(&plan).unwrap();
    for (module, name) in [
        ("catalog.tsx#Catalog", "join"),
        ("dispatch.tsx#Dispatch", "open"),
    ] {
        let link = app.links.iter().find(|l| l.root == module).unwrap();
        let reader = decode_hashed_executable(&link.plan_bytes).unwrap().0;
        let (id, verb) = reader
            .functions
            .iter()
            .flat_map(|f| &f.body.instructions)
            .find_map(|i| match i.operation {
                Operation::SendMember {
                    interface, verb, ..
                } => Some((interface, verb)),
                _ => None,
            })
            .unwrap();
        let reader = verify_plan(&reader).unwrap();
        assert!(
            reader
                .member_view(id, ViewId(id.0), &provider)
                .unwrap()
                .is_some()
        );
        let handler = reader.member_verb(id, verb, &provider).unwrap();
        assert_eq!(
            handler.0,
            app.updated_lock.handlers.active[&format!("entry#{name}")]
        );
    }
}

#[test]
fn writer_tuples_resolve_to_one_clause_of_locked_handler_alternatives() {
    use commonfabric_core_ir::plan::{AtomParameter, atom_kind};
    let source = r#"
        import {pattern, handler, type PatternState, type WriteAuthorizedBy} from "@commonfabric/pattern-language";
        const edit = handler<string, {body: string}>((body,s) => {s.body = body});
        const erase = handler<void, {body: string}>((_,s) => {s.body = ""});
        type Reviewed<W> = WriteAuthorizedBy<string,W>;
        interface State {body: Reviewed<readonly [typeof edit, typeof erase]>}
        export const App = pattern((s: PatternState<State>) => ({edit: edit(s), erase: erase(s)}));
    "#;
    let mut req = request(source);
    let (compiled, plan) = accepted(&req);
    let policy = plan
        .policies
        .values()
        .find_map(|p| p.authorized_writers.as_ref())
        .unwrap();
    assert_eq!(policy.clauses.len(), 1);
    let atoms = &policy.clauses.first().unwrap().alternatives;
    assert_eq!(atoms.len(), 2);
    for name in ["edit", "erase"] {
        let value = i64::from(compiled.updated_lock.handlers.active[&format!("entry#{name}")]);
        assert!(atoms.iter().any(
            |a| a.kind == atom_kind::HANDLER && a.parameters == [AtomParameter::Int { value }]
        ));
    }
    req.lock = Some(compiled.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    req.modules.insert(
        req.entry.clone(),
        source.replace(
            "typeof edit, typeof erase",
            "typeof erase, typeof edit, typeof edit",
        ),
    );
    assert_eq!(accepted(&req).0.plan_bytes, compiled.plan_bytes);
    for invalid in ["", "typeof edit, string"] {
        refused(
            &request(&source.replace("typeof edit, typeof erase", invalid)),
            "PLAN-50",
        );
    }
}

#[test]
fn reverse_stages_compile_in_lists_outputs_and_value_expressions() {
    for output in [
        "[UI]:<div>{s.items.toReversed().map(item=><span>{item.n}</span>)}</div>",
        "values:s.items.toReversed().map(item=>item.n)",
        "last:s.items.toReversed().at(0)",
        "copy:[1,2,1].toReversed()",
    ] {
        accepted(&request(&format!(
            r#"
        import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
        interface Item {{ n:number }}
        export const List=pattern((s:PatternState<{{items:Item[]}}>)=>({{{output}}}));
        "#
        )));
    }
}

#[test]
fn templates_accept_inferred_and_annotated_printable_alternatives() {
    accepted(&request(
        r#"
        import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
        export const Counter=pattern((s:PatternState<{n:number}>)=>{
            const n=s.n;
            const suffix=n===1?"st":n===2?"nd":n===3?"rd":"th";
            const mixed:string|number=n>0?"positive":n;
            return {label:`${n}${suffix}`,[UI]:<span>{`${mixed}${suffix}`}</span>};
        });
    "#,
    ));
}

#[test]
fn collection_read_methods_verify_in_both_compiler_hosts() {
    for expression in [
        "xs.flatMap((x,i)=>[x,i]).flat()",
        "[[xs]].flat(2)",
        "xs.entries().map(([i,x])=>i+x)",
        "xs.findIndex(x=>x===1)",
        "xs.findLastIndex(x=>x===1)",
        "xs.reduce((a,x)=>a+x,0)",
        "xs.reduceRight((a,x)=>a-x,0)",
        "xs.filter((x,i)=>x>i).map((x,i)=>i+x)",
        "Array.from(xs,(x,i)=>x+i)",
        "Array.from(s.items,r=>r.n)",
        "s.items.join('/')",
        "s.items.some(r=>s.items.indexOf(r)===s.items.lastIndexOf(r))",
    ] {
        accepted(&request(&format!(
            r#"
        import {{pattern,type PatternState}} from '@commonfabric/pattern-language';
        interface Row {{n:number}}
        export const Read=pattern((s:PatternState<{{items:Row[]}}>)=>{{
            const xs=[1,2,1];
            return {{result:{expression}}};
        }});
        "#
        )));
    }
}

#[test]
fn an_output_carries_private_fields_and_computed_windows() {
    for (expression, read) in [
        ("s.items.reduce((sum,r)=>sum+r.n,0)", "n"),
        ("s.items.flatMap(r=>[r.n])", "n"),
        ("s.items.map(r=>r.n).join()", "n"),
        ("s.items.findIndex(r=>r.n>0)", "n"),
        ("s.items.slice(0,s.limit+1).map(r=>r.title)", "limit"),
    ] {
        private_output(
            &request(&format!(
                r#"
        import {{pattern,type PatternState,type Confidential}} from '@commonfabric/pattern-language';
        type Team=readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:"alice"}}];
        interface Item {{title:string;n:Confidential<number,Team>}}
        export const Read=pattern((s:PatternState<{{items:Item[];limit:Confidential<number,Team>}}>)=>({{result:{expression}}}));
        "#
            )),
            read,
        );
    }
}

#[test]
fn maintained_lists_explain_why_a_position_is_unavailable() {
    for pipeline in [
        "map((r,i)=><li>{i}</li>)",
        "filter((r,i)=>i>0).map(r=><li>{r.n}</li>)",
    ] {
        let error = refused(
            &request(&format!(
                r#"
        import {{pattern,type PatternState,UI}} from '@commonfabric/pattern-language';
        interface Item {{n:number}}
        export const Read=pattern((s:PatternState<{{items:Item[]}}>)=>({{[UI]:<ul>{{s.items.{pipeline}}}</ul>}}));
        "#
            )),
            "PLAN-61",
        );
        assert!(error.message.contains("index"), "{error:?}");
    }
}

#[test]
fn for_each_does_not_authorize_state_writes_in_a_projection() {
    refused(
        &request(
            r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        export const Read=pattern((s:PatternState<{total:number}>)=>{
            [1,2].forEach(x=>{s.total+=x;});
            return {total:s.total};
        });
    "#,
        ),
        "Type error",
    );
}

#[test]
fn a_callback_with_an_index_reads_the_whole_collection() {
    let source = r#"
        import {pattern,type PatternState} from '@commonfabric/pattern-language';
        interface Item {n:number}
        export const Read=pattern((s:PatternState<{items:Item[]}>)=>({
            result:s.items.slice(1).map((x,i)=>i+x.n)
        }));
    "#;
    let operators = |source: &str| {
        let (analyzed, plan) = accepted(&request(source));
        assert!(analyzed.diagnostics.iter().any(|d| d.rule == "VIEW-11"));
        let nodes = plan.queries.values().flat_map(|query| &query.nodes);
        nodes
            .map(|node| std::mem::discriminant(&node.operator))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        operators(source),
        operators(&source.replace("s.items.slice", "Array.from(s.items).slice"))
    );
}

#[test]
fn a_private_read_carried_between_for_each_iterations_stays_private() {
    let source = r#"
        import {pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
        type Team=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"alice"}];
        interface Item {n:Confidential<number,Team>}
        export const Read=pattern((s:PatternState<{items:Item[]}>)=>{
            let last=0;
            let previous=0;
            s.items.forEach(r=>{previous=last;last=r.n;});
            return {previous};
        });
    "#;
    private_output(&request(source), "n");
}

#[test]
fn t_lang_23_tasting_sheet() {
    use commonfabric_core_ir::plan::*;
    let (_, p) = accepted(&request(include_str!("fixtures/tasting.tsx")));
    let offers: Vec<_> = p.inputs.values().filter_map(|i| i.wish.as_ref()).collect();
    assert_eq!(offers.len(), 2);
    for name in ["taster", "tasterChooser"] {
        assert!(offers.contains(&&WishSpec {
            source: WishSource::Home,
            name: name.into()
        }));
    }
}

#[test]
fn t_lang_23_invalid_wishes() {
    for (declarations, body) in [
        (
            "interface Row { x:Wish<string,'space','x'> } interface Input { xs:Row[] }",
            "<p/>",
        ),
        ("interface Input { x:Wish<string,'space',string> }", "<p/>"),
        ("interface Input { x:Wish<string,'other','x'> }", "<p/>"),
        (
            "interface Input { x:PerSpace<Wish<string,'home','x'>> }",
            "<p/>",
        ),
        (
            "interface Input { x:Wish<PerSession<string>,'home','x'> }",
            "<p/>",
        ),
        (
            "interface Row { x:string } interface Input { xs:Wish<Row[],'space','xs'> }",
            "<p>{s.xs.map(r=><span>{r.x}</span>)}</p>",
        ),
    ] {
        let source = format!(
            "import {{pattern,UI,type Wish,type PerSpace,type PerSession,type PatternState}} from '@commonfabric/pattern-language'; {declarations} export const App=pattern((s:PatternState<Input>)=>({{[UI]:{body}}}));"
        );
        assert!(
            matches!(parity(&request(&source)), CompileResponse::Rejected(_)),
            "{source}"
        );
    }
}

#[test]
fn t_lang_23_guarded_offer() {
    let (_, plan) = accepted(&request(
        r#"
import {pattern,UI,isReady,isUnavailable,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Input { x:Wish<string,"home","fruit"> }
export const App=pattern((s:PatternState<Input>)=>({
[UI]:<div><p>{isReady(s.x)?s.x:"waiting"}</p><p>{isUnavailable(s.x)?"missing":"present"}</p></div>
}));"#,
    ));
    assert!(
        plan.queries
            .values()
            .any(|q| q.viewer_dependent && !q.guards.is_empty())
    );
}

/// A page shows one place for each row of a list, so a method that gives another
/// number of places, or a place for an index, is refused with what to write.
#[test]
fn a_list_on_a_page_names_the_methods_that_it_does_not_have() {
    for (list, message) in [
        (
            "s.rows.flatMap(row=>row.tags).map(tag=><li>{tag}</li>)",
            "flatten values outside JSX",
        ),
        (
            "s.rows.map(row=>row.tags).flat().map(tag=><li>{tag}</li>)",
            "flatten values outside JSX",
        ),
        (
            "s.rows.entries().map(([i,row])=><li>{row.text}</li>)",
            "use entries on an array snapshot outside JSX",
        ),
        (
            "s.rows.toSorted().map(row=><li>{row.text}</li>)",
            "provide a sorting comparator",
        ),
    ] {
        let source = format!(
            r#"import {{pattern,UI,type Default,type PatternState}} from "@commonfabric/pattern-language";
type State={{rows:Default<{{text:string;tags:string[]}}[],[]>}};
export default pattern((s:PatternState<State>)=>({{[UI]:<ul>{{{list}}}</ul>}}));"#
        );
        refused_with(&request(&source), message, list);
    }
}

/// A list callback runs in a query of its own, which gets the guarded input as an
/// argument.
#[test]
fn a_list_callback_asks_whether_a_wish_has_a_value() {
    let source = r#"
import {isReady,isRefused,isUnavailable,pattern,UI,type Default,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {rows:Default<{text:string}[],[]>;own:Wish<string,"home","name">;board:Wish<{text:string}[],"home","board">};
export default pattern((s:PatternState<State>)=>(RESULT));
"#;
    for own in ["own:", "own?:"] {
        for (result, values) in [
            (
                r#"{out:s.rows.map(row=>({text:isUnavailable(s.own)?"away":row.text}))}"#,
                1,
            ),
            (
                r#"{out:s.rows.map(row=>({text:isReady(s.own)?row.text:"away"}))}"#,
                1,
            ),
            (
                r#"{out:s.rows.map(row=>({text:isRefused(s.own)?"away":row.text}))}"#,
                1,
            ),
            (
                r#"{out:s.rows.filter(row=>isReady(s.own)).map(row=>({text:row.text}))}"#,
                1,
            ),
            (
                r#"{out:s.rows.filter(row=>isReady(s.board)).map(row=>({text:row.text}))}"#,
                1,
            ),
            // The first stage reads the value that only the second one tests.
            (
                r#"{[UI]:<ul>{s.rows.map(row=>({text:s.own})).filter(row=>isReady(s.own)).map(row=><li>{row.text}</li>)}</ul>}"#,
                2,
            ),
            (
                r#"{[UI]:<ul>{s.rows.map(row=><li>{isUnavailable(s.own)?"away":s.own}</li>)}</ul>}"#,
                2,
            ),
            (
                r#"{[UI]:<ul>{s.rows.map(row=><li>{isReady(s.board)?s.board.length:0}</li>)}</ul>}"#,
                2,
            ),
            (
                r#"{[UI]:<ul>{s.rows.filter(row=>isReady(s.board)).map(row=><li>{row.text}</li>)}</ul>}"#,
                1,
            ),
            (
                r#"{[UI]:<ul>{s.rows.filter(row=>isReady(s.own)).map(row=><li>{s.own}</li>)}</ul>}"#,
                2,
            ),
        ] {
            let source = source.replace("own:", own).replace("RESULT", result);
            let (_, plan) = accepted(&request(&source));
            let arguments = plan
                .queries
                .values()
                .flat_map(|query| &query.nodes)
                .filter_map(|node| match &node.operator {
                    Operator::Project { arguments, .. } => Some(arguments),
                    _ => None,
                })
                .flatten()
                .filter(|argument| matches!(argument, QueryArgument::GuardedParameter { .. }));
            assert_eq!(arguments.count(), values, "{own} {result}");
        }
    }
    // The test has to be in a stage that the output reads.
    let source = source.replace(
        "RESULT",
        r#"{out:s.rows.filter(row=>isReady(s.board)).map(row=>({text:row.text}))}"#,
    );
    let (_, mut plan) = accepted(&request(&source));
    assert!(verify_plan(&plan).is_ok());
    let tests = |operator: &Operator| match operator {
        Operator::Project {
            from, arguments, ..
        } if matches!(
            arguments[..],
            [QueryArgument::GuardedParameter {
                available: true,
                ..
            }]
        ) =>
        {
            Some(from.clone())
        }
        _ => None,
    };
    let mut queries = plan.queries.values_mut();
    let (nodes, stage, before) = queries
        .find_map(|query| {
            let mut stages = query.nodes.iter().enumerate();
            let (stage, before) = stages.find_map(|(i, node)| Some((i, tests(&node.operator)?)))?;
            Some((&mut query.nodes, stage, before))
        })
        .unwrap();
    match &mut nodes[stage + 1].operator {
        Operator::Project { from, .. } | Operator::Map { from, .. } => *from = before,
        operator => panic!("{operator:?}"),
    }
    assert_eq!(
        verify_plan(&plan).map(|_| ()),
        Err(PlanRejection::InvalidInputKind)
    );
}

#[test]
fn t_lang_23_guarded_collection_count() {
    let (_, plan) = accepted(&request(
        r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Row { x:string }
interface Input { xs:Wish<Row[],"space","fruit"> }
export const App=pattern((s:PatternState<Input>)=>({[UI]:<p>{isReady(s.xs)?s.xs.length:0}</p>}));"#,
    ));
    assert!(plan.queries.values().any(|q| !q.guards.is_empty()));
}

#[test]
fn rows_share_a_variable_that_no_row_changes() {
    let source = r#"
import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface Item { n:number }
interface Input { xs:Item[]; parts:Item[] }
export const App=pattern((s:PatternState<Input>)=>({[UI]:<ul>{s.xs.map(x=>{
    VARIABLE
    return <li>{x.n>1 ? total : 0}</li>;
})}</ul>}));"#;
    for (variable, shared) in [
        ("let total=s.parts.filter(p=>p.n>1).length;", true),
        (
            "let own=x.n; let total=s.parts.filter(p=>p.n>own).length;",
            false,
        ),
        ("let total=s.parts.filter(p=>p.n>x.n).length;", false),
    ] {
        let (_, plan) = accepted(&request(&source.replace("VARIABLE", variable)));
        assert_eq!(shared_parameters(&plan).is_some(), shared, "{variable}");
    }
}

/// The number of parameters of the function that makes the rows, if they share
/// work. `rows` stands for the list in the page.
fn row_parameters(rows: &str) -> Option<usize> {
    let page = shared_page(&format!("<ul>{{{rows}}}</ul>"));
    let (_, plan) = accepted(&page);
    shared_parameters(&plan)
}

fn shared_page(ui: &str) -> CompileRequest {
    let fields = numbered(62, "", |k| format!("f{k}:number;"));
    request(&format!(
        r#"
import {{pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
interface Item {{ n:number }}
interface Input {{ xs:Item[]; words:string[]; {fields} }}
function count(items:readonly Item[],n:number):number {{let c=0;for(const item of items)if(item.n>n)c+=1;return c;}}
export const App=pattern((s:PatternState<Input>)=>({{[UI]:<main>{ui}</main>}}));"#
    ))
}

fn shared_parameters(plan: &ExecutablePlan) -> Option<usize> {
    use commonfabric_core_ir::plan::{Operator, QueryArgument};
    let nodes = plan.queries.values().flat_map(|query| &query.nodes);
    let mut counts = nodes.filter_map(|node| match &node.operator {
        Operator::Project {
            arguments,
            function,
            ..
        } if QueryArgument::shared_function(arguments).is_some() => {
            Some(plan.functions[function.0 as usize].body.parameters.len())
        }
        _ => None,
    });
    counts.next()
}

fn numbered(count: usize, separator: &str, text: impl Fn(usize) -> String) -> String {
    (0..count).map(text).collect::<Vec<_>>().join(separator)
}

#[test]
fn rows_share_more_values_than_a_function_has_parameters() {
    // The parameters are the words, the shared values and the row.
    for (count, parameters) in [(61, 63), (62, 64), (63, 64), (200, 64)] {
        let numbers = numbered(count, ",", |k| k.to_string());
        let rows = format!(
            "s.xs.map(x=><li>{{[{numbers}].map(k=><i>{{s.words.indexOf(`${{k}}`)+x.n}}</i>)}}</li>)"
        );
        assert_eq!(row_parameters(&rows), Some(parameters), "{count}");
    }
    let values = numbered(70, "", |k| format!("const v{k}=s.words.indexOf('{k}');"));
    // One expression can hold only so many operators.
    let groups = numbered(7, "", |group| {
        let compared = numbered(10, "&&", |k| format!("x.n!==v{}", 10 * group + k));
        format!("const g{group}={compared};")
    });
    let filter = format!(
        "s.xs.filter(x=>{{{} {groups} return {};}}).map(x=><li>{{x.n}}</li>)",
        values,
        numbered(7, "&&", |group| format!("g{group}"))
    );
    assert_eq!(row_parameters(&filter), Some(64));
}

#[test]
fn rows_share_values_beside_many_direct_inputs() {
    // The parameters are the inputs, the words, the shared values and the row.
    for (inputs, parameters) in [(60, Some(64)), (61, Some(64)), (62, None)] {
        let direct = numbered(inputs, "", |k| format!("<i>{{s.f{k}+x.n}}</i>"));
        let shared = "{s.words.indexOf('a')+x.n}{s.words.indexOf('b')+x.n}";
        let rows = format!("s.xs.map(x=><li>{direct}{shared}</li>)");
        assert_eq!(row_parameters(&rows), parameters, "{inputs}");
    }
}

#[test]
fn rows_share_many_values_on_either_side_of_a_step_that_can_throw() {
    let values = numbered(70, "", |k| format!("const v{k}=s.words.indexOf('{k}');"));
    let cells = numbered(70, "", |k| format!("<i>{{v{k}+x.n}}</i>"));
    for (before, after) in [
        ("if (s.words.length>9) throw new Error('long');", ""),
        ("", "if (v0>3) throw new Error('late');"),
    ] {
        let rows = format!("s.xs.map(x=>{{{before}{values}{after} return <li>{cells}</li>;}})");
        assert_eq!(row_parameters(&rows), Some(64), "{before}{after}");
    }
}

#[test]
fn rows_repeat_their_work_if_no_record_can_hold_it() {
    // A list of rows can be longer than any list in a record.
    for (count, parameters) in [(4, Some(6)), (63, None)] {
        let lists = numbered(count, "", |k| {
            format!("const l{k}=s.xs.filter(y=>y.n>{k});")
        });
        let cells = numbered(count, "", |k| format!("<i>{{count(l{k},x.n)}}</i>"));
        let page = shared_page(&format!(
            "{{s.xs.map(x=>{{{lists} return <li>{cells}</li>;}})}}"
        ));
        let (build, plan) = accepted(&page);
        assert_eq!(shared_parameters(&plan), parameters, "{count}");
        // The author learns that the work is repeated.
        let notices = build
            .diagnostics
            .iter()
            .map(|d| (&d.severity, d.rule.as_str()));
        let expected = parameters
            .is_none()
            .then_some((&Severity::Notice, "PLAN-106"));
        assert_eq!(notices.collect::<Vec<_>>(), Vec::from_iter(expected));
    }
}

#[test]
fn code_that_uses_too_many_values_is_refused_at_its_line() {
    let compile = |count: usize, case: usize| {
        let fields = numbered(count, "", |k| format!("f{k}:number;"));
        let cells =
            |of: &str, plus: &str| numbered(count, "", |k| format!("<i>{{{of}f{k}{plus}}}</i>"));
        let parameters = numbered(count, ",", |k| format!("f{k}:number"));
        let sum = numbered(count, "", |k| format!("t+=f{k};"));
        let handled = numbered(count, "", |k| format!("s.sum+=s.f{k};"));
        let arguments = numbered(count, ",", |k| k.to_string());
        let (function, handler, page) = match case {
            0 => (String::new(), String::new(), cells("s.", "")),
            1 => (
                String::new(),
                String::new(),
                format!("{{s.xs.map(x=><li>{}</li>)}}", cells("s.", "+x.n")),
            ),
            2 => (
                format!(
                    "function add({parameters}):number {{let t=0;for(const n of [1,2])t+=n;{sum}return t;}}"
                ),
                String::new(),
                format!("{{add({arguments})}}"),
            ),
            3 => (
                String::new(),
                String::new(),
                format!(
                    "{{s.xs.filter(x=>[{}].includes(1)).map(x=><li>{{x.n}}</li>)}}",
                    numbered(count, ",", |k| format!("s.f{k}+x.n"))
                ),
            ),
            _ => (
                String::new(),
                format!("const save=handler<void,Input>((_,s)=>{{{handled}}});"),
                "<button onClick={save(s)}>Save</button>".into(),
            ),
        };
        request(&format!(
            r#"import {{handler,pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
interface Item {{ n:number }}
interface Input {{ xs:Item[]; sum:number; {fields} }}
{function}
{handler}
export const App=pattern((s:PatternState<Input>)=>({{[UI]:<ul>
{page}
</ul>}}));"#
        ))
    };
    // The page, a row in it, a function, a filter and a handler. A row is one
    // value for its callback, and an event and `sum` are two for the handler.
    let cases = [(6, 64), (7, 63), (4, 64), (7, 63), (5, 62)];
    for (case, (line, most)) in cases.into_iter().enumerate() {
        accepted(&compile(most, case));
        let error = refused(&compile(most + 1, case), "PLAN-61");
        assert_eq!(error.line, line, "{error:?}");
        assert!(error.message.contains("at most 64"), "{error:?}");
    }
}

#[test]
fn a_value_that_rows_share_keeps_the_guard_of_a_wish() {
    use commonfabric_core_ir::plan::{Operator, QueryArgument};
    let (_, plan) = accepted(&request(
        r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Item { n:number }
interface Input { xs:Wish<Item[],"home","items">; parts:Item[] }
export const App=pattern((s:PatternState<Input>)=>{
    const sizes=s.parts.map(p=>p.n+1);
    return {[UI]:<ul>{isReady(s.xs)&&s.xs.map(x=>
        <li>{sizes.filter(size=>size>x.n).length}</li>)}</ul>};
});"#,
    ));
    let guarded = plan.queries.values().any(|query| {
        query.nodes.iter().any(|node| {
            let Operator::Project { arguments, .. } = &node.operator else {
                return false;
            };
            QueryArgument::shared_function(arguments)
                .is_some_and(|shared| query.guards.iter().any(|guard| guard.consumer == shared))
        })
    });
    assert!(guarded);
}

#[path = "fixtures/v2.rs"]
mod v2;

#[test]
fn conditional_event_keeps_the_handler_bound_without_exporting_it() {
    for branch in [
        "allowed ? move : undefined",
        "allowed ? undefined : act(s)",
        "allowed ? ()=>move() : undefined",
    ] {
        let (a, plan) = accepted(&request(
            &v2::CONDITIONAL.replace("allowed ? move : undefined", branch),
        ));
        let h = &plan.handlers
            [&commonfabric_core_ir::plan::HandlerId(a.updated_lock.handlers.active["entry#act"])];
        assert!(h.bound);
        assert!(h.exported_verb.is_none());
    }
}

#[test]
fn repeated_conditional_actions_keep_distinct_arms_without_changing_the_lock() {
    use commonfabric_core_ir::plan::{TemplateId, TemplateNode, ViewId};
    let mut req = request(
        r#"
        import { handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
        const select = handler<{ item: string }, {}>(() => {});
        export const Options = pattern((s: PatternState<{}>) => {
            const choose = select(s);
            const items = ["Red", "Blue"];
            return { [UI]: <div>{items.map(item =>
                <button onClick={item !== "" ? () => choose({item}) : undefined}>{item}</button>
            )}</div> };
        });
        "#,
    );
    let mut lock = accepted(&req).0.updated_lock;
    let view = ViewId(lock.root_view_id().unwrap());
    *lock.templates.active.get_mut("entry#Options.[UI]").unwrap() = u32::MAX;
    lock.templates.retired.push(u32::MAX - 1);
    req.lock = Some(lock.clone());
    req.lock_mode = LockMode::Check;
    let (compiled, plan) = accepted(&req);
    assert_eq!(compiled.updated_lock, lock);
    assert_eq!(plan.views[&view].template, Some(TemplateId(u32::MAX)));
    assert!(!plan.templates.contains_key(&TemplateId(u32::MAX - 1)));
    let TemplateNode::Element { children, .. } = &plan.templates[&TemplateId(u32::MAX)].root else {
        panic!("expected the options container")
    };
    let [TemplateNode::Fragment { children }] = children.as_slice() else {
        panic!("expected the expanded tuple")
    };
    let mut ids = std::collections::BTreeSet::new();
    for child in children {
        let TemplateNode::Region { arms, .. } = child else {
            panic!("expected one conditional event per item")
        };
        ids.extend(arms.values().copied());
    }
    assert_eq!(ids.len(), 4);
}

#[test]
fn a_literal_null_view_arm_reuses_the_empty_fragment_plan_and_lock() {
    let source = r#"
        import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
        export const App = pattern((s: PatternState<{ ready: boolean; busy: boolean }>) => ({
            [UI]: <div>
                {s.ready ? <strong>Ready</strong> : null}
                {s.busy ? (null) : (s.ready ? <span>Go</span> : null)}
                {s.busy && <i>Busy</i>}
            </div>
        }));
    "#;
    let (explicit, _) = accepted(&request(&source.replace("null", "<></>")));
    let mut req = request(source);
    req.lock_mode = LockMode::Check;
    req.lock = Some(explicit.updated_lock.clone());
    let (implicit, _) = accepted(&req);
    assert_eq!(implicit.updated_lock, explicit.updated_lock);
    assert_eq!(implicit.plan_bytes, explicit.plan_bytes);
}

#[test]
fn a_side_of_a_conditional_view_can_be_null_or_undefined() {
    let source = r#"
        import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
        export const App = pattern((s: PatternState<{ ready: boolean }>) => ({
            [UI]: <div>{s.ready ? "Ready" : null}</div>
        }));
    "#;
    let helper = "const text = (x: boolean): string | null => x ? \"Ready\" : null;";
    let called = source.replace("s.ready ? \"Ready\" : null", "text(s.ready)");
    let called = called.replace("export const App", &format!("{helper} export const App"));
    for source in [source.to_string(), called] {
        accepted(&request(&source));
    }
    let view = source.replace("\"Ready\"", "<span>Ready</span>");
    accepted(&request(&view));
    accepted(&request(&view.replace("null", "undefined")));
    refused(&request(&view.replace("null", "(null as null)")), "PLAN-14");
}

#[test]
fn flattened_tagged_union_has_a_case_for_each_literal() {
    let (_, plan) = accepted(&request(v2::TAGS));
    assert!(
        plan.types.iter().any(
            |t| matches!(t, commonfabric_core_ir::plan::TypeDef::Union{cases} if cases.len()==4)
        )
    );
}

#[test]
fn written_handler_and_identical_inherited_policy_link_to_the_writer() {
    let (_, plan) = accepted(&request(v2::WRITER));
    assert!(
        plan.policies
            .values()
            .any(|p| p.authorized_writers.is_some())
    );
}

/// LABEL-103. A page can name the writers of a list and give the list to a card. No
/// handler of the card's plan is one of them.
#[test]
fn a_card_gets_a_list_whose_writer_is_a_handler_of_the_page() {
    use commonfabric_core_ir::plan::atom_kind;
    let source = r#"
        import {UI,handler,pattern,type InstanceRef,type JSX,type PatternState,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
        interface Line {text:string}
        interface Shown {[UI]:JSX.Element}
        type Given = {lines:Line[]};
        const add = handler<{text:string},Given>(({text},s)=>{s.lines.push({text});});
        const Card = pattern((s:PatternState<Given>)=>({add:add(s),[UI]:<p>{s.lines.length}</p>}));
        type State = {lines:WriteAuthorizedBy<Line[],typeof own>;card?:InstanceRef<Shown>};
        const own = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
        const make = handler<void,State>((_,s)=>{const card:InstanceRef<Shown>=Card({lines:s.lines});s.card=card;});
        export const Page = pattern((s:PatternState<State>)=>({own:own(s),make:make(s),[UI]:<p>{s.card}</p>}));
    "#;
    let (compiled, page) = linked(&request(source));
    let writers = |plan: &ExecutablePlan| {
        let policies = plan.policies.values();
        let mut writers = policies.filter_map(|p| p.authorized_writers.clone());
        let found = writers.next().expect("the list names its writers");
        assert_eq!(found.clauses.len(), 1);
        found.clauses.first().unwrap().alternatives.clone()
    };
    let own = writers(&page);
    assert_eq!(own.len(), 1);
    assert_eq!(own.iter().next().unwrap().kind, atom_kind::HANDLER);
    let card = &compiled.links[0];
    let (card, _) = decode_hashed_executable(&card.plan_bytes).unwrap();
    assert!(writers(&card).is_empty());

    // The list of a pattern itself has to name one of its own handlers.
    let mut own = source.replace("own:own(s),", "");
    own = own.replace("Card({lines:s.lines})", "Card({lines:[]})");
    refused(&request(&own), "PLAN-50");
}

#[test]
fn writable_keeps_its_scoped_policy_and_default() {
    let (_, plan) = accepted(&request(
        r#"
    import {pattern,type PatternState,type PerSpace,type Writable,type MaxConfidentiality,type Default} from '@commonfabric/pattern-language';
    interface State {n:PerSpace<Writable<MaxConfidentiality<Default<number,7>,readonly []>>>}
    export const App=pattern((s:PatternState<State>)=>({n:s.n.get()}));
    "#,
    ));
    assert!(plan.relations.values().any(|r| {
        r.scope == Scope::PerSpace
            && r.fields
                .values()
                .any(|f| f.default.is_some() && f.write_ceiling.is_some())
    }));
}

#[test]
fn conditional_actions_share_children_and_keep_payloads_on_the_chosen_branch() {
    let src = r#"
        import {handler,pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        interface State {allowed:boolean; n:number}
        const set=handler<{n:number},State>(({n},s)=>{s.n=n;});
        const reset=handler<{},State>((_,s)=>{s.n=0;});
        export const App=pattern((s:PatternState<State>)=>{
            const change=set(s);
            const clear=reset(s);
            return {[UI]:<div>
                <button onClick={s.allowed ? ()=>change({n:s.n+1}) : s.n>0 ? ()=>change({n:0}) : undefined}
                    onInput={s.n>1 ? clear : undefined}>{s.n}{s.allowed && <span>Ready</span>}</button>
                <button onClick={undefined}>Wait</button>
            </div>};
        });
    "#;
    accepted(&request(src));
    assert!(matches!(
        parity(&request(&src.replace("s.n>1 ? clear", "s.n>1 ? 3"))),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn shared_literal_field_cannot_select_a_tagged_case() {
    accepted(&request(
        r#"
        import {handler,pattern,type PatternState,UI} from '@commonfabric/pattern-language';
        type Entry={common:"x";kind:"a"|"b";n:number}|{common:"x";kind:"c";msg:string};
        type State={n:number};
        const set=handler<{item:Entry},State>(({item},s)=>{if(item.kind==="c"){s.n=item.msg.length;}});
        export const App=pattern((s:PatternState<State>)=>{
            const update=set(s);
            return {[UI]:<button onClick={()=>update({item:{common:"x",kind:"c",msg:"ok"}})}>Set</button>};
        });
    "#,
    ));
}

#[test]
fn stored_text_references_survive_the_codec_and_reject_forged_operations() {
    use commonfabric_core_ir::plan::{LibraryOpId, StorageClass};
    let source = r#"
import {type Text,type TextRange,type FieldAnchors,anchorsOf,type Default,type PatternState,pattern,handler,UI} from "@commonfabric/pattern-language";
interface Note {body:Default<Text,"abc">;mark?:TextRange}
const stamp=handler<void,Note>((_,s)=>{
 const points:FieldAnchors=anchorsOf(s.body);
 s.mark=s.body.range(1,2);
 s.body.applyChanges([{from:1,to:2,insert:"ok"}]);
});
export const Pad=pattern((s:PatternState<Note>)=>({[UI]:<cf-code-editor $value={s.body}/>,body:s.body,stamp:stamp(s),version:s.body.version}));
"#;
    let (_, plan) = accepted(&request(source));
    assert_eq!(plan.interface.text_editors.len(), 1);
    assert_eq!(plan.interface.text_exports.len(), 1);
    let mut changed = plan.clone();
    for field in changed
        .relations
        .values_mut()
        .flat_map(|r| r.fields.values_mut())
    {
        field.storage = StorageClass::Column;
    }
    assert!(verify_plan(&changed).is_err());
    let mut changed = plan;
    let args = changed
        .functions
        .iter_mut()
        .flat_map(|f| f.body.instructions.iter_mut())
        .find_map(|i| match &mut i.operation {
            Operation::Library {
                op: LibraryOpId::TEXT_ANCHORS,
                arguments,
                ..
            } => Some(arguments),
            _ => None,
        })
        .unwrap();
    args.clear();
    assert!(verify_plan(&changed).is_err());
    for bad in [
        source.replace("Default<Text", "Default<string"),
        source.replace("anchorsOf(s.body)", "anchorsOf(s.body.slice(1))"),
        source.replace("s.body.range(1,2)", "s.body.range(1,\"2\")"),
        source.replace("insert:\"ok\"", "insert:9"),
        source.replace(
            "FieldAnchors=anchorsOf(s.body)",
            "FieldAnchors=s.body.version",
        ),
    ] {
        assert!(
            matches!(parity(&request(&bad)), CompileResponse::Rejected(_)),
            "{bad}"
        );
    }
}

#[test]
fn member_text_resolves_the_provider_reference_and_refuses_a_computed_string() {
    let source = r#"
    import {pattern,UI,type Text,type Default,type InstanceRef,type PatternState} from '@commonfabric/pattern-language';
    interface NoteBody {body:Text}
    export const Note=pattern((s:PatternState<{body:Default<Text,"draft">}>)=>({
        body:s.body,[UI]:<article>{s.body.trim()}</article>
    }));
    export const Adapter=pattern((s:PatternState<{item:InstanceRef<NoteBody>}>)=>({[UI]:<section>{s.item.body}{s.item}</section>}));
    export const App=pattern((s:PatternState<{}>)=>{
      const note=Note({});
      return {[UI]:<div><Adapter item={note}/></div>};
    });
    export default App;"#;
    let (app, _) = linked(&request(source));
    let adapter = child_plan(&app, "Adapter");
    let note = child_plan(&app, "Note");
    let reader = verify_plan(&adapter).unwrap();
    let provider = verify_plan(&note).unwrap();
    let (&id, contract) = adapter.interface.text_contracts.iter().next().unwrap();
    let field = *contract.keys().next().unwrap();
    let input = reader.member_text(id, field, &provider, false).unwrap();
    assert_eq!(Some(&input), note.interface.text_exports.values().next());
    assert!(reader.member_text(id, field, &provider, true).is_err());
    let mut forged = note.clone();
    forged.interface.text_exports.clear();
    assert!(verify_plan(&forged).is_err());
    assert!(matches!(
        parity(&request(
            &source.replace("body:s.body,", "body:s.body.trim(),")
        )),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn a_guard_asks_whether_a_member_of_an_instance_is_syncing() {
    use commonfabric_core_ir::plan::LibraryOpId;
    let source = r#"
import {pattern,UI,isSyncing,isUnavailable,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
interface Entry { target:InstanceRef<{name?:string}> }
const label = (entry:Entry): string => isSyncing(entry.target.name) ? "Loading"
    : isUnavailable(entry.target.name) ? "Unavailable" : entry.target.name ?? "Unnamed";
export default pattern((s:PatternState<{xs:Entry[]; one:InstanceRef<{name:string}>}>)=>({[UI]:<div>
    {s.xs.map(entry=><p>{label(entry)}</p>)}
    <p>{isSyncing(s.one.name) ? "Loading" : "Settled"}</p>
</div>}));"#;
    let (_, plan) = accepted(&request(source));
    for kind in [LibraryOpId::MEMBER_SYNCING, LibraryOpId::MEMBER_UNAVAILABLE] {
        let reads = plan.functions.iter().any(|function| {
            function.body.contains_op(|op| {
                matches!(op, Operation::Library { op, .. }
                    if op.member_parts().is_some_and(|(found, ..)| found == kind))
            })
        });
        assert!(reads, "{kind:#x}");
    }

    // Only the runtime can give this reason, and only for another instance.
    refused_with(
        &request(&source.replace("isSyncing(s.one.name)", "isSyncing(s.xs.length)")),
        "check a member of a referenced instance",
        "a count of the pattern's own rows",
    );
}

#[test]
fn system_wished_list_guards_its_own_query() {
    use commonfabric_core_ir::plan::Operator;
    let source = r#"
import {pattern,UI,isReady,isUnavailable,isRefused,isSyncing,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Piece { name:string }
interface Input { xs:Wish<Piece[],"home","favorites"> }
export default pattern((s:PatternState<Input>)=>({[UI]:<div>
    {isUnavailable(s.xs) && <p>Unavailable</p>}
    {isReady(s.xs) && s.xs.filter(p=>p.name!=="").map(p=><span>{p.name}</span>)}
</div>}));"#;
    accepted(&request(
        &source
            .replace(r#""home","favorites""#, r#""space","mentionable""#)
            .replace(r#".filter(p=>p.name!=="")"#, ""),
    ));
    refused(
        &request(
            &source
                .replace("xs:Wish", r#"other:Wish<string,"home","others">; xs:Wish"#)
                .replace("isReady(s.xs)", "isReady(s.other)"),
        ),
        "PLAN-61",
    );
    for guard in ["isUnavailable", "isRefused", "isSyncing"] {
        let (_, plan) = accepted(&request(
            &source.replace("isUnavailable(s.xs)", &format!("{guard}(s.xs)")),
        ));
        let q = plan
            .queries
            .values()
            .find(|q| {
                q.nodes
                    .iter()
                    .any(|n| matches!(n.operator, Operator::Input { .. }))
            })
            .unwrap();
        assert!(q.viewer_dependent && !q.guards.is_empty());
        let mut unguarded = plan.clone();
        for query in unguarded.queries.values_mut().filter(|q| {
            q.nodes
                .iter()
                .any(|n| matches!(n.operator, Operator::Input { .. }))
        }) {
            query.guards.clear();
        }
        assert!(verify_plan(&unguarded).is_err());
    }
    refused(
        &request(&source.replace(
            r#"isReady(s.xs) && s.xs.filter(p=>p.name!=="").map(p=><span>{p.name}</span>)"#,
            "s.xs.length",
        )),
        "PLAN-61",
    );
    refused(
        &request(&source.replace("isReady(s.xs) && ", "")),
        "PLAN-61",
    );
    refused(
        &request(&source.replace("isReady(s.xs) &&", "isUnavailable(s.xs) &&")),
        "Type error",
    );
}

#[test]
fn a_wished_list_holds_records_beside_stored_rows_of_the_same_interface() {
    use commonfabric_core_ir::plan::TypeDef;
    let source = r#"
import {pattern,UI,isReady,type Default,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Item { name:string }
const label = (item:Item): string => `Item ${item.name}`;
type State={ saved:Default<Item[],[]>; offered:Wish<Item[],"home","items"> };
export default pattern((s:PatternState<State>)=>({[UI]:<ul>
    {s.saved.map(item=><li>{label(item)}</li>)}
    {isReady(s.offered) && s.offered.map(item=><li>{label(item)}</li>)}
</ul>}));"#;
    let optional = source.replace("offered:Wish", "offered?:Wish").replace(
        "isReady(s.offered) &&",
        "isReady(s.offered) && s.offered!==undefined &&",
    );
    for source in [source, &optional] {
        let (_, plan) = accepted(&request(source));
        let mut wishes = plan.inputs.values().filter(|input| input.wish.is_some());
        let mut ty = wishes.next().unwrap().ty;
        if let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
            ty = value;
        }
        let TypeDef::Array { element } = plan.types[ty.0 as usize] else {
            panic!("{source}")
        };
        assert_eq!(
            plan.interface.record_names[&element],
            ["name".into()],
            "{source}"
        );
    }
}

#[test]
fn a_wished_list_takes_an_interface_whose_fields_say_how_they_are_stored() {
    let source = r#"
import {pattern,UI,isReady,type Confidential,type Default,type PatternState,type RequiresIntegrity,type Wish} from "@commonfabric/pattern-language";
type Anna = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"did:key:anna"}];
type Author = {kind:"authored-by";subject:"did:key:anna"};
interface Item { name:FIELD }
export default pattern((s:PatternState<{offered:Wish<LIST,"home","items">}>)=>({[UI]:<ul>
    {isReady(s.offered) && s.offered.map(item=><li>{item.name}</li>)}
</ul>}));"#;
    let page = |field: &str, list: &str| {
        let source = source.replace("FIELD", field).replace("LIST", list);
        request(&source)
    };
    for field in [
        r#"Default<string,"">"#,
        "Confidential<string,Anna>",
        r#"Confidential<Default<string,"">,Anna>"#,
    ] {
        let (_, plan) = accepted(&page(field, "Item[]"));
        assert!(plan.inputs.values().any(|input| input.wish.is_some()));
    }
    for (field, list) in [
        ("RequiresIntegrity<string,Author>", "Item[]"),
        ("string", "RequiresIntegrity<Item[],Author>"),
    ] {
        let message = "a wished list of records cannot require integrity";
        refused_with(&page(field, list), message, field);
    }
}

#[test]
fn a_wished_list_of_texts_needs_a_guard() {
    let source = r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{words:Wish<string[],"home","words">}>)=>({
    [UI]:<p>{isReady(s.words) ? s.words.length : 0}</p>
}));"#;
    accepted(&request(source));
    refused_with(
        &request(&source.replace("isReady(s.words) ? s.words.length : 0", "s.words.length")),
        "handle refusal before reading a wished collection",
        "a list read without a guard",
    );
}

#[test]
fn system_members_project_fields_and_preserve_handles() {
    use commonfabric_core_ir::plan::{Operator, RefKind, TypeDef};
    let source = r#"
import {pattern,isReady,type PatternState,type Wish,type Members,type InstanceRef} from "@commonfabric/pattern-language";
interface Piece { name?:string; summary?:string }
type Input={mentionable:Wish<Members<Piece>,"space","mentionable">};
export default pattern((s:PatternState<Input>)=>({
    entries:isReady(s.mentionable)
        ? s.mentionable.filter(p=>(p.summary??"").trim()!=="")
          .map(p=>({piece:p,name:p.name??"",summary:p.summary??""}))
        : []
}));"#;
    for ty in ["Members<Piece>", "InstanceRef<Piece>[]"] {
        let (_, plan) = accepted(&request(&source.replace("Members<Piece>", ty)));
        let q = plan
            .queries
            .values()
            .find(|q| {
                q.nodes
                    .iter()
                    .any(|n| matches!(n.operator, Operator::Members { .. }))
            })
            .unwrap();
        assert!(!q.guards.is_empty());
        let q = plan
            .queries
            .values()
            .find(|q| {
                !q.guards.is_empty()
                    && matches!(
                        plan.types[q.output.row_type.0 as usize],
                        TypeDef::Row { .. }
                    )
            })
            .unwrap();
        let TypeDef::Row { fields } = &plan.types[q.output.row_type.0 as usize] else {
            panic!()
        };
        let TypeDef::Array { element } = plan.types[fields.values().next().unwrap().ty.0 as usize]
        else {
            panic!()
        };
        let TypeDef::Record { fields } = &plan.types[element.0 as usize] else {
            panic!()
        };
        assert!(fields.values().any(|f| matches!(
            plan.types[f.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Instance { .. }
            }
        )));
    }
}

#[test]
fn system_picture_bytes_survive_event_and_optional_storage() {
    use commonfabric_core_ir::plan::TypeDef;
    let source = r#"
import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
interface Input { picture?:Uint8Array }
const set=handler<{detail:{bytes:Uint8Array}},Input>((event,s)=>{s.picture=event.detail.bytes});
export default pattern((s:PatternState<Input>)=>({set:set(s),picture:s.picture}));"#;
    accepted(&request(&source.replace("Uint8Array", "Bytes")));
    for field in ["picture?", "picture"] {
        let (_, plan) = accepted(&request(&source.replace("picture?", field)));
        assert!(
            plan.relations
                .values()
                .flat_map(|r| r.fields.values())
                .any(|f| f.ty.optional == field.ends_with('?')
                    && plan.types[f.ty.ty.0 as usize] == TypeDef::Bytes)
        );
    }
}

#[test]
fn system_picture_length_verifies_for_bytes_and_uint8array() {
    let req = request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{picture:Uint8Array}>)=>({size:s.picture.length}));"#,
    );
    assert!(matches!(
        check_types(&req),
        CompileResponse::Analyzed { .. }
    ));
    accepted(&req);
    accepted(&request(
        &req.modules["main.tsx"].replace("Uint8Array", "Bytes"),
    ));
}

#[test]
fn system_wished_profile_sends_the_declared_verb() {
    let (_, plan) = accepted(&request(
        r#"
import {pattern,handler,type Wish,type PatternState,type Verb} from "@commonfabric/pattern-language";
interface Profile {name:string; setName:Verb<{name:string}>}
interface Input {profile?:Wish<Profile,"home","profile">}
const set=handler<{name:string},Input>(({name},s)=>{if(s.profile) s.profile.setName({name})});
export default pattern((s:PatternState<Input>)=>({set:set(s)}));"#,
    ));
    let send = plan
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .find_map(|guard| {
            let Operation::If { yes, .. } = &guard.operation else {
                return None;
            };
            yes.body.instructions.iter().find_map(|i| {
                if let Operation::SendMember {
                    interface, verb, ..
                } = i.operation
                {
                    Some((interface, verb))
                } else {
                    None
                }
            })
        });
    let (interface, verb) = send.unwrap();
    assert_eq!(
        plan.interface.requires[&interface].verbs[&verb]
            .name
            .current
            .index_key(),
        b"setName"
    );
}

#[test]
fn system_string_index_of_with_start() {
    accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{did:string}>)=>({i:s.did.indexOf(":",1),first:s.did.indexOf(":")}));"#,
    ));
}

#[test]
fn system_string_after_early_return() {
    let source = r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
function short(did:string|undefined):string {if(!did)return "";return did.replace("did:","")}
export default pattern((s:PatternState<{did?:string}>)=>({name:short(s.did)}));"#;
    accepted(&request(source));
    accepted(&request(
        &source.replace("did:string|undefined", "did?:string"),
    ));
    refused(
        &request(&source.replace("if(!did)return \"\";", "")),
        "Type error",
    );
}

#[test]
fn system_utc_iso() {
    for expr in [
        "Date.now()",
        "new Date().toISOString()",
        "new Date(s.ms).toLocaleDateString()",
        "new Date(s.ms).toString()",
        "Date.parse(s.ms)",
        "new Date(s.iso).toISOString()",
    ] {
        let source = format!(
            r#"import {{pattern,type PatternState}} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{{ms:number;iso:string}}>)=>({{value:{expr}}}));"#
        );
        assert!(
            matches!(parity(&request(&source)), CompileResponse::Rejected(_)),
            "{expr}"
        );
    }
    for expr in ["new Date(s.ms).toISOString()", "Date.parse(s.iso)"] {
        accepted(&request(&format!(
            r#"import {{pattern,type PatternState}} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{{ms:number;iso:string}}>)=>({{value:{expr}}}));"#
        )));
    }
}

#[test]
fn system_component_bindings() {
    let source = r#"import {pattern,handler,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
interface Piece { name:string }
interface State {piece:InstanceRef<Piece>}
const close=handler<{},State>((_,s)=>{});
export default pattern((s:PatternState<State>)=>({[UI]:<div>
<cf-cell-link $cell={s.piece}/><cf-render variant="tile" $cell={s.piece}/>
<cf-tags tags={["tag"]}/><cf-fab expanded={true} oncf-fab-escape={close(s)}/><cf-pattern-install patternId="id"/>
</div>}));"#;
    accepted(&request(source));
    refused(&request(&source.replace("$cell=", "cell=")), "Type error");
    accepted(&request(
        r#"
import {pattern,type PatternState,type Members,type Wish,UI,isReady} from "@commonfabric/pattern-language";
interface Piece { name:string }
interface State {pieces:Wish<Members<Piece>,"space","mentionable">}
export default pattern((s:PatternState<State>)=>({[UI]:<div>
{isReady(s.pieces) && s.pieces.map(p=><cf-cell-link label={p.name} $cell={p}/>)}
</div>}));"#,
    ));
}

#[test]
fn structured_integrity_aliases_preserve_both_claims_and_the_writer() {
    let src = r#"
    import {handler,pattern,type PatternState,type WriteAuthorizedBy,type AddIntegrity,type Cfc,type CurrentPrincipal,type Principal} from '@commonfabric/pattern-language';
    type Claims=readonly [{kind:"authored-by";subject:CurrentPrincipal},{kind:"represents-principal";subject:CurrentPrincipal}];
    const set=handler<void,{who:Principal}>((_,s,ctx)=>{s.who=ctx.issuer});
    type State={who:WriteAuthorizedBy<AddIntegrity<Principal,Claims>,typeof set>};
    export const App=pattern((s:PatternState<State>)=>({set:set(s)}));"#;
    let (_, plan) = accepted(&request(src));
    let field = plan
        .relations
        .values()
        .flat_map(|r| r.fields.values())
        .next()
        .unwrap();
    let claims = &plan.policies[&field.floor.unwrap()];
    assert!(claims.authorship.is_some());
    assert!(claims.represented_principal.is_some());
    assert!(
        plan.policies[&field.write_ceiling.unwrap()]
            .authorized_writers
            .is_some()
    );
    let expanded = src.replace(
        "AddIntegrity<Principal,Claims>",
        "Cfc<Principal,{addIntegrity:Claims}>",
    );
    assert_eq!(plan.policies, accepted(&request(&expanded)).1.policies);
    for bad in [
        "string",
        "readonly []",
        r#"readonly [""]"#,
        r#"readonly [{kind:"authored-by";subject:CurrentPrincipal;extra:true}]"#,
    ] {
        refused(
            &request(&src.replace("Principal,Claims", &format!("Principal,{bad}"))),
            "PLAN-50",
        );
    }
}

#[test]
fn trusted_contracts_resolve_and_require_enforceable_gesture_evidence() {
    let src = r#"
    import {handler,pattern,type PatternState,type TrustedActionWriteWithIntegrity as Save,type TrustedActionWrite,type TrustedActionUiContract,type TrustedActionWriteWithIntegrity,type Cfc,type WriteAuthorizedBy,type AuthoredByCurrentUser} from '@commonfabric/pattern-language';
    const save=handler<void,{title:string}>((_,s)=>{s.title="ok"});
    type State={title:POLICY};
    export const App=pattern((s:PatternState<State>)=>({save:save(s)}));"#;
    for policy in [
        r#"TrustedActionWrite<string,typeof save,"Save","Surface">"#,
        r#"AuthoredByCurrentUser<Save<string,typeof save,"Save","Surface",["Surface"]>>"#,
        r#"TrustedActionUiContract<string,"Save","Surface",["Surface"]>"#,
        r#"TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Visible","Reviewed"]>"#,
        r#"Cfc<WriteAuthorizedBy<string,typeof save>,{uiContract:{helper:"UiAction";action:"Save";trustedPattern:"Surface";requiredEventIntegrity:["Visible","Reviewed"]}}>"#,
    ] {
        let r = request(&src.replace("POLICY", policy));
        let response = check_types(&r);
        assert!(
            matches!(response, CompileResponse::Analyzed { .. }),
            "{response:?}"
        );
        let (_, plan) = accepted(&r);
        if policy.starts_with("TrustedActionWrite") {
            let alias = src.replace(
                "type State=",
                &format!(
                    "type Protected<W> = {}; type State=",
                    policy.replace("typeof save", "W")
                ),
            );
            assert_eq!(
                accepted(&request(&alias.replace("POLICY", "Protected<typeof save>")))
                    .1
                    .policies,
                plan.policies,
            );
            assert!(matches!(
                parity(&request(&alias.replace("POLICY", "Protected<string>"))),
                CompileResponse::Rejected(_)
            ));
        }
        let id = plan
            .relations
            .values()
            .flat_map(|r| r.fields.values())
            .find_map(|f| f.write_ceiling)
            .unwrap();
        let condition = plan.policies[&id]
            .condition(commonfabric_core_ir::plan::atom_kind::UI_ACTION)
            .unwrap();
        let contract = condition.ui_contract().unwrap();
        assert_eq!(
            condition.paired_handler().is_some(),
            !(policy.starts_with("Cfc<") || policy.starts_with("TrustedActionUiContract<"))
        );
        assert_eq!(contract.action, "Save");
        assert_eq!(contract.trusted_pattern, "Surface");
        assert_eq!(
            contract.required_event_integrity,
            if policy.contains("Reviewed") {
                vec!["Visible", "Reviewed"]
            } else {
                vec!["Surface"]
            }
        );
    }
}

#[test]
fn owner_requires_an_independent_owner_binding() {
    let src = r#"
    import {handler,pattern,type PatternState,type CurrentPrincipal,type WriteAuthorizedBy,type Cfc,type RepresentsCurrentUser,type Principal} from '@commonfabric/pattern-language';
    const set=handler<void,{who:Principal}>((_,s,ctx)=>{s.who=ctx.issuer});
    type State={who:RepresentsCurrentUser<Cfc<WriteAuthorizedBy<Principal,typeof set>,{ownerPrincipal:CurrentPrincipal}>>};
    export const App=pattern((s:PatternState<State>)=>({set:set(s)}));"#;
    use commonfabric_core_ir::plan::atom_kind;
    let (_, plan) = accepted(&request(src));
    let field = plan
        .relations
        .values()
        .flat_map(|r| r.fields.values())
        .next()
        .unwrap();
    let write = &plan.policies[&field.write_ceiling.unwrap()];
    assert!(write.condition(atom_kind::OWNER_PRINCIPAL).is_some());
    assert!(write.condition(atom_kind::HANDLER).is_some());
    let read = &plan.policies[&field.floor.unwrap()];
    assert!(read.represented_principal.is_some());
    assert!(read.authorship.is_none());
}

#[test]
fn literal_string_split_verifies() {
    accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{body:string;sep:string}>)=>({lines:s.body.split("\n"),parts:s.body.split(s.sep,2)}));"#,
    ));
}

#[test]
fn unicode_normalization_verifies() {
    accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{name:string}>)=>({normal:s.name.normalize("NFC"),defaultForm:s.name.normalize()}));"#,
    ));
}

#[test]
fn optional_code_point_verifies() {
    accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{name:string}>)=>({first:s.name.codePointAt(0)}));"#,
    ));
}

#[test]
fn malformed_evidence_and_unknown_metadata_are_rejected() {
    let src = r#"import {pattern,type PatternState,type Cfc,type TrustedActionUiContract} from "@commonfabric/pattern-language";
type State = {title:POLICY};
export default pattern((s:PatternState<State>)=>({title:s.title}));"#;
    for policy in [
        r#"TrustedActionUiContract<string,string,"Surface",["Rendered"]>"#,
        r#"TrustedActionUiContract<string,"Save","Surface",[]>"#,
        r#"TrustedActionUiContract<string,"Save","Surface",["Rendered",string]>"#,
        r#"Cfc<string,{confidentiality:[];unknown:true}>"#,
        r#"Cfc<string,{uiContract:{helper:"UiAction";action:"Save";trustedPattern:"Surface";requiredEventIntegrity:["Surface"];command:string}}>"#,
        r#"Cfc<string,{uiContract:{helper:"UiAction";action:"Save";trustedPattern:"Surface";requiredEventIntegrity:["Surface"];command:"other"}}>"#,
        r#"Cfc<string,{uiContract:{helper:"UiAction";action:"Save";trustedPattern:"Surface"}}>"#,
    ] {
        refused(&request(&src.replace("POLICY", policy)), "PLAN-50");
    }
}

#[test]
fn trusted_aliases_preserve_action_surface_writer_and_every_required_claim() {
    let src = r#"
    import {handler,pattern,type PatternState,type Cfc,type WriteAuthorizedBy,
        type TrustedActionWrite,type TrustedActionWriteWithIntegrity} from "@commonfabric/pattern-language";
    const save=handler<void,{title:string}>((_,s)=>{s.title="ok"});
    const other=handler<void,{title:string}>((_,s)=>{s.title="other"});
    interface Base {title:Cfc<WriteAuthorizedBy<string,typeof save>,{uiContract:{
        helper:"UiAction";action:"Save";trustedPattern:"Surface";requiredEventIntegrity:["Surface"]
    }}>}
    interface Input extends Base {title:TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Surface"]>}
    export const App=pattern((s:PatternState<Input>)=>({save:save(s)}));"#;
    let explicit = src.replace(
        r#"TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Surface"]>"#,
        r#"TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Visible","Reviewed"]>"#)
        .replace(
            r#"requiredEventIntegrity:["Surface"]"#,
            r#"requiredEventIntegrity:["Visible","Reviewed"]"#,
        );
    let shorthand = src.replace(
        r#"TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Surface"]>"#,
        r#"TrustedActionWrite<string,typeof save,"Save","Surface">"#,
    );
    let (_, short_plan) = accepted(&request(&shorthand));
    let (_, long_plan) = accepted(&request(src));
    assert_eq!(short_plan.policies, long_plan.policies);
    let declarations = src.replace("interface Input extends Base", "interface Paired");
    for extension in [
        "type Input = Base & Paired;",
        "interface Input extends Paired, Base {}",
    ] {
        let merged =
            declarations.replace("export const App", &format!("{extension} export const App"));
        let (_, plan) = accepted(&request(&merged));
        assert_eq!(plan.policies, long_plan.policies);
        assert!(
            plan.policies
                .values()
                .filter_map(|p| p.condition(commonfabric_core_ir::plan::atom_kind::UI_ACTION))
                .all(|ui| ui.paired_handler().is_none())
        );
    }
    let inherited = src
        .replace("type Cfc,", "type Cfc,type TrustedActionUiContract,")
        .replace(
            "Cfc<WriteAuthorizedBy<string,typeof save>,{",
            "Cfc<string,{writeAuthorizedBy:typeof save;",
        )
        .replace(
            r#"TrustedActionWriteWithIntegrity<string,typeof save,"Save","Surface",["Surface"]>"#,
            r#"WriteAuthorizedBy<TrustedActionUiContract<string,"Save","Surface">,typeof save>"#,
        );
    for valid in [src, &explicit, &shorthand, &inherited] {
        let response = check_types(&request(valid));
        assert!(
            matches!(response, CompileResponse::Analyzed { .. }),
            "{response:?}"
        );
    }
    for (from, to) in [
        ("typeof save", "typeof other"),
        (r#"action:"Save""#, r#"action:"Publish""#),
        (r#"trustedPattern:"Surface""#, r#"trustedPattern:"Other""#),
        (r#"["Visible","Reviewed"]"#, r#"["Visible"]"#),
    ] {
        let changed = explicit.replacen(from, to, 1);
        assert!(matches!(
            check_types(&request(&changed)),
            CompileResponse::Rejected(_)
        ));
    }
}

#[test]
fn writable_contracts_require_the_same_gesture_as_declared_outputs() {
    let src = r#"import {pattern,type PatternState,type Writable,type TrustedActionUiContract} from "@commonfabric/pattern-language";
type Title=TrustedActionUiContract<string,"Save","Surface",["Surface"]>;
type State={title:Writable<Title>};
export default pattern((s:PatternState<State>)=>({title:s.title.get()}));"#;
    accepted(&request(src));
    let output_only = src
        .replace(
            "pattern((s:PatternState<State>)",
            "pattern<State,{title:Title}>((s)",
        )
        .replace("Writable<Title>", "Writable<string>");
    let (_, plan) = accepted(&request(&output_only));
    assert!(
        plan.relations
            .values()
            .flat_map(|r| r.fields.values())
            .any(|f| f.write_ceiling.is_some())
    );
    refused(
        &request(&output_only.replace("s.title.get()", "s.title.get() + '!'")),
        "PLAN-50",
    );

    let direct = r#"import {handler,pattern,type TrustedActionWrite,type TrustedActionUiContract} from "@commonfabric/pattern-language";
        type Title = TrustedActionUiContract<string,"Save","Surface">;
        type State = {title:TrustedActionWrite<string,typeof save,"Save","Surface">};
        const save = handler<void,{title:string}>((_,s)=>{s.title="ok";});
        export default pattern<State,{title:Title}>((s)=>({title:s.title}));"#;
    let from_handler = direct.replace("title:string", "title:Title").replace(
        "pattern<State,{title:Title}>",
        "pattern<State,{title:string}>",
    );
    for source in [direct, &from_handler] {
        let (_, plan) = accepted(&request(source));
        let ui = plan
            .policies
            .values()
            .find_map(|p| p.condition(commonfabric_core_ir::plan::atom_kind::UI_ACTION))
            .unwrap();
        assert!(ui.paired_handler().is_none());
        let conflict = source.replace(
            r#"UiContract<string,"Save""#,
            r#"UiContract<string,"Other""#,
        );
        assert!(matches!(
            parity(&request(&conflict)),
            CompileResponse::Rejected(_)
        ));
    }
}

#[test]
fn cfc_metadata_binds_confidentiality_and_required_integrity_separately() {
    let src = r#"import {pattern,type PatternState,type Cfc,type CurrentPrincipal} from "@commonfabric/pattern-language";
type User = {type:"https://commonfabric.org/cfc/atom/User";subject:"alice"};
type State={title:Cfc<string,{confidentiality:[User];maxConfidentiality:[];requiredIntegrity:[{kind:"authored-by";subject:CurrentPrincipal}]}>};
export default pattern((s:PatternState<State>)=>({title:s.title}));"#;
    let (_, plan) = accepted(&request(src));
    let field = plan
        .relations
        .values()
        .flat_map(|r| r.fields.values())
        .next()
        .unwrap();
    let read = &plan.policies[&field.floor.unwrap()];
    let write = &plan.policies[&field.write_ceiling.unwrap()];
    assert_eq!(read.confidentiality.clauses.len(), 1);
    assert_eq!(read.confidentiality, write.confidentiality);
    assert!(field.ty.requires_integrity.is_some());
}

#[test]
fn open_interfaces_refuse_write_claims_and_event_evidence_they_cannot_enforce() {
    let src = r#"import {pattern,UI,type AddIntegrity,type CurrentPrincipal,type InstanceRef,
        type PatternState,type Verb,type TrustedActionUiContract} from '@commonfabric/pattern-language';
    interface Service {FIELD}
    export const App=pattern((s:PatternState<{a:InstanceRef<Service>}>)=>({[UI]:<div/>}));"#;
    for field in [
        r#"title:AddIntegrity<string,[{kind:"authored-by";subject:CurrentPrincipal}]>"#,
        r#"write:Verb<{title:TrustedActionUiContract<string,"Save","Surface",["Surface"]>}>"#,
    ] {
        refused(&request(&src.replace("FIELD", field)), "PLAN-50");
    }
}

#[test]
fn cfc_writer_metadata_preserves_the_lexical_handler_binding() {
    let src = r#"
    import {pattern,handler,type Cfc,type PatternState,type WriteAuthorizedBy} from '@commonfabric/pattern-language';
    const save=handler<void,{title:string}>((_,s)=>{s.title="ok"});
    type State={title:Cfc<string,{writeAuthorizedBy:typeof save}>};
    export const App=pattern((s:PatternState<State>)=>({save:save(s)}));"#;
    let direct = src.replace(
        "Cfc<string,{writeAuthorizedBy:typeof save}>",
        "WriteAuthorizedBy<string,typeof save>",
    );
    let (_, plan) = accepted(&request(src));
    assert_eq!(plan.policies, accepted(&request(&direct)).1.policies);
    refused(&request(&src.replace("typeof save", "string")), "PLAN-50");
}

#[test]
fn computed_output_cannot_discard_a_cfc_writer() {
    let src = r#"
    import {pattern,handler,type Cfc,type Verb} from '@commonfabric/pattern-language';
    type Input={title:string};
    const save=handler<void,Input>((_,s)=>{s.title="ok"});
    type Output={title:Cfc<string,{writeAuthorizedBy:typeof save}>;save:Verb<void>};
    export const App=pattern<Input,Output>(s=>({title:s.title+"!",save:save(s)}));"#;
    refused(&request(src), "PLAN-50");
}

#[test]
fn profile_tabs_compile() {
    accepted(&request(
        r#"import { pattern, UI, type PatternState } from "@commonfabric/pattern-language";
    export default pattern((s:PatternState<{name:string}>)=>({[UI]:<cf-tabs><cf-tab-list><cf-tab value="profile">Profile</cf-tab></cf-tab-list><cf-tab-panel value="profile">{s.name}</cf-tab-panel></cf-tabs>}));"#,
    ));
}

#[test]
fn admin_role_alias_carries_its_exact_certification() {
    use commonfabric_core_ir::plan::atom_kind;
    let admin = include_str!("../../../../patterns/system/cfc/admin/mod.ts");
    let mut req = request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
           import type {ActiveAdminRole,Profile} from "./admin.ts";
           type State = {role:ActiveAdminRole<Profile,"project-admin">};
           export default pattern((s:PatternState<State>)=>({name:s.role.displayName}));"#,
    );
    req.modules.insert("admin.ts".into(), admin.into());
    let (_, plan) = accepted(&req);
    let claim = plan
        .policies
        .values()
        .find_map(|p| p.condition(atom_kind::ADD_INTEGRITY))
        .unwrap();
    assert_eq!(
        claim.parameters[0].certifications().unwrap(),
        ["project-admin"]
    );
}

#[test]
fn structured_certificates_and_integrity_floors_keep_the_policy_id() {
    let src = r#"import {pattern, type PatternState, type AddIntegrity, type Integrity} from "@commonfabric/pattern-language";
        type Stamp = {type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"project-admin"};
        type State = {role:AddIntegrity<string,[Stamp]>;checked:Integrity<string,"project-admin">};
        export default pattern((s:PatternState<State>)=>({role:s.role}));"#;
    let (_, plan) = accepted(&request(src));
    let (_, equivalent) = accepted(&request(&src.replace("[Stamp]", r#"["project-admin"]"#)));
    assert_eq!(plan.policies, equivalent.policies);
    assert!(
        plan.relations
            .values()
            .flat_map(|r| r.fields.values())
            .any(|f| f.ty.requires_integrity.is_some() && f.write_ceiling.is_none())
    );
    refused(
        &request(&src.replace("policy:", "extra:true;policy:")),
        "PLAN-50",
    );
}

#[test]
fn native_effect_sites_and_repeatability() {
    use commonfabric_core_ir::plan::{EffectId, RelationId, RuleTrigger};
    let src = r#"import {pattern,handler,fetchText,fetch,generateText,generateObject,llmDialog,type PatternState} from '@commonfabric/pattern-language';
type State={path:string};
const submit=handler<{value:string},State>(({value},s)=>{fetch({method:"POST",url:s.path,body:value});});
export default pattern((s:PatternState<State>)=>{
 const text=generateText({prompt:s.path});
 const object=generateObject<{title:string}>({prompt:s.path});
 const page=fetchText({url:s.path});
 const chat=llmDialog({system:"help"});
 return {add:chat.addMessage,stop:chat.stop,history:chat.messages,submit:submit(s),text:text.pending,title:object.result?.title ?? "",page:page.pending};
});"#;
    let (_, plan) = accepted(&request(src));
    assert_eq!(plan.effects.len(), 5);
    assert_eq!(plan.rules.len(), 4);
    let mut demand = 0;
    for (id, rule) in &plan.rules {
        let effect = &plan.effects[&EffectId(id.0)];
        let relation = &plan.relations[&RelationId(id.0)];
        assert_eq!(relation.row_type, effect.response);
        if let RuleTrigger::Demand { view } = rule.trigger {
            demand += 1;
            assert!(effect.repeatable);
            assert_eq!(plan.views[&view].query, rule.query);
            assert_eq!(relation.fields.len(), 12);
            let mut invalid = plan.clone();
            invalid.effects.get_mut(&EffectId(id.0)).unwrap().repeatable = false;
            assert!(verify_plan(&invalid).is_err());
        } else {
            assert!(matches!(rule.trigger, RuleTrigger::Change));
            assert!(!effect.repeatable);
            assert_eq!(relation.fields.len(), 13);
        }
    }
    assert_eq!(demand, 3);
}

#[test]
fn native_rejects_unsafe_derived_requests() {
    for expression in [
        "generateText({prompt:s.path,repeatable:false})",
        "fetchText({url:s.path,allow_demand:false})",
        "fetch({url:s.path,method:'POST'})",
        "generateObject<{field:null}>({prompt:s.path})",
        "generateObject<{field:Writable<string>}>({prompt:s.path})",
    ] {
        let src = format!(
            r#"import {{pattern,fetchText,fetch,generateText,generateObject,type Writable,type PatternState}} from '@commonfabric/pattern-language';
export default pattern((s:PatternState<{{path:string}}>)=>{{const r={expression};return {{pending:r.pending}};}});"#
        );
        assert!(
            matches!(
                compile_in_process(&request(&src)),
                CompileResponse::Rejected(_)
            ),
            "{expression}"
        );
    }
}

#[test]
fn copy_profile_and_cell_bindings_verify() {
    let source = r#"import {pattern,handler,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
interface Piece { name:string }
interface State {piece:InstanceRef<Piece>;name:string}
const notify=handler<{},State>((_,s)=>{});
export default pattern((s:PatternState<State>)=>({[UI]:<div>
<cf-copy-button text={s.name} size="icon" variant="outline" disabled={false} feedbackDuration={500} iconOnly oncf-copy-success={notify(s)} oncf-copy-error={notify(s)}/>
<cf-profile-badge $profile={s.piece} size="md" variant="chip" noNavigate fallbackName={s.name}/>
<cf-profile-badge profile={s.piece}/>
<cf-cell-link $cell={s.piece} label={s.name} link="/name" spaceName="home" static/>
</div>}));"#;
    use commonfabric_core_ir::plan::{TemplateNode, Text};
    let (_, mut plan) = accepted(&request(source));
    let template = plan.templates.values_mut().next().unwrap();
    let TemplateNode::Element { children, .. } = &mut template.root else {
        panic!()
    };
    let mut badges = 0;
    for child in children {
        if let TemplateNode::Component {
            component,
            properties,
            ..
        } = child
            && component == &Text::from("cf-profile-badge")
        {
            assert!(properties.contains_key(&Text::from("profile")));
            *component = Text::from("cf-cell-link");
            badges += 1;
        }
    }
    assert_eq!(badges, 2);
    assert!(verify_plan(&plan).is_err());
    refused(
        &request(&source.replace("text={s.name}", "text={42}")),
        "Type error",
    );
}

#[test]
fn a_membership_press_keeps_the_subject_and_role_of_the_call() {
    use commonfabric_core_ir::plan::{EventTarget, SpaceAction};
    let source = r#"import {pattern,handler,space,UI,type PatternState,type Principal} from "@commonfabric/pattern-language";
    type State = { guest:Principal };
    const invite = handler<{person:Principal},State>(({person})=>{
        space().give(person, "reader" as const);
    });
    export default pattern((s:PatternState<State>)=>{
        const give={act:"give",role:"reader",subject:s.guest,space:"here"} as const;
        const send=invite(s);
        return {[UI]:<button data-ui-pattern="Family" data-ui-event-integrity="Family" data-ui-action="Invite" discloses={[give]}
            onClick={()=>send({person:give.subject})}><cf-access value={give}/></button>};
    });"#;
    for (role, action) in [
        ("reader", SpaceAction::GiveReader),
        ("writer", SpaceAction::GiveWriter),
        ("owner", SpaceAction::GiveOwner),
    ] {
        let (_, plan) = accepted(&request(&source.replace("reader", role)));
        let mut writers = plan.interface.reviewed_writers.iter();
        let writer = writers.next().unwrap();
        assert!(writers.next().is_none());
        let sends = &plan.handlers[writer].effects.sends;
        assert_eq!(sends.len(), 1);
        assert!(sends.contains(&EventTarget::Space { action }));
    }
    refused(
        &request(&source.replace(r#"give(person, "reader""#, r#"give("everyone", "owner""#)),
        "Type error",
    );
    refused(&request(&source.replace("reader", "other")), "Type error");
}

#[test]
fn a_membership_act_is_disclosed_once_inside_the_pressed_control() {
    use commonfabric_core_ir::plan::EventBindingTarget;
    let source = r#"import {pattern,handler,UI,type PatternState,type TrustedActionWrite} from "@commonfabric/pattern-language";
    type State = { space:string; done:TrustedActionWrite<boolean, typeof approve,"Approve","Room"> };
    const approve = handler<void,State>((_,s)=>{s.done=true;});
    export default pattern((s:PatternState<State>,ctx)=>{
        const act = { act:"invite", role:"writer", subject:ctx.viewer, space:s.space } as const;
        return {[UI]:<div data-ui-pattern="Room" data-ui-event-integrity="Room">
          <button data-ui-action="Approve" discloses={[act]} onClick={approve(s)}>
            <cf-access value={act}/>
          </button>
        </div>};
    });"#;
    let (_, mut plan) = accepted(&request(source));
    let template = plan
        .templates
        .values_mut()
        .find(|t| t.has_reviewed_event())
        .unwrap();
    let TemplateNode::Element { children, .. } = &mut template.root else {
        panic!()
    };
    let TemplateNode::Element { events, .. } = &mut children[0] else {
        panic!()
    };
    let EventBindingTarget::Reviewed { discloses, .. } =
        &mut events.values_mut().next().unwrap().target
    else {
        panic!()
    };
    assert_eq!(discloses.len(), 4);
    discloses.pop_first();
    assert!(verify_plan(&plan).is_err());
    for act in [
        r#"{act:"take", subject:ctx.viewer, space:s.space}"#,
        r#"{act:"give", role:"reader", subject:ctx.viewer, space:s.space}"#,
        r#"{act:"delete", space:s.space, members:5}"#,
        r#"{act:"link", space:s.space, role:"owner", limit:20, until:1950000000000}"#,
    ] {
        accepted(&request(&source.replace(
            r#"{ act:"invite", role:"writer", subject:ctx.viewer, space:s.space }"#,
            act,
        )));
    }
    let stored = source
        .replace("type PatternState", "type PatternState,type Access")
        .replace("space:string;", "act:Access;")
        .replace(
            r#"{ act:"invite", role:"writer", subject:ctx.viewer, space:s.space } as const"#,
            "s.act",
        );
    let (_, mut plan) = accepted(&request(&stored));
    assert_eq!(
        named_properties(&mut plan)
            .iter()
            .filter(|(name, _)| name.starts_with("access"))
            .count(),
        5
    );
    let dynamic = source
        .replace("space:string;", r#"space:string; role:"reader"|"writer";"#)
        .replace(r#"role:"writer""#, "role:s.role");
    let (_, mut plan) = accepted(&request(&dynamic));
    assert!(
        named_properties(&mut plan)
            .iter()
            .any(|(field, _)| field == "accessRole")
    );
    let button = &source[source.find("<button").unwrap()..source.find("</button>").unwrap() + 9];
    accepted(&request(&source.replace(button, &button.repeat(2))));
    let display = "<cf-access value={act}/>";
    for invalid in [
        source.replace(display, "Ben"),
        source
            .replace(display, "")
            .replace("</button>", &format!("</button>{display}")),
        source.replace(display, &display.repeat(2)),
        source.replace("ctx.viewer", r#""Ben""#),
        source.replace("discloses={[act]}", "discloses={[]}"),
    ] {
        assert!(
            matches!(parity(&request(&invalid)), CompileResponse::Rejected(_)),
            "{invalid}"
        );
    }
}

#[test]
fn a_face_takes_a_reference_to_a_person_and_nothing_else() {
    let source = |person: &str| {
        request(&format!(
            r#"import {{pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
interface Guest {{id:number;email:string}}
interface State {{email:string;guests:Guest[]}}
export default pattern((s:PatternState<State>,ctx)=>({{[UI]:<div>
<cf-profile-badge person={{{person}}} variant="chip"/>
{{s.guests.map(g=><cf-profile-badge person={{{{address:g.email}}}} variant="circle"/>)}}
</div>}}));"#
        ))
    };
    use commonfabric_core_ir::plan::SinkClass;
    // The face is told which kind of reference it holds by the property the
    // value is sent to, read from the checked type: the fields themselves
    // travel by position, and text alone would not say.
    for (person, principals, addresses) in [
        ("{address:s.email}", 0, 2),
        ("{principal:ctx.viewer}", 1, 1),
    ] {
        let (_, plan) = accepted(&source(person));
        let sent = |name: &[u8]| {
            plan.templates
                .values()
                .flat_map(|t| t.holes.values())
                .filter(|h| {
                    matches!(&h.sink, SinkClass::ComponentProperty { property }
                    if property.index_key() == name)
                })
                .count()
        };
        assert_eq!(sent(b"personPrincipal"), principals);
        assert_eq!(sent(b"personAddress"), addresses);
        assert_eq!(sent(b"person"), 0);
        verify_plan(&plan).unwrap();
    }
    // One face holds one kind: the language already refuses a value that
    // may be either, since untagged records cannot be told apart.
    refused(
        &source("s.email ? {address:s.email} : {principal:ctx.viewer}"),
        "Unresolved type",
    );
    // A name, a flag or a principal written as text is not a reference.
    for person in [
        "s.email",
        "{address:s.email,name:s.email}",
        "{principal:s.email}",
        "{address:s.email,proved:true}",
        "{name:s.email}",
    ] {
        refused(&source(person), "Type error");
    }
}

#[test]
fn a_finder_hands_a_pattern_one_reference_and_nothing_typed() {
    let source = |finder: &str, extra: &str| {
        request(&format!(
            r#"import {{handler,pattern,UI,type Principal,type PatternState}} from "@commonfabric/pattern-language";
interface Guest {{address:string}}
interface Member {{principal:Principal}}
interface State {{guests:Guest[];members:Member[];typed:string}}
const address=handler<{{address:string}},State>((e,s)=>{{s.guests.push({{address:e.address}});}});
const principal=handler<{{value:Principal}},State>((e,s)=>{{s.members.push({{principal:e.value}});}});
const text=handler<{{value:string}},State>((e,s)=>{{s.typed=e.value;}});
{extra}
export default pattern((s:PatternState<State>)=>({{[UI]:<div>
{finder}
</div>}}));"#
        ))
    };
    use commonfabric_core_ir::plan::SinkClass;
    for (finder, properties) in [
        (
            r#"<cf-person-input placeholder="Add a guest" allowAddress includeSelf excludeAddresses={s.guests.map(g=>({address:g.address}))} excludePrincipals={s.members.map(m=>({principal:m.principal}))} oncf-pick-address={address(s)} oncf-pick-principal={principal(s)}/>"#,
            &[&b"excludeAddresses"[..], &b"excludePrincipals"[..]][..],
        ),
        (
            r#"<cf-person-input excludePrincipals={s.members.map(m=>({principal:m.principal}))} oncf-pick-principal={principal(s)}/>"#,
            &[&b"excludePrincipals"[..]][..],
        ),
        // a group takes the same two lists, and how many places to draw
        (
            r#"<cf-people max={4} principals={s.members.map(m=>({principal:m.principal}))} addresses={s.guests.map(g=>({address:g.address}))}/>"#,
            &[&b"principals"[..], &b"addresses"[..]][..],
        ),
        (
            r#"<cf-people addresses={s.guests.map(g=>({address:g.address}))}/>"#,
            &[&b"addresses"[..]][..],
        ),
    ] {
        let (_, plan) = accepted(&source(finder, ""));
        let sent = |name: &[u8]| {
            plan.templates
                .values()
                .flat_map(|t| t.holes.values())
                .filter(|h| {
                    matches!(&h.sink, SinkClass::ComponentProperty { property }
                    if property.index_key() == name)
                })
                .count()
        };
        for property in properties {
            assert_eq!(sent(property), 1, "{finder}");
        }
        verify_plan(&plan).unwrap();
    }
    // The typed text, a value to read, and any other event are not there to bind.
    for finder in [
        r#"<cf-person-input oncf-input={text(s)}/>"#,
        r#"<cf-person-input oncf-change={text(s)}/>"#,
        r#"<cf-person-input onInput={text(s)}/>"#,
        r#"<cf-person-input value={s.typed}/>"#,
        r#"<cf-person-input $value={s.typed}/>"#,
        // a pick of a principal is a principal, and of an address an address
        r#"<cf-person-input oncf-pick-principal={address(s)}/>"#,
        r#"<cf-person-input oncf-pick-address={principal(s)}/>"#,
        // the people left out are references, of one kind, and not rows
        r#"<cf-person-input excludeAddresses={s.typed}/>"#,
        r#"<cf-person-input excludeAddresses={s.guests}/>"#,
        r#"<cf-person-input excludeAddresses={[{name:s.typed}]}/>"#,
        // each list holds its own kind
        r#"<cf-person-input excludeAddresses={s.members.map(m=>({principal:m.principal}))}/>"#,
        r#"<cf-person-input excludePrincipals={s.guests.map(g=>({address:g.address}))}/>"#,
        r#"<cf-person-input exclude={s.guests.map(g=>({address:g.address}))}/>"#,
        r#"<cf-person-input>{s.typed}</cf-person-input>"#,
        // a group is given references and nothing to draw, and says nothing back
        r#"<cf-people addresses={s.guests}/>"#,
        r#"<cf-people principals={s.guests.map(g=>({address:g.address}))}/>"#,
        r#"<cf-people people={s.guests.map(g=>({address:g.address}))}/>"#,
        r#"<cf-people addresses={s.guests.map(g=>({address:g.address,name:s.typed}))}/>"#,
        r#"<cf-people name={s.typed}/>"#,
        r#"<cf-people onClick={text(s)}/>"#,
        r#"<cf-people oncf-change={text(s)}/>"#,
        r#"<cf-people>{s.typed}</cf-people>"#,
    ] {
        assert!(
            matches!(parity(&source(finder, "")), CompileResponse::Rejected(_)),
            "accepted {finder}"
        );
    }
}

#[test]
fn native_events_send_only_what_a_person_entered() {
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface State {shared:string}
const tap=handler<{},State>((_,s)=>{s.shared="";});
const typed=handler<{value:string},State>((e,s)=>{s.shared=e.value;});
const ticked=handler<{checked:boolean},State>((e,s)=>{s.shared=e.checked?"on":"off";});
const copy=handler<{textContent:string},State>((e,s)=>{s.shared=e.textContent;});
const timed=handler<{timeStamp:number},State>((e,s)=>{s.shared=`${e.timeStamp}`;});
const search=handler<{type?:string;value?:string},State>((e,s)=>{s.shared=e.value ?? "";});
export default pattern((s:PatternState<State>)=>({[UI]:<div>
<p onClick={tap(s)}>{s.shared}</p>
<input onInput={typed(s)}/>
<input type="checkbox" onChange={ticked(s)}/>
<textarea onChange={typed(s)}/>
<textarea onInput={search(s)}/>
<form onSubmit={tap(s)}><button type="submit">Send</button></form>
</div>}));"#;
    accepted(&request(source));
    // Rendered text, an attribute, the event's time, and a box's state where
    // a text field has none are the page's, not the person's.
    for (accepted, replacement) in [
        ("<p onClick={tap(s)}>", "<p onClick={copy(s)}>"),
        ("<p onClick={tap(s)}>", "<p onClick={timed(s)}>"),
        ("<p onClick={tap(s)}>", "<p onClick={typed(s)}>"),
        ("<input onInput={typed(s)}/>", "<input onInput={copy(s)}/>"),
        (
            "<textarea onChange={typed(s)}/>",
            "<textarea onChange={ticked(s)}/>",
        ),
        ("<form onSubmit={tap(s)}>", "<form onSubmit={typed(s)}>"),
    ] {
        assert!(source.contains(accepted), "{accepted}");
        refused(
            &request(&source.replace(accepted, replacement)),
            "Type error",
        );
    }
}

#[test]
fn event_fields_follow_the_control_and_gesture() {
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface State {text:string}
const typed=handler<{value:string},State>((e,s)=>{s.text=e.value;});
interface Change {detail:{value:string}}
const nested=handler<Change,State>((e,s)=>{s.text=e.detail.value;});
const ticked=handler<{checked:boolean},State>((e,s)=>{s.text=e.checked?"yes":"no";});
const kind=handler<{type:string},State>((e,s)=>{s.text=e.type;});
const moved=handler<{fractionX?:number;fractionY?:number},State>((e,s)=>{s.text=`${e.fractionX??0},${e.fractionY??0}`;});
const windowed=handler<{x?:number},State>((e,s)=>{s.text=`${e.x??0}`;});
const key=handler<{key:string;shiftKey:boolean},State>((e,s)=>{s.text=e.key;});
const copy=handler<{textContent:string},State>((e,s)=>{s.text=e.textContent;});
const echo=handler<{oldValue?:string},State>((e,s)=>{s.text=e.oldValue??"";});
export default pattern((s:PatternState<State>)=>({[UI]:<div onPointerMove={moved(s)}>
<input type={"radio"} onChange={ticked(s)}/>
<input type={s.text} onInput={kind(s)}/>
<cf-input oncf-input={nested(s)} oncf-keydown={key(s)}/>
<cf-textarea oncf-change={typed(s)}/>
<cf-checkbox oncf-change={ticked(s)}/>
<cf-tabs oncf-change={typed(s)}/>
</div>}));"#;
    accepted(&request(source));
    for binding in [
        r#"<input value={s.text} onClick={typed(s)}/>"#,
        r#"<input type="text" onInput={ticked(s)}/>"#,
        r#"<input type="checkbox" value={s.text} onChange={typed(s)}/>"#,
        r#"<input type={"RADIO"} value={s.text} onInput={typed(s)}/>"#,
        r#"<input type={s.text} onInput={typed(s)}/>"#,
        r#"<input type={s.text} onChange={ticked(s)}/>"#,
        "<div onPointerMove={copy(s)}/>",
        "<div onPointerMove={windowed(s)}/>",
        "<input onPointerDown={typed(s)}/>",
        "<input onPointerUp={typed(s)}/>",
        "<div onInput={typed(s)}/>",
        "<cf-card onClick={copy(s)}/>",
        "<cf-button onClick={copy(s)}/>",
        "<cf-input onInput={typed(s)}/>",
        "<cf-input oncf-focus={typed(s)}/>",
        "<cf-input oncf-keydown={typed(s)}/>",
        "<cf-textarea oncf-blur={nested(s)}/>",
        "<cf-input oncf-input={echo(s)}/>",
        "<cf-tabs oncf-change={echo(s)}/>",
        "<cf-checkbox onChange={ticked(s)}/>",
        "<cf-checkbox oncf-change={typed(s)}/>",
        "<cf-copy-button text={s.text} oncf-copy-success={typed(s)}/>",
    ] {
        let bad = source.replace("</div>", &format!("{binding}</div>"));
        let diagnostic = refused(&request(&bad), "Type error");
        assert!(
            diagnostic.message.contains("event sends no"),
            "{binding}: {diagnostic:?}"
        );
    }
    for name in [
        "onFocus",
        "onBlur",
        "onKeyDown",
        "onPointerEnter",
        "onPointerCancel",
    ] {
        let bad = source.replace("</div>", &format!("<input {name}={{typed(s)}}/></div>"));
        let diagnostic = refused(&request(&bad), "Type error");
        assert!(
            diagnostic
                .message
                .contains(&format!("invalid attribute {name}"))
        );
    }
}

#[test]
fn display_components_take_exact_values_and_bind_their_own_events() {
    use commonfabric_core_ir::plan::TemplateNode;
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface State {count:number; picked:string; open:boolean}
const add=handler<{},State>((_,s)=>{s.count=s.count+1;});
const pick=handler<{label:string},State>((e,s)=>{s.picked=e.label;});
const expand=handler<{expanded:boolean},State>((e,s)=>{s.open=e.expanded;});
const clear=handler<void,State>((_,s)=>{s.picked="";});
const fill=handler<{value:string},State>((e,s)=>{s.picked=e.value;});
const peek=handler<{label?:string},State>((_,s)=>{s.count=s.count+1;});
export default pattern((s:PatternState<State>)=>{const up=add(s);const choose=pick(s);return {[UI]:<div>
<cf-heading level={2} noMargin className="title">Title</cf-heading>
<cf-text variant="caption" tone={s.count > 2 ? "error" : "muted"} block truncate slot="header" role="status" aria-label="Count">{s.count}</cf-text>
<cf-separator orientation="vertical" decorative/>
<cf-progress value={s.count} max={10}/>
<cf-progress indeterminate/>
<cf-tones notes={s.picked}/>
<cf-hover-reveal revealed={s.open}><span>Message</span><cf-text slot="actions">React</cf-text></cf-hover-reveal>
<cf-chip label={s.picked} color="primary" size="sm" removable interactive oncf-remove={up} oncf-click={() => up({})}/>
<cf-chip label="Clear" removable oncf-remove={clear(s)}/>
<cf-list-item label="Count" oncf-click={up}/>
<cf-list-item label="Settings" description={s.picked} expandable expanded={s.open} disabled={false} oncf-click={() => choose({label:"Settings"})} oncf-expand={expand(s)}><span slot="detail">Detail</span></cf-list-item>
</div>}});"#;
    const CHOOSE: &str = r#"oncf-click={() => choose({label:"Settings"})}"#;
    let (_, plan) = accepted(&request(source));
    type Found = (String, Vec<String>, Vec<String>);
    fn components(node: &TemplateNode, found: &mut Vec<Found>) {
        let text = |t: &[u8]| String::from_utf8(t.to_vec()).unwrap();
        match node {
            TemplateNode::Component {
                component,
                properties,
                events,
                children,
            } => {
                found.push((
                    text(component.index_key()),
                    properties.keys().map(|k| text(k.index_key())).collect(),
                    events.keys().map(|k| text(k.index_key())).collect(),
                ));
                children.iter().for_each(|child| components(child, found));
            }
            TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => {
                children.iter().for_each(|child| components(child, found))
            }
            _ => {}
        }
    }
    let mut found = vec![];
    for template in plan.templates.values() {
        components(&template.root, &mut found);
    }
    for (_, properties, events) in &mut found {
        properties.sort();
        events.sort();
    }
    found.sort();
    let names = |list: &str| list.split_whitespace().map(String::from).collect();
    let expected: Vec<Found> = [
        (
            "cf-chip",
            "color interactive label removable size",
            "cf-click cf-remove",
        ),
        ("cf-chip", "label removable", "cf-remove"),
        ("cf-heading", "class level noMargin", ""),
        ("cf-hover-reveal", "revealed", ""),
        (
            "cf-list-item",
            "description disabled expandable expanded label",
            "cf-click cf-expand",
        ),
        ("cf-list-item", "label", "cf-click"),
        ("cf-progress", "indeterminate", ""),
        ("cf-progress", "max value", ""),
        ("cf-separator", "decorative orientation", ""),
        (
            "cf-text",
            "aria-label block role slot tone truncate variant",
            "",
        ),
        ("cf-text", "slot", ""),
        ("cf-tones", "notes", ""),
    ]
    .into_iter()
    .map(|(tag, properties, events)| (tag.into(), names(properties), names(events)))
    .collect();
    assert_eq!(found, expected);
    // A value outside its declared type, an attribute the component does not
    // declare, and a value where an event binding belongs are each refused.
    for (accepted, replacement) in [
        (
            r#"tone={s.count > 2 ? "error" : "muted"}"#,
            r#"tone="loud""#,
        ),
        (
            r#"tone={s.count > 2 ? "error" : "muted"}"#,
            "tone={s.picked}",
        ),
        (r#"variant="caption""#, r#"variant="title""#),
        ("block truncate", "block={s.count}"),
        ("level={2}", r#"level="2""#),
        ("noMargin", "noMargin={s.picked}"),
        (r#"orientation="vertical""#, r#"orientation="diagonal""#),
        ("value={s.count} max", "value={s.picked} max"),
        ("max={10}", r#"max="10""#),
        ("max={10}", "min={1}"),
        ("max={10}", "max={10} oncf-click={up}"),
        (
            "<cf-tones notes={s.picked}/>",
            "<cf-tones notes={s.picked} muted/>",
        ),
        (
            "<cf-progress indeterminate",
            "<cf-progress indeterminate={s.count}",
        ),
        ("revealed={s.open}", "revealed={s.picked}"),
        ("revealed={s.open}", "revealed={s.open} oncf-click={up}"),
        (r#"size="sm""#, r#"size="s""#),
        (r#"color="primary""#, r#"variant="primary""#),
        (r#"color="primary""#, "color={s.picked}"),
        ("label={s.picked}", "label={s.count}"),
        (CHOOSE, "oncf-click={s.picked}"),
        ("oncf-remove={up}", "oncf-remove={s.open}"),
        // A handler reads only data its control's event sends.
        (CHOOSE, "oncf-click={pick(s)}"),
        (CHOOSE, "oncf-click={fill(s)}"),
        (CHOOSE, "oncf-click={expand(s)}"),
        ("oncf-remove={up}", "oncf-remove={peek(s)}"),
        ("oncf-expand={expand(s)}", "oncf-expand={pick(s)}"),
        ("oncf-remove={up}", "oncf-remove={pick(s)}"),
        (
            "<cf-separator orientation",
            r#"<cf-separator data-store="a" orientation"#,
        ),
    ] {
        assert!(source.contains(accepted), "{accepted}");
        refused(
            &request(&source.replace(accepted, replacement)),
            "Type error",
        );
    }
    // A handler that takes `void` reads none of the event's data, and an
    // event arrow cannot take the event at all.
    accepted(&request(
        &source.replace("oncf-click={up}", "oncf-click={clear(s)}"),
    ));
    accepted(&request(
        &source.replace("oncf-expand={expand(s)}", "oncf-expand={clear(s)}"),
    ));
    refused(
        &request(&source.replace(CHOOSE, "oncf-click={(e: {label: string}) => pick(s)(e)}")),
        "Type error",
    );
}

#[test]
fn map_binds_only_pin_indices_and_personal_view_changes() {
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface State {index:number; zoom:number}
const select=handler<{index:number},State>((e,s)=>{s.index=e.index;});
const move=handler<{lat:number;lng:number;zoom:number},State>((e,s)=>{s.zoom=e.zoom;});
const click=handler<{lat:number;lng:number},State>((e,s)=>{s.index=e.lat;});
const echo=handler<{title:string},State>((_,s)=>{s.index=0;});
export default pattern((s:PatternState<State>)=>({[UI]:
<cf-map center={{lat:1,lng:2}} zoom={s.zoom} markers={[{position:{lat:1,lng:2},title:"Park"}]} selection={s.index} fitToBounds interactive
oncf-marker-click={select(s)} oncf-click={click(s)} oncf-bounds-change={move(s)}/> }));"#;
    accepted(&request(source));
    accepted(&request(&source.replace(",title:\"Park\"", "")));
    for (from, to) in [
        ("lat:1", "lat:true"),
        ("lat:1", "extra:0,lat:1"),
        ("position:{", "id:0,position:{"),
        ("selection={s.index}", "selection={false}"),
        ("select(s)", "echo(s)"),
        ("select(s)", "click(s)"),
        ("click(s)", "move(s)"),
    ] {
        refused(&request(&source.replace(from, to)), "Type error");
    }
}

#[test]
fn layout_controls_take_exact_values_and_bind_their_own_events() {
    use commonfabric_core_ir::plan::TemplateNode;
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
interface State {count:number; open:boolean; key:string}
const add=handler<{},State>((_,s)=>{s.count=s.count+1;});
const press=handler<{code:string;ctrl:boolean},State>((e,s)=>{s.key=e.code;});
const named=handler<{name?:string},State>((_,s)=>{s.count=s.count+1;});
const toggle=handler<{open:boolean},State>((e,s)=>{s.open=e.open;});
const fill=handler<{value:string},State>((e,s)=>{s.key=e.value;});
const reset=handler<void,State>((_,s)=>{s.count=0;});
export default pattern((s:PatternState<State>)=>({[UI]:<div>
<cf-keybind name="next" code="BracketRight" ctrl alt meta={false} shift={false} ignoreEditable preventDefault stopPropagation={false} allowRepeat={false} oncf-keybind={press(s)}/>
<cf-keybind code="KeyR" ctrl oncf-keybind={add(s)}/>
<cf-collapsible open={s.open} disabled={false} oncf-toggle={toggle(s)} style="flex: 0 0 auto"><span slot="trigger">More</span><p>{s.count}</p></cf-collapsible>
<cf-resizable-panel-group direction="horizontal" stackBelow={768} className="body">
<cf-resizable-panel defaultSize={28} minSize={20} maxSize={45} collapsible hideWhenStacked>A</cf-resizable-panel>
<cf-resizable-handle withHandle/>
<cf-resizable-panel defaultSize={72} minSize={40}>B</cf-resizable-panel>
</cf-resizable-panel-group>
</div>}));"#;
    let (_, plan) = accepted(&request(source));
    let mut tags = vec![];
    fn visit(node: &TemplateNode, tags: &mut Vec<(String, usize)>) {
        match node {
            TemplateNode::Component {
                component,
                events,
                children,
                ..
            } => {
                let tag = String::from_utf8(component.index_key().to_vec()).unwrap();
                tags.push((tag, events.len()));
                children.iter().for_each(|child| visit(child, tags));
            }
            TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => {
                children.iter().for_each(|child| visit(child, tags))
            }
            _ => {}
        }
    }
    for template in plan.templates.values() {
        visit(&template.root, &mut tags);
    }
    tags.sort();
    let expected = [
        ("cf-collapsible", 1),
        ("cf-keybind", 1),
        ("cf-keybind", 1),
        ("cf-resizable-handle", 0),
        ("cf-resizable-panel", 0),
        ("cf-resizable-panel", 0),
        ("cf-resizable-panel-group", 0),
    ]
    .map(|(tag, events)| (tag.to_string(), events));
    assert_eq!(tags, expected);
    for (accepted, replacement) in [
        (r#"direction="horizontal""#, r#"direction="diagonal""#),
        ("stackBelow={768}", r#"stackBelow="768""#),
        ("defaultSize={28}", r#"defaultSize="28""#),
        ("withHandle", "withHandle={1}"),
        ("open={s.open}", "open={s.count}"),
        (r#"code="KeyR""#, "code={s.count}"),
        (r#"code="KeyR""#, r#"key="r""#),
        // A size reported by a group carries an array, which an event does not.
        (r#"className="body""#, "oncf-resize={add(s)}"),
        // A handler reads only data its control's event sends.
        ("oncf-toggle={toggle(s)}", "oncf-toggle={fill(s)}"),
        ("oncf-keybind={press(s)}", "oncf-keybind={toggle(s)}"),
        ("oncf-keybind={add(s)}", "oncf-keybind={fill(s)}"),
        // The name is the pattern's own, so the event does not echo it.
        ("oncf-keybind={add(s)}", "oncf-keybind={named(s)}"),
    ] {
        assert!(source.contains(accepted), "{accepted}");
        refused(
            &request(&source.replace(accepted, replacement)),
            "Type error",
        );
    }
    // A handler that takes `void` reads none of the event's data.
    accepted(&request(
        &source.replace("oncf-keybind={add(s)}", "oncf-keybind={reset(s)}"),
    ));
    accepted(&request(
        &source.replace("oncf-toggle={toggle(s)}", "oncf-toggle={reset(s)}"),
    ));
}

#[test]
fn cf_vscroll_properties_and_scroll_event_binding() {
    let source = r#"import { Default, handler, pattern, PatternState, UI } from "@commonfabric/pattern-language";
type State = { top: Default<number, 0>; height: Default<number, 0>; view: Default<number, 0> };
const onScroll = handler<{ scrollTop: number; scrollHeight: number; clientHeight: number }, State>((e, s) => {
    s.top = e.scrollTop;
    s.height = e.scrollHeight;
    s.view = e.clientHeight;
});
const peek = handler<{ scrollTop?: number }, State>((e, s) => {
    s.top = e.scrollTop ?? 0;
});
const badField = handler<{ scrollLeft: number }, State>((e, s) => {
    s.top = e.scrollLeft;
});
const badType = handler<{ scrollTop: string }, State>((_, s) => {
    s.top = 1;
});
const reset = handler<void, State>((_, s) => {
    s.top = 0;
});
export default pattern((s: PatternState<State>) => ({
    [UI]: (
        <cf-vscroll flex showScrollbar fadeEdges snapToBottom oncf-scroll={onScroll(s)}>
            <p>{s.top}</p>
        </cf-vscroll>
    ),
}));"#;
    let (_, plan) = accepted(&request(source));
    let mut found = None;
    for template in plan.templates.values() {
        if let commonfabric_core_ir::plan::TemplateNode::Component {
            component,
            properties,
            events,
            ..
        } = &template.root
            && component.index_key() == b"cf-vscroll"
        {
            let props = properties
                .keys()
                .map(|k| String::from_utf8(k.index_key().to_vec()).unwrap())
                .collect::<Vec<_>>();
            let evs = events
                .keys()
                .map(|k| String::from_utf8(k.index_key().to_vec()).unwrap())
                .collect::<Vec<_>>();
            found = Some((props, evs));
        }
    }
    let (mut props, evs) = found.expect("cf-vscroll component");
    props.sort();
    assert_eq!(
        props,
        vec!["fadeEdges", "flex", "showScrollbar", "snapToBottom"]
    );
    assert_eq!(evs, vec!["cf-scroll"]);

    // Partial and void scroll handlers also compile cleanly.
    accepted(&request(
        &source.replace("oncf-scroll={onScroll(s)}", "oncf-scroll={peek(s)}"),
    ));
    accepted(&request(
        &source.replace("oncf-scroll={onScroll(s)}", "oncf-scroll={reset(s)}"),
    ));

    // Undeclared scroll payload fields and mistyped properties are refused.
    for (accepted_part, replacement) in [
        ("oncf-scroll={onScroll(s)}", "oncf-scroll={badField(s)}"),
        ("oncf-scroll={onScroll(s)}", "oncf-scroll={badType(s)}"),
        ("snapToBottom", "snapToBottom={1}"),
    ] {
        refused(
            &request(&source.replace(accepted_part, replacement)),
            "Type error",
        );
    }
}

#[test]
fn connector_replies_reject_references_and_accept_null() {
    for call in [
        "fetchJson<Data>({url:s.path})",
        "generateObject<Data>({prompt:s.path})",
    ] {
        for (ty, accepted) in [
            ("InstanceRef<{name:string}>", false),
            ("string|null", true),
            ("{name:string|null}[]", true),
            ("InstanceRef<{name:string}>|null", false),
        ] {
            let source = format!(
                r#"import {{pattern,fetchJson,generateObject,type InstanceRef,type PatternState}} from "@commonfabric/pattern-language";
            type Data={{item:{ty}}};
            export default pattern((s:PatternState<{{path:string}}>)=>{{
                const request={call};
                return {{result:request.result}};
            }});"#
            );
            let response = parity(&request(&source));
            let analyzed = matches!(response, CompileResponse::Analyzed { .. });
            assert_eq!(analyzed, accepted, "{call} {ty}: {response:?}");
        }
    }
}

#[test]
fn action_names_are_static_nonempty_template_metadata() {
    use commonfabric_core_ir::plan::{Attribute, TemplateNode};
    let src = r#"import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{action:string}>)=>({
            [UI]:<button data-ui-action="CreateProfile" title={s.action}/>
        }));"#;
    for tag in ["button", "cf-button", "cf-submit-input"] {
        let source = src.replace("button", tag);
        let (_, mut plan) = accepted(&request(&source));
        for bad in [r#""""#, "{s.action}", "{42}"] {
            refused(
                &request(&source.replace(r#""CreateProfile""#, bad)),
                "Type error",
            );
        }
        let root = &mut plan.templates.values_mut().next().unwrap().root;
        let (TemplateNode::Element { attributes, .. }
        | TemplateNode::Component {
            properties: attributes,
            ..
        }) = root
        else {
            panic!()
        };
        let action = "data-ui-action".into();
        assert!(matches!(attributes[&action], Attribute::Constant { .. }));
        let dynamic = attributes.remove(&"title".into()).unwrap();
        attributes.insert(action, dynamic);
        assert!(verify_plan(&plan).is_err());
    }
    let (_, display) = accepted(&request(&src.replace("button", "span")));
    assert!(display.interface.reviewed_writers.is_empty());
    assert!(display.templates.values().all(|t| t.reviewed(0).is_none()));
}

#[test]
fn component_properties_and_events_have_registered_types() {
    use commonfabric_core_ir::plan::SinkClass;
    let src = r#"import {handler,pattern,UI,type PatternState} from '@commonfabric/pattern-language';
        type S={text:string};
        const send=handler<{message:string},S>((e,s)=>{s.text=e.message;});
        const upload=handler<{value:string},S>((e,s)=>{s.text=e.value;});
        export const App=pattern((s:PatternState<S>)=>({[UI]:<div>
            <cf-empty-state message={s.text}/>
            <cf-message-input placeholder={s.text} appearance="rounded" oncf-send={send(s)}/>
            <cf-image-input buttonText={s.text} multiple maxSizeBytes={4000000} includeData showPreview={false} variant="secondary" oncf-change={upload(s)}/>
        </div>}));"#;
    let (_, plan) = accepted(&request(src));
    for name in ["message", "placeholder", "buttonText"] {
        let mut altered = plan.clone();
        let hole = altered.templates.values_mut().flat_map(|t| t.holes.values_mut())
            .find(|h| matches!(&h.sink, SinkClass::ComponentProperty {property} if property.index_key() == name.as_bytes()))
            .unwrap();
        hole.sink = SinkClass::Attribute;
        assert!(verify_plan(&altered).is_err(), "{name}");
    }
    let with = |added: &str| src.replace("<cf-empty-state", &format!("{added}<cf-empty-state"));
    accepted(&request(&with("<cf-author $value={s.text}/>")));
    refused_with(
        &request(&with("<cf-link-preview url={s.text}/>")),
        "use <a href> instead",
        "cf-link-preview",
    );
    for (wrong, message) in [
        (
            "<cf-author $value={s.text}>Ada</cf-author>",
            "takes no children",
        ),
        (
            "<cf-iframe/>",
            "declare a guest<Contract> instead of cf-iframe",
        ),
        (
            "<p data-ui-pattern={s.text}/>",
            "write `data-ui-pattern` as a quoted text",
        ),
        (
            "<p discloses={s.text}/>",
            "expected an array of disclosed values",
        ),
        (
            "<p discloses=\"text\"/>",
            "expected an array of disclosed values",
        ),
        (
            "<p discloses={[s.text]} discloses={[s.text]}/>",
            "duplicate disclosure set",
        ),
    ] {
        refused_with(&request(&with(wrong)), message, wrong);
    }
    for (old, bad) in [
        ("message={s.text}", "message={42}"),
        ("rounded", "square"),
        ("showPreview={false}", "showPreview={42}"),
    ] {
        refused(&request(&src.replace(old, bad)), "Type error");
    }
}

/// Lists the named properties of a plan in template order.
fn named_properties(plan: &mut ExecutablePlan) -> Vec<(String, &mut Attribute)> {
    let mut found = vec![];
    let mut nodes = plan
        .templates
        .values_mut()
        .map(|template| &mut template.root)
        .collect::<Vec<_>>();
    while let Some(node) = nodes.pop() {
        if let TemplateNode::Element {
            attributes,
            children,
            ..
        }
        | TemplateNode::Component {
            properties: attributes,
            children,
            ..
        } = node
        {
            for (name, attribute) in attributes.iter_mut() {
                if matches!(attribute, Attribute::Named { .. }) {
                    found.push((String::from_utf16(&name.to_utf16()).unwrap(), attribute));
                }
            }
            nodes.extend(children.iter_mut().rev());
        }
    }
    found
}

const NAMED_PROPERTIES: &str = r##"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
    interface State {accent:string; border?:string; scheme:"auto"|"dark"; tone:"muted"|"success";
        ink:{kind:"plain";color:string}|{kind:"pair";light:string;dark:string}}
    export default pattern((s:PatternState<State>)=>({[UI]:<div title={s.accent}>
        <cf-theme theme={{fontSize:"1rem",colorScheme:s.scheme,
            colors:{text:{light:s.accent,dark:"#fff"},border:s.border,accent:s.ink}}}><p>Hello</p></cf-theme>
        <cf-copy-button text={{"text/plain":s.accent}} />
        <cf-map center={{lng:2,lat:1}} markers={[{title:"Park",position:{lat:1,lng:2}}]} zoom={3} />
        <cf-markdown content={s.scheme} /><cf-text tone={s.tone}>Tone</cf-text>
    </div>}));"##;

#[test]
fn component_properties_carry_the_names_of_their_fields_and_cases() {
    fn describe(shape: &ValueShape) -> String {
        let text = |t: &Text| String::from_utf16(&t.to_utf16()).unwrap();
        let fields = shape.fields.iter().map(describe).collect::<Vec<_>>();
        let mut out = text(&shape.kind);
        if !shape.name.index_key().is_empty() {
            out = format!("{}: {out}", text(&shape.name));
        }
        if !fields.is_empty() {
            out.push_str(&format!("({})", fields.join(", ")));
        }
        out
    }
    let (_, mut plan) = accepted(&request(NAMED_PROPERTIES));
    let shapes = named_properties(&mut plan)
        .into_iter()
        .map(|(name, attribute)| {
            let Attribute::Named { shape, .. } = attribute else {
                unreachable!()
            };
            (name, describe(shape))
        })
        .collect::<Vec<_>>();
    // The title of the native element and the map's zoom need no names. The
    // engine turns the case of a Markdown text into that text itself.
    let expected = [
        (
            "theme",
            "record(colorScheme: literal(auto: string, dark: string), \
             colors: record(accent: union(\
             record(color: string, kind: string), \
             record(dark: string, kind: string, light: string)), \
             border: optional(string), \
             text: record(dark: string, light: string)), fontSize: string)",
        ),
        ("text", "record(text/plain: string)"),
        ("center", "record(lat: number, lng: number)"),
        (
            "markers",
            "array(record(position: record(lat: number, lng: number), title: optional(string)))",
        ),
        ("tone", "literal(muted: string, success: string)"),
    ];
    assert_eq!(
        shapes,
        expected.map(|(name, shape)| (name.to_owned(), shape.to_owned()))
    );
}

#[test]
fn verifier_matches_the_names_of_a_component_property_to_its_type() {
    let (_, plan) = accepted(&request(NAMED_PROPERTIES));
    fn theme(plan: &mut ExecutablePlan) -> &mut ValueShape {
        let Attribute::Named { shape, .. } = named_properties(plan).swap_remove(0).1 else {
            unreachable!()
        };
        shape
    }
    // A part that keeps its numbers is allowed. The component ignores it.
    let mut opaque = plan.clone();
    theme(&mut opaque).fields[1].kind = "value".into();
    assert!(verify_plan(&opaque).is_err());
    theme(&mut opaque).fields[1].fields.clear();
    verify_plan(&opaque).unwrap();

    type Forgery = (&'static str, fn(&mut ValueShape));
    let forge: [Forgery; 6] = [
        ("missing field", |s| drop(s.fields.pop())),
        ("duplicate name", |s| s.fields[1].name = "fontSize".into()),
        ("empty name", |s| s.fields[2].name = "".into()),
        ("wrong kind", |s| s.fields[2].kind = "number".into()),
        ("unknown kind", |s| s.fields[2].kind = "ref".into()),
        ("wrong case", |s| {
            s.fields[0].fields[1].name = "light".into()
        }),
    ];
    for (case, change) in forge {
        let mut forged = plan.clone();
        change(theme(&mut forged));
        assert!(verify_plan(&forged).is_err(), "{case}");
    }

    // Only a component's own property hole can carry names.
    let mut forged = plan.clone();
    let named = named_properties(&mut forged).swap_remove(0).1.clone();
    for template in forged.templates.values_mut() {
        if let TemplateNode::Element { attributes, .. } = &mut template.root {
            attributes.insert("title".into(), named.clone());
        }
    }
    assert!(verify_plan(&forged).is_err());
}

#[test]
fn handler_randomness_and_numeric_validation_use_plan_operations() {
    use commonfabric_core_ir::plan::ContextValue;
    let src = r#"import {handler,pattern,type PatternState} from '@commonfabric/pattern-language';
        type S={n:number};
        const draw=handler<void,S>((_,s,ctx)=>{s.n=ctx.random();});
        export const App=pattern((s:PatternState<S>)=>({draw:draw(s),finite:Number.isFinite(s.n)}));"#;
    let (_, plan) = accepted(&request(src));
    assert!(
        plan.handlers
            .values()
            .any(|h| h.effects.context.contains(&ContextValue::Random))
    );
    use commonfabric_core_oplib::profile::BootstrapLibraryOp;
    assert!(plan.functions.iter().flat_map(|f| &f.body.instructions).any(|i|
        matches!(i.operation, Operation::Library { op, .. } if op.0 == BootstrapLibraryOp::NumberIsFinite as u32)
    ));
    refused(
        &request(&src.replace("ctx.random()", "ctx.random(1)")),
        "Type error",
    );
}

#[test]
fn fixed_precision_is_a_binary_library_call_even_when_omitted() {
    use commonfabric_core_oplib::profile::BootstrapLibraryOp;
    let src = r#"import {pattern,type PatternState} from '@commonfabric/pattern-language';
      type S={n:number; digits:number; opt?:number};
      export const App=pattern((s:PatternState<S>)=>({
        missing:s.n.toFixed(undefined), optional:s.n.toFixed(s.opt), whole:s.n.toFixed(), cents:s.n.toFixed(2), varying:(2.5).toFixed(s.digits)
      }));"#;
    let (_, plan) = accepted(&request(src));
    let calls = plan
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .filter(|i| {
            matches!(&i.operation, Operation::Library { op, arguments, .. }
            if op.0 == BootstrapLibraryOp::NumberToFixed as u32 && arguments.len() == 2)
        });
    assert_eq!(calls.count(), 5);
    accepted(&request(&src.replace(
        "s.n.toFixed(2)",
        "s.opt !== undefined ? s.opt.toFixed(2) : ''",
    )));
    for invalid in ["'2'", "true", "1, 2"] {
        refused(
            &request(&src.replace("toFixed(2)", &format!("toFixed({invalid})"))),
            "Type error",
        );
    }
}

const EVENT_ARROW: &str = r#"
import {handler,pattern,UI,type BlobRef,type Default,type PatternState,type Principal,type Text} from "@commonfabric/pattern-language";
interface State {round:Default<number,47>;text:Default<string,"">;body:Text;file?:BlobRef;who?:Principal}
const note=handler<{round:number;text:string},State>((e,s)=>{s.round=e.round;s.text=e.text;});
const tick=handler<{round:number;on:boolean},State>((e,s)=>{s.round=e.round;s.text=e.on?"on":"off";});
const at=handler<{round:number;x:number},State>((e,s)=>{s.round=e.round+e.x;});
const near=handler<{round:number;x?:number},State>((e,s)=>{s.round=e.round+(e.x??0);});
const attach=handler<{round:number;files:{file:BlobRef;name:string}[]},State>((e,s)=>{
  s.round=e.round;s.file=e.files[0]?.file;});
const pick=handler<{round:number;who:Principal},State>((e,s)=>{s.round=e.round;s.who=e.who;});
export default pattern((s:PatternState<State>)=>{
  const send=note(s);const ticks=tick(s);const place=at(s);const point=near(s);const add=attach(s);const choose=pick(s);
  return {[UI]:<div>VIEW</div>};
});"#;

/// The names of the values that the view's one event takes from the host, and the
/// number of values that it takes from the row.
fn event_arguments(plan: &ExecutablePlan) -> (Vec<String>, usize) {
    let mut pending: Vec<_> = plan.templates.values().map(|t| &t.root).collect();
    let mut names = vec![];
    let mut computed = 0;
    while let Some(node) = pending.pop() {
        let (events, children) = match node {
            TemplateNode::Element {
                events, children, ..
            }
            | TemplateNode::Component {
                events, children, ..
            } => (Some(events), children),
            TemplateNode::Fragment { children } => (None, children),
            _ => continue,
        };
        pending.extend(children);
        for argument in events
            .into_iter()
            .flatten()
            .flat_map(|(_, e)| e.arguments.values())
        {
            match argument {
                EventArgument::Payload { name } | EventArgument::Handle { name } => {
                    names.push(String::from_utf16(&name.to_utf16()).unwrap());
                }
                EventArgument::Column { .. } => computed += 1,
                other => panic!("{other:?}"),
            }
        }
    }
    (names, computed)
}

#[test]
fn an_event_arrow_joins_what_the_event_sends_with_values_of_the_view() {
    for (view, sent) in [
        (
            "<input onChange={(e)=>send({round:s.round,text:e.value})}/>",
            "value",
        ),
        (
            "<textarea onInput={(e)=>send({round:s.round,text:e.value})}/>",
            "value",
        ),
        (
            "<input type=\"checkbox\" onChange={(e)=>ticks({round:s.round,on:e.checked})}/>",
            "checked",
        ),
        (
            "<cf-input oncf-submit={(e)=>send({round:s.round,text:e.value})}/>",
            "value",
        ),
        (
            "<cf-input oncf-submit={(e)=>send({round:s.round,text:e.detail.value})}/>",
            "value",
        ),
        (
            "<cf-message-input oncf-send={(e)=>send({round:s.round,text:e.message})}/>",
            "message",
        ),
        (
            "<cf-message-input oncf-send={(e:{message:string})=>send({round:s.round,text:e.message})}/>",
            "message",
        ),
        (
            "<cf-message-input oncf-send={({message})=>send({round:s.round,text:message})}/>",
            "message",
        ),
        (
            "<cf-message-input oncf-send={s.round>0?(e)=>send({round:s.round,text:e.message}):undefined}/>",
            "message",
        ),
        (
            "<cf-file oncf-files={(e)=>add({round:s.round,files:e.files})}/>",
            "files",
        ),
        (
            "<cf-principal-input oncf-change={(e)=>choose({round:s.round,who:e.value})}/>",
            "value",
        ),
        (
            "<cf-person-input oncf-pick-principal={(e)=>choose({round:s.round,who:e.value})}/>",
            "value",
        ),
        (
            "<cf-code-editor $value={s.body} oncf-change={(e)=>place({round:s.round,x:e.from})}/>",
            "from",
        ),
        (
            "<cf-code-editor $value={s.body} oncf-selection-change={(e)=>place({round:s.round,x:e.detail.to})}/>",
            "to",
        ),
        (
            "<div onPointerMove={(e)=>point({round:s.round,x:e.fractionX})}/>",
            "fractionX",
        ),
    ] {
        let (_, plan) = accepted(&request(&EVENT_ARROW.replace("VIEW", view)));
        assert_eq!(event_arguments(&plan), (vec![sent.to_owned()], 1), "{view}");
    }
}

#[test]
fn a_drop_sends_the_row_that_the_person_dropped() {
    let source = r#"import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
interface Thing {name:string;at:Default<number,0>}
interface State {things:Default<Thing[],[]>;name:Default<string,"">}
const plain=handler<{sourceCell:Thing},State>((e,_)=>{e.sourceCell.at=1;});
const inside=handler<{detail:{sourceCell:Thing}},State>(({detail},_)=>{detail.sourceCell.at=1;});
const maybe=handler<{detail:{sourceCell?:Thing}},State>((e,s)=>{if(e.detail.sourceCell===undefined)s.name="";});
const nothing=handler<{sourceCell:Thing|null},State>((_,s)=>{s.name="";});
const hidden=handler<{detail:{sourceCell:Thing|null}},State>((_,s)=>{s.name="";});
const kept=handler<{thing:Thing|null},State>((_,s)=>{s.name="";});
const placed=handler<{detail:{sourceCell:Thing};fractionX?:number},State>((e,_)=>{e.detail.sourceCell.at=e.fractionX??0;});
const put=handler<{to:number;thing:Thing;x?:number},State>((e,_)=>{e.thing.at=e.to+(e.x??0);});
const named=handler<{name:string},State>((e,s)=>{s.name=e.name;});
const typed=handler<{detail:{sourceCell:Thing;type:string}},State>((e,_)=>{e.detail.sourceCell.at=1;});
export default pattern((s:PatternState<State>)=>{
  const a=put(s);
  const b=named(s);
  const c=kept(s);
  return {[UI]:<main>
    {s.things.map((thing)=><cf-drag-source $cell={thing}>{thing.name}</cf-drag-source>)}
    <cf-drop-zone oncf-drop={EVENT}>Here</cf-drop-zone>
  </main>};
});"#;
    for (event, sent) in [
        ("plain(s)", &["sourceCell"][..]),
        ("inside(s)", &["sourceCell"]),
        ("maybe(s)", &["sourceCell"]),
        ("placed(s)", &["fractionX", "sourceCell"]),
        ("(e)=>a({to:1,thing:e.sourceCell})", &["sourceCell"]),
        (
            "({detail,fractionX})=>a({to:1,thing:detail.sourceCell,x:fractionX})",
            &["fractionX", "sourceCell"],
        ),
    ] {
        let (_, plan) = accepted(&request(&source.replace("EVENT", event)));
        let mut names = event_arguments(&plan).0;
        names.sort();
        assert_eq!(names, sent, "{event}");
    }
    for (event, message) in [
        // The row is no text and no number.
        ("(e)=>b({name:e.sourceCell})", "not assignable to String"),
        ("typed(s)", "the event sends no type"),
        ("nothing(s)", "Dropped row is not assignable to"),
        ("hidden(s)", "Dropped row is not assignable to"),
        (
            "(e)=>c({thing:e.sourceCell})",
            "Dropped row is not assignable to",
        ),
        ("(e)=>a({to:1,thing:e.row})", "`e.sourceCell`"),
    ] {
        refused_with(&request(&source.replace("EVENT", event)), message, event);
    }
}

#[test]
fn a_press_sends_its_place_where_it_has_one() {
    let source = r#"import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
interface State {round:Default<number,0>;x:Default<number,0>;}
const pin=handler<{round:number;x?:number;y?:number},State>((e,s)=>{s.x=e.x??0.5;});
const bound=handler<{fractionX?:number},State>((e,s)=>{s.x=e.fractionX??0.5;});
const always=handler<{fractionX:number},State>((e,s)=>{s.x=e.fractionX;});
const strict=handler<{round:number;x:number},State>((e,s)=>{s.x=e.x;});
export default pattern((s:PatternState<State>)=>{
  const a=pin(s);
  const b=strict(s);
  return {[UI]:<main>VIEW</main>};
});"#;
    let both = vec!["fractionX".to_owned(), "fractionY".to_owned()];
    for event in ["onClick", "onPointerDown", "onPointerUp", "onPointerMove"] {
        for tag in ["button", "div", "input", "a"] {
            let view = format!(
                "<{tag} {event}={{(e)=>a({{round:s.round,x:e.fractionX,y:e.fractionY}})}}/>"
            );
            let (_, plan) = accepted(&request(&source.replace("VIEW", &view)));
            assert_eq!(event_arguments(&plan), (both.clone(), 1), "{view}");
        }
        let view = format!("<button {event}={{bound(s)}}/>");
        let (_, plan) = accepted(&request(&source.replace("VIEW", &view)));
        assert_eq!(event_arguments(&plan), (both[..1].to_vec(), 0), "{view}");
        let view = format!("<button {event}={{(e)=>b({{round:s.round,x:e.fractionX}})}}/>");
        refused_with(
            &request(&source.replace("VIEW", &view)),
            "such as `x?: number`",
            &view,
        );
        let view = format!("<button {event}={{always(s)}}/>");
        refused_with(
            &request(&source.replace("VIEW", &view)),
            "such as `x?: number`",
            &view,
        );
        // The size of an element follows from the text in it, and from the
        // places in the window of two presses.
        for name in ["width", "height", "x", "y"] {
            let view = format!("<button {event}={{(e)=>a({{round:s.round,x:e.{name}}})}}/>");
            refused_with(
                &request(&source.replace("VIEW", &view)),
                &format!("the event sends no {name}"),
                &view,
            );
        }
    }
    let view = "<cf-card onClick={(e)=>a({round:s.round,x:e.fractionX})}/>";
    refused_with(
        &request(&source.replace("VIEW", view)),
        "sends no data",
        view,
    );
}

/// The form is for text that the person types. What the arrow takes from the
/// event is that text, and other text has to be disclosed (LANG-122).
#[test]
fn a_reviewed_form_takes_the_typed_text_through_an_arrow() {
    let source = r#"
import {handler,pattern,UI,type Default,type PatternState,type TrustedActionWrite} from "@commonfabric/pattern-language";
interface State {
  title:Default<string,"Garden room">; saved:Default<string,"Text from the view">;
  notes:TrustedActionWrite<{text:string}[],typeof add,"Send","Room">;
}
const add=handler<{message:string},State>(({message},s)=>{s.notes.push({text:message});});
export default pattern((s:PatternState<State>)=>{
  const send=add(s);
  return {[UI]:<div><strong>{s.title}</strong>
    <cf-message-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send"
      discloses={[s.title]} oncf-send={(e)=>send({message:e.message})}/></div>};
});"#;
    let (_, plan) = accepted(&request(source));
    assert_eq!(event_arguments(&plan), (vec!["message".to_owned()], 0));
    accepted(&request(
        &source.replace("message:e.message", "message:s.title"),
    ));
    let undisclosed = source.replace("message:e.message", "message:s.saved");
    let error = refused(&request(&undisclosed), "LANG-122");
    assert!(error.message.contains("does not disclose"), "{error:?}");
    let control = undisclosed
        .lines()
        .position(|line| line.contains("<cf-message-input"));
    assert_eq!(error.line, control.unwrap() + 1, "{error:?}");
}

#[test]
fn a_child_takes_an_object_that_its_page_writes() {
    let source = |both: &str, state: &str, event: &str, call: &str, value: &str| {
        request(
            &r#"
import {UI,pattern,handler,type Default,type PatternState,type PerSession} from '@commonfabric/pattern-language';
BOTH
interface State {title:Default<string,"Pear">}
interface Part {both:Both; presses:PerSession<Default<number,0>>}
const press=handler<EVENT,STATE>((event,s)=>{s.presses+=1;});
const Pair=pattern((s:PatternState<Part>)=>({
    [UI]:<button onClick={CALL}>{s.both.title} {s.both.price} {s.presses}</button>
}));
export const App=pattern((s:PatternState<State>)=>({
    [UI]:<main><Pair both={VALUE}/></main>
}));
"#
            .replace("BOTH", both)
            .replace("STATE", state)
            .replace("EVENT", event)
            .replace("CALL", call)
            .replace("VALUE", value),
        )
    };
    let replaced = |page: &CompileRequest, old: &str, new: &str| {
        let text = &page.modules["main.tsx"];
        assert!(text.contains(old), "{old}");
        request(&text.replace(old, new))
    };
    let object = "{title:s.title,price:\"x\"}";
    let alias = "type Both={title:string;price:string};";
    let interface = "interface Both {title:string;price:string}";
    let own = r#"Pick<Part,"presses">"#;
    let sent = "()=>press(s)({both:s.both})";
    linked(&source(alias, own, "{both:Both}", sent, object));
    linked(&source(alias, own, "void", "press(s)", object));
    let state = source(alias, "Part", "void", "press(s)", object);
    let message = "The state of a handler in `Pair` has `both`, so pass a stored field of this page. \
        To pass another value, leave `both` out of the state and send it with the event";
    refused_with(&state, message, "state");
    // Without stored rows of the type, an input of an interface is a record too.
    let record = source(interface, own, "void", "press(s)", object);
    linked(&record);
    let message = "`Pair` takes a stored row as `both`, because its type is the interface `Both`. \
        To pass an object, declare the type as `type Both = {";
    // An object is no stored row where the page stores others of the type.
    let state = "interface State {";
    let stored = "interface State {rows:Default<Both[],[]>; ";
    let other = source(interface, own, "void", "press(s)", object);
    refused_with(&replaced(&other, state, stored), message, "rows");
    // A child has one form in a program, so another page's rows count too.
    let list = r#"const List=pattern((s:PatternState<{rows:Default<Both[],[]>}>)=>({
    [UI]:<main>{s.rows.map(row=><Pair both={row}/>)}</main>
}));
export const App="#;
    let mixed = replaced(&record, "export const App=", list);
    let mixed = replaced(&mixed, "<main><Pair", "<main><List/><Pair");
    refused_with(&mixed, message, "another page");
    let without = |value, input| {
        let page = source(interface, own, "void", "press(s)", value);
        let page = replaced(&page, "both:Both;", input);
        replaced(&page, "s.both.", "s.both?.")
    };
    // An input that allows `null` holds the record itself, so it takes both.
    linked(&without("null", "both:Both|null;"));
    linked(&without(object, "both:Both|null;"));
    let page = without("undefined", "both?:Both;");
    linked(&replaced(&page, state, stored));
    linked(&page);
}

#[test]
fn an_event_arrow_says_what_it_cannot_do() {
    const UNCHANGED: &str = "passes a value of the event unchanged";
    for (view, message) in [
        (
            "<cf-message-input oncf-send={(e)=>send({round:s.round,text:e.detail.message})}/>",
            "can use `e.message`",
        ),
        (
            "<cf-message-input oncf-send={(e:{detail:{message:string}})=>send({round:s.round,text:e.detail.message})}/>",
            "can use `e.message`",
        ),
        (
            "<cf-message-input oncf-send={(e)=>send({round:s.round,text:e.message.trim()})}/>",
            UNCHANGED,
        ),
        (
            "<cf-message-input oncf-send={(e)=>send({round:e.message.length,text:\"\"})}/>",
            UNCHANGED,
        ),
        (
            "<cf-message-input oncf-send={(e)=>send({round:s.round,text:`${e.message}!`})}/>",
            UNCHANGED,
        ),
        (
            "<cf-message-input oncf-send={(e)=>send({round:s.round,text:e.message===\"\"?\"none\":\"some\"})}/>",
            UNCHANGED,
        ),
        (
            "<cf-message-input oncf-send={(e)=>send(e)}/>",
            "Name each field that the handler takes",
        ),
        (
            "<cf-code-editor $value={s.body} oncf-selection-change={(e)=>place({round:s.round,x:e.detail})}/>",
            "Name each field that the handler takes",
        ),
        (
            "<cf-message-input oncf-send={(e)=>{send({round:s.round,text:e.message});}}/>",
            "write one handler call",
        ),
        (
            "<cf-message-input oncf-send={({message=\"\"})=>send({round:s.round,text:message})}/>",
            "without a default",
        ),
        (
            "<cf-message-input oncf-send={({...e})=>send({round:s.round,text:e.message})}/>",
            "name the event, or its fields",
        ),
        (
            "<cf-message-input oncf-send={(e,other)=>send({round:s.round,text:e.message})}/>",
            "take only the event",
        ),
        (
            "<cf-message-input oncf-send={(e={message:\"\"})=>send({round:s.round,text:e.message})}/>",
            "name the event without a default",
        ),
        (
            "<cf-message-input oncf-send={({[\"message\"]:text})=>send({round:s.round,text})}/>",
            "name the field of the event",
        ),
        (
            "<cf-message-input oncf-send={(e:{note:string})=>send({round:s.round,text:e.note})}/>",
            "can use `e.message`",
        ),
        (
            "<cf-message-input oncf-send={([text])=>send({round:s.round,text})}/>",
            "or its fields without a default",
        ),
        (
            "<form onSubmit={(e)=>send({round:s.round,text:\"\"})}/>",
            "`oncf-send` of a `<cf-message-input>`",
        ),
        (
            "<cf-input oncf-focus={(e)=>send({round:s.round,text:\"\"})}/>",
            "On `<cf-input>`",
        ),
    ] {
        refused_with(&request(&EVENT_ARROW.replace("VIEW", view)), message, view);
    }
    // The file is in every event, so the handler's field is not optional.
    let source = EVENT_ARROW
        .replace(
            "files:{file:BlobRef;name:string}[]",
            "files?:{file:BlobRef;name:string}[]",
        )
        .replace("e.files[0]?.file", "undefined")
        .replace(
            "VIEW",
            "<cf-file oncf-files={(e)=>add({round:s.round,files:e.files})}/>",
        );
    refused_with(
        &request(&source),
        "write it without `?`",
        "an optional file",
    );
}

#[test]
fn fixed_authorship_is_an_exact_requirement_and_never_an_attestation() {
    use commonfabric_core_ir::plan::{AtomParameter, IntegrityExpr, atom_kind};
    let source = r#"import { pattern, type PatternState, type Cfc } from "@commonfabric/pattern-language";
    type State={verifiedMessage:Cfc<string,{integrity: readonly [{kind:"authored-by"; subject:"alice"}]}>};
    export default pattern((s:PatternState<State>)=>({message:s.verifiedMessage}));"#;
    let (_, plan) = accepted(&request(source));
    let column = plan
        .relations
        .values()
        .flat_map(|r| r.fields.values())
        .next()
        .unwrap();
    let policy = &plan.policies[&column.ty.requires_integrity.unwrap()];
    let IntegrityExpr::Atom { atom } = &policy.integrity else {
        panic!("missing authorship floor")
    };
    assert_eq!(atom.kind, atom_kind::AUTHORED_BY);
    assert_eq!(
        atom.parameters,
        [AtomParameter::Principal {
            value: "alice".into()
        }]
    );
    assert!(policy.authorship.is_none());
    assert!(column.floor.is_none());
    for bad in [r#""""#, "string", r#""alice";scope:"other""#] {
        refused(&request(&source.replace(r#""alice""#, bad)), "PLAN-50");
    }
    refused(
        &request(&source.replace("integrity:", "addIntegrity:")),
        "PLAN-50",
    );
}

#[test]
fn a_literal_component_property_is_a_template_constant() {
    use commonfabric_core_ir::plan::{Attribute, Constant, Literal, TemplateNode};
    for (written, value) in [("-1", -1f64), ("2", 2f64)] {
        let source = format!(
            r#"import {{pattern, type PatternState, UI}} from "@commonfabric/pattern-language";
    export default pattern((s:PatternState<{{size:number}}>)=>({{ [UI]:<cf-heading level={{{written}}}>{{s.size}}</cf-heading> }}));"#
        );
        let (_, plan) = accepted(&request(&source));
        let template = plan.templates.values().next().unwrap();
        let TemplateNode::Component { properties, .. } = &template.root else {
            panic!("{:?}", template.root)
        };
        let Attribute::Constant { value: id } = properties[&"level".into()] else {
            panic!("{written} is computed")
        };
        let Constant::Value {
            value: Literal::Number { value: number },
            ..
        } = &plan.constants[id.0 as usize]
        else {
            panic!("{written} is not a number")
        };
        assert_eq!(number.bits(), value.to_bits());
    }
}

#[test]
fn a_question_requires_an_instance_with_a_done_view() {
    let src = r#"import {handler, pattern, type PatternState, type InstanceRef, type Default} from "@commonfabric/pattern-language";
    type Asked = {title:string;done:boolean};
    type Home = {cards:Default<{shows:InstanceRef<Asked>}[],[]>};
    export const Card = pattern((s:PatternState<{title:string}>)=>({title:s.title, done:false}));
    const ask = handler<string,Home>((title,s)=>{
        const shows:InstanceRef<Asked> = Card({title});
        s.cards.push({shows});
    });
    export default pattern((s:PatternState<Home>)=>({ask:ask(s)}));"#;
    linked(&request(src));
    refused(&request(&src.replace(", done:false", "")), "Type error");
}

#[test]
fn a_record_author_gets_the_rendered_name_without_a_record_shape() {
    use commonfabric_core_ir::plan::{Attribute, TemplateNode};
    let (_, plan) = accepted(&request(
        r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
    export default pattern((s:PatternState<{body:{text:string}}>)=>({ [UI]:<cf-author $value={s.body}/> }));"#,
    ));
    let TemplateNode::Component { properties, .. } = &plan.templates.values().next().unwrap().root
    else {
        panic!("Expected a component")
    };
    assert!(matches!(
        properties.get(&"value".into()),
        Some(Attribute::Hole { .. })
    ));
}

#[test]
fn cfc_components_keep_public_properties_and_a_public_text_ceiling() {
    use commonfabric_core_ir::plan::SinkClass;
    let src = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
    export default pattern((s:PatternState<{body:string;sender:string}>)=>({ [UI]:<div>
        <cf-cfc-label $value={s.body} variant="badge" />
        <cf-cfc-render-boundary maxConfidentiality={[]} $value={s.body}><span>{s.body}</span></cf-cfc-render-boundary>
        <cf-author $value={s.body}/>
        <cf-custody-answer $terms={s.body} $policy={s.body} $output={s.body}/>
    </div>}));"#;
    let (_, plan) = accepted(&request(src));
    let holes = &plan.templates.values().next().unwrap().holes;
    for key in ["value", "terms", "policy", "output"] {
        assert!(holes.values().any(|hole|matches!(&hole.sink,SinkClass::ComponentProperty{property} if property.index_key()==key.as_bytes())));
    }
    assert!(holes.values().any(|hole|matches!(hole.sink,SinkClass::Trusted{policy} if plan.policies[&policy].confidentiality.clauses.is_empty())));
    for (old, new) in [
        ("variant=\"badge\"", "cfcLabel={s.body}"),
        ("<cf-author ", "<cf-author author={s.sender} "),
        ("<cf-author ", "<cf-author avatar={s.sender} "),
        ("$output={s.body}", "answer={s.body}"),
        ("maxConfidentiality={[]}", "maxConfidentiality={[s.body]}"),
        (
            "maxConfidentiality={[]}",
            "maxConfidentiality={[]} declassifyConfidentiality={[s.body]}",
        ),
    ] {
        refused(&request(&src.replace(old, new)), "Type error");
    }
    // Admission rechecks both destinations independently of the JSX checker.
    for (old, new) in [
        (
            SinkClass::Trusted {
                policy: plan.policies.keys().next().copied().unwrap(),
            },
            SinkClass::Text,
        ),
        (
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            SinkClass::Attribute,
        ),
    ] {
        let mut forged = plan.clone();
        let hole = forged
            .templates
            .values_mut()
            .flat_map(|t| t.holes.values_mut())
            .find(|h| h.sink == old)
            .unwrap();
        hole.sink = new;
        assert!(verify_plan(&forged).is_err());
    }
}

const READER_RULES: &str = r#"
import { cfcPattern, exchangeRule as rule, exchangeRules, THIS_POLICY, v } from "@commonfabric/pattern-language";
export const release = rule({
    appliesTo: THIS_POLICY,
    pre: { integrity: [cfcPattern.hasRole(v("who"), THIS_POLICY.subject, "reader")] },
    post: { addAlternatives: [cfcPattern.user(v("who"))] }
});
export const rules = exchangeRules([release]);
"#;

const WITNESSED_RULES: &str = r#"
import { exchangeRule, exchangeRules, THIS_POLICY, type PolicyOf, type Confidential } from "@commonfabric/pattern-language";
export const release = exchangeRule({
    appliesTo: THIS_POLICY,
    pre: { integrity: [{
        type: "https://commonfabric.org/cfc/atom/TransformedBy",
        identity: { kind: "verified", moduleIdentity: THIS_POLICY.moduleIdentity, symbol: "tally" },
        inputWitness: {
            type: "https://commonfabric.org/cfc/atom/TransformedBy",
            identity: { kind: "verified", moduleIdentity: THIS_POLICY.moduleIdentity, symbol: "commit" },
            inputWitness: {
                type: "https://commonfabric.org/cfc/atom/TransformedBy",
                identity: { kind: "verified", moduleIdentity: THIS_POLICY.moduleIdentity, symbol: "submit" }
            }
        }
    }] },
    post: { dropClause: true }
});
export const rules = exchangeRules([release]);
export type Secret = Confidential<string, readonly [PolicyOf<typeof rules>]>;
export const tally = (x: string): string => x;
export const commit = (x: string): string => x;
export const submit = (x: string): string => x;
"#;

fn analyzed_policy(req: &CompileRequest, file: &str) -> PolicyManifest {
    let result = parity(req);
    let CompileResponse::Analyzed {
        analysis,
        executable: None,
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    analysis[file].exchange.policies["rules"].clone()
}

#[test]
fn exchange_identity_follows_the_defining_export_and_its_dependencies() {
    let mut req = request(
        r#"
        import type { Confidential, PolicyOf } from "@commonfabric/pattern-language";
        import { shared } from "./bridge.ts";
        export type Secret = Confidential<string, readonly [PolicyOf<typeof shared>]>;
    "#,
    );
    req.modules.insert(
        "bridge.ts".into(),
        r#"export { rules as shared } from "./rules.ts";"#.into(),
    );
    req.modules.insert(
        "rules.ts".into(),
        format!("import './dep.ts';{READER_RULES}"),
    );
    req.modules
        .insert("dep.ts".into(), "export const n = 1;".into());
    let first = analyzed_policy(&req, "rules.ts");
    let CompileResponse::Analyzed { analysis, .. } = parity(&req) else {
        panic!()
    };
    let offset = req.modules["main.tsx"].find("PolicyOf<typeof").unwrap() as u32;
    assert_eq!(
        analysis["main.tsx"].exchange.references[&offset],
        PolicyReference {
            module: "rules.ts".into(),
            symbol: "rules".into(),
            policy_digest: first.policy_digest,
        }
    );
    assert_eq!(first.manifest["symbol"], "rules");
    let rule = &first.manifest["template"]["exchangeRules"][0];
    assert_eq!(rule["name"], "release");
    assert_eq!(
        rule["preCondition"]["integrity"][0]["space"]["thisPolicyField"],
        "subject"
    );
    assert_eq!(
        rule["postCondition"]["confidentiality"][0]["subject"]["var"],
        "who"
    );
    req.modules
        .get_mut("main.tsx")
        .unwrap()
        .push_str("// consumer edit");
    assert_eq!(first, analyzed_policy(&req, "rules.ts"));
    req.modules
        .get_mut("dep.ts")
        .unwrap()
        .push_str("// helper edit");
    let changed = analyzed_policy(&req, "rules.ts");
    assert_ne!(
        first.manifest["moduleIdentity"],
        changed.manifest["moduleIdentity"]
    );
    assert_ne!(first.policy_digest, changed.policy_digest);
}

#[test]
fn exchange_preserves_witness_order_and_binds_the_manifest_digest() {
    let policy = analyzed_policy(&request(WITNESSED_RULES), "main.tsx");
    let rule = &policy.manifest["template"]["exchangeRules"][0];
    let tally = &rule["preCondition"]["integrity"][0];
    assert_eq!(tally["identity"]["symbol"], "tally");
    assert_eq!(tally["inputWitness"]["identity"]["symbol"], "commit");
    assert_eq!(
        tally["inputWitness"]["inputWitness"]["identity"]["symbol"],
        "submit"
    );
    assert_eq!(
        rule["postCondition"]["confidentiality"],
        serde_json::json!([])
    );
    // hashStringOf({ domain: "cfc/policy-manifest/v1", manifest }) in @commonfabric/data-model.
    assert_eq!(
        policy.policy_digest,
        [
            28, 90, 203, 32, 80, 129, 157, 47, 152, 78, 110, 14, 218, 182, 63, 19, 65, 58, 42, 90,
            197, 241, 99, 105, 14, 120, 13, 134, 34, 21, 244, 34
        ]
    );
}

#[test]
fn exchange_refuses_ambiguous_ownership_unbound_variables_and_forged_witnesses() {
    for src in [
        READER_RULES.replace("export const release", "const release"),
        READER_RULES
            .replace("export const rules = exchangeRules([release]);", "")
            .replace(
                "export const release",
                "export const rules = exchangeRules([release]); export const release",
            ),
        WITNESSED_RULES.replace("dropClause: true", "dropClause: true as string"),
        READER_RULES.replace("export const rules", "export let rules"),
        READER_RULES.replace("[release]", "[release, release]"),
        format!("{READER_RULES} export const other = exchangeRules([release]);"),
        READER_RULES
            .split("export const rules")
            .next()
            .unwrap()
            .into(),
        READER_RULES.replace("user(v(\"who\"))", "user(v(\"other\"))"),
        // A self-referential postcondition cannot enter the closed rule grammar.
        READER_RULES.replace(r#"cfcPattern.user(v("who"))"#, "THIS_POLICY"),
        READER_RULES.replace("THIS_POLICY.subject", "\"space\""),
        READER_RULES.replace("appliesTo: THIS_POLICY", "appliesTo: {thisPolicy:true}"),
        READER_RULES.replace("appliesTo:", "guard: {}, appliesTo:"),
        READER_RULES.replace("pre:", "pre: {}, pre:"),
        READER_RULES.replace("integrity:", "[\"integrity\"]:"),
        WITNESSED_RULES.replace("export const submit", "const submit"),
        WITNESSED_RULES.replace("THIS_POLICY.moduleIdentity", "\"pretend\""),
        WITNESSED_RULES.replace("inputWitness:", "unknownWitness:"),
        WITNESSED_RULES.replace("symbol: \"commit\"", "symbol: \"unlisted\""),
        WITNESSED_RULES.replace("typeof rules", "typeof release"),
        WITNESSED_RULES.replace("typeof rules", "typeof tally"),
        WITNESSED_RULES.replace("dropClause: true", "dropClause: false"),
    ] {
        let result = check_types(&request(&src));
        assert!(
            matches!(&result, CompileResponse::Rejected(errors) if errors[0].rule == "LANG-27"),
            "{result:?} for {src}"
        );
    }
}

#[test]
fn exchange_seal_is_a_builtin_input_witness_and_the_only_recipient() {
    let (start, _) = WITNESSED_RULES.split_once("inputWitness:").unwrap();
    let src = format!(
        r#"{start}inputWitness: {{
        type: "https://commonfabric.org/cfc/atom/TransformedBy",
        identity: {{kind: "builtin", builtinId: "cfc-custody-seal"}}
    }} }}] }},
    post: {{addAlternatives: [{{type: "https://commonfabric.org/cfc/atom/Builtin",name: "cfc-custody-seal"}}]}}
    }});
    export const rules = exchangeRules([release]);
    export function tally(x: string): string {{ return x; }}
    "#
    );
    let policy = analyzed_policy(&request(&src), "main.tsx");
    let rule = &policy.manifest["template"]["exchangeRules"][0];
    assert_eq!(
        rule["preCondition"]["integrity"][0]["inputWitness"]["identity"]["builtinId"],
        "cfc-custody-seal"
    );
    assert_eq!(
        rule["postCondition"]["confidentiality"],
        serde_json::json!([{
            "type":"https://commonfabric.org/cfc/atom/Builtin","name":"cfc-custody-seal"
        }])
    );
    for src in [
        src.replace("builtinId: \"cfc-custody-seal\"", "builtinId: \"fake\""),
        src.replace("name: \"cfc-custody-seal\"", "name: \"fake\""),
        src.replace(
            "exchangeRules([release]);",
            "exchangeRules([release]) satisfies number;",
        ),
    ] {
        assert!(matches!(
            check_types(&request(&src)),
            CompileResponse::Rejected(_)
        ));
    }
}

#[test]
fn exchange_sets_cannot_take_ownership_of_imported_rules() {
    let mut req = request(
        r#"
        import { exchangeRules } from "@commonfabric/pattern-language";
        import { release } from "./policy.ts";
        export const rules = exchangeRules([release]);
    "#,
    );
    req.modules.insert("policy.ts".into(), READER_RULES.into());
    assert!(matches!(parity(&req), CompileResponse::Rejected(errors)
        if errors[0].rule == "LANG-27" && errors[0].message.contains("local owner")));
}

#[test]
fn exchange_rule_notices_do_not_hide_invalid_rule_sets() {
    for (args, reason) in [
        ("", "expected one static argument"),
        ("release", "expected a static array of local rules"),
        ("[]", "empty exchange rule set"),
        ("[{}]", "expected a direct rule identifier"),
    ] {
        let source = WITNESSED_RULES.replace(
            "exchangeRules([release])",
            &format!("exchangeRules({args})"),
        );
        let error = refused(&request(&source), "LANG-27");
        assert_eq!(error.severity, Severity::Error);
        assert_eq!(error.message, reason);
    }
}

/// The rule compiles, because the same source becomes right once a server gives
/// the evidence.
#[test]
fn exchange_rule_for_evidence_that_no_server_gives_has_a_notice() {
    let notices = |source: &str| match parity(&request(source)) {
        CompileResponse::Analyzed { diagnostics, .. } => diagnostics,
        rejected => panic!("{rejected:?}"),
    };
    let [notice] = &notices(WITNESSED_RULES)[..] else {
        panic!("one notice for the rule")
    };
    assert_eq!(
        (&notice.severity, notice.rule.as_str(), notice.line),
        (&Severity::Notice, "LANG-27", 3)
    );
    assert!(notice.message.ends_with("so this rule never applies."));
    assert_eq!(notices(READER_RULES), []);
}

#[test]
fn exchange_keeps_both_reader_and_transformation_rules_in_declared_order() {
    let reader = READER_RULES
        .split_once("export const rules")
        .unwrap()
        .0
        .replace("exchangeRule as rule, exchangeRules, THIS_POLICY,", "")
        .replace("release = rule(", "read = exchangeRule(");
    let transformer = WITNESSED_RULES
        .replace("exchangeRules([release])", "exchangeRules([release, read])")
        .replace(
            "export const submit = (x: string): string => x;",
            r#"
            import {handler} from "@commonfabric/pattern-language";
            type State = {item: string};
            export const submit = handler<string,State>((event,s) => {s.item = event;});
        "#,
        );
    let src = format!("{reader}{transformer}");
    let policy = analyzed_policy(&request(&src), "main.tsx");
    let rules = policy.manifest["template"]["exchangeRules"]
        .as_array()
        .unwrap();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0]["name"], "release");
    assert_eq!(rules[1]["name"], "read");
    let other = analyzed_policy(
        &request(&src.replace("[release, read]", "[read, release]")),
        "main.tsx",
    );
    assert_ne!(policy.policy_digest, other.policy_digest);
    assert_eq!(other.manifest["template"]["exchangeRules"][0], rules[1]);
}

#[test]
fn exchange_implementation_identity_is_the_defining_export_even_with_matching_bodies() {
    let src = format!(
        r#"{WITNESSED_RULES}
        import {{pattern, type PatternState}} from "@commonfabric/pattern-language";
        export function relay(x:string):string {{return x;}}
        type State = {{ secret: Secret }};
        export default pattern((s:PatternState<State>) => ({{
            result: tally(commit(submit(s.secret))), other: relay(s.secret)
        }}));"#
    );
    let (_, plan) = accepted(&request(&src));
    let (digest, policy) = plan.interface.module_policies.first_key_value().unwrap();
    assert_eq!(Some(*digest), policy.digest());
    let mut names = plan
        .interface
        .transformations
        .values()
        .map(|op| {
            assert_eq!(op.module, policy.module);
            std::str::from_utf8(op.symbol.index_key()).unwrap()
        })
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["commit", "submit", "tally"]);
}

#[test]
fn session_handlers_omit_only_unused_default_state() {
    use commonfabric_core_ir::plan::{InputId, ParameterId, Prediction, TemplateNode};
    let src = r#"
    import {handler,pattern,UI,type PatternState,type Confidential,type CurrentPrincipal,
        type Default,type PerUser,type PerSession} from '@commonfabric/pattern-language';
    type Private=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
    type S={a:Default<number,0>; b:PerUser<Confidential<Default<number,0>,Private>>; draft:PerSession<Default<number,0>>};
    const set=handler<void,S>((_,s)=>{BODY});
    export const App=pattern((s:PatternState<S>)=>({set:set(s),[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    for body in [
        "s.draft=1;",
        "if(s.draft===0) throw new Error('invalid'); s.draft=1;",
        "if(s.draft>0){if(s.draft>1){s.draft=2;}}",
        "let total=0; for(const i of [1,2]) {if(i>1) total+=i;} s.draft=total;",
        "function setDraft(n:number){if(n>0) s.draft=n;} setDraft(1);",
    ] {
        let source = src.replace("BODY", body);
        let (compiled, plan) = accepted(&request(&source));
        let narrow = source.replace(
            "handler<void,S>",
            "handler<void,{draft:PerSession<Default<number,0>>}>",
        );
        let (expected, _) = accepted(&request(&narrow));
        assert_eq!(compiled.plan_bytes, expected.plan_bytes, "{body}");
        let handler = plan.handlers.values().next().unwrap();
        let draft = InputId(compiled.updated_lock.exports.active["state:entry#App.draft"]);
        assert_eq!(handler.state, [(ParameterId(1), draft)].into(), "{body}");
        let function = &plan.functions[handler.function.0 as usize];
        assert_eq!(function.body.parameters.len(), 2);
        assert_eq!(function.body.parameters[0], handler.argument_row_type);
        assert!(
            handler
                .effects
                .writes_through_parameters
                .contains_key(&ParameterId(1))
        );
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        assert_eq!(
            events.values().next().unwrap().prediction,
            Prediction::SessionLocal
        );
    }
}

#[test]
fn captured_state_keeps_the_read_and_write_on_distinct_fields() {
    use commonfabric_core_ir::plan::{InputId, ParameterId};
    let (app, plan) = accepted(&request(
        r#"
        import {UI,pattern,handler,type PatternState,type Default,type PerSession} from '@commonfabric/pattern-language';
        type Draft=PerSession<Default<number,0>>;
        type State={first:Draft; middle:Draft; second:Draft};
        const update=handler<{n:number},State>(({n},s)=>{
            function store(value:number) {
                if (value>0) {
                    if (s.first>value) s.second=s.first;
                }
            }
            store(n);
        });
        export const App=pattern((s:PatternState<State>)=>({
            [UI]:<button onClick={()=>update(s)({n:1})}>Update</button>
        }));
    "#,
    ));
    let handler = plan.handlers.values().next().unwrap();
    let input =
        |name: &str| InputId(app.updated_lock.exports.active[&format!("state:entry#App.{name}")]);
    assert_eq!(
        handler.state,
        [
            (ParameterId(1), input("first")),
            (ParameterId(2), input("second"))
        ]
        .into()
    );
    let reads = &handler.effects.reads.through_parameters;
    let writes = &handler.effects.writes_through_parameters;
    assert!(reads.keys().copied().eq([ParameterId(1)]));
    assert!(writes.keys().copied().eq([ParameterId(2)]));

    // Both paths transfer the same live slots and observe their labels.
    let caller = &plan.functions[handler.function.0 as usize];
    let helper = caller.calls.iter().next().unwrap();
    let body = &plan.functions[helper.0 as usize].body;
    let (yes, no) = body
        .instructions
        .iter()
        .find_map(|i| match &i.operation {
            Operation::If { yes, no, .. } => Some((yes, no)),
            _ => None,
        })
        .unwrap();
    assert_eq!(yes.arguments, no.arguments);
    assert!(no.arguments.len() >= body.parameters.len());
}

#[test]
fn an_arm_in_a_function_of_a_view_takes_only_the_values_that_it_uses() {
    let (_, plan) = accepted(&request(
        r#"
        import {UI,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
        type State={flag:Default<boolean,false>; shown:Default<string,"">; other:Default<string,"">};
        function pick(flag:boolean,shown:string,other:string):string {
            const long=other+"!";
            const short=shown+"?";
            return flag ? short : long;
        }
        export const App=pattern((s:PatternState<State>)=>({
            [UI]:<p>{pick(s.flag,s.shown,s.other)}</p>
        }));
    "#,
    ));
    let arms: Vec<_> = plan
        .functions
        .iter()
        .flat_map(|function| &function.body.instructions)
        .filter_map(|instruction| match &instruction.operation {
            Operation::If { yes, no, .. } => Some((yes, no)),
            _ => None,
        })
        .collect();
    let [(yes, no)] = arms.as_slice() else {
        panic!("{arms:?}")
    };
    assert_eq!(yes.arguments.len(), 1);
    assert_eq!(no.arguments.len(), 1);
    assert_ne!(yes.arguments, no.arguments);
}

#[test]
fn session_handlers_omit_every_kind_of_unused_input() {
    use commonfabric_core_ir::plan::{InputId, Prediction, TemplateNode};
    let src = r#"
    import {handler,pattern,UI,type PatternState,type Default,type PerSession,type Wish,type Writable,
        type Principal} from '@commonfabric/pattern-language';
    interface Row {name:string}
    type S={b:FIELD; rows:Row[]; draft:PerSession<Default<number,0>>};
    const set=handler<void,S>((_,s)=>{BODY});
    export const App=pattern((s:PatternState<S>)=>({[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    for field in [
        "number",
        "Principal",
        "Default<Principal[],[]>",
        "Row",
        "Writable<Default<number,1>>",
        "Wish<number,'home','x'>",
    ] {
        for body in [
            "s.draft+=1;",
            "if(s.draft!==1) s.draft=1;",
            "s.draft=[1,2].reduce((sum,n)=>sum+n,0);",
            "s.draft=[1,2].reduce((sum,n)=>sum+n,s.draft);",
            "for(const n of [1,2,3]){if(n===2)continue;s.draft+=n;}",
            "let n=0;while(true){n+=1;if(n>2)break;s.draft+=n;}",
        ] {
            let source = src.replace("FIELD", field).replace("BODY", body);
            let (compiled, plan) = accepted(&request(&source));
            let handler = plan.handlers.values().next().unwrap();
            let draft = InputId(compiled.updated_lock.exports.active["state:entry#App.draft"]);
            assert!(
                handler.state.values().eq([&draft]),
                "{field} {body} {:?}",
                handler.state
            );
            let TemplateNode::Element { events, .. } =
                &plan.templates.values().next().unwrap().root
            else {
                panic!()
            };
            assert_eq!(
                events.values().next().unwrap().prediction,
                Prediction::SessionLocal,
                "{field} {body}"
            );
        }
    }
}

#[test]
fn session_handlers_keep_evaluated_reads_and_leave_out_unused_requirements() {
    use commonfabric_core_ir::plan::{InputId, Prediction, TemplateNode};
    let src = r#"
    import {handler,pattern,UI,type PatternState,type Default,type PerSession,type Wish,type Writable,
        type RequiresIntegrity,type Principal,type CurrentPrincipal} from '@commonfabric/pattern-language';
    type S={a:Default<number,0>; b:FIELD; draft:PerSession<Default<number,0>>};
    const set=handler<void,S>((_,s)=>{BODY s.draft=1;});
    export const App=pattern((s:PatternState<S>)=>({set:set(s),[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    let authored = "RequiresIntegrity<Default<number,1>,readonly [{kind:'authored-by';subject:CurrentPrincipal}]>";
    for (field, body) in [
        (authored, ""),
        (authored, "const ignored=s.b;"),
        ("Default<number,1>", "const ignored=s.b;"),
        ("Default<number,1>", "if (s.draft>0) {s.b=1;}"),
    ] {
        let (compiled, plan) =
            accepted(&request(&src.replace("FIELD", field).replace("BODY", body)));
        let handler = plan.handlers.values().next().unwrap();
        let other = InputId(compiled.updated_lock.exports.active["state:entry#App.b"]);
        let used = !body.is_empty();
        assert_eq!(
            handler.state.values().any(|&input| input == other),
            used,
            "{field} {body}"
        );
        assert_eq!(handler.state.len(), 1 + usize::from(used), "{field} {body}");
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        let prediction = &events.values().next().unwrap().prediction;
        assert_eq!(
            *prediction == Prediction::SessionLocal,
            !used,
            "{field} {body}"
        );
    }
}

#[test]
fn session_local_needs_only_session_state_and_no_server_authority() {
    use commonfabric_core_ir::plan::{Prediction, TemplateNode};
    let source = r#"
    import {handler,pattern,UI,type PatternState,type PerSession,type PerSpace,type PerUser,type Default,type WriteAuthorizedBy,type TrustedActionUiContract} from '@commonfabric/pattern-language';
    type S={draft:PerSession<Default<number,0>>; saved:PerSpace<Default<number,1>>; mine:PerUser<Default<number,2>>};
    const set=handler<void,S>((_,s,ctx)=>{s.draft=VALUE;});
    export const App=pattern((s:PatternState<S>)=>({set:set(s),[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    let prediction = |src: &str| {
        let (_, plan) = accepted(&request(src));
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        events.values().next().unwrap().prediction.clone()
    };
    assert_eq!(
        prediction(&source.replace("VALUE", "1")),
        Prediction::SessionLocal
    );
    assert_eq!(
        prediction(&source.replace("VALUE", "s.draft + 1")),
        Prediction::SessionLocal
    );
    let private = source
        .replace(
            "type Default,",
            "type Confidential,type CurrentPrincipal,type Default,",
        )
        .replace(
            "draft:PerSession<Default<number,0>>",
            r#"draft:PerSession<Confidential<Default<number,0>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>>"#,
        )
        .replace("VALUE", "1");
    assert_eq!(prediction(&private), Prediction::SessionLocal);
    for value in [
        "ctx.time",
        "ctx.random()",
        "ctx.sessionKey === ctx.issuer ? 1 : 0",
        "s.saved",
        "s.mine",
    ] {
        assert_ne!(
            prediction(&source.replace("VALUE", value)),
            Prediction::SessionLocal,
            "{value}"
        );
    }
    let authorized = source
        .replace(
            "Default<number,0>",
            "WriteAuthorizedBy<Default<number,0>,typeof set>",
        )
        .replace("VALUE", "1");
    assert_ne!(prediction(&authorized), Prediction::SessionLocal);
    let trusted = source
        .replace(
            "handler<void,S>",
            r#"handler<TrustedActionUiContract<{n:number},"Save","Surface">,S>"#,
        )
        .replace("VALUE", "1")
        .replace("onClick={set(s)}", "onClick={()=>set(s)({n:1})}");
    assert_eq!(prediction(&trusted), Prediction::ConfirmedOnly);
}

/// CLIENT-50. The page can have a member of another instance, but it need not. So
/// the server always runs such a handler too.
#[test]
fn a_handler_that_uses_a_member_of_an_instance_is_predicted() {
    use commonfabric_core_ir::plan::{Prediction, TemplateNode};
    let source = r#"
    import {handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession} from '@commonfabric/pattern-language';
    type Board=InstanceRef<{count:number}>;
    type S={board:PerSession<Board>; total:Default<number,0>; draft:PerSession<Default<number,0>>};
    const size=(board:Board):number=>board.count;
    const set=handler<void,S>((_,s)=>{BODY});
    export const App=pattern((s:PatternState<S>)=>({[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    for (body, local) in [
        ("s.total=1;", false),
        ("s.draft=1;", true),
        ("s.draft=s.board.count;", false),
        ("s.draft=size(s.board);", false),
        ("s.total=s.board.count;", false),
        ("s.total=s.board.count; s.draft=0;", false),
        ("s.total=size(s.board);", false),
        ("if(isUnavailable(s.board.count)) s.total=1;", false),
    ] {
        let (_, plan) = accepted(&request(&source.replace("BODY", body)));
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        let prediction = &events.values().next().unwrap().prediction;
        let expected = match local {
            true => matches!(prediction, Prediction::SessionLocal),
            false => matches!(prediction, Prediction::Predict { .. }),
        };
        assert!(expected, "{body}: {prediction:?}");
    }
}

/// CLIENT-50. The lookup of a wish can fail or still run. So the server always runs
/// such a handler too, also if it changes only the tab.
#[test]
fn a_handler_that_uses_a_wish_is_predicted() {
    use commonfabric_core_ir::plan::{Prediction, TemplateNode};
    let source = r#"
    import {handler,pattern,UI,type Default,type PatternState,type PerSession,type Wish} from '@commonfabric/pattern-language';
    type S={name?:Wish<string,'home','title'>; draft:PerSession<Default<string,''>>};
    const set=handler<void,S>((_,s)=>{BODY});
    export const App=pattern((s:PatternState<S>)=>({[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    for (body, local) in [
        ("s.draft='';", true),
        ("s.draft=s.name??'';", false),
        ("if(s.name===undefined) s.draft='';", false),
    ] {
        let (_, plan) = accepted(&request(&source.replace("BODY", body)));
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        let prediction = &events.values().next().unwrap().prediction;
        let expected = match local {
            true => matches!(prediction, Prediction::SessionLocal),
            false => matches!(prediction, Prediction::Predict { .. }),
        };
        assert!(expected, "{body}: {prediction:?}");
    }
}

#[test]
fn a_handler_that_converts_json_runs_in_the_browser() {
    use commonfabric_core_ir::plan::{Prediction, TemplateNode};
    let source = r#"
    import {handler,pattern,UI,type PatternState,type PerSession,type Default} from '@commonfabric/pattern-language';
    type S={count:Default<number,0>; draft:PerSession<Default<string,"1">>};
    const size=(text:string):number=>{ const n:number=JSON.parse(text); return n; };
    const set=handler<void,S>((_,s)=>{BODY});
    export const App=pattern((s:PatternState<S>)=>({[UI]:<button onClick={set(s)}>Set</button>}));
    "#;
    for (body, session_local) in [
        ("s.count=size('1');", false),
        ("s.count=size(s.draft); s.draft='';", false),
        ("s.draft=JSON.stringify(size(s.draft)+1);", true),
    ] {
        let (_, plan) = accepted(&request(&source.replace("BODY", body)));
        let TemplateNode::Element { events, .. } = &plan.templates.values().next().unwrap().root
        else {
            panic!()
        };
        let prediction = &events.values().next().unwrap().prediction;
        assert_ne!(*prediction, Prediction::ConfirmedOnly, "{body}");
        assert_eq!(
            *prediction == Prediction::SessionLocal,
            session_local,
            "{body}"
        );
    }
}

#[test]
fn t_lang_3_numeric_and_unicode_set_operands() {
    let source = |expression: &str| {
        request(&format!(
            r#"
        import {{pattern,type PatternState}} from '@commonfabric/pattern-language';
        export const App=pattern((s:PatternState<{{count:bigint; n?:number; text:string}}>)=>({{ok:{expression}}}));
    "#
        ))
    };
    for op in ["<", "<=", ">", ">=", "===", "!=="] {
        let (_, plan) = accepted(&source(&format!("s.count {op} 10n")));
        assert!(plan.functions.iter().any(|f| {
            f.body
                .instructions
                .iter()
                .any(|i| matches!(i.operation, Operation::IntCompare { .. }))
        }));
        let result = compile_in_process(&source(&format!("s.count {op} 10")));
        assert!(
            matches!(&result,CompileResponse::Rejected(ds) if ds[0].message.contains("10n")),
            "{result:?}"
        );
    }
    for expr in [
        r"/^\p{RGI_Emoji}$/v.test(s.text)",
        r"/[[a-z]--[aeiou]]/v.test(s.text)",
        r"/[[a-z]&&[aeiou]]/v.test(s.text)",
        "Number.isFinite(s.n)",
        "Number.isNaN(NaN)",
        "Number.isInteger(-Infinity)",
        "Number.isSafeInteger(1)",
    ] {
        accepted(&source(expr));
    }
    for expr in [
        "s.count < 9223372036854775808n",
        "s.count > -9223372036854775809n",
        "Number.isFinite(s.text)",
        "Number.isInteger(s.count)",
        "Number.isSafeInteger(true)",
        "Number.isNaN(s.n) && s.n > 1",
        "/x/uv.test(s.text)",
    ] {
        assert!(
            matches!(
                compile_in_process(&source(expr)),
                CompileResponse::Rejected(_)
            ),
            "{expr}"
        );
    }
}

#[test]
fn blob_refs_expose_only_metadata_equality_and_non_navigating_sources() {
    use commonfabric_core_ir::plan::{SinkClass, TypeDef};
    let source = r#"
import {pattern, handler, type PatternState, type BlobRef, UI} from "@commonfabric/pattern-language";
type State = { file: BlobRef, other: BlobRef, files: BlobRef[] };
const store = handler<{file: BlobRef}, State>(({file}, s) => {s.file=file;});
export default pattern((s: PatternState<State>) => ({
    file:s.file, files:s.files, store:store(s), equal:s.file===s.other,
    media:s.file.type, size:s.file.size,
    [UI]: <div><img src={s.file} alt="Image"/><video controls src={s.file}/>
        <audio controls src={s.file}/><cf-file src={s.file}/></div>
}));
"#;
    let (_, mut plan) = accepted(&request(source));
    let instructions = plan
        .functions
        .iter()
        .flat_map(|function| &function.body.instructions)
        .map(|instruction| &instruction.operation)
        .collect::<Vec<_>>();
    assert!(
        instructions
            .iter()
            .any(|op| matches!(op, Operation::BlobEq { .. }))
    );
    assert!(
        instructions
            .iter()
            .any(|op| matches!(op, Operation::BlobType { .. }))
    );
    assert!(
        instructions
            .iter()
            .any(|op| matches!(op, Operation::BlobSize { .. }))
    );
    let mut sources = plan
        .templates
        .values_mut()
        .flat_map(|template| template.holes.values_mut())
        .filter(|hole| plan.types[hole.ty.0 as usize] == TypeDef::Blob)
        .collect::<Vec<_>>();
    assert_eq!(sources.len(), 4);
    assert!(
        sources
            .iter()
            .all(|hole| hole.sink == SinkClass::BlobSource)
    );
    sources[0].sink = SinkClass::Url;
    assert!(verify_plan(&plan).is_err());

    let guarded = source
        .replace("other: BlobRef", "other?: BlobRef")
        .replace("equal:s.file===s.other,", "")
        .replace(
            "<cf-file src={s.file}/>",
            "{s.other !== undefined && <img src={s.other} alt=\"\"/>}",
        );
    let (_, mut plan) = accepted(&request(&guarded));
    let mut sources = plan
        .templates
        .values_mut()
        .flat_map(|template| template.holes.values_mut())
        .filter(|hole| hole.sink == SinkClass::BlobSource)
        .collect::<Vec<_>>();
    assert_eq!(sources.len(), 4);
    // The guard makes the optional file a file, which is no address.
    assert!(
        sources
            .iter()
            .all(|hole| plan.types[hole.ty.0 as usize] == TypeDef::Blob)
    );
    sources[0].sink = SinkClass::Url;
    assert!(verify_plan(&plan).is_err());

    for replacement in [
        "s.file.hash",
        "s.file.bytes",
        "s.file.space",
        "s.file.receipt",
        "s.file < s.other",
    ] {
        assert!(
            matches!(
                parity(&request(&source.replace("s.file.type", replacement))),
                CompileResponse::Rejected(_)
            ),
            "{replacement}"
        );
    }
    for replacement in [
        "<a href={s.file}>Download</a>",
        "<cf-file src=\"javascript:foo\"/>",
        "<img src=\"https://a.example/x.png\" alt=\"\"/>",
        "<img src={`https://a.example/${s.file.size}`} alt=\"\"/>",
        "<cf-avatar src=\"https://a.example/x.png\"/>",
        "<cf-file src={undefined}/>",
        "<cf-file address=\"https://a.example/x.png\"/>",
        "<cf-file addPicture={s.file.type}/>",
        "<cf-file oncf-files={store(s)} />",
    ] {
        assert!(
            matches!(
                parity(&request(
                    &source.replace("<cf-file src={s.file}/>", replacement)
                )),
                CompileResponse::Rejected(_)
            ),
            "{replacement}"
        );
    }
}

#[test]
fn t_lang_25_and_t_client_25_principal_labels_and_controls() {
    use commonfabric_core_ir::plan::*;
    let src = r#"
    import {handler,pattern,type PatternState,UI,type Principal,principalOf,type AuthoredByCurrentUser} from '@commonfabric/pattern-language';
    type State={message:AuthoredByCurrentUser<string>; member:Principal};
    const admit=handler<{value:Principal},State>(({value},s)=>{
        if(principalOf(s.message,"authored-by")===value) s.member=value;
    });
    export default pattern((s:PatternState<State>,ctx)=>({
        author:principalOf(s.message,"authored-by"),
        [UI]:<div><cf-principal value={ctx.viewer}/><cf-principal-input oncf-change={admit(s)}/></div>
    }));"#;
    let (_, mut plan) = accepted(&request(src));
    assert!(plan.functions.iter().any(|f| {
        f.body
            .instructions
            .iter()
            .any(|i| matches!(i.operation, Operation::PrincipalOf { .. }))
    }));
    let hole = plan
        .templates
        .values_mut()
        .flat_map(|t| t.holes.values_mut())
        .find(|h| plan.types[h.ty.0 as usize] == TypeDef::Principal)
        .unwrap();
    assert_eq!(hole.sink, SinkClass::Text);
    hole.sink = SinkClass::Attribute;
    assert!(verify_plan(&plan).is_err());
    for expr in [
        "String(ctx.viewer)",
        "`${ctx.viewer}`",
        "JSON.stringify({member:ctx.viewer})",
    ] {
        let bad = src.replace(
            r#"author:principalOf(s.message,"authored-by")"#,
            &format!("author:{expr}"),
        );
        let CompileResponse::Rejected(ds) = parity(&request(&bad)) else {
            panic!("{expr}")
        };
        assert!(ds[0].message.contains("cf-principal"), "{ds:?}");
    }
}

#[test]
fn a_fixed_caveat_prevents_a_flow_to_an_uncaveated_field_at_compile_time() {
    let source = SECRET.replace("atom/User';subject:'alice'", "atom/Caveat';kind:'prompt-injection-risk-unscreened';source:'cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a'");
    refused(&request(&source), "D18");
}

#[test]
fn a_connector_and_a_standing_share_declare_the_same_caveat() {
    use commonfabric_core_ir::plan::atom_kind;
    let source = r#"
    import {pattern, handler, type PatternState, type PerSpace, type PerUser,
        type CurrentPrincipal, type Confidential, type WriteAuthorizedBy,
        type AuthoredForCurrentUser, type Default} from '@commonfabric/pattern-language';
    type Risk = {type:"https://commonfabric.org/cfc/atom/Caveat";kind:"prompt-injection-risk-unscreened";source:"cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a"};
    type Owner = {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal};
    type Text = Default<string, "">;
    type State = {
        mail: PerUser<Confidential<Text, readonly [Owner, Risk]>>;
        sheet: PerSpace<Confidential<AuthoredForCurrentUser<WriteAuthorizedBy<Text, typeof publish>>, readonly [Risk]>>;
    };
    const publish = handler<{text:string},State>(({text},s)=>{s.sheet=text;});
    export const App = pattern((s:PatternState<State>)=>({
        publish:publish(s), mail:s.mail, summary:"Subject: " + s.sheet
    }));
    "#;
    let (compiled, plan) = accepted(&request(source));
    let canonical = source.replace(
        "prompt-injection-risk-unscreened",
        commonfabric_core_kernel::PROMPT_RISK,
    );
    let mut with_uri = request(&canonical);
    with_uri.lock = Some(compiled.updated_lock.clone());
    with_uri.lock_mode = LockMode::Check;
    assert_eq!(accepted(&with_uri).0.plan_hash, compiled.plan_hash);
    let other = source.replace("cfrow1:2a", "cfrow1:2b");
    assert_ne!(accepted(&request(&other)).0.plan_hash, compiled.plan_hash);
    let mut owner = false;
    let mut delegated = false;
    for policy in plan.policies.values() {
        let clauses = &policy.confidentiality.clauses;
        if clauses.iter().any(|c| {
            c.alternatives
                .iter()
                .any(|a| a.caveat() == Some((commonfabric_core_kernel::PROMPT_RISK, [42; 32])))
        }) {
            owner |= clauses
                .iter()
                .any(|c| c.alternatives.iter().any(|a| a.kind == atom_kind::USER));
            delegated |= policy
                .authorship
                .as_ref()
                .is_some_and(|a| a.kind == atom_kind::AUTHORED_FOR);
        }
    }
    assert!(owner && delegated);
    let mixed = source
        .replace(
            "type CurrentPrincipal,",
            "type AnyOf, type CurrentPrincipal,",
        )
        .replace(
            "readonly [Owner, Risk]",
            "readonly [AnyOf<readonly [Owner, Risk]>]",
        );
    refused(&request(&mixed), "PLAN-50");
    refused(
        &request(&source.replace("prompt-injection-risk-unscreened", "")),
        "PLAN-50",
    );
}

#[test]
fn a_field_can_accept_what_a_delegate_writes_for_its_principal() {
    use commonfabric_core_ir::plan::*;
    let src = r#"
    import {handler,pattern,type PatternState,type Principal,principalOf,type WriteAuthorizedBy,type AuthoredForCurrentUser,type RequiresIntegrity,type CurrentPrincipal} from '@commonfabric/pattern-language';
    const set=handler<{text:string},State>(({text},s)=>{s.text=text;});
    type State={text:WriteAuthorizedBy<AuthoredForCurrentUser<string>,typeof set>;other:RequiresIntegrity<string,readonly [{kind:"authored-for";subject:CurrentPrincipal}]>};
    export const App=pattern((s:PatternState<State>)=>({set:set(s),by:principalOf(s.text,"authored-for")}));
    "#;
    let (_, plan) = accepted(&request(src));
    verify_plan(&plan).unwrap();
    let kinds = |atom: &PolicyAtom| atom.kind == atom_kind::AUTHORED_FOR;
    assert!(
        plan.policies
            .values()
            .any(|p| p.authorship.as_ref().is_some_and(kinds))
    );
    assert!(plan.policies.values().any(|p| {
        p.authorship.is_none()
            && matches!(&p.integrity, IntegrityExpr::Atom { atom } if kinds(atom))
    }));
    assert!(plan.functions.iter().any(|f| {
        f.body.instructions.iter().any(|i| {
            matches!(i.operation, Operation::PrincipalOf { kind, .. } if kind == atom_kind::AUTHORED_FOR)
        })
    }));
    // A field declares one authorship claim.
    let both = src
        .replace(
            "type AuthoredForCurrentUser",
            "type AuthoredByCurrentUser,type AuthoredForCurrentUser",
        )
        .replace(
            "<AuthoredForCurrentUser<string>",
            "<AuthoredByCurrentUser<AuthoredForCurrentUser<string>>",
        );
    let CompileResponse::Rejected(ds) = parity(&request(&both)) else {
        panic!("Two authorship claims were accepted")
    };
    assert!(!ds.is_empty());
    let unknown = src.replace(r#"s.text,"authored-for""#, r#"s.text,"written-for""#);
    let CompileResponse::Rejected(ds) = parity(&request(&unknown)) else {
        panic!("An unknown claim was accepted")
    };
    assert!(
        ds[0].message.contains("principalOf expects the literal"),
        "{ds:?}"
    );
}

#[test]
fn a_field_with_two_writers_requires_the_authorship_claim_it_declares() {
    use commonfabric_core_ir::plan::*;
    let src = r#"
    import {handler,pattern,type PatternState,type WriteAuthorizedBy,type CLAIM} from '@commonfabric/pattern-language';
    const set=handler<{text:string},State>(({text},s)=>{s.text=text;});
    const clear=handler<void,State>((_,s)=>{s.text="";});
    type State={text:WriteAuthorizedBy<CLAIM<string>,readonly [typeof set,typeof clear]>};
    export const App=pattern((s:PatternState<State>)=>({set:set(s),clear:clear(s)}));
    "#;
    for (claim, kind) in [
        ("AuthoredByCurrentUser", atom_kind::AUTHORED_BY),
        ("AuthoredForCurrentUser", atom_kind::AUTHORED_FOR),
    ] {
        let (_, plan) = accepted(&request(&src.replace("CLAIM", claim)));
        let ceiling = plan
            .relations
            .values()
            .flat_map(|r| r.fields.values())
            .find_map(|f| f.write_ceiling)
            .unwrap();
        let policy = &plan.policies[&ceiling];
        let writers = policy.authorized_writers.as_ref().unwrap();
        assert_eq!(writers.clauses.first().unwrap().alternatives.len(), 2);
        let IntegrityExpr::Atom { atom } = &policy.integrity else {
            panic!("{claim}: {:?}", policy.integrity)
        };
        assert_eq!(atom.kind, kind);
        assert_eq!(
            atom.parameters,
            [AtomParameter::Context {
                value: ContextValue::Principal
            }]
        );
    }
}

#[test]
fn a_nullable_field_can_default_to_null_or_to_its_other_type() {
    use commonfabric_core_ir::plan::*;
    let (_, plan) = accepted(&request(
        r#"
    import {pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
    type State={chosen:Default<string|null,null>;list:Default<string|null,"inbox">;only:Default<null,null>};
    export const App=pattern((s:PatternState<State>)=>({chosen:s.chosen,list:s.list,only:s.only}));
    "#,
    ));
    let defaults: Vec<_> = plan
        .relations
        .values()
        .flat_map(|r| r.fields.values())
        .filter_map(|f| f.default)
        .map(|id| match &plan.constants[id.0 as usize] {
            Constant::Value { value, .. } => value.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    let union = |tag, payload| Literal::Union {
        tag,
        payload: Box::new(payload),
    };
    let expected = [
        union(0, Literal::Null),
        union(
            1,
            Literal::String {
                value: "inbox".into(),
            },
        ),
        Literal::Null,
    ];
    assert_eq!(defaults.len(), expected.len(), "{defaults:?}");
    for value in expected {
        assert!(defaults.contains(&value), "{value:?}: {defaults:?}");
    }
}

#[test]
fn a_write_policy_names_one_owner_and_only_handlers() {
    use commonfabric_core_ir::plan::*;
    let src = r#"
    import {handler,pattern,type PatternState,type Cfc,type WriteAuthorizedBy,type WritePolicyAnyOf,type TrustedActionWrite} from '@commonfabric/pattern-language';
    const other="set";
    const set=handler<{text:string},{text:string}>(({text},s)=>{s.text=text;});
    type State={text:POLICY};
    export const App=pattern((s:PatternState<State>)=>({set:set(s)}));
    "#;
    // An owner can be one fixed principal, whoever is acting.
    let owned = r#"Cfc<WriteAuthorizedBy<string,typeof set>,{ownerPrincipal:"did:key:alice"}>"#;
    let (_, plan) = accepted(&request(&src.replace("POLICY", owned)));
    let owner = plan
        .policies
        .values()
        .find_map(|p| p.condition(atom_kind::OWNER_PRINCIPAL))
        .unwrap();
    assert_eq!(
        owner.parameters,
        [AtomParameter::Principal {
            value: "did:key:alice".into()
        }]
    );
    for (policy, message) in [
        (
            "WriteAuthorizedBy<string,readonly [typeof set,string]>",
            "expected a declared handler",
        ),
        (
            "WriteAuthorizedBy<string,readonly [typeof set,typeof other]>",
            "expected a declared handler",
        ),
        (
            "WritePolicyAnyOf<string,[]>",
            "expected at least one write policy",
        ),
        (
            "WritePolicyAnyOf<string,WriteAuthorizedBy<unknown,typeof set>>",
            "expected a tuple of write policies",
        ),
        (
            "WritePolicyAnyOf<string,[WriteAuthorizedBy<string,typeof set>]>",
            "expected a single writer policy over unknown",
        ),
        (
            "Cfc<string,{}>",
            "Cfc requires a nonempty record of policy declarations",
        ),
        (
            r#"TrustedActionWrite<{text:string}[],typeof set,string,"Surface">"#,
            "expected literal action and surface names",
        ),
    ] {
        let CompileResponse::Rejected(ds) = parity(&request(&src.replace("POLICY", policy))) else {
            panic!("{policy} was accepted")
        };
        assert!(ds[0].message.contains(message), "{policy}: {ds:?}");
    }
}

#[test]
fn conditional_events_pair_each_present_handler_with_its_own_disclosures() {
    use commonfabric_core_ir::plan::*;
    let source = r#"import {pattern, handler, UI, type PatternState, type TrustedActionWrite} from "@commonfabric/pattern-language";
    type State = { ready:boolean; title:string; saved:TrustedActionWrite<string, typeof save, "Save", "Review"> };
    const save=handler<{text:string},State>(({text},s)=>{s.saved=text;});
    export default pattern((s:PatternState<State>)=>{
        const commit=save(s);
        return {[UI]:<button data-ui-action="Save" data-ui-pattern="Review" data-ui-event-integrity="Review"
            discloses={[s.title]} onClick={s.ready ? ()=>commit({text:s.title}) : undefined}>{s.title}</button>};
    });"#;
    for (other, count) in [("undefined", 1), (r#"()=>commit({text:""})"#, 2)] {
        let (_, plan) = accepted(&request(&source.replace("undefined", other)));
        let events = plan
            .templates
            .values()
            .filter_map(|t| t.reviewed(0))
            .collect::<Vec<_>>();
        assert_eq!(events.len(), count);
        for event in events {
            let EventBindingTarget::Reviewed { discloses, .. } = &event.target else {
                panic!("expected a reviewed conditional event")
            };
            assert_eq!(discloses.len(), 1);
            assert_eq!(event.prediction, Prediction::ConfirmedOnly);
        }
    }
    let nullable = source.replace("title:string;", "title:string | null;");
    let disclosed = nullable.replace("text:s.title", "text:\"\"");
    let message = refused(&request(&disclosed), "LANG-122").message;
    assert!(message.contains("cannot be `null`"), "{message}");
    let text = nullable
        .replace(
            "const commit=",
            "const shown=s.title === null ? \"none\" : s.title; const commit=",
        )
        .replace("[s.title]", "[shown]")
        .replace("text:s.title", "text:shown")
        .replace("{s.title}<", "{shown}<");
    accepted(&request(&text));

    let fixed = source
        .replace("discloses={[s.title]}", "")
        .replace("text:s.title", r#"text:"saved""#);
    let (_, plan) = accepted(&request(&fixed));
    assert!(plan.templates.values().any(|t| t.has_reviewed_event()));

    let twice = source.replace(
        "onClick=",
        "onInput={s.ready ? ()=>commit({text:s.title}) : undefined} onClick=",
    );
    assert!(
        refused(&request(&twice), "PLAN-61")
            .message
            .contains("one reviewed event")
    );
    for bad in [
        source.replace("{s.title}</button>", "Save</button>"),
        source.replace("const save=", "const other=handler<{text:string},State>(({text},s)=>{s.saved=text;}); const save=")
            .replace("const commit=save(s)", "const commit=other(s)"),
        source.replace(r#"data-ui-action="Save""#, r#"data-ui-action="Other""#),
        source.replace("undefined", "()=>commit({text:s.title})"),
    ] {
        assert!(matches!(
            parity(&request(&bad)),
            CompileResponse::Rejected(_)
        ));
    }

    let (_, mut plan) = accepted(&request(source));
    let template = plan
        .templates
        .values_mut()
        .find(|t| t.has_reviewed_event())
        .unwrap();
    let TemplateNode::Element { tag, .. } = &mut template.root else {
        panic!()
    };
    *tag = "label".into();
    assert!(matches!(
        verify_plan(&plan),
        Err(commonfabric_core_verify::PlanRejection::InvalidEventBinding)
    ));
    assert!(matches!(
        parity(&request(&source.replace("button", "label"))),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn conditional_parent_keeps_editor_and_reviewed_child_in_both_templates() {
    use commonfabric_core_ir::plan::EventBindingTarget;
    let source = r#"import {pattern, handler, UI, type Text, type PatternState, type TrustedActionWrite} from "@commonfabric/pattern-language";
    type State = { body:Text; ready:boolean; title:string; saved:TrustedActionWrite<string, typeof save, "Save", "Review"> };
    const save=handler<{text:string},State>(({text},s)=>{s.saved=text;});
    const enable=handler<{},State>((_,s)=>{s.ready=true;});
    export default pattern((s:PatternState<State>)=>{
        const commit=save(s);
        return {[UI]:<div onClick={s.ready ? undefined : enable(s)}>
            <cf-code-editor $value={s.body}/>
            <button data-ui-action="Save" data-ui-pattern="Review" data-ui-event-integrity="Review"
                discloses={[s.title]} onClick={()=>commit({text:s.title})}>{s.title}</button>
        </div>};
    });"#;
    let (_, plan) = accepted(&request(source));
    assert_eq!(plan.interface.region_editors.len(), 2);
    assert_eq!(
        plan.templates
            .values()
            .filter(|t| matches!(
                t.reviewed(0).map(|b| &b.target),
                Some(EventBindingTarget::Reviewed { discloses, .. }) if discloses.len() == 1
            ))
            .count(),
        2
    );
}

#[test]
fn t_label_38_t_client_24_reviewed_writers_and_disclosed_holes() {
    use commonfabric_core_ir::plan::*;
    let source = r#"import {pattern,handler,UI,type PatternState,type TrustedActionWrite,type Default} from "@commonfabric/pattern-language";
    type Note = { text:string };
    type State = { title:Default<string,"Room">; notes:TrustedActionWrite<Note[], typeof addNote,"AddNote","Room"> };
    const addNote = handler<{text:string},State>(({text},s)=>{s.notes.push({text});});
    export default pattern((s:PatternState<State>)=>({[UI]:<div>{s.title}<cf-submit-input discloses={[s.title]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" onSubmit={addNote(s)} /></div>}));"#;
    let byline = source.replace("<div>{s.title}", "<div><cf-author $value={s.title}/>");
    refused(&request(&byline), "LANG-122");
    accepted(&request(
        &byline.replace("/><cf-submit-input", "/>{s.title}<cf-submit-input"),
    ));
    // A valid binding in one named view cannot cover another template.
    let views = source.replace("[UI]:", r#"[UI.terminal]:<div>{s.title}<cf-submit-input discloses={[s.title]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" onSubmit={addNote(s)} /></div>,[UI.web]:"#);
    let (_, named) = accepted(&request(&views));
    assert_eq!(
        named
            .templates
            .values()
            .filter(|t| t.has_reviewed_event())
            .count(),
        2
    );
    let incomplete = views.replacen(r#"discloses={[s.title]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" "#, "", 1);
    assert!(matches!(
        parity(&request(&incomplete)),
        CompileResponse::Rejected(_)
    ));
    let list=source.replace("<div>{s.title}<cf-submit-input discloses={[s.title]} data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"AddNote\" onSubmit={addNote(s)} /></div>","<div>{s.notes.map(note=><div>{note.text}<cf-submit-input discloses={[note.text]} data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"AddNote\" onSubmit={addNote(s)} /></div>)}</div>");
    accepted(&request(&list));
    let split = list.replace(
        "<div>{s.notes.map",
        "<div><cf-submit-input onSubmit={addNote(s)} />{s.notes.map",
    );
    assert!(matches!(
        parity(&request(&split)),
        CompileResponse::Rejected(_)
    ));
    let conflict = source.replace("type TrustedActionWrite,", "type TrustedActionUiContract,type TrustedActionWrite,")
        .replace("text:string };", r#"text:TrustedActionUiContract<TrustedActionWrite<string,typeof addNote,"AddNote","Room">,"Other","OtherRoom"> };"#);
    refused(&request(&conflict), "PLAN-50");
    let row = source.replace("type TrustedActionWrite,", "type TrustedActionUiContract,type WriteAuthorizedBy,type TrustedActionWrite,")
        .replace("text:string };", r#"text:TrustedActionUiContract<WriteAuthorizedBy<string,typeof addNote>,"AddNote","Room"> };"#);
    assert!(
        refused(&request(&row), "PLAN-50")
            .message
            .contains("TrustedActionWrite")
    );
    let paired = row.replace(
        r#"TrustedActionUiContract<WriteAuthorizedBy<string,typeof addNote>,"#,
        "TrustedActionWrite<string,typeof addNote,",
    );
    accepted(&request(&paired));
    let ordered = source
        .replace("TrustedActionWrite", "TrustedActionWriteWithIntegrity")
        .replace(
            r#"typeof addNote,"AddNote","Room">"#,
            r#"typeof addNote,"AddNote","Room",["First","Second"]>"#,
        )
        .replace(
            r#"data-ui-event-integrity="Room""#,
            r#"data-ui-event-integrity="First Second""#,
        );
    accepted(&request(&ordered));
    assert!(matches!(
        parity(&request(&ordered.replace("First Second", "Second First"))),
        CompileResponse::Rejected(_)
    ));
    let second = source.replace("export default", "const other = handler<{text:string},State>(({text},s)=>{s.notes.push({text});}); export default")
        .replace("</div>","<cf-submit-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Other\" onSubmit={other(s)} /></div>");
    assert!(matches!(
        parity(&request(&second)),
        CompileResponse::Rejected(_)
    ));
    let either=second.replace("type TrustedActionWrite,","type TrustedActionWrite,type WritePolicyAnyOf,")
        .replace("TrustedActionWrite<Note[], typeof addNote,\"AddNote\",\"Room\">", "WritePolicyAnyOf<Note[],[TrustedActionWrite<unknown, typeof addNote,\"AddNote\",\"Room\">,TrustedActionWrite<unknown,typeof other,\"Other\",\"Room\">]>");
    let (_, paired) = accepted(&request(&either));
    let writer = "writeAuthorizedBy:typeof addNote";
    let ui = r#"uiContract:{helper:"UiAction";action:"AddNote";trustedPattern:"Room";requiredEventIntegrity:["Room"]}"#;
    let explicit = |fields: &str| {
        either
            .replace("type WritePolicyAnyOf,", "type Cfc,type WritePolicyAnyOf,")
            .replace(
                r#"TrustedActionWrite<unknown, typeof addNote,"AddNote","Room">"#,
                &format!("Cfc<unknown,{{{fields}}}>"),
            )
    };
    for fields in [format!("{writer};{ui}"), format!("{ui};{writer}")] {
        let (_, written) = accepted(&request(&explicit(&fields)));
        assert_eq!(written.policies, paired.policies);
    }
    let nested = either
        .replace("type WritePolicyAnyOf,", "type TrustedActionUiContract,type WriteAuthorizedBy,type WritePolicyAnyOf,")
        .replace(
            r#"TrustedActionWrite<unknown, typeof addNote,"AddNote","Room">"#,
            r#"WriteAuthorizedBy<TrustedActionUiContract<unknown,"AddNote","Room">,typeof addNote>"#,
        );
    let (_, written) = accepted(&request(&nested));
    assert_eq!(written.policies, paired.policies);
    let extra = explicit(&format!(r#"{ui};{writer};ownerPrincipal:"alice""#));
    assert!(matches!(
        parity(&request(&extra)),
        CompileResponse::Rejected(_)
    ));
    // Neither the handler nor a second valid pair can stand in for the first pair.
    assert!(matches!(
        parity(&request(&either.replace(
            r#"data-ui-action="AddNote""#,
            r#"data-ui-action="Other""#
        ))),
        CompileResponse::Rejected(_)
    ));
    let shortcut = source.replace("</div>", "<cf-submit-input onSubmit={addNote(s)} /></div>");
    let (_, mut unconfirmed) = accepted(&request(&shortcut));
    let template = unconfirmed.templates.values_mut().next().unwrap();
    let TemplateNode::Element { children, .. } = &mut template.root else {
        panic!()
    };
    let TemplateNode::Component { events, .. } = children.last_mut().unwrap() else {
        panic!()
    };
    let event = events.values_mut().next().unwrap();
    assert!(matches!(event.target, EventBindingTarget::Handler { .. }));
    event.prediction = Prediction::Predict {
        holes: Default::default(),
    };
    assert!(verify_plan(&unconfirmed).is_err());

    let (_, mut collision) = accepted(&request(source));
    let template = collision.templates.values().next().unwrap().clone();
    collision.templates.insert(TemplateId(u32::MAX), template);
    assert!(matches!(
        verify_plan(&collision),
        Err(commonfabric_core_verify::PlanRejection::DuplicateReviewedTemplate)
    ));
    let (_, mut both) = accepted(&request(&either));
    assert_eq!(both.interface.reviewed_writers.len(), 2);
    let clause = both
        .policies
        .values_mut()
        .find_map(|p| p.authorized_writers.as_mut())
        .unwrap()
        .clauses
        .iter()
        .next()
        .unwrap()
        .clone();
    let mut changed = clause.clone();
    changed.alternatives.pop_last();
    let writers = both
        .policies
        .values_mut()
        .find_map(|p| p.authorized_writers.as_mut())
        .unwrap();
    writers.clauses.remove(&clause);
    writers.clauses.insert(changed);
    assert!(verify_plan(&both).is_err());
    let capture = source
        .replace("=>({[UI]", "=>{const send=addNote(s);return {[UI]")
        .replace(
            "onSubmit={addNote(s)}",
            "onSubmit={()=>send({text:s.title})}",
        )
        .replace("</div>}));", "</div>};});");
    accepted(&request(&capture));
    assert!(matches!(
        parity(&request(&capture.replace("discloses={[s.title]}", ""))),
        CompileResponse::Rejected(_)
    ));
    let titled = source
        .replace("handler,UI,", "handler,UI,TITLE,")
        .replace("({[UI]", "({[TITLE]:s.title,[UI]");
    let (_, mut plan) = accepted(&request(&titled));
    let t = plan.templates.values_mut().next().unwrap();
    let TemplateNode::Element { children, .. } = &mut t.root else {
        panic!()
    };
    let TemplateNode::Component { events, .. } = &mut children[1] else {
        panic!()
    };
    let event = events.values_mut().next().unwrap();
    let EventBindingTarget::Reviewed {
        handler,
        ref discloses,
        ..
    } = event.target
    else {
        panic!()
    };
    assert_eq!(discloses.len(), 1);
    assert_eq!(t.holes[&HoleId(0)].sink, SinkClass::Title);
    assert_eq!(
        t.holes[discloses.iter().next().unwrap()].sink,
        SinkClass::Text
    );
    event.target = EventBindingTarget::Handler { handler };
    assert!(verify_plan(&plan).is_err());
    for bad in [
        source.replace("{s.title}", ""),
        source.replace(r#"typeof addNote,"AddNote","Room">"#, "typeof addNote>"),
        source.replace(r#"data-ui-action="AddNote""#, ""),
        source
            .replace(r#"data-ui-action="AddNote""#, "")
            .replace("discloses={[s.title]}", ""),
        source.replace(r#"data-ui-pattern="Room""#, ""),
        source.replace(r#"data-ui-event-integrity="Room""#, ""),
        source.replace(r#"data-ui-pattern="Room""#, "data-ui-pattern={s.title}"),
        source.replace(r#"data-ui-action="AddNote""#, "data-ui-action={s.title}"),
        source.replace(r#"data-ui-action="AddNote""#, r#"data-ui-action="Other""#),
        source.replace(
            r#"data-ui-pattern="Room""#,
            r#"data-ui-pattern="AnotherRoom""#,
        ),
        source.replace(
            r#"data-ui-event-integrity="Room""#,
            r#"data-ui-event-integrity="Other""#,
        ),
    ] {
        assert!(matches!(
            parity(&request(&bad)),
            CompileResponse::Rejected(_)
        ));
    }
}

#[test]
fn t_label_39_confidential_attestation_cannot_be_published() {
    let source = r#"import {handler,pattern,principalOf,type PatternState,type Principal,type Confidential,type RepresentsCurrentUser} from '@commonfabric/pattern-language';
    type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
    type State={secret:Confidential<RepresentsCurrentUser<string>,Team>; visible:Principal};
    const copy=handler<void,State>((_,s)=>{
        const p=principalOf(s.secret,"represents-principal");
        if (p!==undefined) s.visible=p;
    });
    export default pattern((s:PatternState<State>)=>({copy:copy(s)}));"#;
    let diagnostic = refused(&request(source), "D18");
    assert!(diagnostic.message.contains("alice"));
}

#[test]
fn t_lang_24_slots_once_and_per_row() {
    use commonfabric_core_ir::plan::*;
    let source = r#"import {pattern,UI,type PatternState,type PatternRef} from "@commonfabric/pattern-language";
    type Editor = PatternRef<{text:string},{title:string}>;
    interface Item { kind:Editor; text:string }
    type State = {editor:Editor; draft:string; items: Item[]};
    export default pattern((s:PatternState<State>)=>{
        const EditorView = s.editor;
        return {[UI]:<div><s.editor text={s.draft}/><EditorView text='copy'/>{s.items.map(row=><row.kind text={row.text}/>)}</div>};
    });"#;
    let writable = r#"import {pattern,UI,type PatternState,type PatternRef,type Writable} from "@commonfabric/pattern-language";
    type Editor = PatternRef<{text:Writable<string>},{title:string}>;
    type State = {editor:Editor; draft:Writable<string>};
    export default pattern((s:PatternState<State>)=>({[UI]:<div><s.editor text={s.draft}/></div>}));"#;
    accepted(&request(writable));
    let call = writable
        .replace(
            "=>({[UI]:<div>",
            "=>{const editor=s.editor({text:s.draft});return {[UI]:<div>{editor.title}",
        )
        .replace("</div>}));", "</div>};});");
    let (_, called) = accepted(&request(&call));
    assert_eq!(called.interface.ref_outputs.len(), 1);
    let optional = writable.replace("editor:Editor", "editor?:Editor").replace(
        "<s.editor text={s.draft}/>",
        "{s.editor ? <s.editor text={s.draft}/> : <span>fallback</span>}",
    );
    accepted(&request(&optional));
    let (_, mut plan) = accepted(&request(source));
    assert_eq!(plan.interface.ref_sites.len(), 3);
    assert_eq!(
        plan.sub_plans
            .values()
            .filter(|s| s.mode == SubPlanMode::Once)
            .count(),
        2
    );
    *plan.interface.ref_sites.values_mut().next().unwrap() = Binding::Compute {
        function: FunctionId(0),
    };
    assert!(verify_plan(&plan).is_err());
    for bad in [
        source.replace("text='copy'", "absent='copy'"),
        source.replace("text='copy'/>", "text='copy'>child</EditorView>"),
        source.replace("editor:Editor", "editor?:Editor"),
        source.replace(
            "EditorView = s.editor",
            "EditorView = s.draft === '' ? s.editor : s.editor",
        ),
    ] {
        assert!(
            matches!(parity(&request(&bad)), CompileResponse::Rejected(_)),
            "{bad}"
        );
    }
}

#[test]
fn url_parameters_bind_only_literal_names_and_session_local_handlers() {
    use commonfabric_core_ir::plan::*;
    let src = r#"
    import {handler,pattern,type PatternState,UI,type Default,type PerSession} from '@commonfabric/pattern-language';
    type State={open:PerSession<Default<string,"">>; saved:Default<string,"">};
    type Input={detail:{value:string}};
    const choose=handler<Input,Pick<State,"open">>(({detail},s)=>{s.open=detail.value;});
    const save=handler<Input,Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
    export default pattern((s:PatternState<State>)=>({
        saved:s.saved, save:save(s),
        [UI]:<div><cf-url-param name="topic" value={s.open} oncf-change={choose(s)}/></div>
    }));"#;
    let (_, plan) = accepted(&request(src));
    for (from, to) in [
        (r#"name="topic""#, r#"name="panel""#),
        (r#"name="topic""#, r#"name="k""#),
        (r#"name="topic""#, r#"name="cf-topic""#),
        (r#"name="topic""#, r#"name="Topic""#),
        (r#"name="topic""#, "name={s.open}"),
        (r#"name="topic" "#, ""),
        ("oncf-change={choose(s)}", ""),
        ("oncf-change={choose(s)}", "oncf-change={save(s)}"),
        (
            "oncf-change={choose(s)}",
            "oncf-change={s.saved === '' ? choose(s) : undefined}",
        ),
        (
            "oncf-change={choose(s)}/>",
            "oncf-change={choose(s)}>x</cf-url-param>",
        ),
    ] {
        let bad = src.replace(from, to);
        assert_ne!(bad, src);
        assert!(
            matches!(parity(&request(&bad)), CompileResponse::Rejected(_)),
            "{bad}"
        );
    }

    // A character reference in the name is read as its character.
    accepted(&request(
        &src.replace("name=\"topic\"", "name=\"t&#111;pic\""),
    ));

    // A plan from another compiler is held to the same rules.
    let reject = |change: &dyn Fn(&mut TemplateNode)| {
        let mut plan = plan.clone();
        let node = plan
            .templates
            .values_mut()
            .find_map(|t| match &mut t.root {
                TemplateNode::Element { children, .. } => children.first_mut(),
                _ => None,
            })
            .unwrap();
        assert!(matches!(node, TemplateNode::Component { .. }), "{node:?}");
        change(node);
        assert!(verify_plan(&plan).is_err());
    };
    reject(&|node| {
        if let TemplateNode::Component { events, .. } = node {
            events.clear();
        }
    });
    reject(&|node| {
        if let TemplateNode::Component { events, .. } = node {
            events.values_mut().next().unwrap().prediction = Prediction::ConfirmedOnly;
        }
    });
    reject(&|node| {
        if let TemplateNode::Component { children, .. } = node {
            children.push(TemplateNode::Fragment { children: vec![] });
        }
    });
}

#[test]
fn space_actions_accept_everyone_without_making_it_a_principal() {
    let control = |element| COUNTER.replace("<span>{doubled}</span>", element);
    accepted(&request(&control(
        r#"<cf-space-act act="grant" subject="everyone" role="reader" verb="reset"/>"#,
    )));
    let (_, mut plan) = accepted(&request(
        r#"
        import {pattern, type PatternState, type Principal, UI} from "@commonfabric/pattern-language";
        export default pattern((s:PatternState<{invitee?:Principal}>) => ({
          [UI]:<div>{s.invitee !== undefined && <cf-space-act act="create" verb="created"
            subjects={[{role:"reader", subject:"everyone"}, {role:"writer", subject:s.invitee}]}/>}</div>
        }));"#,
    ));
    // The shell tells everyone from a principal by the tag, so the names must
    // leave the subject as it is, and a plan cannot claim otherwise.
    let [(_, Attribute::Named { shape, .. })] = &mut named_properties(&mut plan)[..] else {
        panic!("expected the subjects")
    };
    let row = &mut shape.fields[0];
    assert_eq!(row.fields[1].name, "subject".into());
    assert_eq!(row.fields[1].kind, "value".into());
    let case = |kind: &str| ValueShape {
        name: "".into(),
        kind: kind.into(),
        fields: vec![],
    };
    row.fields[1].kind = "union".into();
    row.fields[1].fields = vec![case("principal"), case("string")];
    assert!(verify_plan(&plan).is_err());
    for element in [
        r#"<cf-principal value="everyone"/>"#,
        r#"<cf-space-act act="grant" subject="somebody" role="reader" verb="reset"/>"#,
        r#"<cf-space-act act="create" subjects={[{role:"writer",subject:"anyone"}]} verb="reset"/>"#,
    ] {
        assert!(
            matches!(
                parity(&request(&control(element))),
                CompileResponse::Rejected(_)
            ),
            "{element}"
        );
    }
}

/// The browser decoder reads 32 levels of names. An optional field takes two of
/// them, and the cases of an enum take one more.
#[test]
fn component_properties_carry_at_most_32_levels_of_names() {
    let compile = |fields: usize| {
        let theme = "{a?:".repeat(fields) + r#""x"|"y""# + &"}".repeat(fields);
        parity(&request(&format!(
            r#"import {{pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
            export default pattern((s:PatternState<{{theme:{theme}}}>)=>({{
                [UI]:<cf-theme theme={{s.theme}}><p>Hello</p></cf-theme>
            }}));"#
        )))
    };
    let CompileResponse::Analyzed {
        executable: Some(_),
        ..
    } = compile(15)
    else {
        panic!("expected a plan with 32 levels")
    };
    let CompileResponse::Rejected(diagnostics) = compile(16) else {
        panic!("expected a refusal of 33 levels")
    };
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("InvalidTemplate")),
        "{diagnostics:?}"
    );
}

#[test]
fn a_mapped_query_can_filter_by_position() {
    let source = r#"
        import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
        export const App = pattern((s:PatternState<{rows:Default<{n:number}[],[]>}>)=>({
            select:(q:{n:number})=>s.rows.filter((row,i)=>row.n===q.n+i).map(row=>row.n)
        }));
    "#;
    accepted(&request(source));
}

#[test]
fn an_instance_query_has_a_caller_argument_and_a_named_result() {
    let source = r#"
        import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
        interface Board {
            detail: (page: { number: number; start: number }) => { revision: number };
        }
        export const App = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
            value:s.board.detail({number:4786, start:0}).revision,
        }));
    "#;
    let mut reserving = request(&source.replace(
        "interface Board {",
        "interface Board { another:(q:{n:number})=>number;",
    ));
    let mut lock = accepted(&reserving).0.updated_lock;
    *lock
        .exports
        .active
        .iter_mut()
        .find(|(name, _)| name.starts_with("interface:"))
        .unwrap()
        .1 = 1;
    reserving.lock = Some(lock);
    reserving.lock_mode = LockMode::Check;
    let (_, reserved) = accepted(&reserving);
    let queries = &reserved.interface.requires.values().next().unwrap().queries;
    assert_eq!(queries.len(), 3);
    assert_eq!(queries[&ExportQueryId(1)].name.current.index_key(), b"[UI]");

    let (_, plan) = accepted(&request(source));
    let contract = plan.interface.requires.values().next().unwrap();
    let query = contract
        .queries
        .values()
        .find(|q| q.name.current.index_key() == b"detail")
        .unwrap();
    assert_eq!(query.parameters.len(), 1);
    assert_eq!(
        plan.interface.record_names[&query.row_type][0].index_key(),
        b"revision"
    );
    let reader = verify_plan(&plan).unwrap();
    let provider = r#"
        import {pattern, type PatternState} from "@commonfabric/pattern-language";
        export const Board = pattern((s:PatternState<{revision:number}>)=>({
            detail:(q:{start:number;number:number})=>({title:"Extra",revision:q.number+q.start+s.revision})
        }));
    "#;
    let (_, exact) = accepted(&request(provider));
    assert!(
        reader
            .member_query(query, &verify_plan(&exact).unwrap())
            .is_some()
    );
    for wrong in [
        provider
            .replace("number:number", "index:number")
            .replace("q.number", "q.index"),
        provider.replace("revision:q.", "version:q."),
    ] {
        let (_, different) = accepted(&request(&wrong));
        assert!(
            reader
                .member_query(query, &verify_plan(&different).unwrap())
                .is_none()
        );
    }
    let argument = query.parameters[0].ty;
    let mut invalid = plan.clone();
    let fields = invalid.interface.record_names.get_mut(&argument).unwrap();
    fields[1] = fields[0].clone();
    assert!(verify_plan(&invalid).is_err());
}

/// XSPACE-38. The numbers of arguments follow the order of their names, so a
/// caller and a provider with other names can agree on every number and type.
#[test]
fn a_plan_names_the_arguments_of_its_verbs_and_of_the_verbs_it_calls() {
    use commonfabric_core_ir::plan::{ExecutablePlan, InterfaceId, VerbId};
    use commonfabric_core_verify::upgrade::{Arguments, accepts_arguments};

    let provider = |fields: &str| {
        let source = r#"
            import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
            type State = {shown:Default<string,"">};
            const move = handler<{FIELDS},State>((_,s)=>{s.shown="moved";});
            const clear = handler<void,State>((_,s)=>{s.shown="";});
            const say = handler<string,State>((text,s)=>{s.shown=text;});
            export const Board = pattern((s:PatternState<State>)=>({
                move:move(s),clear:clear(s),say:say(s)
            }));
        "#;
        accepted(&request(&source.replace("FIELDS", fields))).1
    };
    let caller = r#"
        import {pattern,handler,type PatternState,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
        type Board = {move:Verb<{to:string;from:string}>;clear:Verb<void>;say:Verb<string>};
        type State = {board:InstanceRef<Board>};
        const send = handler<void,State>((_,s)=>{s.board.move({from:"a",to:"b"});});
        const clear = handler<void,State>((_,s)=>{s.board.clear();});
        const say = handler<void,State>((_,s)=>{s.board.say("a");});
        export const Page = pattern((s:PatternState<State>)=>({send:send(s),clear:clear(s),say:say(s)}));
    "#;
    let (_, caller) = accepted(&request(caller));
    let texts = |names: &[Text]| {
        let names = names.iter();
        let names = names.map(|name| String::from_utf8(name.index_key().to_vec()).unwrap());
        names.collect::<Vec<_>>()
    };
    let stated = |plan: &ExecutablePlan| {
        let verbs = plan.interface.verbs.iter();
        let mut names = verbs
            .map(|(id, verb)| {
                let names = plan.interface.verb_arguments.get(id);
                let name = verb.name.current.clone();
                (texts(&[name]).remove(0), names.map(|n| texts(n)))
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    let same = provider("to:string;from:string");
    let named = |names: &[&str]| Some(names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
    assert_eq!(
        stated(&same),
        [
            ("clear".to_string(), None),
            ("move".to_string(), named(&["from", "to"])),
            ("say".to_string(), named(&["value"])),
        ]
    );
    assert!(caller.interface.verb_arguments.is_empty());
    let (&interface, contract) = caller.interface.requires.first_key_value().unwrap();
    let verb = |name: &[u8]| {
        let mut verbs = contract.verbs.iter();
        let found = verbs.find(|(_, verb)| verb.name.current.index_key() == name);
        *found.unwrap().0
    };
    let [transfer, clear, say] = [&b"move"[..], b"clear", b"say"].map(verb);
    let names = &caller.interface.member_arguments[&interface];
    assert_eq!(texts(&names[&transfer]), ["from", "to"]);
    assert_eq!(texts(&names[&say]), ["value"]);
    assert!(!names.contains_key(&clear));

    let calls = |caller: &ExecutablePlan, provider: &ExecutablePlan, verb: VerbId| {
        let name = &contract.verbs[&verb].name;
        let mut exports = provider.interface.verbs.iter();
        let (&export, _) = exports.find(|(_, v)| v.name.accepts(name)).unwrap();
        let sent = Arguments::required(caller, interface, verb).unwrap();
        let received = Arguments::exported(provider, export).unwrap();
        let provider = verify_plan(provider).unwrap();
        accepts_arguments(&verify_plan(caller).unwrap(), sent, &provider, received)
    };
    let renamed = provider("sender:string;receiver:string");
    let wider = provider("from:string;to:string;amount?:number");
    let stricter = provider("from:string;to:string;amount:number");
    for (provider, accepts) in [
        (&same, true),
        (&renamed, false),
        (&wider, true),
        (&stricter, false),
    ] {
        assert_eq!(calls(&caller, provider, transfer), accepts);
        assert!(calls(&caller, provider, clear));
        assert!(calls(&caller, provider, say));
    }
    // A plan from before the names is matched by its numbers.
    let unnamed = |plan: &ExecutablePlan| {
        let mut plan = plan.clone();
        plan.interface.verb_arguments.clear();
        plan.interface.member_arguments.clear();
        plan
    };
    for (caller, provider) in [
        (&unnamed(&caller), &renamed),
        (&caller, &unnamed(&renamed)),
        (&unnamed(&caller), &unnamed(&renamed)),
    ] {
        assert!(calls(caller, provider, transfer));
        assert!(calls(caller, provider, clear));
    }

    let invalid = |change: &dyn Fn(&mut ExecutablePlan)| {
        let mut plan = caller.clone();
        change(&mut plan);
        assert!(verify_plan(&plan).is_err());
    };
    let of = |plan: &mut ExecutablePlan| -> Vec<Text> {
        plan.interface.member_arguments[&interface][&transfer].clone()
    };
    let set = |plan: &mut ExecutablePlan, id: InterfaceId, verb: VerbId, names: Vec<Text>| {
        let members = &mut plan.interface.member_arguments;
        members.entry(id).or_default().insert(verb, names);
    };
    invalid(&|plan| {
        let first = of(plan)[0].clone();
        set(plan, interface, transfer, vec![first.clone(), first]);
    });
    invalid(&|plan| {
        let names = of(plan);
        set(plan, interface, transfer, names[..1].to_vec());
    });
    invalid(&|plan| {
        let names = of(plan);
        set(plan, interface, clear, names);
    });
    invalid(&|plan| {
        let names = of(plan);
        set(plan, interface, VerbId(9999), names);
    });
    invalid(&|plan| {
        let names = of(plan);
        set(plan, InterfaceId(9999), transfer, names);
    });
}

#[test]
fn only_handlers_replacing_an_instance_need_its_writable_input() {
    use commonfabric_core_ir::plan::{RefKind, TypeDef};

    let source = r#"
        import {pattern, handler, type PatternState, type InstanceRef, type PerSpace, type Default} from "@commonfabric/pattern-language";
        type Board = InstanceRef<{revision:number}>;
        type State = {board:PerSpace<Board>, count:PerSpace<Default<number,0>>};
        function change(s:State, next:Board) { s.count++; }
        const update=handler<{next:Board},State>(({next}, s)=>{
            const alias=s;
            change(alias, next);
            if (s.board===next) s.count=s.board.revision;
        });
        export const App=pattern((s:PatternState<State>)=>({update:update(s)}));
    "#;
    for (action, direct) in [("s.count++;", true), ("s.board=next;", false)] {
        let (_, plan) = accepted(&request(&source.replace("s.count++;", action)));
        let handler = plan.handlers.values().next().unwrap();
        assert_eq!(
            handler.state.values().any(|id| matches!(
                plan.types[plan.inputs[id].ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. }
                }
            )),
            direct
        );
    }
}

#[test]
fn viewer_queries_require_a_guard_on_an_optional_board() {
    let source = r#"
        import {pattern, myRole, members, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
        type State = {board?:InstanceRef<{revision:number}>};
        export default pattern((s:PatternState<State>)=>{
            const board=s.board;
            return {
                role:s.board !== undefined ? myRole(s.board) : "reader",
                count:board !== undefined ? members(board).length : 0,
            };
        });
    "#;
    let (_, plan) = accepted(&request(source));
    assert!(plan.queries.values().any(|q| q.viewer_dependent));
    refused(
        &request(&source.replace(
            "s.board !== undefined ? myRole(s.board) : \"reader\"",
            "myRole(s.board)",
        )),
        "Type error",
    );
}

// T-LANG-26
#[test]
fn viewer_role_is_private_to_view_evaluation() {
    let control = COUNTER.replace(
        "<span>{doubled}</span>",
        r#"<cf-space-act act="delete" verb="reset"/>"#,
    );
    accepted(&request(&control));

    let (_, references) = accepted(&request(
        r#"
        import {pattern, myRole, isRefused, type PatternState, type Members} from "@commonfabric/pattern-language";
        interface Room { title:string }
        export default pattern((s:PatternState<{rooms:Members<Room>}>) => ({
            roles:s.rooms.map(room => ({role:myRole(room),removed:isRefused(myRole(room))}))
        }));"#,
    ));
    assert!(references.queries.values().any(|q| q.viewer_dependent));
    let import = "import { myRole } from '@commonfabric/pattern-language';";
    let view = COUNTER.replace(
        "{doubled}</span>",
        "{myRole() === 'owner' ? 'Remove' : 'Read'}</span>",
    );
    let (_, plan) = accepted(&request(&format!("{import}\n{view}")));
    assert!(plan.queries.values().any(|q| q.viewer_dependent));
    let body = COUNTER.replace("s.count=0;", "if (myRole() === 'owner') s.count=0;");
    refused(&request(&format!("{import}\n{body}")), "LANG-125");
    refused(
        &request(
            r#"import { pattern, generateText, myRole, type PatternState } from "@commonfabric/pattern-language";
    export default pattern((s:PatternState<{path:string}>)=>{
        const text=generateText({prompt:myRole()});
        return {pending:text.pending};
    });"#,
        ),
        "LANG-125",
    );
}

// T-PLAN-25, the row of PLAN-101 for a window, and PLAN-102
#[test]
fn a_window_over_a_number_field_declares_its_index_and_is_a_view() {
    use commonfabric_core_ir::plan::{
        Direction, IndexDef, Operator, OrderColumn, OrderKey, TypeDef,
    };
    let source = |exports: &str| {
        format!(
            r#"import {{pattern, type PatternState, type Default}} from "@commonfabric/pattern-language";
            type Item = {{at:number,key:string}};
            export default pattern((s:PatternState<{{items:Default<Item[],[]>}}>) => ({{ {exports} }}));"#
        )
    };
    let ordered = |plan: &ExecutablePlan| {
        plan.relations
            .values()
            .flat_map(|relation| relation.indexes.values())
            .filter_map(|index| match index {
                IndexDef::Ordered { keys } => Some(keys.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Suffixes retain the stored row type. Prefixes use the fused record
    // window checked by exported_prefixes_keep_row_order_and_fuse_numeric_sort_keys.
    let (_, plan) = accepted(&request(&source(
        "oldest:s.items.toSorted((a,b)=>b.at-a.at).slice(-5), \
         earliest:s.items.toSorted((a,b)=>b.at-a.at).slice(-20), \
         newest:s.items.toSorted((a,b)=>a.at-b.at).slice(-5)",
    )));
    let at = plan
        .relations
        .values()
        .find_map(|relation| {
            relation.fields.iter().find_map(|(id, field)| {
                (field.nested_path.is_none()
                    && matches!(plan.types[field.ty.ty.0 as usize], TypeDef::Number))
                .then_some(*id)
            })
        })
        .unwrap();
    let key = |direction| {
        vec![
            OrderKey {
                column: OrderColumn::Field { field: at },
                direction,
            },
            OrderKey {
                column: OrderColumn::InputOrder,
                direction: Direction::Ascending,
            },
            OrderKey {
                column: OrderColumn::RowIdentity,
                direction: Direction::Ascending,
            },
        ]
    };
    // Two windows in one order read one index.
    let mut declared = ordered(&plan);
    declared.sort_by_key(|keys| keys[0].direction == Direction::Ascending);
    assert_eq!(
        declared,
        [key(Direction::Descending), key(Direction::Ascending)]
    );
    // Each export is a view of the collection's rows (PLAN-102): its query
    // is the window and a map of each row to the export's row type, with no
    // step that gathers the rows into one value.
    for name in ["oldest", "earliest", "newest"] {
        let (view, _) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, output)| output.name.current == name.into())
            .unwrap_or_else(|| panic!("{name}"));
        let query = &plan.queries[&plan.views[view].query];
        let operators = query
            .nodes
            .iter()
            .map(|node| &node.operator)
            .collect::<Vec<_>>();
        assert!(
            matches!(
                operators[..],
                [
                    Operator::Scan { .. },
                    Operator::Sort { .. },
                    Operator::Window { .. },
                    Operator::Map { .. }
                ]
            ),
            "{name}: {operators:?}"
        );
        let output = query.nodes[query.output.node.0 as usize].row_type;
        let Operator::Scan { relation } = operators[0] else {
            unreachable!()
        };
        let source = &plan.relations[relation];
        assert_eq!(output, source.row_type);
        let export = &plan.interface.outputs[view];
        assert_eq!(export.row_type, source.row_type);
        assert_eq!(export.fields.len(), 2);
        for (id, column) in &export.fields {
            assert_eq!(id.0, column.field.0);
            assert_eq!(column.ty, source.fields[&column.field].ty);
            assert_eq!(
                column.name.current,
                if column.field == at { "at" } else { "key" }.into()
            );
        }
    }

    let optional = source(
        "filtered:s.items.filter((item)=>item.at>0), ranked:s.items.toSorted((a,b)=>a.at-b.at)",
    )
    .replace("key:string", "key?:string");
    let (_, projected) = accepted(&request(&optional));
    for name in ["filtered", "ranked"] {
        let view = projected
            .interface
            .outputs
            .values()
            .find(|output| output.name.current == name.into())
            .unwrap();
        let source = projected
            .relations
            .values()
            .find(|def| def.row_type == view.row_type)
            .unwrap();
        assert_eq!(view.fields.len(), 2);
        for (id, column) in &view.fields {
            assert_eq!(id.0, column.field.0);
            assert_eq!(column.ty, source.fields[&column.field].ty);
            assert_eq!(column.ty.optional, column.name.current == "key".into());
        }
    }

    // A sort by anything but the difference of one number field declares
    // no index, and a pass answers it.
    let (_, plan) = accepted(&request(&source(
        "byKey:s.items.toSorted((a,b)=>a.key < b.key ? -1 : 1).slice(-5)",
    )));
    assert_eq!(ordered(&plan), Vec::<Vec<OrderKey>>::new());
}

#[test]
fn projection_keeps_an_unused_call_that_writes_to_a_set() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const seen = new Set<string>();
        const mark = (xs: Set<string>) => { xs.add("x"); return "x"; };
        const visit = (xs: Set<string>) => [1].map(n => mark(xs)).length;
        const unused = CALL(seen);
        return { present: seen.has("x") };
    });"#;
    for call in ["mark", "visit"] {
        let (_, plan) = accepted(&request(&source.replace("CALL", call)));
        let projection = plan
            .functions
            .iter()
            .find(|f| {
                f.body
                    .contains_op(|op| matches!(op, Operation::SetHas { .. }))
            })
            .expect("projection reads the set");
        assert!(
            projection
                .body
                .contains_op(|op| matches!(op, Operation::Call { .. })),
            "{call}"
        );
    }
}

#[test]
fn collection_replay_preserves_row_exports_across_unrelated_writes() {
    use commonfabric_core_ir::plan::Operator;
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{ items: { title: string }[] }>) => {
        const unrelated = new Set<string>();
        BODY
    });"#;
    for body in [
        r#"unrelated.add("other");
        return { page: s.items.filter(r => r.title === "x") };"#,
        r#"const seen = new Set<string>();
        const alias = seen;
        const mark = () => alias.add("x").size;
        const count = mark();
        const page = s.items.filter(r => seen.has(r.title));
        unrelated.add("other");
        return { page };"#,
        r#"const box = { values: unrelated };
        box.values.add("other");
        return { page: s.items.filter(r => r.title === "x") };"#,
        r#"return { page: s.items.filter(r => {
          const local = new Set<string>();
          return local.add(r.title).size === 1;
        }) };"#,
    ] {
        let (_, plan) = accepted(&request(&source.replace("BODY", body)));
        let (view, page) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| o.name.current == "page".into())
            .unwrap();
        let query = &plan.queries[&plan.views[view].query];
        let Operator::Scan { relation } = query.nodes[0].operator else {
            panic!("expected a collection scan for {body}");
        };
        assert_eq!(page.row_type, plan.relations[&relation].row_type, "{body}");
        assert!(
            query
                .nodes
                .iter()
                .any(|n| matches!(n.operator, Operator::Project { filter: true, .. })),
            "{body}"
        );
        assert_eq!(
            page.fields.values().next().unwrap().name.current,
            "title".into()
        );
    }
}

#[test]
fn keyed_lists_allow_a_guard_to_mutate_a_helper_local_set() {
    let source = r#"import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

    function distinct(a: string, b: string): boolean {
        const seen = new Set<string>();
        return seen.add(a).add(b).size === 2;
    }

    export default pattern((s: PatternState<{
        a: string;
        b: string;
        items: { title: string }[];
    }>) => ({
        [UI]: <ul>{distinct(s.a, s.b) &&
            s.items.map(r => <li>{r.title}</li>)}</ul>
    }));"#;
    accepted(&request(source));
}

#[test]
fn collection_replay_rejects_stateful_keyed_callbacks() {
    let source = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{ items: { title: string }[] }>) => {
        const seen = new Set<string>();
        const mark = (title: string) => seen.add(title).size;
        return { [UI]: <ul>{LIST}</ul> };
    });"#;
    for list in [
        "s.items.filter(r => seen.add(r.title).size === 1).map(r => <li>{r.title}</li>)",
        "s.items.filter(r => mark(r.title) === 1).map(r => <li>{r.title}</li>)",
        "s.items.map(r => <li>{mark(r.title)}</li>)",
        r#"s.items.map(r => r.title !== "" ? <li>{seen.add(r.title).size}</li> : <li/>)"#,
        r#"s.items.slice(0, seen.add("x").size).map(r => <li>{r.title}</li>)"#,
        r#"seen.add("x").size === 1 && s.items.slice(0, seen.size).map(r => <li>{r.title}</li>)"#,
    ] {
        let error = refused(&request(&source.replace("LIST", list)), "PLAN-61");
        assert!(error.message.contains("collection mutation"), "{error:?}");
    }
}

#[test]
fn a_list_cannot_capture_its_earlier_stage_after_an_alias_writes_to_it() {
    let source = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{ items: { n: number }[] }>) => {
        const excluded = new Set<number>();
        const alias = excluded;
        const rows = s.items.filter(r => !excluded.has(r.n)).map(r => ({ n: r.n }));
        const ranked = rows.toSorted((a, b) => a.n - b.n);
        alias.add(4);
        return { [UI]: <ul>{ranked.map(r => <li>{rows.length + r.n}</li>)}</ul> };
    });"#;
    let error = refused(&request(source), "PLAN-61");
    assert!(error.message.contains("collection mutation"), "{error:?}");
}

#[test]
fn keyed_lists_reject_replaying_a_filter_after_a_captured_set_changes() {
    let source = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{ items: { title: string }[] }>) => {
        const seen = new Set<string>();
        const alias = seen;
        const matches = (title: string) => alias.has(title);
        const page = s.items.filter(r => PREDICATE).slice(0, 1);
        WRITE
        return { [UI]: <ul>{page.map(r => <li>{r.title}</li>)}</ul> };
    });"#;
    for predicate in ["seen.has(r.title)", "matches(r.title)"] {
        for write in [
            r#"seen.add("x");"#,
            r#"for (const n of [1, 2]) { seen.add("x"); }"#,
        ] {
            let src = source
                .replace("PREDICATE", predicate)
                .replace("WRITE", write);
            let error = refused(&request(&src), "PLAN-61");
            assert!(error.message.contains("collection mutation"), "{error:?}");
        }
    }
}

#[test]
fn projection_keeps_a_faulting_guard_through_helper_calls() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{bad: boolean}>) => {
        const guard = (bad: boolean): void => { if (bad) throw new Error("bad"); };
        const check = (bad: boolean): void => { guard(bad); };
        check(s.bad);
        return { ok: true };
    });"#;
    let (compiled, plan) = accepted(&request(source));
    let output = compiled
        .flows
        .iter()
        .find(|flow| flow.sink == "output ok")
        .unwrap();
    assert!(
        plan.functions[output.function as usize]
            .body
            .contains_op(|op| matches!(op, Operation::Call { .. }))
    );
}

#[test]
fn nested_helpers_cannot_return_wrapped_reducer_collections() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const m = new COLLECTION();
        const result = [m, m].reduce((acc, x) => {
            const escape = HELPER;
            escape();
            return acc;
        });
        return { present: result.has("k") };
    });"#;
    for (collection, helper) in [
        ("Map<string, number>", "() => ({ m: acc })"),
        (
            "Map<string, number>",
            "(): Map<string, number> | undefined => acc",
        ),
        ("Set<string>", "() => [acc]"),
    ] {
        let source = source
            .replace("COLLECTION", collection)
            .replace("HELPER", helper);
        let error = refused(&request(&source), "Type error");
        assert!(
            error.message.contains("Map and Set must stay"),
            "{helper}: {error:?}"
        );
    }
}

#[test]
fn an_inline_reducer_cannot_return_a_map_from_a_nested_helper() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const m = new Map<string, number>();
        const result = [m, m].reduce((acc, x) => {
            const escape = () => acc;
            return escape();
        });
        return { present: result.has("k") };
    });"#;
    let error = refused(&request(source), "Type error");
    assert!(error.message.contains("Map and Set must stay"), "{error:?}");
}

#[test]
fn projection_keeps_an_unused_reduce_that_writes_through_its_accumulator() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const m = new Map<string, number>();
        const unused = [m, m].METHOD((acc, x) => { acc.set("k", 1); return acc; });
        return { present: m.has("k") };
    });"#;
    for method in ["reduce", "reduceRight"] {
        let (_, plan) = accepted(&request(&source.replace("METHOD", method)));
        assert!(
            plan.functions.iter().any(|f| {
                f.body
                    .contains_op(|op| matches!(op, Operation::MapHas { .. }))
                    && f.body
                        .contains_op(|op| matches!(op, Operation::MapSet { .. }))
            }),
            "{method}"
        );
    }
}

#[test]
fn projection_keeps_a_reducer_write_visible_through_an_earlier_alias() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const m = new Map<string, number>();
        const alias = { m };
        const unused = [1].reduce((acc, x) => { acc.set("k", x); return acc; }, m);
        return { present: alias.m.has("k") };
    });"#;
    let (_, plan) = accepted(&request(source));
    assert!(plan.functions.iter().any(|f| {
        f.body
            .contains_op(|op| matches!(op, Operation::MapHas { .. }))
            && f.body
                .contains_op(|op| matches!(op, Operation::MapSet { .. }))
    }));
}

#[test]
fn projection_keeps_an_unused_sort_that_writes_through_an_element() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{}>) => {
        const seen = new Set(["x"]);
        const unused = [seen, seen].toSorted((a, b) => { a.delete("x"); return 0; });
        return { present: seen.has("x") };
    });"#;
    let (_, plan) = accepted(&request(source));
    assert!(plan.functions.iter().any(|f| {
        f.body
            .contains_op(|op| matches!(op, Operation::SetHas { .. }))
            && f.body
                .contains_op(|op| matches!(op, Operation::ArraySort { .. }))
    }));
}

#[test]
fn comparator_writes_carry_the_enclosing_branch_into_later_reads() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{flag: boolean}>) => {
        const seen = new Set<string>();
        const unused = s.flag ? [seen, seen].toSorted((a, b) => { a.add("x"); return 0; }).length : 0;
        return { present: seen.has("x") };
    });"#;
    let (compiled, _) = accepted(&request(source));
    let flow = compiled
        .flows
        .iter()
        .find(|flow| flow.sink == "output present")
        .unwrap();
    assert!(
        flow.value.iter().any(|input| input.read == "flag"),
        "{flow:?}"
    );
}

#[test]
fn comparator_parameters_carry_element_influences_into_set_writes() {
    for param in ["a", "b"] {
        check_collection_write(
            &["mode"],
            &r#"const seen = new Set<string>();
  const item = { seen, key: mode === "open" ? "x" : "y" };
  const unused = [item, item].toSorted((a, b) => {
    PARAM.seen.add(PARAM.key);
    return 0;
  });
  s.found.push({ active: seen.has("x") });"#
                .replace("PARAM", param),
        );
    }
}

#[test]
fn projection_drops_a_pure_helper_from_an_unrelated_output() {
    check_projection_with_helpers(
        "const identity = (value: string) => value;",
        r#"s.flag ? identity(s.key) : """#,
        &["flag", "key"],
    );
}

#[test]
fn projection_drops_a_purely_local_builder_from_an_unrelated_output() {
    check_projection_with_helpers(
        "const add = (xs: Set<string>, key: string) => xs.add(key).size;
         const size = (key: string) => add(new Set<string>(), key);",
        "s.flag ? size(s.key) : 0",
        &["flag", "key"],
    );
}

#[test]
fn projection_keeps_a_conditional_helper_write_to_a_captured_set() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{flag: boolean}>) => {
        const seen = new Set<string>();
        const mark = (xs: Set<string>) => { xs.add("x"); return "x"; };
        const unused = s.flag ? EXPR : 0;
        return { present: seen.has("x") };
    });"#;
    for expr in [
        "new Set([mark(seen)]).size",
        "[1].map(x => { const ignored = mark(seen); return x; }).length",
    ] {
        let (_, plan) = accepted(&request(&source.replace("EXPR", expr)));
        let projection = plan
            .functions
            .iter()
            .find(|f| {
                f.body
                    .contains_op(|op| matches!(op, Operation::SetHas { .. }))
            })
            .expect("projection reads the set");
        let calls_mark = projection.body.contains_op(|op| {
            let Operation::Call { function, .. } = op else {
                return false;
            };
            plan.functions[function.0 as usize]
                .body
                .contains_op(|op| matches!(op, Operation::SetAdd { .. }))
        });
        assert!(calls_mark, "{expr}");
    }
}

#[test]
fn projection_keeps_a_map_callback_write_when_one_arm_aliases_a_captured_set() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{flag: boolean}>) => {
        const seen = new Set<string>();
        const unused = [1].map(x => (s.flag ? seen : new Set<string>()).add("x").size);
        return { present: seen.has("x") };
    });"#;
    let (_, plan) = accepted(&request(source));
    assert!(plan.functions.iter().any(|f| {
        f.body
            .contains_op(|op| matches!(op, Operation::SetHas { .. }))
            && f.body
                .contains_op(|op| matches!(op, Operation::SetAdd { .. }))
    }));
}

#[test]
fn for_of_traces_appended_scalars_into_later_writes() {
    check_found_write(
        &["mode"],
        "{ value: string }",
        r#"const xs: string[] = ["seed"];
  for (const value of xs) {
    if (value === "seed") xs.push(mode);
    s.found.push({ value });
  }"#,
    );
}

fn check_projection_inputs(expr: &str, expected: &[&str]) {
    check_projection_with_helpers("", expr, expected);
}

fn check_projection_with_helpers(helpers: &str, expr: &str, expected: &[&str]) {
    use commonfabric_core_ir::plan::{InputId, ViewInput};
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export const App = pattern((s: PatternState<{flag: boolean; other: boolean; key: string; count: number}>) => {
        HELPERS
        const n = EXPR;
        return { n, count: s.count };
    });"#;
    let (compiled, plan) = accepted(&request(
        &source.replace("HELPERS", helpers).replace("EXPR", expr),
    ));
    let binding = |name: &str| ViewInput::Binding {
        input: InputId(compiled.updated_lock.exports.active[&format!("input:entry#App.{name}")]),
    };
    let inputs = |name: &str| {
        let (id, _) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, output)| output.name.current == name.into())
            .unwrap();
        &plan.queries[&plan.views[id].query].inputs
    };
    assert_eq!(inputs("count"), &[binding("count")].into());
    assert_eq!(
        inputs("n"),
        &expected.iter().map(|name| binding(name)).collect()
    );
}

#[test]
fn projection_drops_branch_local_set_from_unrelated_output() {
    for expr in ["new Set([s.key]).size", "new Set([s.key]).add(s.key).size"] {
        check_projection_inputs(&format!("s.flag ? {expr} : 0"), &["flag", "key"]);
    }
}

#[test]
fn projection_drops_a_private_set_selected_by_a_nested_conditional() {
    check_projection_inputs(
        "s.flag ? (s.other ? new Set<string>() : new Set<string>()).add(s.key).size : 0",
        &["flag", "other", "key"],
    );
}

#[test]
fn projection_drops_a_private_set_built_in_a_map_callback() {
    check_projection_inputs(
        "[1].map(x => s.flag ? new Set([s.key]).size : 0)",
        &["flag", "key"],
    );
}

fn comparator_in_mapper(items: &str, receiver: &str) -> CompileRequest {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export const App = pattern((s: PatternState<{}>) => {
        const set = new Set([1, 2]);
        const values = Array.from(set, n => ITEMS.toSorted((a, b) => {
            RECEIVER.delete(2);
            return 0;
        }).length);
        return { values };
    });"#;
    request(&source.replace("ITEMS", items).replace("RECEIVER", receiver))
}

#[test]
fn array_from_mapper_cannot_mutate_its_source_through_a_comparator_parameter() {
    for (items, receiver) in [("[set, set]", "a"), ("[{set}, {set}]", "b.set")] {
        let error = refused(&comparator_in_mapper(items, receiver), "PLAN-61");
        assert!(error.message.contains("`Array.from` mapper"), "{error:?}");
    }
    accepted(&comparator_in_mapper("[new Set([1]), new Set([2])]", "a"));
}

#[test]
fn array_from_mapper_cannot_mutate_its_source_through_a_comparator_capture() {
    let error = refused(&comparator_in_mapper("[set, set]", "set"), "PLAN-61");
    assert!(error.message.contains("`Array.from` mapper"), "{error:?}");
}

#[test]
fn array_from_mapper_cannot_mutate_its_map_or_set() {
    let source = |body: &str| {
        request(
            &r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
        export const App = pattern((s: PatternState<{}>) => {
            BODY
            return { values };
        });"#
                .replace("BODY", body),
        )
    };
    for body in [
        "const m = new Map<number, number>(); m.set(1, 10); m.set(2, 20);
         const values = Array.from(m, ([k, v]) => { m.delete(2); return v; });",
        "const set = new Set([1, 2]); const alias = set;
         const values = Array.from(set, n => { alias.add(3); return n; });",
        "const set = new Set([1, 2]);
         const remove = (xs: Set<number>) => { xs.delete(2); };
         const values = Array.from(set, n => { if (n === 1) remove(set); return n; });",
    ] {
        let error = refused(&source(body), "PLAN-61");
        assert!(error.message.contains("`Array.from` mapper"), "{error:?}");
    }
    accepted(&source(
        "const set = new Set([1, 2]); const other = new Set<number>();
         const values = Array.from(set, n => { other.add(n); return n; });
         set.delete(2);",
    ));
}

#[test]
fn projection_keeps_a_conditional_delete_with_an_unused_result() {
    let source = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
    export default pattern((s: PatternState<{remove: boolean}>) => {
        const seen = new Set<string>();
        seen.add("x");
        const removed = s.remove ? seen.delete("x") : false;
        return { present: seen.has("x") };
    });"#;
    let (_, plan) = accepted(&request(source));
    let projection = plan
        .functions
        .iter()
        .find(|f| {
            f.body
                .contains_op(|op| matches!(op, Operation::SetHas { .. }))
        })
        .expect("projection reads the set");
    assert!(projection.body.contains_op(|op| {
        match op {
            Operation::If { yes, .. } => yes
                .body
                .contains_op(|op| matches!(op, Operation::SetDelete { .. })),
            _ => false,
        }
    }));
}

#[test]
fn a_prediction_cannot_replace_a_member_address() {
    let source = r#"import {pattern,handler,UI,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
    type Profile = InstanceRef<{name:string}>;
    type State = {profile:Profile; other:Profile};
    const change = handler<void,State>((_,s)=>{s.profile=s.other;});
    export default pattern((s:PatternState<State>)=>({
        [UI]:<div onClick={change(s)}>{s.profile}</div>
    }));"#;
    let (_, mut plan) = accepted(&request(source));
    let template = plan
        .templates
        .values_mut()
        .find(|t| !t.root.sites().is_empty())
        .unwrap();
    let TemplateNode::Element {
        events, children, ..
    } = &mut template.root
    else {
        panic!()
    };
    let TemplateNode::MemberView { member, .. } = &children[0] else {
        panic!()
    };
    let event = events.values_mut().next().unwrap();
    event.prediction = Prediction::Predict {
        holes: [*member].into(),
    };
    assert!(matches!(
        verify_plan(&plan),
        Err(PlanRejection::InvalidTemplate)
    ));
}

#[test]
fn a_conditional_event_shares_the_address_of_its_child() {
    let source = r#"import {pattern,handler,UI,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
    type State = {rows:{profile:InstanceRef<{name:string}>}[]; enabled:boolean};
    const hit = handler<void,State>((_,s)=>{s.enabled=false;});
    export default pattern((s:PatternState<State>)=>({
        [UI]:<div>{s.rows.map(row=><div onClick={s.enabled ? hit(s) : undefined}>{row.profile}</div>)}</div>
    }));"#;
    accepted(&request(source));
}

#[test]
fn a_reviewed_argument_beside_a_part_keeps_the_reference_column() {
    let source = r#"import {pattern,handler,UI,type PatternState,type InstanceRef,type TrustedActionWrite} from "@commonfabric/pattern-language";
    type Profile = InstanceRef<{name:string}>;
    type Row = {profile:Profile};
    type State = {rows:Row[]; sent:TrustedActionWrite<Profile,typeof save,"Save","Room">};
    const save = handler<Row,State>(({profile},s)=>{s.sent=profile;});
    export default pattern((s:PatternState<State>)=>{
        const commit=save(s);
        return {[UI]:<div>{s.rows.map(row=><div>{row.profile}
            <button type="button" discloses={[row.profile]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" onClick={()=>commit({profile:row.profile})}>Confirm</button></div>)}</div>};
    });"#;
    for source in [
        source.to_owned(),
        source.replace("discloses={[row.profile]}", ""),
    ] {
        let (_, plan) = accepted(&request(&source));
        let template = plan
            .templates
            .values()
            .find(|t| t.has_reviewed_event())
            .unwrap();
        let [TemplateNode::MemberView { member, .. }] = template.root.sites()[..] else {
            panic!()
        };
        let argument = template
            .reviewed(0)
            .unwrap()
            .arguments
            .values()
            .next()
            .unwrap();
        let EventArgument::Column { field } = argument else {
            panic!()
        };
        assert_ne!(*field, template.holes[member].field);
    }
}

#[test]
fn t_lang_122_reviewed_constants_and_disclosures_after_a_fold() {
    let source = r#"import {pattern,handler,UI,type PatternState,type Principal,type TrustedActionWrite} from "@commonfabric/pattern-language";
    interface Row {name:string; peer?:Principal}
    type State = {rows:Row[]; sent:TrustedActionWrite<boolean,typeof save,"Save","Room">};
    const save = handler<{confirm:boolean},State>(({confirm},s)=>{s.sent=confirm;});
    export default pattern((s:PatternState<State>)=>{
        const counts=new Map<string,number>();
        for(const r of s.rows) counts.set(r.name,(counts.get(r.name)??0)+1);
        const commit=save(s);
        return {[UI]:<div>{s.rows.map(r=><div>{r.peer!==undefined&&<cf-principal value={r.peer}/>}{r.name} {counts.get(r.name)??0}
            <button type="button" discloses={[r.name]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" onClick={()=>commit({confirm:true})}>Confirm</button></div>)}</div>};
    });"#;
    accepted(&request(source));
    let conditional = source.replace(
        "onClick={()=>commit({confirm:true})}>Confirm",
        r#"onClick={r.name !== "" ? ()=>commit({confirm:true}) : undefined}>{r.name}"#,
    );
    accepted(&request(&conditional));
    let captured = conditional
        .replace("confirm:boolean", "confirm:string")
        .replace("TrustedActionWrite<boolean", "TrustedActionWrite<string")
        .replace("confirm:true", "confirm:r.name");
    accepted(&request(&captured));
    let other = captured
        .replace("name:string", "name:string; other:string")
        .replace("discloses={[r.name]}", "discloses={[r.other]}");
    refused(&request(&other), "LANG-122");
}

#[test]
fn t_view_87_concat_after_query_slice_renders_each_occurrence() {
    let source = r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
    type State = {rows:{root:boolean;name:string}[]};
    export default pattern((s:PatternState<State>)=>{
        const head=s.rows.filter(r=>r.root);
        const tail=s.rows.filter(r=>!r.root).slice(-100);
        return {[UI]:<div>{head.concat(tail).map(r=><p>{r.name}</p>)}</div>};
    });"#;
    accepted(&request(source));
}

/// VIEW-87 projects the union once. Only the map displaying reply counts
/// needs the full relation, even when the count key is optional.
#[test]
fn t_view_87_union_filters_do_not_recompute_an_unrelated_fold() {
    use commonfabric_core_ir::plan::Operator;
    let source = r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
    type State = {rows:{parent?:string;name:string}[]};
    export default pattern((s:PatternState<State>)=>{
        const counts=new Map<string,number>();
        for(const r of s.rows) {
            if(r.parent!==undefined) counts.set(r.parent,(counts.get(r.parent)??0)+1);
        }
        const head=s.rows.filter(r=>r.parent===undefined);
        const tail=s.rows.filter(r=>r.parent!==undefined).slice(-100);
        return {[UI]:<div>{head.concat(tail).map(r=><p>{r.name} {counts.get(r.name)??0}</p>)}</div>};
    });"#;
    let (_, plan) = accepted(&request(source));
    let query = plan
        .queries
        .values()
        .find(|q| {
            q.nodes
                .iter()
                .any(|n| matches!(n.operator, Operator::Union { .. }))
        })
        .unwrap();
    let captures = query
        .nodes
        .iter()
        .filter_map(|node| match &node.operator {
            Operator::Project {
                filter, sources, ..
            } => Some((*filter, sources.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(captures, [(true, 0), (true, 0), (false, 1)]);
}

#[test]
fn t_space_13_members_are_read_only_in_views_and_handlers() {
    let source = format!("import {{members}} from '@commonfabric/pattern-language';\n{COUNTER}")
        .replace("s.count=0;", "s.count=members().length;")
        .replace(
            "<span>{doubled}</span>",
            "<span>{members().length}</span>{members().map(m=><span>{m.role}</span>)}",
        );
    let (_, plan) = accepted(&request(&source));
    assert!(plan.reads_space_members());
    for bad in [
        "members(1)",
        "members().push({role:'reader'})",
        "members()[0].role='owner'",
        "members().pop()",
    ] {
        let r = request(&source.replace("s.count=members().length;", &format!("{bad};")));
        assert!(matches!(parity(&r), CompileResponse::Rejected(_)), "{bad}");
    }
    accepted(&request(
        r#"
        import {pattern, members, isRefused, type PatternState, type Members} from "@commonfabric/pattern-language";
        interface Room { title:string }
        export default pattern((s:PatternState<{rooms:Members<Room>}>) => ({
            counts:s.rooms.map(room => ({count:members(room).length,removed:isRefused(members(room))}))
        }));"#,
    ));
}

#[test]
fn t_lang_28_presence_is_local_until_a_stored_drop() {
    let src = r#"
    import {handler,pattern,present,type Presence,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
    interface State { pointer:Presence<number>; saved:Default<number,0> }
    const move=handler<void,State>((_,s)=>{s.pointer=3;});
    const drop=handler<void,State>((_,s)=>{s.saved=3;s.pointer=undefined;});
    export const Board=pattern((s:PatternState<State>)=>({[UI]:<div><button onClick={move(s)}>move</button><button onClick={drop(s)}>drop</button>{present(s.pointer).map(e=><span>{e.value}</span>)}</div>}));
    "#;
    let (_, plan) = accepted(&request(src));
    assert!(plan.relations.values().any(|r| r.presence()));
    assert!(plan.queries.values().any(|q| q.reads_presence()));
    accepted(&request(
        &src.replace("s.pointer=3", "s.pointer=present(s.pointer).length"),
    ));
    accepted(&request(
        &src.replace("Presence<number>", "Presence<Default<number,1>>"),
    ));
}

#[test]
fn t_lang_28_closed_presence_region_keeps_the_durable_projection() {
    use commonfabric_core_ir::plan::{ParameterSource, ViewId};
    let source = r#"
        import {pattern,present,type Presence,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
        interface State { status:Presence<string>; saved:Default<string,'ready'> }
        export default pattern((s:PatternState<State>)=>{
            const busy=present(s.status).filter(e=>e.value==='busy');
            return {[UI]:<main>{s.saved}{s.saved==='ready' && <section>
                {busy.length===0 && <p role="status">Nobody</p>}
            </section>}</main>};
        });
    "#;
    let (compiled, plan) = accepted(&request(source));
    let view = ViewId(compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)]);
    let root = &plan.queries[&plan.views[&view].query];
    assert!(
        root.parameters
            .iter()
            .any(|p| matches!(p.source, ParameterSource::Input { .. }))
    );
    assert!(root.presence_fields(&plan).is_empty());
    let child = plan.views.iter().find(|(id, _)| **id != view).unwrap().1;
    let local = &plan.queries[&child.query];
    assert_eq!(local.presence_fields(&plan).len(), 1);
    assert!(local.parameters.is_empty());
    let mut checked = request(source);
    checked.lock_mode = LockMode::Check;
    checked.lock = Some(compiled.updated_lock.clone());
    assert_eq!(accepted(&checked).0.plan_bytes, compiled.plan_bytes);
    for mixed in [
        source.replace("busy.length===0", "busy.length===s.saved.length"),
        source.replace("Nobody", "{s.saved}"),
    ] {
        let (_, plan) = accepted(&request(&mixed));
        assert_eq!(plan.views.len(), 1);
        assert_eq!(
            plan.queries[&plan.views.values().next().unwrap().query]
                .presence_fields(&plan)
                .len(),
            1
        );
    }
}

#[test]
fn t_lang_28_presence_event_reference_sets_the_field() {
    let source = r#"
        import {pattern,present,type Presence,type PatternState,UI} from '@commonfabric/pattern-language';
        interface State { pointer:Presence<{fractionX?:number;fractionY?:number}>; name:Presence<string> }
        export const Board=pattern((s:PatternState<State>)=>({
            [UI]:<div onPointerMove={s.pointer}><input onInput={s.name}/>{present(s.pointer).map(e=><span>{e.value.fractionX??0}</span>)}</div>
        }));
    "#;
    accepted(&request(source));
    for bad in [
        source.replace("fractionY?:number", "fractionY?:number;value?:string"),
        source.replace("onInput", "onClick"),
    ] {
        let diagnostic = refused(&request(&bad), "Type error");
        assert!(diagnostic.message.contains("event sends no value"));
    }
}

#[test]
fn t_lang_28_rejects_non_values_and_durable_presence_reads() {
    let source = r#"
        import {pattern,handler,present,type Vector,type PatternRef,type WriteAuthorizedBy,type Text,type BlobRef,type Presence,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
        interface State { pointer:Presence<number>; saved:Default<number,0> }
        const drop=handler<void,State>((_,s)=>{s.saved=1;});
        export const Board=pattern((s:PatternState<State>)=>({[UI]:<button onClick={drop(s)}>drop</button>}));
    "#;
    accepted(&request(source));
    accepted(&request(&source.replace("interface State {", "interface Card { title:string; pointer:Presence<number> } interface State { cards:Default<Card[],[]>;")));
    for ty in [
        "number[]",
        "Text",
        "BlobRef",
        "Vector<'numbers'>",
        "PatternRef<{name:string},{name:string}>",
        "WriteAuthorizedBy<number,typeof drop>",
        "number | null",
        "{ x: number | null }",
        "{ nested: BlobRef }",
        "{ x: string[] }",
    ] {
        let bad = source.replace("Presence<number>", &format!("Presence<{ty}>"));
        assert!(
            matches!(parity(&request(&bad)), CompileResponse::Rejected(_)),
            "{ty}"
        );
    }
    for bad in [
        source.replace("s.saved=1", "s.saved=present(s.pointer).length"),
        source.replace("[UI]:", "count:present(s.pointer).length,[UI]:"),
        source.replace("drop</button>", "{present(s.saved).length}</button>"),
    ] {
        assert!(
            matches!(parity(&request(&bad)), CompileResponse::Rejected(_)),
            "{bad}"
        );
    }
}

#[test]
fn t_lang_28_pointer_can_join_a_stored_item_by_reference() {
    accepted(&request(
        r#"
        import {pattern,present,type Presence,type Default,type PatternState,UI} from '@commonfabric/pattern-language';
        interface Item { x:number; y:number }
        interface Pointer { fractionX?:number; fractionY?:number; dragging?:Item }
        interface State { items:Default<Item[],[]>; pointer:Presence<Pointer> }
        export default pattern((s:PatternState<State>)=>({
          [UI]:<div onPointerMove={s.pointer}>{s.items.map(item=>
            <span>{present(s.pointer).filter(e=>e.value.dragging===item).length}</span>
          )}</div>
        }));
    "#,
    ));
}

#[test]
fn sorted_tuple_window_falls_back_to_sort_and_verifies() {
    let (_, plan) = accepted(&request(
        r#"
        import {pattern,type Default,type PatternState} from '@commonfabric/pattern-language';
        interface Item { score:number; label:string }
        export const App = pattern((s:PatternState<{ items:Default<Item[],[]> }>) => ({
          top: s.items
            .map((item): [number, string] => [item.score, item.label])
            .toSorted((a, b) => b[0] - a[0])
            .slice(0, 5),
        }));
    "#,
    ));
    commonfabric_core_verify::verify_plan(&plan).unwrap();
}

#[test]
fn windowed_record_with_optional_blob_preserves_export_field_type() {
    let (_, plan) = accepted(&request(
        r#"
        import {pattern,type BlobRef,type Default,type PatternState} from '@commonfabric/pattern-language';
        interface Item { score:number; file?:BlobRef }
        export const App = pattern((s:PatternState<{ items:Default<Item[],[]> }>) => ({
          top: s.items
            .map((item) => ({ score: item.score, file: item.file }))
            .toSorted((a, b) => b.score - a.score)
            .slice(0, 5),
        }));
    "#,
    ));
    commonfabric_core_verify::verify_plan(&plan).unwrap();
}

const GUEST: &str = r#"
import { guest,handler,pattern,UI,type Default } from "@commonfabric/pattern-language";
import type { Contract } from "./contract.ts";
interface State { count:Default<number,0> }
const Board=guest<Contract>({document:"./index.html",script:"./guest.js",assets:"./assets",grants:["gamepad"]});
const increment=handler<{by:number},State>((e,s)=>{s.count=s.count+e.by;});
export default pattern<State,{}>((s)=>({[UI]:<Board count={s.count} onIncrement={increment(s)} self title="Board"/>}));
"#;

fn guest_request() -> CompileRequest {
    let mut req = request(GUEST);
    req.modules.extend([
        ("contract.ts".into(),"export interface Contract { inputs:{count:number};verbs:{increment:{by:number}};self:{} }".into()),
        ("index.html".into(),"<main></main>".into()),
        ("guest.js".into(),"// guest".into()),
        ("assets/a.png".into(),commonfabric_core_ir::bundle::source_text("assets/a.png",&[255,0,1]).unwrap()),
    ]);
    req
}

#[test]
fn a_guest_input_can_be_an_optional_file() {
    let mut req = guest_request();
    let source = GUEST
        .replace("type Default }", "type BlobRef,type Default }")
        .replace(
            "{ count:Default<number,0> }",
            "{ count:Default<number,0>; icon?:BlobRef }",
        )
        .replace("count={s.count}", "count={s.count} icon={s.icon}");
    req.modules.insert(req.entry.clone(), source);
    let contract = format!(
        "import type {{ BlobRef }} from \"@commonfabric/pattern-language\";\n{}",
        req.modules["contract.ts"].replace("count:number", "count:number;icon?:BlobRef")
    );
    req.modules.insert("contract.ts".into(), contract);
    let (_, plan) = accepted(&req);
    assert!(plan.templates.values().any(|t| t.root.gives_files()));
}

#[test]
fn guest_contract_and_files_are_verified() {
    use commonfabric_core_ir::plan::TemplateNode;
    let mut req = guest_request();
    let (artifact, plan) = accepted(&req);
    let TemplateNode::Guest { frame, .. } = &plan.templates.values().next().unwrap().root else {
        panic!()
    };
    assert_eq!(
        frame.assets[0].hash,
        commonfabric_core_ir::bundle::content_hash(&[255, 0, 1])
    );
    assert_eq!(frame.bindings.len(), 4);
    let notice = artifact.diagnostics.iter().find(|d| d.rule == "PLAN-104");
    assert_eq!(
        notice.unwrap().message,
        "The view gives this guest `count`, `increment`, `self`, `title`. Its grants are `gamepad`."
    );
    for case in 0..5 {
        let mut bad = plan.clone();
        let TemplateNode::Guest { frame, events } =
            &mut bad.templates.values_mut().next().unwrap().root
        else {
            panic!()
        };
        match case {
            0 => frame.document = frame.script.clone(),
            1 => frame.script.hash = [0; 32],
            2 => frame.grants.push("fullscreen".into()),
            3 => frame.bindings[0].shape.kind = "string".into(),
            _ => events.clear(),
        }
        assert!(verify_plan(&bad).is_err());
    }
    req.modules.insert("assets/a.png".into(), "other".into());
    assert_ne!(accepted(&req).0.plan_hash, artifact.plan_hash);
}

#[test]
fn guest_collection_retains_row_identity_and_projects_only_requested_fields() {
    let mut req = guest_request();
    req.modules.insert(req.entry.clone(),GUEST.replace("interface State {", "interface Item {label:string;hidden:string} interface State {cards:Default<Item[],[]>;").replace("<Board ", "<Board cards={s.cards} "));
    req.modules.insert(
        "contract.ts".into(),
        req.modules["contract.ts"].replace(
            "count:number",
            "count:number;cards:readonly {label:string}[]",
        ),
    );
    let (_, plan) = accepted(&req);
    let commonfabric_core_ir::plan::TemplateNode::Guest { frame, .. } =
        &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    assert_eq!(frame.bindings[0].kind.index_key(), b"collection");
    assert_eq!(frame.bindings[0].shape.fields.len(), 1);
    assert_eq!(frame.bindings[0].shape.fields[0].name.index_key(), b"label");
}

fn guest_row_request() -> CompileRequest {
    let mut req = guest_request();
    req.modules.remove("assets/a.png");
    req.modules.insert(req.entry.clone(), r#"
import { guest, handler, pattern, type Default, type PatternState, UI } from "@commonfabric/pattern-language";
import type { Contract, Item } from "./contract.ts";
interface State { items: Default<Item[], []> }
const Pad = guest<Contract>({document:"./index.html", script:"./guest.js"});
const bump = handler<{item: Item}, State>(({item},s) => {
  if (s.items.includes(item)) item.count = item.count + 1;
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <Pad onBump={bump(s)} items={s.items} />
}));
"#.into());
    req.modules.insert(
        "contract.ts".into(),
        r#"
export interface Item { count: number }
export interface Contract { inputs: {items: Item[]}; verbs: {bump: {item: Item}} }
"#
        .into(),
    );
    req
}

#[test]
fn guest_row_argument_requires_a_matching_collection_in_the_frame() {
    use commonfabric_core_ir::plan::{EventArgument, FieldId, TemplateNode};

    let req = guest_row_request();
    let (_, mut plan) = accepted(&req);
    let template = plan.templates.values_mut().next().unwrap();
    let TemplateNode::Guest { frame, events } = &mut template.root else {
        panic!()
    };
    let arg = events
        .values_mut()
        .next()
        .unwrap()
        .arguments
        .values_mut()
        .next()
        .unwrap();
    let EventArgument::GuestRow { name, collection } = arg else {
        panic!()
    };
    assert_eq!(name.index_key(), b"item");
    assert_eq!(
        *collection,
        template.holes[&frame.bindings[1].hole.unwrap()].field
    );
    *collection = FieldId(u32::MAX);
    assert!(verify_plan(&plan).is_err());
}

#[test]
fn guest_row_arguments_require_direct_required_fields() {
    for field in ["item?: Item", "item: Item[]", "item: { nested: Item }"] {
        let mut req = guest_row_request();
        for source in req.modules.values_mut() {
            *source = source.replace("item: Item", field).replace(
                "if (s.items.includes(item)) item.count = item.count + 1;",
                "",
            );
        }
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("accepted {field}")
        };
        let message = if field.contains('?') {
            "a guest row argument must be a required field"
        } else {
            "unsupported guest binding type"
        };
        assert!(
            errors.iter().any(|e| e.message.contains(message)),
            "{field}: {errors:?}"
        );
    }
}

#[test]
fn guest_presence_cannot_publish_rows() {
    let mut req = guest_row_request();
    let source = req.modules[&req.entry]
        .replace("type Default", "type Presence, type Default")
        .replace(
            "interface State {",
            "interface State { choice: Presence<Item>;",
        )
        .replace("<Pad ", "<Pad choice={s.choice} ");
    req.modules.insert(req.entry.clone(), source);
    let contract =
        req.modules["contract.ts"].replace("inputs:", "presence: { choice: Item }; inputs:");
    req.modules.insert("contract.ts".into(), contract);
    let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
        panic!("accepted row presence")
    };
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("unsupported guest binding type")),
        "{errors:?}"
    );
}

#[test]
fn guest_row_collections_must_be_unambiguous() {
    use commonfabric_core_ir::plan::TemplateNode;
    let mut req = guest_row_request();
    let (_, mut plan) = accepted(&req);
    let TemplateNode::Guest { frame, .. } = &mut plan.templates.values_mut().next().unwrap().root
    else {
        panic!()
    };
    let mut duplicate = frame.bindings[1].clone();
    duplicate.name = "other".into();
    frame.bindings.push(duplicate);
    assert!(verify_plan(&plan).is_err());

    let source = req.modules[&req.entry].replace("<Pad ", "<Pad other={s.items} ");
    req.modules.insert(req.entry.clone(), source);
    let contract =
        req.modules["contract.ts"].replace("items: Item[]", "items: Item[]; other: Item[]");
    req.modules.insert("contract.ts".into(), contract);
    let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
        panic!("accepted two matching collections")
    };
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("exactly one matching collection")),
        "{errors:?}"
    );
}

#[test]
fn every_drawn_property_belongs_to_its_component() {
    let table = commonfabric_core_compiler::table::language();
    for (tag, name) in commonfabric_core_verify::drawn_properties() {
        if tag != "*" {
            let component = &table.components[tag];
            let binding = if (tag, name) == ("cf-author", "value") {
                "$value"
            } else {
                name
            };
            assert!(component.attributes.contains_key(binding), "{tag} {name}");
        }
    }
}

#[test]
fn private_values_reach_only_the_component_properties_that_stay_with_the_viewer() {
    let page = |readers: &str, value: &str, jsx: &str| {
        let library = value.starts_with("Label(");
        let import = if library {
            "import { Label } from \"./label\";"
        } else {
            ""
        };
        let mut page = request(&format!(
            r#"
import {{ type Confidential, type CurrentPrincipal, type Default, type InstanceRef, pattern, type PatternState, type Principal, UI, type UserRole }} from "@commonfabric/pattern-language";{import}
type Me = {{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }};
type Alice = {{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }};
type State = {{
  editors: Default<Principal[], []>;
  open: Default<string, "open">;
  note: Confidential<Default<string, "">, {readers}>;
  notes: Confidential<Default<{{ text: string }}[], []>, {readers}>;
  done: Confidential<Default<boolean, false>, {readers}>;
  marks: Confidential<Default<{{ active: boolean; range: {{ from: number; to: number }} }}[], []>, {readers}>;
  people: Confidential<Default<{{ displayName: string; principal: Principal }}[], []>, {readers}>;
  rows: Default<{{ text: string; mine: Confidential<string, {readers}> }}[], []>;
  links: Confidential<Default<{{ source: InstanceRef<Titled> }}[], []>, {readers}>;
}};
type Titled = {{ title: string; body: string }};
const Copy = pattern((s: PatternState<{{ text: string }}>) => ({{ [UI]: <cf-copy-button text={{s.text}} /> }}));
export default pattern((s: PatternState<State>) => {{
  const value = {value};
  return {{ [UI]: <div>{jsx}</div> }};
}});
type Two = {{ open: string; note: string }};
const Pair = pattern((s: PatternState<Two>) => {{
  const both = {{ open: s.open, note: s.note }};
  return {{ [UI]: <p>{{both.note}}<cf-copy-button text={{both.open}} /><Copy text={{both.open}} /></p> }};
}});
const Source = pattern((s: PatternState<Two>) => ({{ title: s.open, body: s.note, [UI]: <p>{{s.note}}</p> }}));
const Reader = pattern((s: PatternState<{{ source: InstanceRef<Titled> }}>) => ({{
  [UI]: <p>{{s.source.body}}<cf-copy-button text={{s.source.title}} /></p>,
}}));
const Maybe = pattern((s: PatternState<{{ source?: InstanceRef<Titled> }}>) => ({{
  [UI]: <cf-copy-button text={{s.source?.title ?? ""}} />,
}}));
function trimmed(text: string): string {{
  let start = 0;
  while (start < text.length && text.slice(start, start + 1) === " ") start++;
  return text.slice(start);
}}
"#
        ));
        if library {
            page.modules.insert(
                "label.ts".into(),
                r#"
import { pattern, type PatternState } from "@commonfabric/pattern-language";
export const Label = pattern((s: PatternState<{ open: string; note: string }>) => ({ short: s.open + "!", long: s.note }));
"#
                .into(),
            );
        }
        page
    };
    let mine = "readonly [Me]";
    for readers in [mine, "readonly [Alice]", "readonly [UserRole<\"editors\">]"] {
        let error = refused(
            &page(readers, "s.note", "<cf-copy-button text={value} />"),
            "D18",
        );
        for part in ["cf-copy-button text", "public data only", "note"] {
            assert!(error.message.contains(part), "{error:?}");
        }
        assert_eq!(error.line, 20);
    }
    for (value, jsx) in [
        ("`${s.open}: ${s.note}`", "<cf-copy-button text={value} />"),
        (
            "s.note === \"\" ? \"\" : s.open",
            "<cf-copy-button text={value} />",
        ),
        ("trimmed(s.note)", "<cf-copy-button text={value} />"),
        ("s.note", "<Copy text={value} />"),
        ("s.note", "<cf-button aria-label={value}>Go</cf-button>"),
        (
            "s.done",
            r#"{value ? <cf-access value={{act:"delete", space:s.open, members:5} as const} /> : null}"#,
        ),
        ("s.done", "<cf-checkbox checked={value} />"),
        ("s.note", "<cf-message-input value={value} />"),
        ("s.note", "<cf-tabs value={value} />"),
        (
            "s.done",
            "{value ? <cf-copy-button text={`${s.open}!`} /> : null}",
        ),
        (
            "s.notes",
            "{value.map((n) => <cf-copy-button text={n.text} />)}",
        ),
        (
            "s.rows",
            "{value.map((r) => <cf-copy-button text={r.mine} />)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map((r) => <cf-copy-button text={r.text} />)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map(({ text }) => <cf-copy-button text={text} />)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map((r) => <Copy text={r.text} />)}",
        ),
        (
            "s.rows.toSorted((a, b) => a.mine < b.mine ? -1 : 1)",
            "{value.map((r) => <cf-copy-button text={r.text} />)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map((r) => <p>{s.rows.map((q) => <i>{q.text}</i>)}<cf-copy-button text={r.text} /></p>)}",
        ),
        (
            "s.rows.at(0)?.mine",
            "<cf-button aria-label={value}>Go</cf-button>",
        ),
        ("s.rows.map((r) => r.mine)", "<cf-tags tags={value} />"),
        (
            "s.open",
            "<p><Copy text={value} />{s.rows.map((r) => <Copy text={r.mine} />)}</p>",
        ),
        (
            "{ ...{ note: s.note } }",
            "<cf-copy-button text={value.note} />",
        ),
    ] {
        refused(&page(mine, value, jsx), "D18");
    }
    for (value, jsx) in [
        ("s.open", "<cf-copy-button text={value} />"),
        (
            "trimmed(s.note)",
            "<p>{value}<cf-copy-button text={trimmed(s.open)} /></p>",
        ),
        ("s.note", "<cf-avatar name={value} />"),
        ("s.note", "<cf-input value={value} />"),
        ("s.note", "<cf-textarea value={value} />"),
        (
            "s.note.length",
            "<cf-copy-button text={s.open} feedbackDuration={value} />",
        ),
        ("s.marks", "<cf-code-editor highlights={value} />"),
        ("s.people", "<cf-code-editor profiles={value} />"),
        ("s.note", "<cf-pattern-install patternTitle={value} />"),
        (
            "{ open: s.open, note: s.note }",
            "<cf-copy-button text={value.open} />",
        ),
        (
            "{ open: s.open, note: s.note }",
            "<Copy text={value.open} />",
        ),
        (
            "{ ...{ open: s.open }, note: s.note }",
            "<cf-copy-button text={value.open} />",
        ),
        (
            "s.open; const { note, ...rest } = { open: value, name: s.open, note: s.note }",
            "<p>{note}<cf-copy-button text={rest.name} /></p>",
        ),
        ("s.open", "<Pair open={value} note={s.note} />"),
        (
            "s.open; const pair: [string, string] = [value, s.note]",
            "<cf-copy-button text={pair[0]} />",
        ),
        (
            "s.open; const pairs: [string, string][] = [[\"Note\", s.note]]",
            "{pairs.map(([name, text]) => <p>{text}<cf-copy-button text={name} /></p>)}",
        ),
        ("[s.note]", "<cf-copy-button text={`${value.length}`} />"),
        (
            "Label({ open: s.open, note: s.note })",
            "<p>{value.long}<cf-copy-button text={value.short} /></p>",
        ),
        (
            "Source({ open: s.open, note: s.note })",
            "<Reader source={value} />",
        ),
        (
            "s.links",
            "{value.map((r) => <Reader source={r.source} />)}",
        ),
        ("s.links.at(0)?.source", "<Maybe source={value} />"),
        (
            "s.rows",
            "{value.map((r) => <cf-copy-button text={r.text} />)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map((r) => <p>{r.text}<cf-copy-button text={s.open} /></p>)}",
        ),
        (
            "s.rows.filter((r) => r.mine !== \"\")",
            "{value.map((r) => <p>{r.text}<Copy text={s.open} /></p>)}",
        ),
        ("s.done", "{value ? <Copy text={s.open} /> : null}"),
        (
            "s.done",
            "{value ? <cf-copy-button text={s.open} /> : null}",
        ),
        ("s.note", "<p title={value}>{value}</p>"),
    ] {
        let response = parity(&page(mine, value, jsx));
        let CompileResponse::Analyzed { executable, .. } = &response else {
            panic!("{value} in {jsx}: {response:?}")
        };
        assert!(executable.is_some(), "{value} in {jsx}");
    }
}

/// The text of `$value` comes in the editor's own stream, whose readers the
/// server checks. The server sends an empty text for a private `value`.
#[test]
fn an_editor_can_be_bound_to_a_private_text() {
    let page = |jsx: &str| {
        request(&format!(
            r#"
import {{ type Confidential, type CurrentPrincipal, type Default, pattern, type PatternState, type Text, UI }} from "@commonfabric/pattern-language";
type Mine<T> = Confidential<T, readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }}]>;
type State = {{ body: Mine<Default<Text, "">>; note: Mine<Default<string, "">> }};
export default pattern((s: PatternState<State>) => ({{ [UI]: <div>{jsx}</div> }}));
"#
        ))
    };
    let (_, plan) = accepted(&page("<cf-code-editor $value={s.body} />"));
    assert_eq!(plan.interface.text_editors.len(), 1);
    let error = refused(&page("<cf-code-editor value={s.note} />"), "D18");
    assert!(error.message.contains("cf-code-editor value"), "{error:?}");
}

/// The text of an editor belongs to everyone who reads the row. A row of a list
/// can give each person or session its own text, so only an assignment writes
/// one there.
#[test]
fn an_editor_cannot_be_bound_to_a_text_of_a_list_row() {
    let page = |ty: &str, body: &str, jsx: &str| {
        request(&format!(
            r#"
import {{ type Default, handler, pattern, type PatternState, type PerSession, type PerUser, type Text, UI }} from "@commonfabric/pattern-language";
type State = {{ items: Default<{{ note: {ty} }}[], []>; note: {ty} }};
const Editor = pattern((s: PatternState<{{ note: {ty} }}>) => ({{ [UI]: <cf-code-editor $value={{s.note}} /> }}));
const save = handler<void, State>((_, s) => {{ for (const item of s.items) {body}; }});
export default pattern((s: PatternState<State>) => {{
    const first = s.items.at(0);
    return {{ save: save(s), [UI]: <div>{jsx}</div> }};
}});
"#
        ))
    };
    let assigned = r#"item.note = "text""#;
    for ty in ["TEXT", "PerUser<TEXT>", "PerSession<TEXT>"] {
        let ty = &ty.replace("TEXT", r#"Default<Text, "">"#);
        accepted(&page(ty, assigned, "<cf-code-editor $value={s.note} />"));
        for (jsx, message) in [
            (
                "{s.items.map((item) => <cf-code-editor $value={item.note} />)}",
                "bind the editor to a stored Text field",
            ),
            (
                "{first ? <cf-code-editor $value={first.note} /> : null}",
                "bind the editor to a stored Text field",
            ),
            (
                "{s.items.map((item) => <Editor note={item.note} />)}",
                "InvalidBinding",
            ),
        ] {
            refused_with(&page(ty, assigned, jsx), message, ty);
        }
        let edit = r#"item.note.applyChanges([{ from: 0, to: 0, insert: "text" }])"#;
        refused(&page(ty, edit, ""), "PLAN-61");
    }
}

#[test]
fn guest_private_input_cannot_drive_a_public_row_write() {
    for reader in [
        r#"{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}"#,
        r#"UserRole<"editors">"#,
    ] {
        let mut req = guest_row_request();
        let source = req.modules[&req.entry]
            .replace("type Default", "type Confidential, type CurrentPrincipal, type Principal, type UserRole, type Default")
            .replace("interface State {", &format!("interface State {{ editors: Default<Principal[],[]>; note: Confidential<Default<number,0>,readonly [{reader}]>;"))
            .replace("<Pad ", "<Pad note={s.note} ");
        req.modules.insert(req.entry.clone(), source);
        let contract =
            req.modules["contract.ts"].replace("items: Item[]", "items: Item[]; note: number");
        req.modules.insert("contract.ts".into(), contract);
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("accepted a private input of {reader} on the row editor")
        };
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("note") && e.message.contains("count")),
            "{errors:?}"
        );
    }
}

#[test]
fn guest_arrow_captures_its_arguments_in_the_template() {
    let mut req = guest_request();
    req.modules.insert(
        req.entry.clone(),
        GUEST.replace("increment(s)", "()=>increment(s)({by:1})"),
    );
    req.modules.insert(
        "contract.ts".into(),
        req.modules["contract.ts"].replace("{by:number}", "void"),
    );
    accepted(&req);
}

#[test]
fn invalid_guest_declarations_are_refused() {
    for (from, to) in [
        ("gamepad", "fullscreen"),
        ("guest.js", "index.html"),
        ("guest.js", "missing.js"),
        ("self title", "extra title"),
        ("count={s.count}", ""),
        ("count={s.count}", "count=\"no\""),
        ("by:number", "by:string"),
        ("<Board ", "<cf-iframe "),
    ] {
        let mut req = guest_request();
        req.modules
            .insert(req.entry.clone(), GUEST.replace(from, to));
        assert!(
            matches!(compile_in_process(&req), CompileResponse::Rejected(_)),
            "{to}"
        );
    }
}

#[test]
fn guest_script_must_be_a_classic_browser_script() {
    for (case, script, expected) in [
        (
            "esm import",
            "import { connect } from \"@commonfabric/pattern-language/guest\";\nconnect();",
            "classic browser script",
        ),
        (
            "esm export",
            "export const ready = true;",
            "classic browser script",
        ),
        (
            "top-level await",
            "const conn = await Promise.resolve(1);",
            "classic browser script",
        ),
        (
            "import.meta",
            "console.log(import.meta.url);",
            "classic browser script",
        ),
        (
            "typescript syntax",
            "const count: number = 1;",
            "classic browser script",
        ),
        (
            "duplicate binding",
            "let x = 1; let x = 2;",
            "valid classic JavaScript",
        ),
        (
            "invalid regex",
            "const re = /(/;",
            "valid classic JavaScript",
        ),
        (
            "syntax error",
            "function broken( {",
            "valid classic JavaScript",
        ),
        (
            "html comment opener",
            "const marker = \"<!--\";",
            "HTML comment openers",
        ),
        ("nul byte", "const bad = \"\0\";", "NUL bytes"),
    ] {
        let mut req = guest_request();
        req.modules.insert("guest.js".into(), script.into());
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("expected {case} to be rejected");
        };
        assert!(
            errors.iter().any(|e| {
                e.file == "guest.js" && e.rule == "PLAN-104" && e.message.contains(expected)
            }),
            "{case}: unexpected diagnostics {errors:?}"
        );
    }

    // Non-UTF-8 guest scripts remain rejected under PLAN-104.
    {
        let mut req = guest_request();
        req.modules.insert(
            "guest.js".into(),
            commonfabric_core_ir::bundle::source_text("guest.js", &[0xff, 0xfe]).unwrap(),
        );
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("expected non-UTF-8 guest script to be rejected");
        };
        assert!(
            errors
                .iter()
                .any(|e| e.file == "guest.js" && e.rule == "PLAN-104"),
            "unexpected diagnostics {errors:?}"
        );
    }

    // Deeply nested guest scripts, operator chains, and exhausted work budgets respect PLAN-94 (D16).
    for (case, script) in [
        (
            "deep parens",
            format!("{}1{}", "(".repeat(200), ")".repeat(200)),
        ),
        (
            "chained comparisons",
            format!("let x = 0{};", "<1".repeat(300)),
        ),
        (
            "chained greater-than comparisons",
            format!("let x = 0{};", ">1".repeat(300)),
        ),
        (
            "chained divisions",
            format!("let x = 1{};", "/2".repeat(300)),
        ),
        (
            "chained remainders",
            format!("let x = 1{};", "%2".repeat(300)),
        ),
        (
            "chained bitwise xor",
            format!("let x = 1{};", "^2".repeat(300)),
        ),
        (
            "chained object additions",
            format!("let x = a{};", "+{}".repeat(300)),
        ),
        (
            "chained template additions",
            format!("let x = a{};", "+`${1}`".repeat(300)),
        ),
        (
            "multiline trailing operator chain",
            format!("let x = 0{};", " +\n1".repeat(300)),
        ),
        (
            "multiline leading operator chain",
            format!("let x = 0{};", "\n+ 1".repeat(300)),
        ),
    ] {
        let mut req = guest_request();
        req.modules.insert("guest.js".into(), script);
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("expected {case} to be rejected");
        };
        assert!(
            errors
                .iter()
                .any(|e| e.file == "guest.js" && e.rule == "D16"),
            "{case}: unexpected diagnostics {errors:?}"
        );
    }
    {
        let mut req = guest_request();
        req.limits.work_budget = 6_000;
        req.modules
            .insert("guest.js".into(), "var x = 1;\n".repeat(400));
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("expected guest script to respect work budget");
        };
        assert!(
            errors.iter().any(|e| e.rule == "D16"),
            "unexpected diagnostics {errors:?}"
        );
    }
    {
        // Work budget exhaustion during the module/TS probe propagates D16 rather than falling back.
        let probe_script = format!("const a: number = 1;\n{}", "var x = 1;\n".repeat(400));
        let mut sufficient = guest_request();
        sufficient
            .modules
            .insert("guest.js".into(), probe_script.clone());
        let CompileResponse::Rejected(plan_errors) = compile_in_process(&sufficient) else {
            panic!("expected TS guest script with default budget to be rejected");
        };
        assert!(
            plan_errors.iter().any(|e| e.file == "guest.js"
                && e.rule == "PLAN-104"
                && e.message.contains("classic browser script")),
            "unexpected diagnostics with sufficient budget: {plan_errors:?}"
        );

        let mut req = guest_request();
        req.limits.work_budget = 10_000;
        req.modules.insert("guest.js".into(), probe_script);
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("expected work-budget exhaustion during module probe to be rejected");
        };
        assert!(
            errors.iter().any(|e| e.file == "guest.js"
                && e.rule == "D16"
                && e.message.contains("work budget")),
            "unexpected diagnostics {errors:?}"
        );
    }

    let asi_statements = "globalThis.answer = 1\n".repeat(160);
    let asi_in_block = format!("function init() {{\n{asi_statements}}}\ninit()\n");
    let asi_postfix_inc = format!("let x = 0\n{}", "x++\n".repeat(300));
    let asi_prefix_inc = format!("let x = 0\n{}", "++x\n".repeat(300));
    let asi_postfix_dec = format!("let x = 0\n{}", "x--\n".repeat(300));
    let asi_prefix_dec = format!("let x = 0\n{}", "--x\n".repeat(300));
    let many_blank_lines = format!("let x = 1{}let y = 2", "\n".repeat(20_000));
    for (_case, script) in [
        (
            "bundled classic iife",
            "(() => { const label = \"import { connect } from 'x'\"; // export default\nconsole.log(label); })();",
        ),
        (
            "strict mode and valid regex",
            "\"use strict\"; const re = /[a-z]+/gi; console.log(re.test('ok'));",
        ),
        (
            "legal duplicate var and dynamic import syntax",
            "var x = 1; var x = 2; function load(p) { return import(p); }",
        ),
        ("semicolon-free ASI statements", asi_statements.as_str()),
        (
            "semicolon-free ASI statements inside block",
            asi_in_block.as_str(),
        ),
        (
            "semicolon-free postfix increments",
            asi_postfix_inc.as_str(),
        ),
        ("semicolon-free prefix increments", asi_prefix_inc.as_str()),
        (
            "semicolon-free postfix decrements",
            asi_postfix_dec.as_str(),
        ),
        ("semicolon-free prefix decrements", asi_prefix_dec.as_str()),
        ("long run of blank lines", many_blank_lines.as_str()),
        (
            "real guest-counter bundle",
            include_str!("../../../../patterns/examples/guest-counter/guest.js"),
        ),
        (
            "real guest-list bundle",
            include_str!("../../../../patterns/examples/guest-list/guest.js"),
        ),
        (
            "large showcase bundle (407 KB)",
            include_str!("../../../../patterns/showcase/iframe-impossible-machine/guest.js"),
        ),
    ] {
        let mut req = guest_request();
        req.modules.insert("guest.js".into(), script.into());
        let _ = accepted(&req);
    }
}

#[test]
fn t_lang_29_guest_board() {
    let mut req = guest_request();
    let source = GUEST
        .replace("type Default", "type Default, type Presence")
        .replace(
            "count:Default<number,0>",
            "count:Default<number,0>; note:Default<string,\"\">; cursor:Presence<number>",
        )
        .replace(
            "self title",
            "note={s.note} cursor={s.cursor} onRename={s.note} self participants title",
        );
    let contract = "export interface Contract { inputs:{count:number;note:string};verbs:{increment:{by:number};rename:string};presence:{cursor:number};self:{};participants:{} }";
    req.modules.insert(req.entry.clone(), source.clone());
    req.modules.insert("contract.ts".into(), contract.into());
    let (_, plan) = accepted(&req);
    let commonfabric_core_ir::plan::TemplateNode::Guest { frame, events } =
        &plan.templates.values().next().unwrap().root
    else {
        panic!()
    };
    assert_eq!(frame.bindings.len(), 8);
    assert_eq!(events.len(), 4);
    assert_eq!(frame.grants[0].index_key(), b"gamepad");
    for (from, to) in [
        ("by:number", "by:string"),
        ("cursor:number", "cursor:string"),
        ("self:{};", ""),
        ("note:string", "self:string"),
    ] {
        req.modules
            .insert("contract.ts".into(), contract.replace(from, to));
        assert!(
            matches!(compile_in_process(&req), CompileResponse::Rejected(_)),
            "{from}"
        );
    }
    req.modules.insert("contract.ts".into(), contract.into());
    req.modules.insert(
        req.entry.clone(),
        source.replace(
            " self participants",
            " self={{displayName:s.note}} participants",
        ),
    );
    assert!(matches!(
        compile_in_process(&req),
        CompileResponse::Rejected(_)
    ));
}

#[test]
fn guest_private_input_cannot_drive_a_public_write() {
    for (binding, verb, input) in [
        ("increment(s)", "{by:number}", "s.note"),
        ("s.count", "number", "s.note"),
        ("s.count", "number", "first([s.note])"),
        ("s.count", "number", "hasPositive([s.note])"),
    ] {
        let mut req = guest_request();
        let source = GUEST.replace("type Default", "type Confidential,type CurrentPrincipal,type Default")
            .replace("count:Default<number,0>",r#"count:Default<number,0>; note:Confidential<Default<number,0>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>"#)
            .replace("count={s.count}", &format!("count={{{input}}}"))
            .replace("const Board", r#"
function first(xs:number[]):number { for(const x of xs) { return x; } return 0; }
function hasPositive(xs:number[]):number { for(const x of xs) { if(x > 0) return 1; } return 0; }
const Board"#)
            .replace("increment(s)",binding);
        req.modules.insert(req.entry.clone(), source);
        let contract = req.modules["contract.ts"].replace("{by:number}", verb);
        req.modules.insert("contract.ts".into(), contract);
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("accepted {input} for {binding}")
        };
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("note") && e.message.contains("count")),
            "{errors:?}"
        );
    }
}

/// A page that creates a card and shares a list with it. A verb of each looks a
/// line up, by the field `page` or `card`. The card shows the list as `view`
/// selects it, and the page shows the five lines with the highest rank.
fn shared_lines(page: &str, card: &str, view: &str) -> CompileRequest {
    request(&format!(
        r#"import {{handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI}} from "@commonfabric/pattern-language";
        interface Bare {{}}
        interface Line {{key:string; text:string; rank:number}}
        type CardInput = {{lines:Line[]}};
        const bump = handler<string,CardInput>((name,s)=>{{
            for (const line of s.lines.filter(l=>l.{card}===name)) line.rank += 1;
        }});
        interface CardShown {{bump:Verb<string>; lines:Line[]; [UI]:JSX.Element}}
        export const Card = pattern<CardInput,CardShown>((s:PatternState<CardInput>)=>({{
            bump:bump(s), lines:s.lines{view}, [UI]:<p>card</p>,
        }}));
        type Page = {{lines:Line[]; cards:Default<{{piece:InstanceRef<Bare>}}[],[]>}};
        const make = handler<string,Page>((name,s)=>{{
            if (s.lines.some(l=>l.{page}===name)) return;
            const piece:InstanceRef<Bare> = Card({{lines:s.lines}});
            s.cards.push({{piece}});
        }});
        export default pattern((s:PatternState<Page>)=>({{
            make:make(s), last:s.lines.toSorted((a,b)=>b.rank-a.rank).slice(0,5),
        }}));"#
    ))
}

/// The indexes of the list that the page and the card share, first the page's.
/// The verifier has checked that each read names an index with its key.
fn shared_indexes(
    req: &CompileRequest,
) -> [commonfabric_core_ir::plan::PlanTable<
    commonfabric_core_ir::plan::SearchIndexId,
    commonfabric_core_ir::plan::IndexDef,
>; 2] {
    let (app, page) = linked(req);
    let [card] = app.links.as_slice() else {
        panic!("one card")
    };
    let card = decode_hashed_executable(&card.plan_bytes).unwrap().0;
    let mut lines = page
        .relations
        .iter()
        .filter_map(|(id, list)| Some([list, card.relations.get(id)?]));
    let [page, card] = lines.next().unwrap();
    assert!(lines.next().is_none());
    [page.indexes.clone(), card.indexes.clone()]
}

#[test]
fn t_plan_25_patterns_that_share_a_list_declare_the_same_indexes() {
    let latest = ".filter(l=>l.text===\"a\").toSorted((a,b)=>a.rank-b.rank).slice(0,5)";
    let [alone, _] = shared_indexes(&shared_lines("key", "key", ""));
    assert_eq!(alone.len(), 1);
    // The lookup of the card compares another field than the one of the page,
    // or the same. Each lookup is the first one of its pattern.
    for (card, view) in [("text", ""), ("text", latest), ("key", latest)] {
        let [page, card] = shared_indexes(&shared_lines("key", card, view));
        assert_eq!(page, card);
        // The page's own index keeps its number, and a read that both have
        // needs one index.
        for (number, index) in &alone {
            assert_eq!(page.get(number), Some(index));
        }
        assert!(page.len() > alone.len());
        for index in page.values() {
            assert_eq!(page.values().filter(|other| *other == index).count(), 1);
        }
    }
}

#[test]
fn a_pattern_names_a_shared_index_by_its_new_number_in_nested_blocks() {
    use commonfabric_core_ir::plan::IndexDef;
    let mut req = shared_lines("key", "text", "");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "for (const line of s.lines.filter(l=>l.text===name)) line.rank += 1;",
        r#"if (name !== "") {
            for (const part of [name, "b"]) {
                switch (part) {
                    case "a": {
                        const found = s.lines.find(l=>l.text===part);
                        if (found) found.rank = 2;
                        break;
                    }
                    default: for (const line of s.lines.filter(l=>l.text===part)) line.rank += 1;
                }
            }
        }"#,
    );
    let (app, _) = linked(&req);
    let card = decode_hashed_executable(&app.links[0].plan_bytes)
        .unwrap()
        .0;
    let mut seeks = vec![];
    for function in &card.functions {
        function.body.operations(&mut |operation| {
            if let Operation::RowSeek {
                relation, index, ..
            } = operation
            {
                seeks.push((*relation, *index));
            }
        });
    }
    assert_eq!(seeks.len(), 2);
    for (relation, index) in seeks {
        let list = &card.relations[&relation];
        let IndexDef::Ordered { keys } = &list.indexes[&index] else {
            panic!()
        };
        let TypeDef::Row { fields } = &card.types[list.row_type.0 as usize] else {
            panic!()
        };
        assert_eq!((keys.len(), fields.len()), (3, 3));
        assert_ne!(index.0, 0, "the page's index has this number");
    }
}

#[test]
fn t_plan_25_equality_indexes() {
    let (compiled, plan) = accepted(&request(
        r#"import {pattern, type PatternState, type Default, type PerUser} from "@commonfabric/pattern-language";
        type Item = {at:number,key:string};
        export default pattern((s:PatternState<{items:Default<Item[],[]>, selected:PerUser<Default<string,"">>}>) => ({
            matches:s.items.filter(r=>r.key==="one"),
            thread:s.items.filter(r=>r.key===s.selected).toSorted((a,b)=>a.at-b.at),
            page:s.items.filter(r=>r.key===s.selected).toSorted((a,b)=>b.at-a.at).slice(0,50),
            lookup:s.items.filter(r=>42===r.at),
            titles:s.items.filter(r=>r.key==="one").map(r=>r.at),
            other:s.items.filter(r=>r.key!=="one"),
        }));"#,
    ));
    use commonfabric_core_ir::plan::*;
    let read = |name: &str| {
        let view = plan
            .interface
            .outputs
            .iter()
            .find(|(_, out)| out.name.current == name.into())
            .unwrap()
            .0;
        let id = plan.views[view].query;
        plan.interface.index_reads.get(&id)
    };
    let keys = |name: &str| {
        let r = read(name).unwrap();
        let IndexDef::Ordered { keys } = &plan.relations[&r.relation].indexes[&r.index] else {
            panic!()
        };
        keys
    };
    assert_eq!(plan.interface.index_reads.len(), 5);
    assert_eq!(read("titles"), read("matches"));
    assert!(read("other").is_none());
    assert!(compiled.diagnostics.iter().any(|d| d.rule == "VIEW-11"));
    assert_eq!(keys("thread").len(), 4);
    assert_eq!(keys("thread")[0], keys("page")[0]);
    assert_eq!(keys("thread")[0].direction, Direction::Ascending);
    assert_eq!(keys("thread")[1].direction, Direction::Ascending);
    assert_eq!(keys("page")[1].direction, Direction::Descending);
    assert_eq!(keys("lookup").len(), 2);
    assert_eq!(keys("lookup")[0], keys("thread")[1]);
    assert!(
        ["thread", "page"]
            .iter()
            .any(|n| read(n) == read("matches"))
    );
    let mut invalid = plan.clone();
    invalid
        .interface
        .index_reads
        .values_mut()
        .next()
        .unwrap()
        .index = SearchIndexId(0);
    assert!(verify_plan(&invalid).is_err());

    // A ceiling on the sort field can restrict visibility of the longer key.
    let (_, plan) = accepted(&request(
        r#"import {pattern,type PatternState,type Default,type MaxConfidentiality} from "@commonfabric/pattern-language";
        type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
        type Item={key:string,at:MaxConfidentiality<number,Team>};
        export default pattern((s:PatternState<{items:Default<Item[],[]>}>)=>({
            matches:s.items.filter(r=>r.key==="one"),
            page:s.items.filter(r=>r.key==="one").toSorted((a,b)=>a.at-b.at).slice(0,50),
        }));"#,
    ));
    assert_separate_equality_index(&plan);
}

#[test]
fn t_plan_25_mail_thread_uses_the_conversation_and_sent_time() {
    let (_, plan) = accepted(&request(include_str!("../../workloads/mail/main.ts")));
    for name in ["thread", "recent"] {
        let view = plan
            .interface
            .outputs
            .iter()
            .find(|(_, out)| out.name.current == name.into())
            .unwrap()
            .0;
        let id = plan.views[view].query;
        assert!(
            plan.interface.index_reads.contains_key(&id),
            "{name}: {:?}",
            plan.queries[&id]
        );
        let read = commonfabric_core_verify::row_lookup(&plan, id).unwrap();
        assert_eq!(read.filter.tests.len(), usize::from(name == "thread"));
        assert!(read.sort.is_some());
    }
}

/// The key of an index has a column for each test of a filter. A verifier that
/// knows filters of one test only refuses a declared read of the others.
#[test]
fn t_plan_101_a_filter_of_several_tests_has_one_key() {
    use commonfabric_core_ir::plan::IndexDef;
    let source = |filter: &str| {
        format!(
            r#"import {{pattern,UI,type PatternState,type Default}} from "@commonfabric/pattern-language";
            type Item={{room:string,rank:number,open:boolean,tag?:string,kind:"a"|"b"}};
            export default pattern((s:PatternState<{{items:Default<Item[],[]>,room:Default<string,"">,on:Default<boolean,true>}}>)=>({{
                [UI]:<div>{{s.items.{filter}.map((r)=><i>{{r.rank}}</i>)}}</div>
            }}));"#
        )
    };
    let keys = |filter: &str| {
        let (_, plan) = accepted(&request(&source(filter)));
        assert!(plan.interface.index_reads.is_empty(), "{filter}");
        let (relation, _) = plan
            .relations
            .iter()
            .find(|(_, r)| r.fields.len() == 5)
            .unwrap();
        let ordered = plan.relations[relation].indexes.values();
        let mut keys = ordered.filter_map(|index| match index {
            IndexDef::Ordered { keys } => Some(keys.len()),
            _ => None,
        });
        let first = keys.next();
        assert_eq!(keys.next(), None, "{filter}");
        first
    };
    // Each has the tested fields and the row's identity.
    for (filter, columns) in [
        ("filter((r)=>r.room===s.room)", 2),
        ("filter((r)=>r.open)", 2),
        ("filter((r)=>r.rank===0&&r.open)", 3),
        ("filter((r)=>r.rank===-0&&r.open)", 3),
        ("filter((r)=>r.rank===NaN&&r.open)", 3),
        ("filter((r)=>r.tag===undefined)", 2),
        ("filter((r)=>r.tag===s.room)", 2),
        ("filter((r)=>s.on&&r.room===s.room)", 2),
        ("filter((r)=>r.room===s.room&&!r.open)", 3),
        ("filter((r)=>r.room===s.room).filter((r)=>r.open)", 3),
        ("filter((r)=>r.room===s.room&&r.open&&r.kind==='a')", 4),
    ] {
        assert_eq!(keys(filter), Some(columns), "{filter}");
    }
    for filter in [
        "filter((r)=>r.room===s.room||r.open)",
        "filter((r)=>r.room!==s.room)",
        "filter((r)=>r.rank>1&&r.open)",
        "filter((r)=>r.tag!==undefined)",
        "filter((r)=>r.room===s.room&&r.room==='x')",
        "filter(()=>s.on)",
    ] {
        assert_eq!(keys(filter), None, "{filter}");
    }
}

#[test]
fn t_plan_25_caller_key() {
    let (_, plan) = accepted(&request(
        r#"import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
        export default pattern((s:PatternState<{rows:Default<{key:string,at:number}[],[]>}>)=>({
            rowsByKey:(params:{thread:string})=>s.rows.filter(r=>r.key===params.thread).toSorted((a,b)=>a.at-b.at).slice(0,5)
        }));"#,
    ));
    assert_eq!(plan.interface.index_reads.len(), 1, "{:?}", plan.queries);
}

#[test]
fn t_plan_25_a_separate_sort_label_requires_a_separate_index() {
    let (_, plan) = accepted(&request(
        r#"import {pattern,type PatternState,type Default,type Confidential} from "@commonfabric/pattern-language";
        type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
        type Item={key:string,at:Confidential<number,Team>};
        type State={items:Default<Item[],[]>};
        type Outputs={matches:Confidential<Item[],Team>,page:Confidential<Item[],Team>};
        export default pattern<State,Outputs>(s=>({
            matches:s.items.filter(r=>r.key==="one"),
            page:s.items.filter(r=>r.key==="one").toSorted((a,b)=>a.at-b.at).slice(0,50),
        }));"#,
    ));
    assert_separate_equality_index(&plan);
}

fn assert_separate_equality_index(plan: &ExecutablePlan) {
    use commonfabric_core_ir::plan::IndexDef;

    let reads = plan.interface.index_reads.values().collect::<Vec<_>>();
    assert_eq!(reads.len(), 2);
    assert_ne!(reads[0].index, reads[1].index);
    assert_eq!(reads[0].relation, reads[1].relation);
    let indexes = &plan.relations[&reads[0].relation].indexes;
    assert_eq!(indexes.len(), 2);
    let mut lengths = [reads[0], reads[1]].map(|read| {
        let IndexDef::Ordered { keys } = &indexes[&read.index] else {
            panic!("expected an ordered index")
        };
        keys.len()
    });
    lengths.sort();
    assert_eq!(lengths, [2, 4]);
}

#[test]
fn filter_on_state_field_without_row_parameter_is_not_an_equality_index() {
    use commonfabric_core_ir::plan::TypeDef;

    let (_, plan) = accepted(&request(
        r#"import {pattern,type PatternState,type Default,type PerSpace,type Principal,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
        type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
        type Row={runId:string,step:string};
        type State={owner:Principal,receipts:PerSpace<Private<Default<Row[],[]>>>};
        export default pattern((s:PatternState<State>,{viewer})=>{
            const n=s.receipts.length;
            return {
                count:n,
                spaceActReceipts:s.receipts.filter(()=>viewer===s.owner).map(row=>({runId:row.runId,step:row.step})),
            };
        });"#,
    ));
    let view = plan
        .views
        .values()
        .find(|view| {
            matches!(
                &plan.types[view.row_type.0 as usize],
                TypeDef::Row { fields } if fields.values().any(|f| matches!(&plan.types[f.ty.0 as usize], TypeDef::Array { .. }))
            )
        })
        .expect("expected spaceActReceipts singleton array export");
    let TypeDef::Row { fields } = &plan.types[view.row_type.0 as usize] else {
        panic!("expected row type");
    };
    assert_eq!(fields.len(), 1);
    assert!(plan.interface.index_reads.is_empty());
}

// T-LANG-27
#[test]
fn keyed_handlers_and_first_rows_use_declared_keys() {
    use commonfabric_core_ir::plan::{IndexDef, Operator};
    let (_, plan) = accepted(&request(include_str!("../../workloads/mail/main.ts")));
    let mut blocks = plan
        .handlers
        .values()
        .map(|h| &plan.functions[h.function.0 as usize].body)
        .collect::<Vec<_>>();
    let mut seeks = 0;
    while let Some(block) = blocks.pop() {
        for instruction in &block.instructions {
            match &instruction.operation {
                Operation::RowSeek {
                    relation,
                    index,
                    first,
                    values,
                } => {
                    assert!(*first);
                    assert_eq!(values.len(), 1);
                    assert!(
                        matches!(&plan.relations[relation].indexes[index],IndexDef::Ordered{keys} if keys.len()==3)
                    );
                    seeks += 1;
                }
                Operation::Block { arm } => blocks.push(&arm.body),
                Operation::Loop { body, .. } => blocks.push(body),
                Operation::If { yes, no, .. } => blocks.extend([&yes.body, &no.body]),
                _ => {}
            }
        }
    }
    assert_eq!(seeks, 1);
    let grouped = plan
        .queries
        .values()
        .find(|q| {
            q.nodes
                .iter()
                .any(|n| matches!(n.operator, Operator::FirstRows { .. }))
        })
        .unwrap();
    assert!(grouped.nodes.iter().all(|n| !matches!(
        n.operator,
        Operator::Apply { .. } | Operator::ApplyWithArguments { .. }
    )));
    assert!(plan.relations.values().any(|r| {
        r.indexes
            .values()
            .filter(|i| matches!(i, IndexDef::Ordered { .. }))
            .count()
            >= 4
    }));
}

#[test]
fn t_lang_27_distinct_and_unwindowed_first_rows_are_indexed() {
    use commonfabric_core_ir::plan::Operator;
    let source = r#"
import {pattern,type PatternState,type PerSpace,type Default} from '@commonfabric/pattern-language';
interface Message { conversation:string; sentAt:number }
interface State { messages:PerSpace<Default<Message[],[]>> }
const newest=(a:Message,b:Message)=>b.sentAt-a.sentAt;
export default pattern((s:PatternState<State>)=>{
    const {messages}=s;
    const conversations=[...new Set(messages.map(m=>m.conversation))];
    return {
        conversations,
        first: conversations.map(c=>messages.filter(m=>m.conversation===c).toSorted(newest)[0]),
        threads: conversations.map(c=>messages.filter(m=>m.conversation===c).toSorted(newest)[0]).toSorted(newest).slice(0,50)
    };
});
"#;
    let (_, plan) = accepted(&request(source));
    let mut groups = 0;
    for (&id, query) in &plan.queries {
        assert!(!query.nodes.iter().any(|n| matches!(
            n.operator,
            Operator::Apply { .. } | Operator::ApplyWithArguments { .. }
        )));
        if query
            .nodes
            .iter()
            .any(|n| matches!(n.operator, Operator::FirstRows { .. }))
        {
            assert!(plan.interface.index_reads.contains_key(&id));
            groups += 1;
        }
    }
    assert_eq!(groups, 3);
}

#[test]
fn a_lookup_reads_its_key_once_before_it_runs() {
    use commonfabric_core_ir::plan::Operation;
    let source = r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
interface State { items:Default<{a:number,b:number}[],[]>; wanted:Default<number,0> }
const count=handler<{ row:{a:number,b:number} },State>((e,s)=>s.items.filter(r=>r.a===0 && KEY).length);
export default pattern((s:PatternState<State>)=>({count:count(s)}));
"#;
    for (key, seeks) in [
        ("r.b===s.wanted", true),
        ("r.b===e.row.b", true),
        // These would read the row, or do work, for each row that is tested.
        ("r.b===r.a", false),
        ("r.b===e.row.b+1", false),
        ("r.b===s.items.length", false),
        ("r.b!==s.wanted", false),
    ] {
        let (_, plan) = accepted(&request(&source.replace("KEY", key)));
        let handler = plan.handlers.values().next().unwrap().function;
        let body = &plan.functions[handler.0 as usize].body.instructions;
        let at = |wanted: fn(&Operation) -> bool| body.iter().position(|i| wanted(&i.operation));
        let seek = at(|o| matches!(o, Operation::RowSeek { .. }));
        assert_eq!(seek.is_some(), seeks, "{key}");
        let read = at(|o| matches!(o, Operation::RowGet { .. } | Operation::RecordGet { .. }));
        assert!(!seeks || read < seek, "{key}");
    }
}

#[test]
fn a_lookup_that_reads_every_row_gets_a_notice() {
    let source = r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item { name:string; count:number; done:boolean; kind:"a"|"b"|"c"; next?:Item; closed?:string|null; mark?:"a"|"b"|null; near:Item|null; size:number|"none"|null }
interface Other { first:"a"; same:"b"|"a" }
interface State { items:Default<Item[],[]>; names:Default<string[],[]> }
interface Event { name:string; maybe?:string; closed:string|null; row:Item; other?:Item; kinds:Other }
const WANTED='x', FIRST='a';
const byName=(rows:Item[],name:string)=>rows.find((r)=>r.name===name);
const busy=(rows:Item[])=>rows.some((r)=>!r.done);
const isOpen=(r:Item)=>!r.done;
function isNamed(r:Item) { return r.name==='x'; }
const outer=(rows:Item[],name:string)=>{ const same=rows; return same.find((r)=>r.name===name); };
const late=(rows:Item[],name:string)=>{ const wanted=name.trim(); return rows.find((r)=>r.name===wanted); };
const run=handler<Event,State>((e,s)=>{ const closed=e.closed, found=CALL; if (!found) throw new Error("None"); });
export default pattern((s:PatternState<State>)=>({run:run(s)}));
"#;
    let tests = "An index serves only fields compared by `===` with a value from outside the row.";
    let others = "Give those tests a `filter` of their own";
    let constant = "Assign the value that a field is compared with to a `const`";
    let missing = "compare it with `undefined` before the call";
    let absent = "An index does not find the rows that have no value in a field.";
    let form = "An index serves only a test written as one expression over the row";
    let copy = "A variable or a parameter holds a copy of the rows.";
    let own_type = "An index serves only values of the field's own type.";
    for (call, reason) in [
        ("s.items.find((r)=>r.name===e.name)", None),
        ("s.items.some((r)=>r.next===e.row)", None),
        ("s.items.find((r)=>r===e.row)", None),
        ("s.items.some((r)=>r===e.row)", None),
        ("s.items.filter((r)=>r===e.row)", Some(tests)),
        ("s.names.filter((n)=>n===e.name)", None),
        (
            "s.items.toSorted((a,b)=>a.count-b.count).find((r)=>r.done)",
            None,
        ),
        ("s.items.find((r)=>r.name===(e.name))", None),
        ("s.items.find((r)=>r.name===(e.name as string))", None),
        ("s.items.find((r)=>r===(e.row))", None),
        ("s.items.find((r)=>r.count===(1))", None),
        ("s.items.find((r)=>r.name===WANTED)", None),
        ("s.items.find((r)=>r.kind===FIRST)", None),
        ("s.items.find((r)=>r.kind===e.kinds.first)", None),
        ("s.items.find((r)=>r.kind===e.kinds.same)", None),
        ("byName(s.items,e.name)", None),
        ("byName(s.items,'x')", None),
        ("s.items.filter((r)=>r.done)", Some(tests)),
        ("s.items.filter((r)=>r.name===r.kind)", Some(tests)),
        ("s.items.filter((r)=>r.name===r.kind.trim())", Some(tests)),
        ("s.items.filter((r)=>r.name.trim()===e.name)", Some(tests)),
        ("s.items.find((r)=>r.next===undefined)", Some(absent)),
        ("s.items.find((r,i)=>r.name===e.name)", Some(form)),
        (
            "s.items.find((r)=>{ const n=r.name; return n===e.name; })",
            Some(form),
        ),
        ("busy(s.items)", Some(tests)),
        ("s.items.find(isOpen)", Some(form)),
        ("s.items.find(isNamed)", Some(form)),
        ("late(s.items,e.name)", Some(copy)),
        ("outer(s.items,e.name)", Some(copy)),
        ("s.items.some((r)=>r.count>e.row.count)", Some(tests)),
        ("s.items.find((r)=>r.name===e.name||r.done)", Some(tests)),
        ("s.items.find((r)=>r.name===e.name&&!r.done)", Some(others)),
        ("s.items.find((r)=>r.name===e.name.trim())", Some(constant)),
        ("s.items.find((r)=>r.name===e.maybe)", Some(missing)),
        ("s.items.find((r)=>r===e.other)", Some(missing)),
        (
            "closed===null ? undefined : s.items.find((r)=>r.name===closed)",
            None,
        ),
        // A callback does not narrow a field that is checked outside it.
        (
            "e.closed===null ? undefined : s.items.find((r)=>r.name===e.closed)",
            Some(own_type),
        ),
        ("s.items.find((r)=>r.name===e.closed)", Some(own_type)),
        ("s.items.find((r)=>r.closed===e.name)", None),
        ("s.items.find((r)=>r.closed===e.closed)", None),
        ("s.items.find((r)=>r.closed===null)", None),
        ("s.items.find((r)=>null===r.closed)", None),
        ("s.items.find((r)=>r.closed==='x')", None),
        ("s.items.find((r)=>r.name===e.name&&r.closed===null)", None),
        ("s.items.find((r)=>r.mark==='a')", None),
        ("s.items.find((r)=>r.mark===e.kinds.first)", None),
        ("s.items.find((r)=>r.mark===null)", None),
        ("s.items.find((r)=>r.near===e.row)", None),
        ("s.items.find((r)=>r.near===null)", None),
        ("s.items.find((r)=>r.size===null)", Some(tests)),
        ("s.items.find((r)=>r.closed===undefined)", Some(absent)),
        ("s.items.find((r)=>r.closed===e.maybe)", Some(missing)),
        ("s.items.find((r)=>r.kind===e.name)", Some(own_type)),
        ("s.items.find((r)=>r.name===e.kinds.same)", Some(own_type)),
        ("s.items.find((r)=>r.name===(e.maybe??''))", Some(constant)),
    ] {
        let response = compile_in_process(&request(&source.replace("CALL", call)));
        let CompileResponse::Analyzed { diagnostics, .. } = response else {
            panic!("{call}: {response:?}");
        };
        let found: Vec<_> = diagnostics
            .iter()
            .map(|d| (&*d.rule, &*d.message))
            .collect();
        match reason {
            None => assert!(found.is_empty(), "{call}: {found:?}"),
            Some(reason) => {
                let [("LANG-126", message)] = found[..] else {
                    panic!("{call}: {found:?}");
                };
                assert!(message.contains("reads every row"), "{call}: {message}");
                assert!(message.contains(reason), "{call}: {message}");
                assert_eq!(diagnostics[0].severity, Severity::Notice);
            }
        }
    }
}

#[test]
fn a_lookup_does_not_drop_a_default_of_its_parameter() {
    let source = r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item { name:string; note?:string }
interface State { items:Default<Item[],[]>; found:Default<number,0> }
const run=handler<void,State>((_,s)=>{ s.found=s.items.filter(({PARAM})=>note==='x').length; });
export default pattern((s:PatternState<State>)=>({run:run(s)}));
"#;
    let compile = |param| compile_in_process(&request(&source.replace("PARAM", param)));
    let response = compile("note");
    assert!(
        matches!(&response, CompileResponse::Analyzed { diagnostics, .. } if diagnostics.is_empty()),
        "{response:?}"
    );
    // An index on the field would not find the rows that lack it.
    let response = compile("note='x'");
    assert!(
        matches!(&response, CompileResponse::Analyzed { executable: Some(_), diagnostics, .. }
            if diagnostics.len() == 1 && diagnostics[0].message.contains("reads every row")),
        "{response:?}"
    );
}

#[test]
fn repeated_equality_columns_keep_the_full_predicate() {
    let source = r#"
import {handler,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
interface State { items:Default<{a:number}[],[]> }
const count=handler<void,State>((_,s)=>s.items.filter(r=>r.a===0 && r.a===1).length);
export default pattern((s:PatternState<State>)=>({count:count(s)}));
"#;
    let (_, plan) = accepted(&request(source));
    assert!(plan.relations.values().all(|r| r.indexes.is_empty()));
}

const LINKS: &str = r#"
import {handler,pattern,type PatternState,UI,TITLE,open,type Default} from '@commonfabric/pattern-language';
type Room={title:string};
type State={rooms:Default<Room[],[]>;title:string;bookmark:string};
const add=handler<void,State>((_,s)=>{
 s.rooms.push({title:s.title});
 const room=s.rooms.at(-1);
 if(room===undefined)throw new Error("Room absent");
 return open(room);
});
export const Rooms=pattern((s:PatternState<State>)=>({
 add:add(s),[TITLE]:s.title,
 [UI]:<div><button onClick={add(s)}>Add</button>{s.rooms.map(room=><a href={room}>{room.title}</a>)}<a href={s.bookmark}>Bookmark</a></div>
}));
"#;

#[test]
fn t_lang_31_links_opened_and_title() {
    use commonfabric_core_ir::plan::{OutputKind, SinkClass};
    let (_, plan) = accepted(&request(LINKS));
    for sink in [
        SinkClass::InsideLink,
        SinkClass::OutsideLink,
        SinkClass::Title,
    ] {
        assert_eq!(
            plan.templates
                .values()
                .flat_map(|t| t.holes.values())
                .filter(|h| h.sink == sink)
                .count(),
            1
        );
    }
    assert!(
        plan.interface
            .outputs
            .values()
            .any(|o| o.kind() == OutputKind::Title)
    );
    let block = LINKS.replace("return open(room);", "{ return open(room); }");
    assert_ne!(block, LINKS);
    for plan in [&plan, &accepted(&request(&block)).1] {
        let verb = plan.interface.verbs.values().next().unwrap();
        assert!(plan.interface.opened_handlers.contains(&verb.handler));
    }
    let mut changed = plan.clone();
    let inside = changed
        .templates
        .values_mut()
        .flat_map(|t| t.holes.values_mut())
        .find(|h| h.sink == SinkClass::InsideLink)
        .unwrap();
    inside.sink = SinkClass::OutsideLink;
    assert!(verify_plan(&changed).is_err());
    let mut changed = plan.clone();
    let outside = changed
        .templates
        .values_mut()
        .flat_map(|t| t.holes.values_mut())
        .find(|h| h.sink == SinkClass::OutsideLink)
        .unwrap();
    outside.sink = SinkClass::InsideLink;
    assert!(verify_plan(&changed).is_err());
    for (from, to) in [
        ("<a href=", "<a target='_blank' href="),
        ("<a href=", "<a rel='noopener' href="),
        ("<a href=", "<a ping='x' href="),
        ("<a href=", "<a download href="),
        ("href={room}", "href={1}"),
        ("href={room}", "href={add(s)}"),
        ("href={room}", "href={Rooms}"),
        ("href={room}", "href={{title:'plain'}}"),
        ("return open(room)", "return open({title:'plain'})"),
        ("return open(room)", "const target=open(room);return target"),
        ("[TITLE]:s.title", "[TITLE]:open(s.rooms.at(0))"),
        ("<button ", "<form action='x'/><button "),
        ("s.bookmark}", "open(s.bookmark)}"),
        ("return open(room)", "return open(s.title)"),
        ("return open(room)", "open(room)"),
        ("[TITLE]:s.title", "[TITLE]:1"),
        ("type State={", "type State={[TITLE]:string;"),
    ] {
        assert!(
            matches!(
                compile_in_process(&request(&LINKS.replace(from, to))),
                CompileResponse::Rejected(_)
            ),
            "{to}"
        );
    }
}

#[test]
fn static_lists_mount_a_stable_child_at_each_position() {
    let mut req = request(
        r#"
import {UI,pattern,type PatternState} from '@commonfabric/pattern-language';
export const Leaf=pattern((s:PatternState<{text:string}>)=>({[UI]:<span>{s.text}</span>}));
export const App=pattern((s:PatternState<{}>)=>({
    [UI]:<div>{["Steps","Topics","PRs","Steps"].map(t=><Leaf text={t}/>)}</div>
}));
export default App;
"#,
    );
    let (before, plan) = linked(&req);
    assert_eq!(plan.sub_plans.len(), 4);
    let ids = plan
        .sub_plans
        .values()
        .map(|s| s.site)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
    req.lock = Some(before.updated_lock);
    req.lock_mode = LockMode::Check;
    let text = req.modules.get_mut("main.tsx").unwrap();
    *text = text.replace("Topics", "Updates");
    assert_eq!(plan.sub_plans, linked(&req).1.sub_plans);
    req.lock = None;
    req.lock_mode = LockMode::Init;
    let text = req.modules.get_mut("main.tsx").unwrap();
    *text = text.replace(
        "<Leaf text={t}/>",
        "<div>{[1,2].map(i=><Leaf text={t}/>)}</div>",
    );
    assert_eq!(linked(&req).1.sub_plans.len(), 8);
}

#[test]
fn reading_a_mapped_child_title_shares_its_mount() {
    let req = request(
        r#"
import {UI,TITLE,pattern,type PatternState} from '@commonfabric/pattern-language';
export const Child=pattern((s:PatternState<{name:string}>)=>({
    [TITLE]:s.name,[UI]:<span>{s.name}</span>
}));
export const App=pattern((s:PatternState<{name:string}>)=>({
    [UI]:<div>{[1,2].map(i=>{
        const child=Child({name:s.name});
        return <div title={child[TITLE]}>{child[UI]}</div>;
    })}</div>
}));
export default App;
"#,
    );
    assert_eq!(linked(&req).1.sub_plans.len(), 2);
}

#[test]
fn t_lang_31_child_title() {
    let response = parity(&request(
        r#"
import {pattern, UI, TITLE, type PatternState} from "@commonfabric/pattern-language";
const Child=pattern((s:PatternState<{name:string}>)=>({[TITLE]:s.name,[UI]:<div>{s.name}</div>}));
export const Parent=pattern((s:PatternState<{name:string}>)=>{
 const child=Child({name:s.name});
 return {[TITLE]:child[TITLE],[UI]:<div>{child[UI]}</div>};
});
"#,
    ));
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    assert!(
        plan.interface
            .outputs
            .values()
            .any(|output| output.kind() == commonfabric_core_ir::plan::OutputKind::Title)
    );
}

#[test]
fn diagnostic_locates_in_place_array_calls_inside_a_view() {
    for (method, args, hint) in [
        ("sort", "", ".toSorted()"),
        ("reverse", "", ".toReversed()"),
        ("splice", "0, 1", ".toSpliced()"),
        ("push", "4", "[...items, value]"),
    ] {
        let src = format!(
            r#"import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{{}}>) => ({{
  [UI]: <div>{{[1, 2].map(i => {{
    [i, 3]
      .{method}({args});
    return <span>{{i}}</span>;
  }})}}</div>
}}));"#
        );
        let d = refused(&request(&src), "EFFECT-21");
        assert_eq!((d.line, d.column), (5, 7));
        assert!(d.message.contains(&format!(".{method}()")));
        assert!(d.message.contains(hint));
        assert!(d.message.contains("derived expressions"));
        assert!(d.message.contains("handler"));
    }
}

#[test]
fn diagnostic_locates_a_verb_in_a_parenthesized_arrow() {
    let src = r#"import {pattern, type PatternState, type Verb} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{send: Verb<number>}>) => {
  const items = [1, 2].map(((i: number) => {
    s.send(i);
    return i;
  }));
  return {items};
});"#;
    for src in [src, &src.replace("i: number", "i")] {
        let d = refused(&request(src), "EFFECT-21");
        assert_eq!((d.line, d.column), (4, 5));
        assert!(d.message.contains("invoke a verb"));
    }
}

#[test]
fn diagnostic_says_why_a_mutable_array_rejects_narrower_elements() {
    let source = |parameter: &str, target: &str| {
        format!(
            r#"import {{pattern, type PatternState}} from '@commonfabric/pattern-language';
function first(xs: {target}): string {{ return xs.at(0) ?? ""; }}
function run(ns: {parameter}): string {{
  const labels = ns.map((n) => (n > 1 ? "keep" : "drop"));
  return first(labels);
}}
export const App = pattern((s: PatternState<{{}}>) => ({{label: run([1])}}));"#
        )
    };
    accepted(&request(&source("number[]", "readonly string[]")));
    let d = refused(&request(&source("number[]", "string[]")), "Type error");
    assert_eq!((d.line, d.column), (5, 16));
    assert!(d.message.contains("Enum") && d.message.contains("String"));
    assert!(d.message.contains("declare the target `readonly`"));

    let copied = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
function run(xs: readonly string[]): string[] { return xs; }
export const App = pattern((s: PatternState<{}>) => ({label: run(["a"])}));"#;
    let d = refused(&request(copied), "Type error");
    assert!(d.message.contains("`.slice()`"));
    accepted(&request(&copied.replace("return xs", "return xs.slice()")));
}

#[test]
fn diagnostic_locates_a_mutator_in_a_function_expression() {
    let src = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{}>) => {
  const items = [1, 2].map(function (i: number) {
    [i, 3]
      .reverse();
    return i;
  });
  return {items};
});"#;
    for src in [src, &src.replace("i: number", "i")] {
        let d = refused(&request(src), "EFFECT-21");
        assert_eq!((d.line, d.column), (5, 7));
        assert!(d.message.contains(".reverse()"));
    }
}

#[test]
fn diagnostic_locates_a_missing_keyed_list_parameter() {
    let src = r#"import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
type Item = {id: string};
export const App = pattern((s: PatternState<{items: Item[]}>) => ({
  [UI]: <div>{s.items.map(
    () => <span>item</span>
  )}</div>
}));"#;
    let d = refused(&request(src), "PLAN-61");
    assert_eq!((d.line, d.column), (5, 5), "{d:?}");
    assert!(d.message.contains("use one item parameter"));
}

#[test]
fn diagnostic_locates_a_keyed_query_over_literal_items() {
    for source in ["items", "[1, 2]"] {
        let src = format!(
            r#"import {{pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{{}}>) => {{
  const items = [1, 2];
  return {{[UI]: <div>{{
    {source}.filter(i => i > 0).map(i => <span>{{i}}</span>)
  }}</div>}};
}});"#
        );
        let d = refused(&request(&src), "PLAN-61");
        assert_eq!((d.line, d.column), (5, 5));
        assert!(d.message.contains("row identity"));
        assert!(d.message.contains("stored collection"));
        assert!(!d.message.contains("spread"));
        accepted(&request(&src.replace(".filter(i => i > 0)", "")));
    }
}

#[test]
fn diagnostic_names_incompatible_array_types_at_the_argument() {
    let src = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{}>) => {
  const items = [{id: "1"}];
  const more = [{id: "2", title: "two"}];
  const combined = items.concat(
    more
  );
  return {count: combined.length};
});"#;
    let d = refused(&request(src), "PLAN-61");
    assert_eq!((d.line, d.column), (6, 5));
    assert!(d.message.contains("{ id: string, title: string }[]"));
    assert!(d.message.contains("{ id: string }[]"));
    assert!(!d.message.contains("TypeId("));
    assert!(!d.message.contains("Array { element:"));
}

#[test]
fn diagnostic_locates_a_stored_collection_mutator_in_a_chain() {
    let src = r#"import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
type Item = {id: string};
export const App = pattern((s: PatternState<{items: Item[]}>) => ({
  [UI]: <div>{s.items
    .reverse()
    .map(item => <span>{item.id}</span>)}</div>
}));"#;
    let d = refused(&request(src), "EFFECT-21");
    assert_eq!((d.line, d.column), (5, 5));
    assert!(d.message.contains(".reverse()") && d.message.contains(".toReversed()"));
}

#[test]
fn a_refused_style_is_reported_wherever_constants_decide_it() {
    let request = |constants: &str, body: &str| {
        let mut request = request(&format!(
            r##"import {{pattern, type Default, type PatternState, UI}} from '@commonfabric/pattern-language';
import {{imported, helper}} from './styles.ts';
type State = {{wide: Default<string, "1px">; on: Default<boolean, false>; rows: Default<{{name: string}}[], []>}};
{constants}
export const App = pattern((s: PatternState<State>) => {{
  return {{
    used: imported.length + helper(true).length,
    [UI]: {body}
  }};
}});"##
        ));
        request.modules.insert(
            "styles.ts".into(),
            r##"export const imported = "float: left";
export const helper = (on: boolean): string => on ? "color: red" : "float: left";"##
                .into(),
        );
        request
    };
    // Each case gives the expression that the diagnostic points at.
    for (constants, body, at) in [
        ("const css = 'float: left';", "<p style={css}>a</p>", "css}"),
        (
            "const css: string = 'float: left';",
            "<p style={css}>a</p>",
            "css}",
        ),
        ("", "<p style={imported}>a</p>", "imported}"),
        ("", "<p style={helper(s.on)}>a</p>", "helper("),
        (
            "const css = 'float: left';",
            "<p style={`width: ${s.wide}; ${css}`}>a</p>",
            "`width",
        ),
        (
            "const side = 'left';",
            "<p style={`width: ${s.wide}; float: ${side}`}>a</p>",
            "`width",
        ),
        (
            "const a = 'color: red'; const b = 'float: left'; const css = (on: boolean): string => on ? a : b;",
            "<p style={css(s.on)}>a</p>",
            "css(",
        ),
        (
            "const a = 'color: red'; const b = 'float: left';",
            "<p style={`${s.on ? a : b}; width: ${s.wide}`}>a</p>",
            "`${",
        ),
        (
            "const css = 'float: left';",
            "<ul>{s.rows.map((row) => <li style={css}>{row.name}</li>)}</ul>",
            "css}",
        ),
        // A helper can return before its end.
        (
            "const css = (on: boolean): string => { if (on) return 'float: left'; return 'color: red'; };",
            "<p style={css(s.on)}>a</p>",
            "css(",
        ),
        (
            "const base = 'width: 1px; '; const css = (w: string): string => { if (w === 'a') return base; \
             if (w === 'b') return base + 'color: red'; return base + 'float: left'; };",
            "<p style={css(s.wide)}>a</p>",
            "css(",
        ),
        // A helper can return a style object, or a record that holds one.
        (
            "const card = () => ({color: 'red', float: 'left'});",
            "<p style={card()}>a</p>",
            "card()",
        ),
        (
            "const card = () => ({color: 'red', float: 'left'});",
            "<div>{s.on ? <p style={card()}>a</p> : <p>b</p>}</div>",
            "card()",
        ),
        (
            "const css = (on: boolean) => ({card: {width: on ? '1px' : '2px', float: 'left'}});",
            "<p style={css(s.on).card}>a</p>",
            "css(",
        ),
    ] {
        let source = request(constants, body);
        let d = refused(&source, "PLAN-61");
        let column = 11 + body.find(at).unwrap();
        assert_eq!((d.line, d.column), (8, column), "{body}: {d:?}");
        assert!(
            d.message.contains("`float: left`") || d.message.contains("`float:left`"),
            "{body}: {d:?}"
        );
    }
    let d = refused(
        &request(
            "const side = 'left';",
            "<p style={{width: s.wide, float: side}}>a</p>",
        ),
        "PLAN-61",
    );
    assert!(d.message.contains("`float:left`"), "{d:?}");

    // The renderer writes a small number with an exponent, which CSS here refuses.
    let d = refused(
        &request(
            "const faint = 0.0000001;",
            "<p style={`width: ${s.wide}; opacity: ${faint}`}>a</p>",
        ),
        "PLAN-61",
    );
    assert!(d.message.contains("`opacity: 1e-7`"), "{d:?}");

    // A declaration with a part that is not known yet is checked when it renders.
    for (constants, body) in [
        ("const css = 'color: red';", "<p style={css}>a</p>"),
        ("", "<p style={s.wide}>a</p>"),
        ("", "<p style={`float: ${s.wide}`}>a</p>"),
        (
            "const side = 'left';",
            "<p style={`${s.wide}: ${side}`}>a</p>",
        ),
        (
            "const css = 'color: red';",
            "<p style={`${s.on ? css : s.wide}; ${css}`}>a</p>",
        ),
        // A condition leaves out a value that its branch cannot hold.
        (
            "const css = (w: string): string => w ? `width: ${w}` : '';",
            "<p style={css('')}>a</p>",
        ),
        (
            "const css = (t: string): string => t === 'none' ? '' : `background: ${t}`;",
            "<p style={css('none')}>a</p>",
        ),
        (
            "const css = (t: string): string => { if (t === 'none') return ''; return `background: ${t}`; };",
            "<p style={css('none')}>a</p>",
        ),
        (
            "const css = (t: string): string => ['none', 'other'].includes(t) ? '' : `background: ${t}`;",
            "<p style={css('none')}>a</p>",
        ),
        (
            "const accent = '';",
            "<p style={{background: accent || 'transparent'}}>a</p>",
        ),
        (
            "const css = (w: string): string => w ? `width: ${w}` : '';",
            "<p style={css(s.on ? '' : '1px')}>a</p>",
        ),
        (
            "const css = (on: boolean): string => `width: ${on ? '' : '1px'}`;",
            "<p style={s.on ? '' : css(s.on)}>a</p>",
        ),
        (
            "const hex = (c: string): string => c === 'none' ? '' : 'f00'; \
             const css = (c: string): string => c === 'none' ? '' : `background: #${hex(c)}`;",
            "<p style={css(s.wide)}>a</p>",
        ),
        (
            "const css = (c: string): string => c === 'none' ? '' : c;",
            "<p style={css(s.on ? 'none' : 'color: red')}>a</p>",
        ),
        (
            "const css = (w: string, compact: boolean): string => { let show = w !== ''; \
             if (compact) show = false; return show ? `width: ${w}` : ''; };",
            "<p style={css('', s.on)}>a</p>",
        ),
        (
            "const css = (): string => { const m = new Map<string, string>(); m.set('s', '1px'); \
             return `width: ${m.get('s') ?? ''}`; };",
            "<p style={css()}>a</p>",
        ),
        (
            "const css = (hex: string): string => /^[0-9a-f]{6}$/.test(hex) ? `background: #${hex}` : '';",
            "<p style={css('')}>a</p>",
        ),
        (
            "const css = (t: string): string => ['left', 'other'].includes(t) ? '' : `float: ${t}`.trim();",
            "<p style={css('left')}>a</p>",
        ),
        // The condition can be outside the style.
        (
            "const accent: string = '';",
            "<div>{accent ? <p style={`color: ${accent}`}>a</p> : <p>b</p>}</div>",
        ),
        (
            "const accent: string = '';",
            "<div>{accent ? <p style={`background: #${accent}`}>a</p> : <p>b</p>}</div>",
        ),
        (
            "const accent: string = '';",
            "<div>{accent ? <p style={'background: #' + accent}>a</p> : <p>b</p>}</div>",
        ),
        (
            "const width = (z: string): string => z === 'none' ? '' : '1px';",
            "<div>{s.wide !== 'none' ? <p style={`width: ${width(s.wide)}`}>a</p> : <p>b</p>}</div>",
        ),
        (
            "const width = (z: string): string => z === 'none' ? '' : '1px';",
            "<ul>{s.rows.filter((row) => row.name !== 'none').map((row) => \
             <li style={{width: width(row.name)}}>{row.name}</li>)}</ul>",
        ),
        // `cf test` reports a declaration that several parts and a condition decide.
        (
            "const css = (on: boolean) => ({color: 'red', float: on ? 'left' : 'none'});",
            "<p style={css(s.on)}>a</p>",
        ),
    ] {
        accepted(&request(constants, body));
    }
}

#[test]
fn a_style_takes_the_branch_that_a_constant_selects() {
    let request = |helper: &str, argument: &str| {
        request(&format!(
            r##"import {{pattern, type Default, type PatternState, UI}} from '@commonfabric/pattern-language';
type Kind = {{type: 'plain'}} | {{type: 'marked'; mark: string}};
type State = {{kind: Kind; word: Default<string, ''>}};
const css = {helper};
export const App = pattern((s: PatternState<State>) => ({{
  [UI]: <p style={{css({argument})}}>{{s.word}}{{s.kind.type}}</p>
}}));"##
        ))
    };
    // Each helper with an argument that selects the refused declaration, and
    // one that does not.
    for (helper, refuses, accepts) in [
        (
            "(n: number): string => n === 1 ? 'float: left' : ''",
            "1",
            "2",
        ),
        (
            "(n: number): string => n !== 1 ? 'float: left' : ''",
            "2",
            "1",
        ),
        (
            "(n: number): string => n < 1 ? 'float: left' : ''",
            "0",
            "1",
        ),
        (
            "(n: number): string => n <= 1 ? 'float: left' : ''",
            "1",
            "2",
        ),
        (
            "(n: number): string => n > 1 ? 'float: left' : ''",
            "2",
            "1",
        ),
        (
            "(n: number): string => n >= 1 ? 'float: left' : ''",
            "1",
            "0",
        ),
        (
            "(on: boolean): string => !on ? 'float: left' : ''",
            "false",
            "true",
        ),
        (
            "(on: boolean): string => { const w = on ? 'color: red' : undefined; return w === undefined ? 'float: left' : w; }",
            "false",
            "true",
        ),
        (
            "(on: boolean): string => { const w = on ? 'color: red' : undefined; return w ?? 'float: left'; }",
            "false",
            "true",
        ),
        // Nothing runs after a throw.
        (
            "(on: boolean): string => { if (on) throw new Error('on'); return 'float: left'; }",
            "false",
            "true",
        ),
    ] {
        let d = refused(&request(helper, refuses), "PLAN-61");
        assert!(d.message.contains("`float: left`"), "{helper}: {d:?}");
        accepted(&request(helper, accepts));
    }

    // Constants do not decide these. The style is checked when it renders.
    for (helper, argument) in [
        (
            "(w: string): string => { for (const c of w.split('')) { if (c === 'a') return 'float: left'; } return ''; }",
            "'b'",
        ),
        (
            "(kind: Kind): string => { switch (kind.type) { case 'plain': return ''; case 'marked': return `float: ${kind.mark}`; } }",
            "s.kind",
        ),
        (
            "(w: string): string => ({small: '', large: `width: ${w}`}).large",
            "s.word",
        ),
    ] {
        accepted(&request(helper, argument));
    }
}

#[test]
fn an_optional_field_takes_one_case_of_its_union() {
    for value in [
        "1.5",
        "chosen ? 1.5 : 'few'",
        "count(chosen)",
        "chosen ? 'few' : count(chosen)",
        "color(chosen)",
        "chosen ? 1.5 : color(chosen)",
        "chosen ? color(chosen) : undefined",
    ] {
        accepted(&request(&format!(
            r#"import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
type State = {{out?: number | string}};
const count = (chosen: boolean): number | undefined => chosen ? 2 : undefined;
const color = (chosen: boolean): 'red' | 'blue' => chosen ? 'red' : 'blue';
const load = handler<{{text: string}}, State>(({{text}}, s) => {{
  const chosen = text === 'a';
  s.out = {value};
}});
export const App = pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"#
        )));
    }
}

#[test]
fn a_guard_in_a_conditional_gives_a_text_or_a_number() {
    let (_, plan) = accepted(&request(
        r#"import {isUnavailable, pattern, type PatternState, UI} from '@commonfabric/pattern-language';
const total = (prices: number[]): number => {
  if (prices.length === 0) throw new Error('empty');
  return prices.reduce((sum, price) => sum + price, 0);
};
export const App = pattern((s: PatternState<{open: boolean; prices: number[]}>) => {
  const sum = total(s.prices);
  return {[UI]: <div>{s.open ? <p>{isUnavailable(sum) ? '?' : sum}</p> : null}</div>};
});"#,
    ));
    // The branch is not shown at first, so its value can be absent.
    let optional = plan.types.iter().any(|ty| match ty {
        TypeDef::Row { fields } => fields.values().any(|field| {
            field.optional && matches!(plan.types[field.ty.0 as usize], TypeDef::Union { .. })
        }),
        _ => false,
    });
    assert!(optional, "{:?}", plan.types);
}

#[test]
fn long_styles_do_not_use_up_the_budget_of_a_build() {
    // Each use of the helper reaches the limit for one style.
    let part = format!(
        "${{on ? '{}' : '{}'}}",
        "width: 1px;".repeat(40),
        "width: 2px;".repeat(40)
    );
    let source = format!(
        r##"import {{pattern, type Default, type PatternState, UI}} from '@commonfabric/pattern-language';
const css = (on: boolean): string => `{}`;
export const App = pattern((s: PatternState<{{on: Default<boolean, false>}}>) => ({{
  [UI]: <div>{}</div>
}}));"##,
        part.repeat(10),
        "<p style={css(s.on)}>a</p>".repeat(100)
    );
    accepted(&request(&source));
}

#[test]
fn diagnostic_locates_a_refused_style_declaration() {
    let app = |attribute: &str| {
        format!(
            r#"import {{pattern, type Default, type PatternState, UI}} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{{wide: Default<string, "1px">; tint?: string}}>) => ({{
  [UI]: <p
    {attribute}
  >text</p>
}}));"#
        )
    };
    // Each case gives the literal that the diagnostic points at.
    for (attribute, literal, declaration) in [
        (
            r##"style="padding: 8px; color: var(--cf-theme-color-text, #333)""##,
            r#""padding"#,
            "color: var(--cf-theme-color-text, #333)",
        ),
        (
            r#"style="background:var(--cf-theme-color-surface)""#,
            r#""background"#,
            "background:var(--cf-theme-color-surface)",
        ),
        (
            r##"style={"color: var(--cf-theme-color-text, #333)"}"##,
            r#""color"#,
            "color: var(--cf-theme-color-text, #333)",
        ),
        (
            "style={`background: var(--cf-theme-color-surface)`}",
            "`background",
            "background: var(--cf-theme-color-surface)",
        ),
        (r#"style="float: left""#, r#""float"#, "float: left"),
        (
            "style={`color: red; float: left; width: ${s.wide}`}",
            "`color",
            "float: left",
        ),
        (
            "style={`width: ${s.wide}; background: var(--cf-theme-color-surface)`}",
            "`width",
            "background: var(--cf-theme-color-surface)",
        ),
        (
            "style={`width: ${s.wide}; float: left; height: ${s.wide}`}",
            "`width",
            "float: left",
        ),
        (
            r##"style={{width: s.wide, color: s.tint ?? "var(--cf-theme-color-text, #333)"}}"##,
            r#""var"#,
            "color:var(--cf-theme-color-text, #333)",
        ),
        (
            r##"style={{color: "var(--cf-theme-color-text, #333)"}}"##,
            r#""var"#,
            "color:var(--cf-theme-color-text, #333)",
        ),
        (
            r#"style={{width: s.wide, zIndex: "var(--cf-theme-spacing-unit)"}}"#,
            r#""var"#,
            "z-index:var(--cf-theme-spacing-unit)",
        ),
        (
            r#"style="transform: rotateX(45deg)""#,
            r#""transform"#,
            "transform: rotateX(45deg)",
        ),
        (
            r##"style={{width: s.wide, color: s.wide === "1px" ? "red" : "var(--cf-theme-color-text, #333)"}}"##,
            r#""var"#,
            "color:var(--cf-theme-color-text, #333)",
        ),
    ] {
        let d = refused(&request(&app(attribute)), "PLAN-61");
        let column = 5 + attribute.find(literal).unwrap();
        assert_eq!((d.line, d.column), (4, column), "{d:?}");
        assert!(d.message.contains(&format!("`{declaration}`")), "{d:?}");
        // The advice about variables is only for a declaration that uses one.
        assert_eq!(
            d.message.contains("without a fallback"),
            declaration.contains("var("),
            "{d:?}"
        );
    }
    for attribute in [
        r#"style={"color: var(--cf-theme-color-text)"}"#,
        "style={`color: red; width: ${s.wide}; height: calc(${s.wide} + 1px); top: 0`}",
        "style={`transform: rotate(${s.wide}) scale(2); transition: transform 0.6s`}",
        r#"style={{width: s.wide, color: s.wide === "1px" ? "red" : "var(--cf-theme-color-text)"}}"#,
    ] {
        accepted(&request(&app(attribute)));
    }
}

/// The type checker knows only the lowercase name, so no other spelling
/// reaches the check of a style's declarations.
#[test]
fn diagnostic_locates_a_style_attribute_in_another_case() {
    let d = refused(
        &request(
            r#"import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{}>) => ({
  [UI]: <p STYLE="float: left">text</p>
}));"#,
        ),
        "Type error",
    );
    assert_eq!((d.line, d.column), (3, 12), "{d:?}");
}

#[test]
fn diagnostic_names_a_mutating_fetch_in_a_derived_value() {
    let src = r#"import {pattern, type PatternState, fetch} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{}>) => {
  fetch({url: "https://example.com/", method: "POST"});
  return {done: true};
});"#;
    let d = refused(&request(src), "EFFECT-21");
    assert_eq!((d.line, d.column), (3, 3));
    assert!(d.message.contains("fetch()") && d.message.contains("handler"));
}

/// The lock names each `fetch` of a handler, and several handlers can call a
/// function that is outside of them.
#[test]
fn a_function_outside_a_handler_cannot_call_fetch() {
    let send = "const send = (text: string) => { fetch({ url: 'https://example.com/', method: 'POST', body: text }); };";
    let source = |top: &str, inside: &str| {
        request(&format!(
            r#"import {{ fetch, handler, pattern, type PatternState }} from '@commonfabric/pattern-language';
{top}
const submit = handler<{{ text: string }}, {{}}>(({{ text }}) => {{ {inside} send(text); }});
export default pattern((s: PatternState<{{}}>) => ({{ submit: submit(s) }}));"#
        ))
    };
    let found = refused(&source(send, ""), "PLAN-61");
    assert_eq!(found.line, 2, "{found:?}");
    assert_eq!(
        found.message,
        "A function outside a handler cannot call `fetch`. Declare the function in the handler."
    );
    let (_, plan) = accepted(&source("", send));
    assert_eq!(plan.effects.len(), 1);
}

#[test]
fn diagnostic_locates_an_array_conversion_in_a_declaration() {
    let src = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
export const App = pattern((s: PatternState<{}>) => {
  const items = [1, 2];
  let values: readonly (number | string)[] =
    items;
  return {count: values.length};
});"#;
    let d = refused(&request(src), "PLAN-61");
    assert_eq!((d.line, d.column), (5, 5), "{d:?}");
    assert!(d.message.contains("number[]"), "{d:?}");
    assert!(d.message.contains("(number | string)[]"), "{d:?}");
}

#[test]
fn parenthesized_initializer_overrides_the_row_default() {
    let source = LIST.replace("push({title})", "push({title,priority:0})");
    let wrapped = source.replace("priority:0", "priority:(0)");
    let plan = accepted(&request(&wrapped)).0.plan_hash;
    assert_eq!(plan, accepted(&request(&source)).0.plan_hash);
    assert_ne!(plan, accepted(&request(LIST)).0.plan_hash);
}

fn assert_undefined_matches_omission(list: &str) {
    let source = list.replace(
        "s.items.push({title});",
        "const next={title};s.items.push(next);",
    );
    let explicit = source.replace("next={title}", "next={title,priority:undefined}");
    assert_eq!(
        accepted(&request(&explicit)).0.plan_hash,
        accepted(&request(&source)).0.plan_hash
    );
}

#[test]
fn undefined_in_an_inferred_record_uses_the_row_default() {
    assert_undefined_matches_omission(LIST);
}

#[test]
fn undefined_in_an_inferred_record_omits_the_optional_column() {
    assert_undefined_matches_omission(
        &LIST.replace("priority:Default<number,1>", "priority?:number"),
    );
}

#[test]
fn narrowed_record_uses_the_readonly_row_default() {
    assert_readonly_priority(
        "const raw = { title, priority: 42 };
  const next: { title: string } = raw;
  s.items.push(next);",
    );
}

#[test]
fn creation_uses_the_asserted_record_fields() {
    assert_readonly_priority(
        "const raw = { title, priority: 42 };
  s.items.push(raw as { title: string });",
    );
}

#[test]
fn creation_rejects_an_excess_field_in_a_direct_literal_assertion() {
    let source = LIST
        .replace("priority:Default", "readonly priority:Default")
        .replace(
            "push({title})",
            "push(({ title, priority: 42 }) as { title: string })",
        );
    let d = refused(&request(&source), "Type error");
    assert_eq!(d.message, "unexpected field priority");
}

#[test]
fn creation_uses_the_outer_assertion_on_a_checked_literal() {
    assert_readonly_priority(
        "s.items.push(({ title, priority: 42 } satisfies { title: string; priority: number }) as { title: string });",
    );
}

#[test]
fn creation_rejects_readonly_fields_on_interfaces_and_intersections() {
    let list = LIST
        .replace("priority:Default", "readonly priority:Default")
        .replace(
            "s.items.push({title});",
            "const next: Draft = { title, priority: 42 }; s.items.push(next);",
        );
    for declaration in [
        "interface Draft { title: string; priority: number }",
        "interface Raw { title: string; priority: number } type Draft = Raw;",
        "interface Base { title: string } type Draft = Base & { priority: number };",
    ] {
        let source = list.replace("type Item", &format!("{declaration}\ntype Item"));
        let d = refused(&request(&source), "Type error");
        assert_eq!(
            d.message, "unexpected row field `priority`",
            "{declaration}"
        );
    }
}

fn assert_readonly_priority(body: &str) {
    use commonfabric_core_ir::plan::{Constant, Literal, Number, ValueId};

    let source = LIST
        .replace("priority:Default", "readonly priority:Default")
        .replace("s.items.push({title});", body);
    let (compiled, plan) = accepted(&request(&source));
    let write = compiled
        .flows
        .iter()
        .find(|v| v.sink == "write to items")
        .unwrap();
    let block = &plan.functions[write.function as usize].body;
    let definition = |id: ValueId| {
        &block
            .instructions
            .iter()
            .filter(|i| i.result.is_some())
            .nth(id.0 as usize - block.parameters.len())
            .unwrap()
            .operation
    };
    let Operation::RowCreate {
        relation, record, ..
    } = block.instructions[write.instruction as usize].operation
    else {
        panic!("expected row creation");
    };
    let Operation::RecordNew { fields } = definition(record) else {
        panic!("expected a row initializer");
    };
    let priority = compiled.updated_lock.fields[&relation.0].active["priority"];
    let entry = fields.iter().find(|e| e.field == priority).unwrap();
    let Operation::Constant { constant } = definition(entry.value) else {
        panic!("expected a constant priority");
    };
    assert!(matches!(
        plan.constants[constant.0 as usize],
        Constant::Value { value: Literal::Number { value }, .. } if value == Number::new(1.)
    ));
}

#[test]
fn pushes_a_local_record_with_a_default_and_an_optional_field() {
    let source = LIST
        .replace("priority:Default", "note?:string;priority:Default")
        .replace(
            "s.items.push({title});",
            "const next={title};s.items.push(next);",
        );
    let (compiled, _) = accepted(&request(&source));
    let write = compiled
        .flows
        .iter()
        .find(|v| v.sink == "write to items")
        .unwrap();
    assert!(write.value.iter().any(|i| i.read == "title"));
    assert_eq!(write.decision, flow::Decision::DecidedAtRunTime);
}

const TEAM_ROWS: &str = r#"import {pattern, UI, type Confidential, type PatternState} from '@commonfabric/pattern-language';
type Team = readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State = { items: { n: number }[]; secret: Confidential<number, Team> };
HELPER
export default pattern((s: PatternState<State>) => ({ list: LIST }));"#;

/// The first form reads `secret` into a value. The others choose rows by it.
#[test]
fn an_exported_list_carries_the_state_its_callback_reads() {
    for list in [
        "s.items.map(i => i.n + s.secret)",
        "s.items.map(i => s.items.filter(o => o.n === i.n + s.secret).length)",
        "s.items.filter(i => i.n > s.secret).map(i => i.n)",
        "s.items.filter(i => i.n > s.secret).length",
        "s.items.some(i => i.n > s.secret)",
        "s.items.every(i => i.n > s.secret)",
    ] {
        for list in [
            list.to_owned(),
            format!("{list}, [UI]: <p>{{s.items.length}}</p>"),
        ] {
            let source = TEAM_ROWS.replace("HELPER\n", "").replace("LIST", &list);
            let flow = private_output(&request(&source), "secret");
            assert_eq!(flow.sink, "output list", "{list}");
            accepted(&request(
                &source.replace("Confidential<number, Team>", "number"),
            ));
        }
    }
}

/// A local variable and a local array each carry the value or the condition
/// that a helper used to change them.
#[test]
fn a_helper_that_changes_a_local_keeps_the_labels_it_read() {
    for body in [
        "let n = 0; for (const x of xs) { n += secret; } return n;",
        "let n = 0; for (const x of xs) { if (x > secret) { n += 1; } } return n;",
        "const o: number[] = []; for (const x of xs) { o.push(secret); } return o.length;",
        "const o: number[] = []; for (const x of xs) { if (x > secret) { o.push(1); } } return o.length;",
        "const o: number[] = []; xs.forEach((x) => { if (x > secret) { o.push(1); } }); return o.length;",
        "const o: number[] = []; if (secret > 0) { fill(o); } return o.length;",
        "for (const x of xs) { if (x > secret) { return 1; } } return 0;",
    ] {
        let helper = format!(
            "function fill(o: number[]): void {{ o.push(1); }}
function run(xs: number[], secret: number): number {{ {body} }}"
        );
        let source = TEAM_ROWS
            .replace("HELPER", &helper)
            .replace("LIST", "run(s.items.map(i => i.n), s.secret)");
        private_output(&request(&source), "secret");
        accepted(&request(
            &source.replace("Confidential<number, Team>", "number"),
        ));
    }
}

#[test]
fn an_assignment_in_a_loop_keeps_the_labels_it_read() {
    let source = |body: &str| {
        format!(
            r#"import {{handler, pattern, type Confidential, type PatternState}} from '@commonfabric/pattern-language';
type Team = readonly [{{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}}];
type State = {{ items: {{ n: number }}[]; open: number; secret: Confidential<number, Team> }};
const go = handler<void, State>((_, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ open: s.open, go: go(s) }}));"#
        )
    };
    for body in [
        "for (const n of [1, 2]) { s.open = s.secret + n; }",
        "for (const row of s.items) { if (row.n > s.secret) s.open = 1; }",
        "for (const n of [1, 2]) { for (const m of [1, 2]) { if (s.secret > n) s.open = m; } }",
    ] {
        let source = source(body);
        let d = refused(&request(&source), "D18");
        assert!(d.message.contains("reads secret"), "{body} {d:?}");
        accepted(&request(
            &source.replace("Confidential<number, Team>", "number"),
        ));
    }
    // The first pass writes before it reads the secret.
    let body =
        "let last = 0; for (const row of s.items) { s.open = last; last = s.secret + row.n; }";
    let (compiled, _) = accepted(&request(&source(body)));
    let write = &compiled.flows[0];
    assert_eq!(write.decision, flow::Decision::DecidedAtRunTime);
    assert!(write.value.iter().any(|read| read.read == "secret"));
    let [notice] = compiled.diagnostics.as_slice() else {
        panic!("{:?}", compiled.diagnostics)
    };
    assert_eq!(notice.rule, "D18");
    assert_eq!(notice.severity, Severity::Notice);
    let refused = "refused at commit after a later observation";
    assert!(notice.message.contains(refused), "{notice:?}");
}

/// Exports evaluate independently, so none can observe another's change.
#[test]
fn an_export_cannot_change_a_value_of_the_pattern_body() {
    let source = |helper: &str, body: &str, output: &str| {
        format!(
            r#"import {{pattern, type PatternState}} from '@commonfabric/pattern-language';
{helper}
export default pattern((s: PatternState<{{ rows: {{ n: number }}[] }}>) => {{
  {body}
  return {{ {output} }};
}});"#
        )
    };
    let add = "function add(xs: number[]): number { const ys = xs; ys.push(1); return ys.length; }";
    let rows = "const ns = s.rows.map((r) => r.n);";
    let d = refused(
        &request(&source(add, rows, "added: add(ns), count: ns.length")),
        "LANG-116",
    );
    assert_eq!((d.line, d.column), (5, 19));
    accepted(&request(&source(add, rows, "added: add(ns)")));
    for (body, output) in [
        (
            "const b = { ns: s.rows.map((r) => r.n) };",
            "added: add(b.ns), count: b.ns.length",
        ),
        (
            "const ns = s.rows.map((r) => r.n); const b = { ns };",
            "added: add(ns), count: b.ns.length",
        ),
    ] {
        refused(&request(&source(add, body, output)), "LANG-116");
    }
    // The query changes the array before it returns its rows.
    let query = "found: ({ n }: { n: number }) => { const size = add(ns); return s.rows.filter((r) => r.n === n).map((r) => r.n); }";
    accepted(&request(&source(add, rows, query)));
    refused(
        &request(&source(add, rows, &format!("{query}, count: ns.length"))),
        "LANG-116",
    );
    // A parameter can receive a stored array.
    let stored = source(add, "", "sizes: s.rows.map((r) => add(r.tags))")
        .replace("n: number }[]", "n: number; tags: number[] }[]");
    let d = refused(&request(&stored), "PLAN-61");
    assert!(
        d.message
            .contains("can change only an array that this function made"),
        "{d:?}"
    );
    let keep = "function keep(m: Map<string, number>): number { m.set('a', 1); return 1; }";
    refused(
        &request(&source(
            keep,
            "const m = new Map<string, number>();",
            "kept: keep(m), found: m.has('a')",
        )),
        "LANG-116",
    );
    // Each call receives an array that nothing else reads.
    accepted(&request(&source(
        add,
        "",
        "first: add(s.rows.map((r) => r.n)), second: add(s.rows.map((r) => r.n))",
    )));
    let copied = add.replace("= xs;", "= [...xs];");
    accepted(&request(&source(
        &copied,
        rows,
        "added: add(ns), count: ns.length",
    )));
}

#[test]
fn a_pattern_body_names_the_change_that_belongs_in_a_function() {
    let source = |helper: &str, value: &str| {
        format!(
            r#"import {{pattern, type PatternState}} from '@commonfabric/pattern-language';
type State = {{ n: number; tags: string[] }};
{helper}
export default pattern((s: PatternState<State>) => {{
  return {{ value: {value} }};
}});"#
        )
    };
    let call = "[1, 2].map((x) => { let n = x; n = n + 1; return n; })";
    let d = refused(&request(&source("", call)), "Type error");
    assert_eq!(d.line, 5);
    assert!(d.message.contains("function at module scope"), "{d:?}");
    for body in ["s.n = 1; return 1;", "s.tags.push(\"a\"); return 1;"] {
        let helper = format!("function f(s: State): number {{ {body} }}");
        let d = refused(&request(&source(&helper, "f(s)")), "Type error");
        assert!(d.message.contains("writes state"), "{d:?}");
    }
    // A local name can hold a stored row or the state itself.
    let alias = "function f(s: State): number { const t = s; t.n = 1; return 1; }";
    let d = refused(&request(&source(alias, "f(s)")), "Type error");
    assert!(d.message.contains("writes state"), "{d:?}");
    let stored = "function f(xs: string[]): number { xs.push(\"a\"); return 1; }";
    let d = refused(&request(&source(stored, "f(s.tags)")), "PLAN-61");
    assert!(
        d.message
            .contains("can change only an array that this function made"),
        "{d:?}"
    );
}

/// The helper writes the row through its own name for it, which ends the
/// caller's narrowing.
#[test]
fn a_helper_that_writes_a_row_ends_a_narrowing() {
    let source = |helper: &str| {
        request(&format!(
            r#"import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
interface Item {{ name: string; note?: string }}
type State = {{ items: Item[]; log: {{ text: string }}[] }};
{helper}
const h = handler<{{ name: string }}, State>(({{ name }}, s) => {{
  const it = s.items.find((i) => i.name === name);
  if (it === undefined || it.note === undefined) return;
  use(it);
  s.log.push({{ text: it.note }});
}});
export default pattern((s: PatternState<State>) => ({{ h: h(s) }}));"#
        ))
    };
    accepted(&source(
        "function use(item: Item): string { let text = ''; text += item.name; return text; }",
    ));
    for body in [
        "const same = item; same.note = undefined;",
        "let same: Item = { name: '' }; same = item; same.note = undefined;",
    ] {
        let d = refused(
            &source(&format!("function use(item: Item): void {{ {body} }}")),
            "Type error",
        );
        assert_eq!(d.line, 9, "{d:?}");
    }
}

const REMOVAL: &str = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
interface Item { name: string; group: string }
type State = { items: Item[]; log: { text: string }[] };
HELPER
const h = handler<{ name: string }, State>(({ name }, s) => {
  const it = s.items.find((i) => i.name === name);
  if (it === undefined) return;
BODY
});
export default pattern((s: PatternState<State>) => ({ h: h(s) }));"#;

fn removal(helper: &str, body: &str) -> CompileRequest {
    request(&REMOVAL.replace("HELPER", helper).replace("BODY", body))
}

#[test]
fn a_handler_cannot_use_a_row_after_removing_it() {
    let drop = "function drop(s: PatternState<Pick<State, 'items'>>, item: Item): void { s.items.remove(item); }";
    let label = "function label(item: Item): string { return item.name; }";
    for (helper, body, line) in [
        ("", "s.items.remove(it);\ns.log.push({ text: it.name });", 9),
        ("", "s.items.remove(it);\nit.name = 'b';", 9),
        (
            "",
            "s.items.remove(it);\nconst { group } = it;\ns.log.push({ text: group });",
            9,
        ),
        (
            "",
            "const other = it;\ns.items.remove(other);\ns.log.push({ text: it.name });",
            10,
        ),
        (
            "",
            "if (name === 'a') {\ns.items.remove(it);\n}\ns.log.push({ text: it.name });",
            11,
        ),
        (drop, "drop(s, it);\ns.log.push({ text: it.name });", 9),
        (
            label,
            "s.items.remove(it);\ns.log.push({ text: label(it) });",
            4,
        ),
    ] {
        let d = refused(&removal(helper, body), "LANG-44");
        assert_eq!(d.line, line, "{body} {d:?}");
        assert!(d.message.contains("removed this row on line"), "{d:?}");
        assert!(d.message.contains("before the removal"), "{d:?}");
    }
}

#[test]
fn a_loop_cannot_use_rows_that_an_earlier_step_removed() {
    for (body, line) in [
        (
            "for (const row of s.items) {\nconst first = s.items.find((i) => i.group === name);\nif (first !== undefined) s.items.remove(first);\ns.log.push({ text: row.name });\n}",
            11,
        ),
        (
            "for (const row of s.items) {\nfor (const other of s.items) {\nif (other.group === row.group) s.items.remove(other);\n}\n}",
            10,
        ),
        (
            "for (const n of ['a', 'b']) {\nif (it.name === n) s.items.remove(it);\n}",
            9,
        ),
        (
            "const rows: (Item | undefined)[] = [it, s.items.find((i) => i.group === name)];\nfor (const row of rows) {\nif (row !== undefined) {\ns.log.push({ text: row.name });\ns.items.remove(it);\n}\n}",
            11,
        ),
    ] {
        let d = refused(&removal("", body), "LANG-44");
        assert_eq!(d.line, line, "{body} {d:?}");
        assert!(d.message.contains("after the loop"), "{d:?}");
    }
}

#[test]
fn a_removal_leaves_other_rows_and_paths_usable() {
    for body in [
        "const old = it.name;\ns.items.remove(it);\ns.log.push({ text: old });",
        "if (name === 'a') {\ns.items.remove(it);\nreturn;\n}\ns.log.push({ text: it.name });",
        "if (name === 'a') {\ns.items.remove(it);\n} else {\ns.log.push({ text: it.name });\n}",
        "for (const row of s.items) {\nif (row.name === name) s.items.remove(row);\n}",
        "const gone: Item[] = [];\nfor (const row of s.items) {\nif (row.group === it.group) gone.push(row);\n}\nfor (const row of gone) s.items.remove(row);",
        "for (const n of ['a', 'b']) {\nconst row = s.items.find((i) => i.name === n);\nif (row !== undefined) {\ns.log.push({ text: row.name });\ns.items.remove(row);\n}\n}",
    ] {
        accepted(&removal("", body));
    }
    let take = "function take(s: PatternState<Pick<State, 'items'>>, item: Item): string { const old = item.name; s.items.remove(item); return old; }";
    accepted(&removal(
        take,
        "const text = name === 'a' ? take(s, it) : it.name;\ns.log.push({ text });",
    ));
}

#[test]
fn a_switch_case_starts_with_the_rows_from_before_the_switch() {
    let source = |after: &str| {
        format!(
            r#"import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
interface Item {{ name: string }}
interface Entry {{ text: string }}
type Action = {{ kind: 'remove' }} | {{ kind: 'note'; text: string }};
interface State {{ items: Item[]; log: Entry[] }}
const act = handler<{{ it: Item; action: Action }}, State>(({{ it, action }}, s) => {{
switch (action.kind) {{
case 'remove': s.items.remove(it); break;
case 'note': s.log.push({{ text: it.name }}); break;
}}
{after}
}});
export default pattern((s: PatternState<State>) => ({{ act: act(s) }}));"#
        )
    };
    accepted(&request(&source("")));
    let d = refused(&request(&source("it.name = 'b';")), "LANG-44");
    assert_eq!(d.line, 11);
}

#[test]
fn identifies_the_computed_local_at_the_callback_capture() {
    let source = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { n: number }[] };
const threshold = 1 + 2;
export default pattern((s: PatternState<State>) => {
  return { selected: s.items.filter(i => i.n > threshold).map(i => i.n) };
});"#;
    let d = refused(&request(source), "PLAN-35");
    let line = source.lines().nth(4).unwrap();
    assert_eq!((d.line, d.column), (5, line.find("threshold").unwrap() + 1));
    assert!(d.message.contains("cannot capture `threshold`"), "{d:?}");
    assert!(d.message.contains("scalar literal"));
    assert!(d.message.contains("compute it inside the callback"));
    assert!(d.message.contains("constant scalar"));
}

#[test]
fn pushes_a_record_expression_with_nested_and_optional_fields() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type Item = { title: string; done: boolean; note?: string; detail: { count: number } };
type State = {items: Item[]};
function make(title:string):Item { return {title,done:false,detail:{count:1}}; }
const add = handler<{title:string}, State>(({title},s)=>{s.items.push(make(title));});
export default pattern((s:PatternState<State>)=>({add:add(s)}));"#;
    accepted(&request(source));
    accepted(&request(&source.replace(
        "handler<{title:string}, State>(({title},s)=>{s.items.push(make(title));",
        "handler<Item, State>((event,s)=>{s.items.push(event);",
    )));
}

#[test]
fn reports_invalid_row_fields_at_the_push_argument() {
    for (literal, problem) in [
        ("{priority:1}", "missing required row field `title`"),
        ("{title:1}", "incompatible type for row field `title`"),
        (
            "{title:undefined}",
            "incompatible type for row field `title`",
        ),
        ("{title, extra:1}", "unexpected row field `extra`"),
        ("{title, extra:undefined}", "unexpected row field `extra`"),
    ] {
        let source = LIST.replace(
            "s.items.push({title});",
            &format!("const next={literal};s.items.push(next);"),
        );
        let d = refused(&request(&source), "Type error");
        assert_eq!(d.message, problem);
        assert_eq!(
            (d.line, d.column),
            (5, source.lines().nth(4).unwrap().rfind("next").unwrap() + 1)
        );
    }
}

#[test]
fn local_row_keeps_the_confidential_source_in_the_write_check() {
    let source = SECRET
        .replace("visible:number", "items:{value:number}[]")
        .replace(
            "if(read(s)>0){s.visible=1;}",
            "const next={value:s.secret};s.items.push(next);",
        );
    let d = refused(&request(&source), "D18");
    assert!(
        d.message.contains("secret") && d.message.contains("items"),
        "{d:?}"
    );
}

#[test]
fn a_draft_enum_keeps_the_condition_in_the_optional_column_write() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { title?: string }[] };
const add = handler<{ active: boolean }, State>(({ active }, s) => {
  const draft: { mode: "open" | "closed" } = { mode: active ? "open" : "closed" };
  s.items.push({ title: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to items" && flow.value.iter().any(|input| input.read == "active")
    }));
}

#[test]
fn widening_an_optional_draft_enum_keeps_the_input_in_the_write() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { title?: string }[] };
const add = handler<{ mode: "open" | "closed" }, State>(({ mode }, s) => {
  const draft: { mode?: "open" | "closed" } = { mode };
  s.items.push({ title: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to items" && flow.value.iter().any(|input| input.read == "mode")
    }));
}

#[test]
fn defaulting_an_optional_enum_keeps_the_event_field_in_the_write() {
    let source = r#"import {Default, handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { title: Default<string, "fallback"> }[] };
const add = handler<{ title?: "open" | "closed" }, State>((event, s) => {
  s.items.push(event);
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to items" && flow.value.iter().any(|input| input.read == "title")
    }));
}

#[test]
fn comparing_a_draft_enum_with_a_string_keeps_both_inputs_in_the_write() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { same: boolean }[] };
const add = handler<{ mode: "open" | "closed"; text: string }, State>(({ mode, text }, s) => {
  const draft: { mode: "open" | "closed" } = { mode };
  s.items.push({ same: COMPARISON });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    for comparison in [
        "draft.mode === text",
        "draft.mode !== text",
        "text === draft.mode",
        "text !== draft.mode",
    ] {
        let (compiled, _) = accepted(&request(&source.replace("COMPARISON", comparison)));
        assert!(compiled.flows.iter().any(|flow| {
            flow.sink == "write to items"
                && flow.value.iter().any(|input| input.read == "mode")
                && flow.value.iter().any(|input| input.read == "text")
        }));
    }
}

#[test]
fn string_operations_keep_enum_inputs_in_the_write() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { result: RESULT }[] };
type Event = { mode: "open" | "closed"; other: "archived" | "open" | "closed" };
const add = handler<Event, State>(({ mode, other }, s) => {
  const draft: { mode?: "open" | "closed" } = { mode };
  s.items.push({ result: EXPR });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    for (ty, expr) in [
        ("string", "draft.mode ?? String(other)"),
        ("boolean", "mode === other"),
        ("boolean", "mode !== other"),
        ("boolean", "mode.includes(other)"),
        ("string", "mode + other"),
        ("string", "`${mode}:${other}`"),
        ("string", "mode.replace(/open/, other)"),
    ] {
        let (compiled, _) = accepted(&request(
            &source.replace("RESULT", ty).replace("EXPR", expr),
        ));
        assert!(
            compiled.flows.iter().any(|flow| {
                flow.sink == "write to items"
                    && flow.value.iter().any(|input| input.read == "mode")
                    && flow.value.iter().any(|input| input.read == "other")
            }),
            "{expr}"
        );
    }
}

#[test]
fn enum_conversions_keep_event_inputs_in_each_write() {
    let source = r#"import {Default, handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type Mode = "archived" | "closed" | "open";
type State = {
  items: { mode: Mode }[];
  optional: { mode?: Mode }[];
  saved: { mode: Default<Mode, "archived"> }[];
  flags: { active: boolean }[];
  titles: { title: string }[];
  mapped: { title: string }[];
  listed: { title: string }[];
  found: { active: boolean }[];
};
type Event = { mode: "closed" | "open"; note?: string };
const add = handler<Event, State>(({ mode, note }, s) => {
  const draft: { mode: "closed" | "open" } = { mode };
  const next: { mode?: "closed" | "open" } = { mode };
  const text: { note?: string } = { note };
  s.items.push(draft);
  s.optional.push(next);
  s.saved.push(next);
  s.flags.push({ active: !draft.mode });
  s.titles.push({ title: text.note ? `${text.note}` : "fallback" });
  const m = new Map<string, string>();
  m.set("mode", draft.mode);
  s.mapped.push({ title: m.get("mode") ?? "missing" });
  let titles: string[] = [];
  titles.push(draft.mode);
  s.listed.push({ title: titles.join(",") });
  const modes = new Set<string>();
  modes.add(draft.mode);
  s.found.push({ active: modes.has("open") });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    for (sink, read) in [
        ("items", "mode"),
        ("optional", "mode"),
        ("saved", "mode"),
        ("flags", "mode"),
        ("titles", "note"),
        ("mapped", "mode"),
        ("listed", "mode"),
        ("found", "mode"),
    ] {
        assert!(
            compiled.flows.iter().any(|flow| {
                flow.sink == format!("write to {sink}")
                    && flow.value.iter().any(|input| input.read == read)
            }),
            "{sink} should depend on {read}"
        );
    }
}

// Scale the work limit with the small fixtures so each exercises the
// cost of its loop shape without a full application around it.
fn loop_work(helpers: &str, body: &str, budget: usize) {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { found: { text: string }[] };
type Event = { rows: string[]; first: string; second: string; third: string };
HELPERS
const add = handler<Event, State>((e, s) => {
  if (!e.first || !e.second || !e.third) throw new Error("missing name");
  BODY
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let mut req = request(&source.replace("HELPERS", helpers).replace("BODY", body));
    req.limits.work_budget = budget;
    let (compiled, _) = accepted(&req);
    let write = compiled
        .flows
        .iter()
        .find(|f| f.sink == "write to found")
        .unwrap();
    assert!(write.value.iter().any(|r| r.read == "rows"));
    assert!(write.branch.iter().any(|r| r.read == "third"));
}

#[test]
fn path_filters_carry_reassigned_arrays_through_prefix_checks() {
    loop_work(
        r#"function prefix(a: string[], b: string[]): boolean {
  let i = 0;
  for (const part of a) {
    if (part !== b.at(i)) return false;
    i += 1;
  }
  return true;
}"#,
        r#"let fields = [e.rows];
  for (const key of e.rows) {
    const path = [key];
    fields = fields.filter(f => !prefix(f, path) && !prefix(path, f));
    fields = fields.concat([path]);
  }
  s.found.push({ text: fields.map(f => f.at(0) ?? "").join("") });"#,
        120 * 1024,
    );
}

#[test]
fn repeated_display_name_helpers_keep_short_circuit_inputs() {
    loop_work(
        r#"function display(name: string): string {
  if (name.endsWith("@group") || name.endsWith("@user")) return "";
  const digits = name.startsWith("-") ? name.slice(1) : name;
  return digits !== "" && digits.split("").every(c => c >= "0" && c <= "9") ? "" : name;
}"#,
        r#"const labels = e.rows.map(name => ({
    title: display(name) || display(e.first),
    sender: display(e.second) || display(name)
  }));
  for (const label of labels) s.found.push({ text: label.title || label.sender });"#,
        54 * 1024,
    );
}

#[test]
fn nested_digit_scans_converge_inside_a_map_update() {
    loop_work(
        r#"function digits(text: string): number {
  let count = 0;
  for (const i of [0, 1]) {
    const c = text.codePointAt(i) ?? 0;
    if (c >= 48 && c <= 57) count += 1;
  }
  return count;
}
function kind(text: string): number {
  let total = 0;
  for (const i of [0, 2]) total += digits(text.slice(i, i + 2));
  return total;
}
function title(text: string): string {
  let hidden = false;
  for (const part of text.split(",")) {
    if (!hidden && part !== "") hidden = kind(part) > 0;
  }
  return hidden ? "" : text;
}"#,
        r#"const names = new Map<string, string>();
  for (const row of e.rows) {
    if (!names.has(row)) names.set(row, title(row));
  }
  s.found.push({ text: names.get(e.first) ?? "" });"#,
        80 * 1024,
    );
}

#[test]
fn nested_membership_scans_keep_block_search_inputs() {
    loop_work(
        r#"function locate(rows: string[], key: string): number {
  let index = 0;
  for (const step of [4, 2, 1]) {
    const next = rows.at(index + step);
    if (next !== undefined && next < key) index += step;
  }
  return index;
}"#,
        r#"const blocks = [e.rows];
  for (const head of e.rows.filter(x => x !== "")) {
    for (const member of e.rows.filter(x => x === head)) {
      const empty: string[] = [];
      const block = blocks.find(b => b.includes(member)) ?? empty;
      const index = locate(block, head);
      const rows = block.slice(0, index).concat([head]).concat(block.slice(index));
      s.found.push({ text: rows.at(0) ?? "" });
    }
  }"#,
        106 * 1024,
    );
}

#[test]
fn nested_helper_scans_fit_the_default_work_budget() {
    let mut helpers = String::new();
    let mut increment = "v".to_owned();
    for depth in 0..12 {
        helpers.push_str(&format!(
            r#"function scan{depth}(v: number): number {{
  let count = 0;
  for (const step of [1, 2]) {{
    if (v >= step) count += {increment};
  }}
  return count;
}}
"#
        ));
        increment = format!("scan{depth}(v)");
    }
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { count: number };
HELPERS
const add = handler<void, State>((_, s) => { s.count = scan11(s.count); });
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    accepted(&request(&source.replace("HELPERS", &helpers)));
}

#[test]
fn a_text_of_sixty_lists_fits_the_default_work_budget() {
    let source = r#"import {pattern, type PatternState} from '@commonfabric/pattern-language';
type Row = { n: number; title: string };
type State = { rows: Row[] };
function report(rows: readonly Row[]): string {
  let text = "";
  LISTS
  return text;
}
export default pattern((s: PatternState<State>) => ({ text: report(s.rows) }));"#;
    let lists = (0..60)
        .map(|i| {
            format!(
                "text += rows.filter(r => r.n > {i}).map(r => `${{r.title}} ${{r.n}}`).join(\", \");\n"
            )
        })
        .collect::<String>();
    accepted(&request(&source.replace("LISTS", &lists)));
}

#[test]
fn large_branch_fanout_exhausts_the_default_work_budget() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { count: number };
const add = handler<void, State>((_, s) => {
  let count = s.count;
  BODY
  s.count = count;
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let source = source.replace("BODY", &"if (count > 0) count += 1;\n".repeat(480));
    let diagnostic = refused(&request(&source), "D16");
    assert_eq!(diagnostic.message, "work budget exhausted");
}

#[test]
fn distinct_guard_reads_exhaust_the_trace_budget() {
    // Both guards add one slot per condition. Only the individual field
    // reads introduce distinct source locations into the branch trace.
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { flag: boolean; out: boolean };
const run = handler<void, State>((_, s) => {
  const flag = s.flag;
  BODY
  s.out = true;
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let guards = "if (s.flag) { const ok = true; }\n".repeat(120);
    let mut req = request(&source.replace("BODY", &guards));
    req.limits.work_budget = 300_000;
    let diagnostic = refused(&req, "D16");
    assert_eq!(diagnostic.message, "work budget exhausted");
    req.modules.insert(
        req.entry.clone(),
        source.replace("BODY", &guards.replace("s.flag", "!flag")),
    );
    accepted(&req);
}

#[test]
fn constant_pushes_leave_wide_parent_traces_unchanged() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { out: string };
function one(): number { return 1; }
const run = handler<{ text: string; count: number }, State>((e, s) => {
  const items = [0];
  const wide = WIDE;
  PARENTS
  PUSHES
  s.out = parent0.wide;
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let parents = (0..40)
        .map(|i| format!("const parent{i} = {{ items, wide }};\n"))
        .collect::<String>();
    let source = source
        .replace("WIDE", &vec!["e.text"; 64].join(" + "))
        .replace("PARENTS", &parents);
    let pushes = "items.push(1);\n".repeat(205);
    let (compiled, _) = accepted(&request(&source.replace("PUSHES", &pushes)));
    let write = compiled
        .flows
        .iter()
        .find(|f| f.sink == "write to out")
        .unwrap();
    assert_eq!(write.value.len(), 64);

    // A prior write gives both helper restoration and subsequent pushes
    // a nonempty trace to merge into each uniquely owned parent.
    let calls = "items.push(one());\n".repeat(205);
    accepted(&request(
        &source.replace("PUSHES", &format!("items.push(e.count);\n{calls}")),
    ));
}

#[test]
fn constant_pushes_charge_each_reverse_parent_scan() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { out: number };
function fill(): number {
  const child = [0];
  ROWS
  return 1;
}
const run = handler<void, State>((_, s) => {
  const items = [0];
  const start = FIRST;
  PUSHES
  s.out = start + LAST;
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let rows = (0..80)
        .map(|i| format!("const row{i} = {{ child, n: 1 }};\n"))
        .collect::<String>();
    let source = source
        .replace("ROWS", &rows)
        .replace("PUSHES", &"items.push(1);\n".repeat(100));
    // Moving the same helper call changes only the heap width during the
    // pushes. The rows are unrelated to the receiver and its empty trace.
    let mut req = request(&source.replace("FIRST", "1").replace("LAST", "fill()"));
    req.limits.work_budget = 75_000;
    accepted(&req);
    let before = source.replace("FIRST", "fill()").replace("LAST", "1");
    req.modules.insert(req.entry.clone(), before);
    assert_eq!(refused(&req, "D16").message, "work budget exhausted");
    req.limits.work_budget = 150_000;
    accepted(&req);
}

#[test]
fn sibling_loops_charge_heap_entries_independently_of_live_bindings() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { out: number };
function fill(): number {
  const x = 1;
  const y = [1];
  LOCALS
  return 1;
}
const run = handler<void, State>((_, s) => {
  const start = FIRST;
  let result = 0;
  for (const i of [1, 2]) {
    LOOPS
  }
  s.out = start + result + LAST;
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let locals = (0..80)
        .map(|i| format!("const row{i} = {{ a: x, b: 2, c: 3, d: 4 }};\n"))
        .collect::<String>();
    let source = source.replace("LOCALS", &locals).replace(
        "LOOPS",
        &"for (const j of [1, 2]) { result = j; }\n".repeat(12),
    );
    // The helper leaves its heap entries behind. Moving the call past the
    // loops keeps the same source size, live bindings and forwarded slots.
    let mut req = request(&source.replace("FIRST", "1").replace("LAST", "fill()"));
    req.limits.work_budget = 105_000;
    accepted(&req);
    let before = source.replace("FIRST", "fill()").replace("LAST", "1");
    req.modules.insert(req.entry.clone(), before.clone());
    assert_eq!(refused(&req, "D16").message, "work budget exhausted");

    // Keep the projections and give one field per row an allocation ID.
    req.limits.work_budget = 140_000;
    accepted(&req);
    req.modules
        .insert(req.entry.clone(), before.replace("a: x", "a: y"));
    assert_eq!(refused(&req, "D16").message, "work budget exhausted");
}

#[test]
fn sibling_loops_share_unchanged_bindings_and_charge_growing_traces() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { out: string };
const run = handler<{ text: string }, State>((e, s) => {
  const wide = WIDE;
  BINDINGS
  let result = "";
  for (const i of [1, 2]) {
    LOOPS
  }
  s.out = result;
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let wide = vec!["e.text"; 64].join(" + ");
    let bindings = (0..40)
        .map(|i| format!("const copy{i} = wide;\n"))
        .collect::<String>();
    let loops = (0..12)
        .map(|i| {
            format!(
                "let x{i} = \"\"; for (const j of [1, 2]) {{ result = x{i}; x{i} = copy{i}; }}\n"
            )
        })
        .collect::<String>();
    let source = source
        .replace("BINDINGS", &bindings)
        .replace("LOOPS", &loops);
    let mut req = request(&source.replace("WIDE", &wide));
    req.limits.work_budget = 900_000;
    let (compiled, _) = accepted(&req);
    let write = compiled
        .flows
        .iter()
        .find(|f| f.sink == "write to out")
        .unwrap();
    assert_eq!(write.value.len(), 64);
    req.limits.work_budget = 700_000;
    assert_eq!(refused(&req, "D16").message, "work budget exhausted");
    // Each literal occupies the same slot as an event read.
    let narrow = format!("e.text{}", r#" + "text""#.repeat(63));
    req.modules
        .insert(req.entry.clone(), source.replace("WIDE", &narrow));
    accepted(&req);
}

#[path = "lowering/arrays.rs"]
mod arrays;
#[path = "lowering/required_authors.rs"]
mod required_authors;

#[path = "lowering/parameters.rs"]
mod parameters;

#[path = "lowering/matches.rs"]
mod matches;

#[path = "lowering/named_records.rs"]
mod named_records;

#[path = "lowering/nested.rs"]
mod nested;

#[path = "lowering/dates.rs"]
mod dates;

#[path = "lowering/public_first.rs"]
mod public_first;

#[path = "lowering/search.rs"]
mod search;

#[test]
fn nested_join_drops_conditional_influences_already_in_the_guard() {
    // Collection reads and writes have local origins inside loops. The
    // scalar version exercises the same join before reference verification.
    let source = nested::HANDLER
        .replace(
            "flag: boolean; out: boolean",
            "flag: { on: boolean }[]; out: { x: boolean }[]",
        )
        .replace("s.out = x;", "s.out.push({ x });")
        .replace("b = s.flag;", "b = s.flag.length > 0;");
    let (compiled, plan) = accepted(&request(&source));
    let label = nested::check_write(&compiled.flows, &plan);
    use commonfabric_core_ir::plan::LabelExpr;
    assert!(
        matches!(label, LabelExpr::Join { terms } if matches!(terms.as_slice(), [LabelExpr::Existence { .. }]))
    );
}

#[test]
fn nested_helper_call_sites_keep_disjoint_value_influences() {
    // Both loops have the same instruction path. Only scan assigns local
    // zero, so only its result can acquire the outer guard as a value.
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { first: { value: boolean }[]; second: { value: boolean }[] };
type Event = { left: boolean; right: boolean; guard: boolean };
function scan(input: boolean): boolean {
  let found: boolean = false;
  let previous: boolean = false;
  for (const j of [1, 2]) {
    found = previous;
    previous = input;
  }
  return found;
}
function invert(input: boolean): boolean {
  let found: boolean = !input;
  let previous: boolean = false;
  for (const j of [1, 2]) {
    previous = input;
  }
  return found;
}
const run = handler<Event, State>((e, s) => {
  let seen: boolean = false;
  for (const i of [e.guard]) {
    s.first.push({ value: scan(e.left) });
    s.second.push({ value: invert(e.right) });
    seen = e.left;
  }
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    for (sink, expected) in [
        ("write to first", vec![("guard", true), ("left", true)]),
        ("write to second", vec![("right", true)]),
    ] {
        let write = compiled.flows.iter().find(|f| f.sink == sink).unwrap();
        assert_eq!(
            write
                .value
                .iter()
                .map(|i| (i.read.as_str(), i.dynamic))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(write.decision, flow::Decision::DecidedAtRunTime);
    }
}

#[test]
fn nested_loops_join_new_outer_aliases_after_the_first_pass() {
    check_collection_write(
        &["mode"],
        r#"const left = new Set<string>();
  const right = new Set<string>();
  let current = left;
  for (const outer of [1, 2]) {
    let slot = left;
    for (const inner of [1, 2]) {
      slot.add(draft.mode);
      slot = current;
    }
    current = right;
  }
  s.found.push({ active: right.has("open") });"#,
    );
}

fn check_collection_write(inputs: &[&str], body: &str) {
    check_found_write(inputs, "{ active: boolean }", body);
}

fn check_found_write(inputs: &[&str], row: &str, body: &str) {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { found: ROW[] };
type Event = { mode: "closed" | "open"; pick: boolean };
const add = handler<Event, State>(({ mode, pick }, s) => {
  const draft: { mode: "closed" | "open" } = { mode };
  BODY
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(&source.replace("ROW", row).replace("BODY", body)));
    let flow = compiled
        .flows
        .iter()
        .find(|flow| flow.sink == "write to found")
        .expect("write to found");
    for name in ["mode", "pick"] {
        assert_eq!(
            flow.value.iter().any(|input| input.read == name),
            inputs.contains(&name),
            "{body}: {name}"
        );
    }
}

#[test]
fn collection_keys_require_interfaces_to_resolve_to_row_references() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
interface Item { name: string }
type Id = string;
type State = { items: Item[]; found: { active: boolean }[] };
const add = handler<void, State>((_, s) => {
  const seen = new Set<Item>();
  const ids = new Map<Id, Item>();
  for (const item of s.items) {
    seen.add(item);
    ids.set(item.name, item);
    s.found.push({ active: seen.has(item) && ids.has(item.name) });
  }
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    accepted(&request(source));
    let invalid = source.replace("items: Item[]", "items: Item[]; more: Item[]");
    let diagnostic = refused(&request(&invalid), "PLAN-14");
    assert!(diagnostic.message.contains("scalar key"), "{diagnostic:?}");
}

#[test]
fn collection_keys_support_scalar_operations() {
    for (ty, key) in [
        ("string", "draft.mode"),
        ("number", "1"),
        ("boolean", "pick"),
        (r#""open" | "closed""#, "draft.mode"),
        ("1 | 2", "1"),
    ] {
        let inputs = match key {
            "draft.mode" => &["mode"][..],
            "pick" => &["pick"][..],
            _ => &[],
        };
        check_collection_write(
            inputs,
            &format!(
                r#"const seen = new Set<{ty}>();
  const lookup = new Map<{ty}, boolean>();
  seen.add({key});
  lookup.set({key}, seen.has({key}));
  const present = lookup.has({key});
  const value = lookup.get({key}) ?? false;
  const removed = seen.delete({key});
  const deleted = lookup.delete({key});
  s.found.push({{ active: present && value && removed && deleted }});"#
            ),
        );
    }
}

#[test]
fn collection_writes_keep_inputs_through_chains_and_conditional_arms() {
    for body in [
        r#"const modes = new Set<string>();
  modes.add("closed").add(draft.mode);
  s.found.push({ active: modes.has("open") });"#,
        r#"let modes = new Map<string, string>();
  modes.set("first", "closed").set("next", draft.mode);
  s.found.push({ active: modes.get("next") === "open" });"#,
    ] {
        check_collection_write(&["mode"], body);
    }
    check_collection_write(
        &["mode", "pick"],
        r#"const modes = new Set<string>();
  const result = pick ? modes.add(draft.mode) : modes.add("closed");
  s.found.push({ active: modes.has("open") });"#,
    );
}

#[test]
fn conditional_set_keeps_chained_add_inputs() {
    check_collection_write(
        &["mode", "pick"],
        r#"const modes = pick ? new Set<string>() : new Set<string>();
  modes.add("closed").add(draft.mode);
  s.found.push({ active: modes.has("open") });"#,
    );
}

#[test]
fn conditional_map_keeps_chained_set_inputs() {
    check_collection_write(
        &["mode", "pick"],
        r#"let modes = pick ? new Map<string, string>() : new Map<string, string>();
  modes.set("first", "closed").set("next", draft.mode);
  s.found.push({ active: modes.get("next") === "open" });"#,
    );
}

#[test]
fn conditional_alias_writes_reach_both_original_collections() {
    for alias in ["left", "right"] {
        check_collection_write(
            &["mode", "pick"],
            &r#"const left = new Set<string>();
  const right = new Set<string>();
  const modes = pick ? left : right;
  modes.add("closed").add(draft.mode);
  s.found.push({ active: ALIAS.has("open") });"#
                .replace("ALIAS", alias),
        );
    }
}

#[test]
fn conditional_writes_leave_unrelated_collections_alone() {
    check_collection_write(
        &[],
        r#"const modes = pick ? new Set<string>() : new Set<string>();
  const other = new Set<string>();
  modes.add("closed").add(draft.mode);
  s.found.push({ active: other.has("open") });"#,
    );
}

#[test]
fn collection_flow_nullish_set_reaches_both_aliases() {
    for alias in ["left", "right"] {
        check_collection_write(
            &["mode", "pick"],
            &r#"const left = new Set<string>();
  const right = new Set<string>();
  const modes = (pick ? left : undefined) ?? right;
  modes.add("closed").add(draft.mode);
  s.found.push({ active: ALIAS.has("open") });"#
                .replace("ALIAS", alias),
        );
    }
}

#[test]
fn collection_flow_nullish_map_reaches_both_aliases() {
    for alias in ["left", "right"] {
        check_collection_write(
            &["mode", "pick"],
            &r#"const left = new Map<string, string>();
  const right = new Map<string, string>();
  const modes = (pick ? left : undefined) ?? right;
  modes.set("first", "closed").set("next", draft.mode);
  s.found.push({ active: ALIAS.get("next") === "open" });"#
                .replace("ALIAS", alias),
        );
    }
}

#[test]
fn collection_flow_short_circuit_keeps_collection_aliases() {
    for expression in [
        "(pick ? left : undefined) || right",
        "((pick ? left : undefined) && right) ?? left",
    ] {
        check_collection_write(
            &["mode", "pick"],
            &r#"const left = new Set<string>();
  const right = new Set<string>();
  const modes = EXPRESSION;
  modes.add("closed").add(draft.mode);
  s.found.push({ active: right.has("open") });"#
                .replace("EXPRESSION", expression),
        );
    }
}

#[test]
fn collection_flow_set_write_reaches_a_later_iteration() {
    check_collection_write(
        &["mode", "pick"],
        r#"const left = new Set<string>();
  const right = new Set<string>();
  let modes = left;
  for (const n of [1, 2]) {
    modes.add("closed").add(draft.mode);
    modes = pick ? left : right;
  }
  s.found.push({ active: right.has("open") });"#,
    );
}

#[test]
fn collection_flow_map_write_follows_multiple_loop_assignments() {
    check_collection_write(
        &["mode", "pick"],
        r#"const left = new Map<string, string>();
  const right = new Map<string, string>();
  let modes = left;
  let next = left;
  for (const n of [1, 2, 3]) {
    modes.set("first", "closed").set("next", draft.mode);
    modes = next;
    next = pick ? left : right;
  }
  s.found.push({ active: right.get("next") === "open" });"#,
    );
}

#[test]
fn collection_flow_loop_set_observation_reaches_scalar() {
    check_collection_write(
        &["mode"],
        r#"const left = new Set<string>();
  const right = new Set<string>();
  let modes = left;
  let active: boolean = false;
  for (const n of [1, 2]) {
    modes.add(draft.mode);
    active = right.has("open");
    modes = right;
  }
  s.found.push({ active });"#,
    );
}

#[test]
fn collection_flow_loop_map_observation_reaches_scalar() {
    check_collection_write(
        &["mode"],
        r#"const left = new Map<string, string>();
  const right = new Map<string, string>();
  let modes = left;
  let active: boolean = false;
  for (const n of [1, 2]) {
    modes.set("key", draft.mode);
    active = right.get("key") === "open";
    modes = right;
  }
  s.found.push({ active });"#,
    );
}

#[test]
fn collection_flow_loop_sink_reads_previous_write() {
    check_collection_write(
        &["mode", "pick"],
        r#"const left = new Set<string>();
  const right = new Set<string>();
  let modes = left;
  let next = left;
  for (const n of [1, 2, 3, 4]) {
    s.found.push({ active: right.has("open") });
    modes.add(draft.mode);
    modes = next;
    next = pick ? left : right;
  }"#,
    );
}

#[test]
fn collection_flow_loop_element_reads_previous_set_write() {
    check_collection_write(
        &["mode"],
        r#"const xs = new Set<string>();
  for (const x of [xs, xs]) {
    s.found.push({ active: x.has("open") });
    x.add(draft.mode);
  }"#,
    );
}

#[test]
fn collection_flow_loop_element_reads_previous_map_write() {
    check_collection_write(
        &["mode"],
        r#"const xs = new Map<string, string>();
  for (const x of [xs, xs]) {
    s.found.push({ active: x.get("key") === "open" });
    x.set("key", draft.mode);
  }"#,
    );
}

#[test]
fn collection_flow_callback_source_observes_previous_iteration_writes() {
    check_found_write(
        &["mode"],
        "{ flags: boolean[] }",
        r#"const flags = ["a", "b"].map((x, i, all) => {
    const seen = [...all].includes("open");
    all.push(draft.mode);
    return seen;
  });
  s.found.push({ flags });"#,
    );
}

#[test]
fn collection_flow_replays_literal_callback_source_without_captured_collections() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { found: { active: boolean }[] };
const add = handler<{ mode: string }, State>(({ mode }, s) => {
  const active = ["a", "b"].some((x, i, all) => {
    const seen = [...all].includes("open");
    all.push(mode);
    return seen;
  });
  s.found.push({ active });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to found" && flow.value.iter().any(|input| input.read == "mode")
    }));
}

#[test]
fn collection_flow_find_keeps_predicate_writes_to_the_match() {
    check_predicate_write("find");
}

#[test]
fn collection_flow_find_last_keeps_predicate_writes_to_the_match() {
    check_predicate_write("findLast");
}

fn check_predicate_write(method: &str) {
    check_collection_write(
        &["mode"],
        &r#"let titles: string[] = [];
  const chosen = [titles].METHOD(x => {
    x.push(mode);
    return true;
  }) ?? ["fallback"];
  const active = [...chosen].includes("open");
  s.found.push({ active });"#
            .replace("METHOD", method),
    );
}

#[test]
fn collection_flow_reducers_keep_seed_and_callback_arrays() {
    for method in ["reduce", "reduceRight"] {
        for (result, mutated) in [("acc", "titles"), ("other", "other")] {
            check_found_write(
                &["mode"],
                "{ titles: string[] }",
                &r#"let titles: string[] = [];
  let other: string[] = [];
  const row = { titles: [1, 2].METHOD((acc, n) => RESULT, titles) };
  MUTATED.push(draft.mode);
  s.found.push(row);"#
                    .replace("METHOD", method)
                    .replace("MUTATED", mutated)
                    .replace("RESULT", result),
            );
        }
        check_found_write(
            &["mode"],
            "{ titles: string[] }",
            &r#"let titles: string[] = [];
  const row = { titles: [titles].METHOD((acc, item) => acc) };
  titles.push(draft.mode);
  s.found.push(row);"#
                .replace("METHOD", method),
        );
    }
}

#[test]
fn collection_flow_helper_writes_reach_caller_aliases() {
    check_collection_write(
        &["mode"],
        r#"const insert = (xs: Set<string>, key: string) => { xs.add(key); };
  const modes = new Set<string>();
  insert(modes, draft.mode);
  s.found.push({ active: modes.has("open") });"#,
    );
    check_collection_write(
        &["mode"],
        r#"const insert = (xs: Map<string, string>, key: string) => { xs.set(key, "yes"); };
  const modes = new Map<string, string>();
  insert(modes, draft.mode);
  s.found.push({ active: modes.get("open") === "yes" });"#,
    );
    for (name, inputs) in [("titles", &["mode"][..]), ("other", &[][..])] {
        check_found_write(
            inputs,
            "{ titles: string[] }",
            &r#"const append = (xs: string[], key: string) => { xs.push(key); };
  let titles: string[] = [];
  let other: string[] = [];
  const row = { titles: ARRAY };
  append(titles, draft.mode);
  s.found.push(row);"#
                .replace("ARRAY", name),
        );
    }
}

/// Every way that the messages name has to compile.
#[test]
fn the_message_about_a_list_of_an_instance_names_what_compiles() {
    let source = |items: &str, shown: &str| {
        request(&format!(
            r#"import {{type Default, type InstanceRef, pattern, type PatternState, UI}} from '@commonfabric/pattern-language';
type Topic = InstanceRef<{{ count: number; items: {{ title: string }}[]; tags: string[]; pair?: {{ title: string }}[] }}>;
type State = {{ mine?: Topic; must: Topic; reqs: Default<{{ topic: Topic; near?: Topic }}[], []>; own: Default<{{ title: string }}[], []> }};
{items}
export default pattern((s: PatternState<State>) => {{ const near = s.mine; const {{ mine }} = s; return {{ [UI]: <div>{{{shown}}}</div> }}; }});"#
        ))
    };
    // The list of an instance that can be absent.
    let item = ".map((x) => <li>{x.title}</li>)";
    let listed = [
        "s.mine !== undefined && <ul>{s.mine.itemsITEM}</ul>",
        "s.mine && s.mine.itemsITEM",
        "s.mine?.itemsITEM",
        "(s.mine?.items ?? [])ITEM",
        "(s.mine?.items || [])ITEM",
        "(s.mine ? s.mine.items : [])ITEM",
        "(s.mine === undefined ? [] : s.mine.items).filter((x) => x.title !== \"\")ITEM",
        "(s.mine !== undefined ? s.mine.items : []).slice(0, 3)ITEM",
        "((s.mine && s.mine.items) || [])ITEM",
        "s.must.items.concat(s.mine?.items ?? [])ITEM",
        "Array.from(s.mine?.items ?? [])ITEM",
        "(s.mine?.items ?? []).toSorted((a, b) => (a.title < b.title ? -1 : 1)).slice(0, 3)ITEM",
        "[...(s.mine?.items ?? []), ...s.must.items]ITEM",
        "(near?.items ?? [])ITEM",
        "(mine?.items ?? [])ITEM",
        "<>{(s.mine?.items ?? [])ITEM}{(mine?.items ?? [])ITEM}</>",
        "(s.mine?.pair ?? [])ITEM",
        "(s.must.pair ?? [])ITEM",
        "(s.must.items ?? [])ITEM",
        "(s.mine?.tags ?? []).map((x) => <li>{x}</li>)",
    ];
    let rejected = listed.map(|shown| {
        let compiled = parity(&source("", &shown.replace("ITEM", item)));
        matches!(compiled, CompileResponse::Rejected(_)).then_some((shown, compiled))
    });
    let rejected: Vec<_> = rejected.into_iter().flatten().collect();
    assert!(rejected.is_empty(), "{rejected:#?}");
    // Elsewhere such a list needs a list of its own.
    let titles = "JSON.stringify(LIST.map((x) => x.title))";
    let near = titles.replace("LIST", "s.mine?.items");
    let message = refused(&source("", &near), "Type error").message;
    assert!(
        message.contains("`(s.topic?.items ?? []).map(…)`"),
        "{message}"
    );
    // The list of an instance in a row, and the way that the message names.
    for (shown, instance, list) in [
        ("row.topic.itemsITEM", "row.topic", "items"),
        ("(row.topic.pair ?? [])ITEM", "row.topic", "pair"),
        ("row.near && row.near.itemsITEM", "row.near", "items"),
        ("(row.near?.items ?? [])ITEM", "row.near", "items"),
        (
            "(row.near === undefined ? [] : row.near.items)ITEM",
            "row.near",
            "items",
        ),
    ] {
        let in_row = |shown: &str| format!("s.reqs.map((row) => <div>{{{shown}}}</div>)");
        let shown = in_row(&shown.replace("ITEM", item));
        let message = refused(&source("", &shown), "PLAN-61").message;
        let named = format!("list `{list}` of the instance `{instance}` in this place");
        assert!(message.contains(&named), "{shown}: {message}");
        // What the message says to write compiles.
        let advice: Vec<_> = message.split('`').skip(5).step_by(2).collect();
        let guard = if instance == "row.near" {
            advice[2]
        } else {
            ""
        };
        let items = advice[1].replace('…', "(x) => <li>{x.title}</li>");
        let compiled = parity(&source(&items, &in_row(&format!("{guard}{}", advice[0]))));
        assert!(
            !matches!(compiled, CompileResponse::Rejected(_)),
            "{message}: {compiled:?}"
        );
    }
    // Here the message would lose what the author wrote.
    for shown in [
        "(s.mine?.items ?? s.own).map((x) => <li>{x.title}</li>)",
        "(s.must.items && s.own).map((x) => <li>{x.title}</li>)",
        "(s.must.count > 1 ? s.must.items : []).filter((x) => x.title !== \"\").map((x) => <li>{x.title}</li>)",
    ] {
        let message = refused(&source("", shown), "PLAN-61").message;
        assert!(!message.contains("<Items"), "{shown}: {message}");
    }
}

#[test]
fn optional_instance_ref_lists_follow_only_constant_aliases() {
    let source = |bindings: &str, list: &str| {
        request(&format!(
            r#"import {{ type InstanceRef, pattern, type PatternState, UI }} from '@commonfabric/pattern-language';
type Board = InstanceRef<{{ items: {{ title: string }}[] }}>;
type State = {{ mine?: Board; other?: Board }};
export default pattern((s: PatternState<State>) => {{
  {bindings}
  return {{ [UI]: <div><>
    {{(s.mine?.items ?? []).map(x => <p>{{x.title}}</p>)}}
    {{({list} ?? []).map(x => <p>{{x.title}}</p>)}}
  </></div> }};
}});"#
        ))
    };
    accepted(&source("const { mine: board } = s;", "board?.items"));
    refused(
        &source("let { mine } = s; mine = s.other;", "mine?.items"),
        "Type error",
    );
    refused(&source("", r#"s.mine?.["items"]"#), "PLAN-61");
    // A chain beyond the resolver's depth bound cannot stand for a field.
    let mut bindings = String::from("const a0 = s.mine;");
    for i in 1..=66 {
        bindings.push_str(&format!("const a{i} = a{};", i - 1));
    }
    refused(&source(&bindings, "a66?.items"), "PLAN-61");
}

#[test]
fn the_message_about_a_list_of_the_state_names_what_compiles() {
    let source = |helper: &str, body: &str| {
        request(&format!(
            r#"import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Row = {{ title: string }};
type State = {{ rows: Default<Row[], []>; tags: Default<string[], []> }};
{helper}
const add = handler<{{ title: string }}, State>(({{ title }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ add: add(s) }}));"#
        ))
    };
    let refusal = |helper: &str, body: &str| refused(&source(helper, body), "PLAN-61").message;
    let grow = "const grow = (tags: string[], tag: string) => { tags.push(tag); };";
    let message = refusal(grow, "grow(s.tags, title);");
    for part in [
        "`s.rows.push(row)` in the handler or in a function declared in the handler",
        "`s.tags = [...s.tags, tag]`",
        "`const copy = xs.slice()`",
    ] {
        assert!(message.contains(part), "{message}");
    }
    let add = "const put = (s: PatternState<State>, title: string) => { s.rows.push({ title }); };";
    let message = refusal(add, "put(s, title);");
    assert!(
        message.contains("Declare the function in the handler"),
        "{message}"
    );

    let replace =
        "const put = (s: PatternState<State>, tag: string) => { s.tags = [...s.tags, tag]; };";
    let copy = "const longest = (xs: string[]) => { const copy = xs.slice(); copy.push('a'); return copy.length; };";
    let row = "const row = (title: string): Row => ({ title: title.trim() });";
    for (helper, body) in [
        ("", "s.rows.push({ title });"),
        (
            "",
            "const put = (title: string) => { s.rows.push({ title }); }; put(title);",
        ),
        (row, "s.rows.push(row(title));"),
        (replace, "put(s, title);"),
        (copy, "if (longest(s.tags) > 3) throw new Error('full');"),
    ] {
        accepted(&source(helper, body));
    }
}

/// A row type that two lists share names neither of them, so a field of the type
/// holds a copy.
#[test]
fn a_comparison_with_a_copy_of_a_row_says_how_to_hold_the_row() {
    let source = |other: &str, link: &str, body: &str| {
        request(&format!(
            r#"import {{handler, isUnavailable, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
interface Task {{ title: string }}
interface Chore {{ title: string; hours: number }}
interface Link {{ task: {link} }}
type State = {{ tasks: Default<Task[], []>; others: Default<{other}[], []>; links: Default<Link[], []>; found: Default<number, 0> }};
const find = handler<void, State>((_, s) => {{ for (const link of s.links) {{ {body} }} }});
export default pattern((s: PatternState<State>) => ({{ find: find(s) }}));"#
        ))
    };
    let compare = "if (s.tasks.find((t) => t === link.task)) s.found += 1;";
    accepted(&source("Chore", "Task", compare));
    let d = refused(&source("Task", "Task", compare), "PLAN-61");
    assert!(d.message.contains("only one list uses"), "{d:?}");
    let missing = "if (isUnavailable(link.task.title)) s.found += 1;";
    accepted(&source("Chore", "Task", missing));
    let d = refused(&source("Task", "Task", missing), "PLAN-14");
    assert!(d.message.contains("only one list uses"), "{d:?}");
    // A row that the handler copied is another case, and so are two records.
    for (body, advice) in [
        (
            "const copy = { ...link }; if (copy === link) s.found += 1;",
            "a.name === b.name",
        ),
        (
            "const a = { x: 1 }; const b = { x: 1, y: s.found }; if (a === b) s.found += 1;",
            "different types",
        ),
    ] {
        let d = refused(&source("Chore", "Task", body), "PLAN-61");
        assert!(d.message.contains(advice), "{d:?}");
    }
}

#[test]
fn helper_early_return_of_state_array_rejects_push() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { titles: string[] };
const add = handler<{ mode: string; pick: boolean }, State>((draft, s) => {
  const choose = (x: string[], y: string[], flag: boolean): string[] => {
    if (flag) return x;
    return y;
  };
  let local: string[] = [];
  choose(s.titles, local, draft.pick).push(draft.mode);
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let error = refused(&request(source), "PLAN-61");
    assert!(
        error
            .message
            .contains("can change only an array that this function made"),
        "{error:?}"
    );
}

#[test]
fn collection_reads_include_receiver_writes_during_argument_evaluation() {
    for body in [
        r#"const insert = (xs: Set<string>, key: string): string => {
    xs.add(key);
    return "open";
  };
  const modes = new Set<string>();
  s.found.push({ active: modes.has(insert(modes, draft.mode)) });"#,
        r#"const insert = (xs: Map<string, string>, key: string): string => {
    xs.set(key, "yes");
    return "open";
  };
  const modes = new Map<string, string>();
  s.found.push({ active: modes.get(insert(modes, draft.mode)) === "yes" });"#,
        r#"const insert = (xs: string[], key: string): string => {
    xs.push(key);
    return "open";
  };
  let modes: string[] = [];
  s.found.push({ active: modes.includes(insert(modes, draft.mode)) });"#,
    ] {
        check_collection_write(&["mode"], body);
    }
}

fn check_insert_flow(row: &str, body: &str) {
    check_found_write(
        &["mode"],
        row,
        &format!(
            r#"const insert = (xs: string[], key: string): string => {{
    xs.push(key);
    return "closed";
  }};
  let titles: string[] = [];
  {body}"#
        ),
    );
}

#[test]
fn collection_flow_concat_observes_later_argument_writes() {
    check_insert_flow(
        "{ active: boolean }",
        r#"let prefix: string[] = [];
  s.found.push({ active: prefix.concat(titles, insert(titles, draft.mode)).includes("open") });"#,
    );
}

#[test]
fn collection_flow_spread_keeps_only_writes_to_shared_elements() {
    for (result, inputs) in [("snapshot", &[][..]), ("copy.at(0) ?? []", &["mode"][..])] {
        check_found_write(
            inputs,
            "{ titles: string[] }",
            &r#"const insert = (xs: string[], key: string): string => {
    xs.push(key);
    return "closed";
  };
  let titles: string[] = [];
  const groups = [titles];
  const copy = [...groups, ["last"]];
  const snapshot = [...titles, insert(titles, draft.mode)];
  s.found.push({ titles: RESULT });"#
                .replace("RESULT", result),
        );
    }
}

#[test]
fn collection_flow_set_snapshots_keep_only_prior_writes() {
    for body in [
        r#"const groups = new Set<string>();
  groups.add(draft.mode);
  const copy = [...groups, "last"];"#,
        r#"const groups = new Set([String(draft.mode)]);
  const copy = Array.from(groups);"#,
    ] {
        check_found_write(
            &["mode"],
            "{ groups: string[] }",
            &format!(
                r#"{body}
  groups.add(String(pick));
  s.found.push({{ groups: copy }});"#
            ),
        );
    }
}

#[test]
fn collection_flow_map_value_can_mutate_a_shared_array() {
    check_insert_flow(
        "{ titles: string[] }",
        r#"const groups = new Map<string, string>();
  groups.set("first", insert(titles, draft.mode));
  s.found.push({ titles });"#,
    );
}

#[test]
fn collection_flow_map_snapshots_keep_keys_and_values_separate() {
    for (source, shared) in [
        ("groups.values()", true),
        ("groups.keys()", false),
        ("groups.entries().map(([k, v]) => v)", true),
        ("[...groups].map(([k, v]) => v)", true),
        ("Array.from(groups, ([k, v]) => k)", false),
    ] {
        check_found_write(
            if shared { &["mode"] } else { &[] },
            if shared {
                "{ groups: string[][] }"
            } else {
                "{ groups: string[] }"
            },
            &r#"let titles: string[] = [];
  const groups = new Map<string, string[]>();
  groups.set("first", titles);
  const copy = SOURCE;
  titles.push(draft.mode);
  groups.set(String(pick), []);
  s.found.push({ groups: copy });"#
                .replace("SOURCE", source),
        );
    }
}

#[test]
fn collection_flow_nested_concat_observes_later_argument_writes() {
    check_insert_flow(
        "{ groups: string[][] }",
        r#"let prefix: string[][] = [];
  s.found.push({ groups: prefix.concat([titles], [[insert(titles, draft.mode)]]) });"#,
    );
}

#[test]
fn collection_flow_push_observes_later_argument_writes() {
    check_insert_flow(
        "{ groups: string[][] }",
        r#"let groups: string[][] = [];
  groups.push(titles, [insert(titles, draft.mode)]);
  s.found.push({ groups });"#,
    );
}

#[test]
fn collection_flow_record_observes_later_field_writes() {
    check_insert_flow(
        "{ titles: string[]; label: string }",
        r#"const row = { titles, label: insert(titles, draft.mode) };
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_inline_row_observes_later_field_writes() {
    check_insert_flow(
        "{ titles: string[]; label: string }",
        "s.found.push({ titles, label: insert(titles, draft.mode) });",
    );
}

#[test]
fn collection_flow_array_observes_later_element_writes() {
    check_insert_flow(
        "{ groups: string[][] }",
        "s.found.push({ groups: [titles, [insert(titles, draft.mode)]] });",
    );
}

#[test]
fn collection_flow_tuple_observes_later_element_writes() {
    check_insert_flow(
        "{ pair: [string[], string] }",
        r#"const pair: [string[], string] = [titles, insert(titles, draft.mode)];
  s.found.push({ pair });"#,
    );
}

#[test]
fn collection_flow_tagged_union_retains_payload_arrays() {
    let holder =
        r#"{ item: { kind: "list"; titles: string[] } | { kind: "archive"; titles: string[] } }"#;
    for (row, value) in [
        (holder, "holder"),
        ("{ titles: string[] }", "{ titles: holder.item.titles }"),
    ] {
        check_found_write(
            &["mode"],
            row,
            &r#"let titles: string[] = [];
  const holder: HOLDER = { item: { kind: "list", titles } };
  const row = VALUE;
  titles.push(draft.mode);
  s.found.push(row);"#
                .replace("HOLDER", holder)
                .replace("VALUE", value),
        );
    }
}

#[test]
fn collection_flow_projected_field_retains_its_own_array() {
    for (name, inputs) in [("titles", &["mode"][..]), ("other", &[][..])] {
        check_found_write(
            inputs,
            "{ titles: string[] }",
            &r#"let titles: string[] = [];
  let other: string[] = [];
  const holder = { titles, other };
  const row = { titles: holder.FIELD };
  titles.push(draft.mode);
  s.found.push(row);"#
                .replace("FIELD", name),
        );
    }
}

#[test]
fn collection_flow_projected_map_value_retains_its_array() {
    check_found_write(
        &["mode"],
        "{ titles: string[] }",
        r#"let titles: string[] = [];
  const lookup = new Map<string, string[]>();
  lookup.set("key", titles);
  const row = { titles: lookup.get("key") ?? ["fallback"] };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_projected_spread_element_retains_its_array() {
    check_found_write(
        &["mode"],
        "{ titles: string[] }",
        r#"let titles: string[] = [];
  const groups = [titles];
  const copy = [...groups];
  const row = { titles: copy.at(0) ?? ["fallback"] };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_projected_slice_retains_element_arrays() {
    check_found_write(
        &["mode"],
        "{ groups: { titles: string[] }[] }",
        r#"let titles: string[] = [];
  const groups = [{ titles }];
  const row = { groups: groups.slice() };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_shallow_copies_exclude_later_appends_to_the_source() {
    for copy in ["groups.slice()", "[...groups]"] {
        check_found_write(
            &[],
            "{ groups: { titles: string[] }[] }",
            &r#"let groups: { titles: string[] }[] = [];
  const row = { groups: COPY };
  groups.push({ titles: [draft.mode] });
  s.found.push(row);"#
                .replace("COPY", copy),
        );
    }
}

#[test]
fn collection_flow_map_projection_follows_loop_carried_values() {
    check_found_write(
        &["mode"],
        "{ titles: string[] }",
        r#"let titles: string[] = [];
  let selected: string[] = [];
  const lookup = new Map<string, string[]>();
  for (const n of [1, 2]) {
    lookup.set("key", selected);
    selected = titles;
  }
  const row = { titles: lookup.get("key") ?? ["fallback"] };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_record_push_reads_current_array_contents() {
    check_found_write(
        &["mode"],
        "{ titles: string[] }",
        r#"let titles: string[] = [];
  const row = { titles };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_record_push_reads_nested_array_contents() {
    check_found_write(
        &["mode"],
        "{ groups: { titles: string[] }[] }",
        r#"let titles: string[] = [];
  const row = { groups: [{ titles }] };
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_record_tracks_arrays_added_after_construction() {
    check_found_write(
        &["mode"],
        "{ groups: { titles: string[] }[] }",
        r#"let titles: string[] = [];
  let groups: { titles: string[] }[] = [];
  const row = { groups };
  groups.push({ titles });
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_record_tracks_arrays_captured_on_later_iterations() {
    check_found_write(
        &["mode"],
        "{ groups: { titles: string[] }[] }",
        r#"let titles: string[] = [];
  let later: string[] = [];
  let groups: { titles: string[] }[] = [];
  const row = { groups };
  for (const n of [1, 2]) {
    groups.push({ titles });
    titles = later;
  }
  later.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_record_keeps_the_captured_allocation_after_reassignment() {
    check_found_write(
        &[],
        "{ titles: string[] }",
        r#"let titles: string[] = [];
  const row = { titles };
  titles = [];
  titles.push(draft.mode);
  s.found.push(row);"#,
    );
}

#[test]
fn collection_flow_loop_leaves_independently_assigned_collections_alone() {
    check_collection_write(
        &[],
        r#"const left = new Set<string>();
  const right = new Set<string>();
  const other = new Set<string>();
  let modes = left;
  let separate = new Set<string>();
  for (const n of [1, 2]) {
    modes.add("closed").add(draft.mode);
    modes = pick ? left : right;
    separate = other;
  }
  s.found.push({ active: other.has("open") });"#,
    );
}

#[test]
fn scalar_state_arrays_reject_in_place_push() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { titles: string[] };
const add = handler<{}, State>((_, s) => {
  BODY
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    for body in [
        r#"let a: string[] = []; for (const n of [1, 2]) { a.push("x"); a = s.titles; }"#,
        r#"let a: string[] = [];
  let b: string[] = [];
  for (const n of [1, 2, 3]) { a.push("x"); a = b; b = s.titles; }"#,
        r#"const holder = { titles: s.titles }; const a = holder.titles; a.push("x");"#,
        r#"const lookup = new Map<string, string[]>();
  lookup.set("key", s.titles);
  const a = lookup.get("key") ?? ["local"]; a.push("x");"#,
        r#"const append = (xs: string[]) => { xs.push("x"); }; append(s.titles);"#,
        r#"let local: string[] = [];
  const selected = [1, 2].reduce((acc, n) => s.titles, local);
  selected.push("x");"#,
        r#"s.titles.push("x");"#,
        r#"const titles = s.titles; titles.push("x");"#,
        r#"const length = s.titles.push("x");"#,
        r#"const titles = s.titles.length ? s.titles : ["local"]; titles.push("x");"#,
        r#"const titles = (s.titles.length ? s.titles : undefined) ?? ["local"]; titles.push("x");"#,
    ] {
        let error = refused(&request(&source.replace("BODY", body)), "PLAN-61");
        assert!(
            error
                .message
                .contains("can change only an array that this function made"),
            "{error:?}"
        );
    }
}

#[test]
fn singleton_enum_columns_keep_the_source_input() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { mode: "closed" | "open" }[] };
const add = handler<{ mode: "open" }, State>(({ mode }, s) => {
  const draft: { mode: "open" } = { mode };
  s.items.push(draft);
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to items" && flow.value.iter().any(|input| input.read == "mode")
    }));
}

#[test]
fn optional_fallback_keeps_both_inputs() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { title?: string }[] };
const add = handler<{ note?: string; backup?: string }, State>(({ note, backup }, s) => {
  s.items.push({ title: note ? PRESENT : backup });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    for present in ["note", "String(note)"] {
        let (compiled, _) = accepted(&request(&source.replace("PRESENT", present)));
        for name in ["note", "backup"] {
            assert!(compiled.flows.iter().any(|flow| {
                flow.sink == "write to items" && flow.value.iter().any(|input| input.read == name)
            }));
        }
    }
}

#[test]
fn guarded_string_results_accept_required_fallbacks() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { title: string }[] };
const add = handler<{ note?: string }, State>(({ note }, s) => {
  s.items.push({ title: note ? PRESENT : "fallback" });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    for present in ["note", "String(note)"] {
        accepted(&request(&source.replace("PRESENT", present)));
    }
}

#[test]
fn optional_singleton_enum_columns_keep_the_source_input() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { mode?: "closed" | "open" }[] };
const add = handler<{ mode?: "open" }, State>(({ mode }, s) => {
  const draft: { mode?: "open" } = { mode };
  s.items.push({ mode: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    let (compiled, _) = accepted(&request(source));
    assert!(compiled.flows.iter().any(|flow| {
        flow.sink == "write to items" && flow.value.iter().any(|input| input.read == "mode")
    }));
}

#[test]
fn optional_enum_columns_accept_only_the_cases_left_by_a_guard() {
    let source = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { items: { mode?: "closed" | "open" }[] };
const add = handler<{ mode: "archived" | "closed" | "open" }, State>(({ mode }, s) => {
  if (mode !== "archived") s.items.push({ mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s) }));"#;
    accepted(&request(source));
}

#[test]
fn regression_loop_exits() {
    use commonfabric_core_ir::plan::Exit;
    let (_, plan) = accepted(&request(
        r#"import {handler, pattern, type PatternState} from "@commonfabric/pattern-language";
type State = { items: {name:string; done:boolean}[] };
const change = handler<void, State>((_, s) => {
  for (const r of s.items) { r.done = true; return; }
});
const abort = handler<void, State>((_, s) => {
  for (const r of s.items) { r.done = true; throw new Error("stop"); }
});
function first(xs: string[]): string { for (const x of xs) { return x; } return "none"; }
export default pattern((s: PatternState<State>) => ({
  change: change(s), abort: abort(s), name: first(s.items.map(r => r.name))
}));"#,
    ));
    for expected in ["void", "fault", "value"] {
        assert!(
            plan.functions.iter().any(|fun| fun.body.contains_op(|op| {
                let Operation::Loop { body, .. } = op else {
                    return false;
                };
                matches!(
                    (&body.exit, expected),
                    (Exit::Return { value: None }, "void")
                        | (Exit::Return { value: Some(_) }, "value")
                        | (Exit::Fault { .. }, "fault")
                )
            })),
            "{expected}"
        );
    }
}

#[test]
fn regression_optional_chain_guards_each_link() {
    let (_, plan) = accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
type State = { a?: { b?: { c?: { d: string } } } };
export default pattern((s: PatternState<State>) => ({ value: s.a?.b?.c?.d ?? "absent" }));"#,
    ));
    use commonfabric_core_ir::plan::Exit;
    assert!(!plan.functions.iter().any(|fun| fun.body.contains_op(
        |op| matches!(op,Operation::If {no,..} if matches!(no.body.exit,Exit::InvalidValue))
    )));
}

#[test]
fn regression_guest_presence_input() {
    let mut req = guest_request();
    req.modules.remove("contract.ts");
    req.modules.remove("assets/a.png");
    req.modules.insert("main.tsx".into(), r#"import {pattern, type PatternState, type Presence, present, guest, UI} from "@commonfabric/pattern-language";
type Point = { name:string; x:number; y:number; focus:string };
interface BoardContract { inputs: { pointers: Point[] }; verbs: {} }
const Board = guest<BoardContract>({document:"./index.html",script:"./guest.js"});
export default pattern((s: PatternState<{pointer: Presence<Point>}>) => ({
  [UI]: <Board pointers={present(s.pointer).map(entry => entry.value)} />
}));"#.into());
    let (_, plan) = accepted(&req);
    let loops = std::cell::Cell::new(0);
    for fun in &plan.functions {
        fun.body.contains_op(|op| {
            if matches!(op, Operation::Loop { .. }) {
                loops.set(loops.get() + 1);
            }
            false
        });
    }
    assert_eq!(
        loops.get(),
        1,
        "the projected records already match the guest contract"
    );
    assert!(plan.interface.queries.is_empty());
    assert!(plan.queries.values().any(|q| q.reads_presence()));

    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("[UI]:", "pointers: present(s.pointer), [UI]:");
    let diagnostic = refused(&req, "LANG-132");
    assert_eq!(diagnostic.line, 6);
    assert!(diagnostic.message.contains("pointers"));
}

#[test]
fn mixed_optional_chain() {
    accepted(&request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
type State = { a?: { b: { c: string } } };
export default pattern((s: PatternState<State>) => ({ value: s.a?.b.c ?? "absent" }));"#,
    ));
}

#[test]
fn optional_instance_ref_export_lowers_and_verifies() {
    use commonfabric_core_ir::plan::{RefKind, TypeDef};
    let (_, plan) = accepted(&request(
        r#"import {pattern,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
interface ProfileView { profile?: { displayName: string } }
interface Entry { target: InstanceRef<ProfileView>; retired: boolean }
interface State { entries: Default<Entry[], []>; chosen?: Entry }
export default pattern((s: PatternState<State>) => {
  const picked = s.chosen ?? s.entries.find((e) => !e.retired);
  return { profile: picked?.target };
});"#,
    ));
    let output = plan
        .interface
        .outputs
        .values()
        .find(|o| o.name.current.index_key() == b"profile")
        .expect("profile export");
    let field = output.fields.values().next().expect("export field");
    let inner = match plan.types[field.ty.ty.0 as usize] {
        TypeDef::Optional { value } => value,
        _ => field.ty.ty,
    };
    assert!(matches!(
        plan.types[inner.0 as usize],
        TypeDef::Reference {
            kind: RefKind::Instance { .. }
        }
    ));
}

#[test]
fn collection_defaults_require_plain_rows_and_matching_inputs() {
    use commonfabric_core_ir::plan::{Literal, RowKind};
    let source = r#"import { type Default, pattern, type PatternState } from "@commonfabric/pattern-language";
type Book = { title: string; copies: number; read: boolean; status?: "new" | "used" };
type State = { books: Default<Book[], [{ title: "Dawn"; copies: 2; read: false; status: "new" }, { title: "Dusk"; copies: 1; read: true }]> };
export default pattern((s: PatternState<State>) => ({ titles: s.books.map(b => b.title) }));"#;
    let (_, plan) = accepted(&request(source));
    let (&id, defaults) = plan
        .interface
        .collection_defaults
        .first_key_value()
        .unwrap();
    assert_eq!(defaults.rows.len(), 2);
    for duplicate in [false, true] {
        let mut changed = plan.clone();
        let rows = &mut changed
            .interface
            .collection_defaults
            .get_mut(&id)
            .unwrap()
            .rows;
        let Literal::Record { fields } = &mut rows[0] else {
            panic!()
        };
        if duplicate {
            fields[1].field = fields[0].field;
        } else {
            fields.swap(0, 1);
        }
        assert!(verify_plan(&changed).is_err());
    }
    let mut changed = plan.clone();
    changed
        .interface
        .collection_defaults
        .get_mut(&id)
        .unwrap()
        .rows[0] = Literal::Record { fields: vec![] };
    assert!(verify_plan(&changed).is_err());
    let mut changed = plan.clone();
    changed.inputs.get_mut(&defaults.input).unwrap().default = None;
    assert!(verify_plan(&changed).is_err());
    let mut changed = plan.clone();
    changed.relations.get_mut(&id).unwrap().scope = Scope::PerUser;
    assert!(verify_plan(&changed).is_err());
    let mut changed = plan.clone();
    changed.relations.get_mut(&id).unwrap().kind = RowKind::Statement {
        subject: *plan.relations[&id].fields.keys().next().unwrap(),
    };
    assert!(verify_plan(&changed).is_err());
    for replacement in [
        "",
        "copies: number;",
        "copies: true;",
        "copies: 1; other: 2;",
    ] {
        let source = source.replace("copies: 2;", replacement);
        assert!(
            matches!(
                compile_in_process(&request(&source)),
                CompileResponse::Rejected(_)
            ),
            "{source}"
        );
    }
}

#[test]
fn collection_defaults_reject_collaborative_text_columns() {
    let source = r#"import { type Default, pattern, type PatternState, type Text } from "@commonfabric/pattern-language";
type Book = { title: Text };
type State = { books: Default<Book[], [{ title: "Dawn" }]> };
export default pattern((s: PatternState<State>) => ({ count: s.books.length }));"#;
    let diagnostic = refused(&request(source), "Type error");
    assert!(diagnostic.message.contains("Use string for title"));
}

#[test]
fn collection_defaults_reject_rows_of_one_person() {
    let source = r#"import { type Default, pattern, type PatternState, type PerUser } from "@commonfabric/pattern-language";
type State = { books: PerUser<Default<{ title: string }[], [{ title: "Dawn" }]>> };
export default pattern((s: PatternState<State>) => ({ count: s.books.length }));"#;
    let diagnostic = refused(&request(source), "PLAN-50");
    let message = "starting rows require a per-space collection of plain scalar fields";
    assert!(diagnostic.message.contains(message), "{diagnostic:?}");
}

#[test]
fn collection_defaults_reject_linked_children() {
    let mut request = composites::home();
    let child = request.modules.get_mut("library.tsx").unwrap();
    *child = child
        .replace("type PatternState,", "type PatternState, type Default,")
        .replace(
            "items:Favorite[]",
            r#"items:Favorite[]; books:Default<{title:string}[],[{title:"Dawn"}]>"#,
        );
    let diagnostic = refused(&request, "PLAN-50");
    assert!(diagnostic.message.contains(
        "declares starting rows, which only an entry pattern or the root of a new space can do"
    ));
    assert_ne!((diagnostic.line, diagnostic.column), (1, 1));
}

/// A shop whose handler creates a bakery with the arguments `call`.
fn bakery(list: &str, call: &str) -> CompileRequest {
    request(
        &r#"import { type Confidential, type CurrentPrincipal, type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, type PerUser, type Statement, UI } from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
interface Shown { total: number }
interface Review { text: string }
interface Sealed { text: Confidential<string, Own> }
interface Visit { text: string; private: Confidential<string, Own> }
interface Guest { visitor: InstanceRef<Shown> }
interface Menu { title: string }
interface Dish { text: string; menu?: Menu }
interface Course { text: string; from?: { menus: Menu[] } }
interface Reply { text: string; parent?: Reply }
interface Said extends Statement { text: string }
interface Rating { text: string; stars: Default<number, 3>; by?: string; at?: { place: string }; taste?: "good" | "bad" }
type Inner = { name: string; menus: Default<Menu[], []>; reviews: LIST };
export const Bakery = pattern((s: PatternState<Inner>) => ({ total: s.reviews.length, [UI]: <p>{s.name}</p> }));
interface Kind { make: PatternRef<{ name: string; reviews: Review[] }, Shown> }
type State = { bakeries: Default<{ bakery: InstanceRef<Shown> }[], []>; kinds: Default<Kind[], []>; mine: Default<Review[], []> };
const create = handler<{ text: string }, State>(({ text }, s) => {
  CALL
});
export default pattern((s: PatternState<State>) => ({
  create: create(s), totals: s.bakeries.map((b) => b.bakery.total), mine: s.mine.length, kinds: s.kinds.length,
}));"#
            .replace("LIST", list)
            .replace("CALL", call),
    )
}

// DATA-32. The argument names the collection and its columns by the
// permanent IDs of the new instance's plan.
#[test]
fn a_created_instance_takes_its_first_rows_as_a_record_of_its_collection() {
    use commonfabric_core_ir::plan::{FieldType, SubPlanTarget};
    use commonfabric_core_verify::{InstalledPlan, verify_plan, verify_plan_with_imports};
    let (compiled, plan) = linked(&bakery(
        "Default<Review[], []>",
        r#"const bakery: InstanceRef<Shown> = Bakery({ name: "Rye", reviews: [{ text }] });
  s.bakeries.push({ bakery });"#,
    ));
    let lock = &compiled.updated_lock;
    let (_, &relation) = lock
        .relations
        .active
        .iter()
        .find(|(path, _)| path.ends_with("#Bakery.reviews"))
        .unwrap_or_else(|| panic!("{:?}", lock.relations.active));
    let column = lock.fields[&relation].active["text"];
    let (argument, row) = plan
        .types
        .iter()
        .enumerate()
        .find_map(|(i, ty)| match ty {
            TypeDef::Record { fields } if fields.len() == 1 => {
                match plan.types[fields.get(&relation)?.ty.0 as usize] {
                    TypeDef::Array { element } => Some((i, element.0 as usize)),
                    _ => None,
                }
            }
            _ => None,
        })
        .expect("a record of the collection");
    assert!(matches!(&plan.types[row], TypeDef::Record { fields } if fields.keys().eq([&column])));

    // The verifier compares the argument with the installed collection.
    assert_eq!(compiled.links.len(), 1);
    let (child, _) = decode_hashed_executable(&compiled.links[0].plan_bytes).unwrap();
    let check = |plan: &ExecutablePlan, child: &ExecutablePlan| {
        let hash = verify_plan(child).unwrap().hash();
        let child = InstalledPlan::from_executable(child.clone(), hash).unwrap();
        let mut plan = plan.clone();
        for sub in plan.sub_plans.values_mut() {
            sub.target = SubPlanTarget::Plan { hash };
        }
        verify_plan_with_imports(&plan, &[&child]).map(|_| ())
    };
    check(&plan, &child).unwrap();
    let flag = TypeId(plan.types.len() as u32);
    let forge = |edit: &dyn Fn(&mut Vec<TypeDef>)| {
        let mut plan = plan.clone();
        plan.types.push(TypeDef::Bool);
        edit(&mut plan.types);
        plan
    };
    let record =
        |types: &mut Vec<TypeDef>, at: usize, edit: &dyn Fn(u32, &mut FieldType) -> u32| {
            if let TypeDef::Record { fields } = &mut types[at] {
                *fields = std::mem::take(fields)
                    .into_iter()
                    .map(|(id, mut field)| (edit(id, &mut field), field))
                    .collect();
            }
        };
    for (name, forged) in [
        (
            "another relation",
            forge(&|types| record(types, argument, &|id, _| id + 1)),
        ),
        (
            "another column",
            forge(&|types| record(types, row, &|id, _| id + 1)),
        ),
        (
            "an optional required column",
            forge(&|types| {
                record(types, row, &|id, field| {
                    field.optional = true;
                    id
                });
            }),
        ),
        (
            "another column type",
            forge(&|types| {
                record(types, row, &|id, field| {
                    field.ty = flag;
                    id
                });
            }),
        ),
    ] {
        assert!(check(&forged, &child).is_err(), "{name}");
    }

    // A collection that restricts its rows takes none from a creator, even
    // when its columns are the same.
    for (list, takes_rows) in [
        ("Default<Review[], []>", true),
        ("PerUser<Default<Review[], []>>", false),
        ("Confidential<Default<Review[], []>, Own>", false),
        ("Default<Sealed[], []>", false),
    ] {
        let (compiled, _) = linked(&bakery(
            list,
            r#"const bakery: InstanceRef<Shown> = Bakery({ name: "Rye" });
  s.bakeries.push({ bakery });"#,
        ));
        let (child, _) = decode_hashed_executable(&compiled.links[0].plan_bytes).unwrap();
        let lock = &compiled.updated_lock;
        assert_eq!(lock.fields[&relation].active["text"], column, "{list}");
        assert_eq!(check(&plan, &child).is_ok(), takes_rows, "{list}");
    }
}

// DATA-32, LANG-59. A list that the handler writes out travels as a record of
// its collection. The handler's own collection travels as a reference.
#[test]
fn a_creation_takes_each_form_of_a_list() {
    let ratings = "Default<Rating[], []>";
    for (list, reviews, written) in [
        (ratings, "[]", true),
        (ratings, "[{ text }]", true),
        (
            ratings,
            r#"[{ text, stars: 5, by: text, at: { place: text }, taste: "good" }]"#,
            true,
        ),
        (
            ratings,
            r#"[{ text, by: text === "" ? undefined : text }]"#,
            true,
        ),
        (ratings, r#"text === "" ? [] : [{ text }]"#, true),
        (ratings, r#"text === "" ? undefined : [{ text }]"#, true),
        (ratings, "s.mine.map((row) => ({ text: row.text }))", true),
        (
            ratings,
            r#"[{ text }, ...s.mine.filter((row) => row.text !== text).map((row) => ({ text: row.text }))]"#,
            true,
        ),
        (
            ratings,
            r#"text.split(" ").map((text) => ({ text }))"#,
            true,
        ),
        ("Rating[]", "[{ text }]", true),
        ("Review[]", "s.mine", false),
    ] {
        let call = format!(
            r#"const bakery: InstanceRef<Shown> = Bakery({{ name: "Rye", reviews: {reviews} }});
  s.bakeries.push({{ bakery }});"#
        );
        let mut shop = bakery(list, &call);
        if !written {
            let source = shop.modules.values_mut().next().unwrap();
            *source = source.replace("mine: Default<Review[], []>", "mine: Review[]");
        }
        let (compiled, plan) = linked(&shop);
        let lock = &compiled.updated_lock;
        let input =
            commonfabric_core_ir::plan::InputId(lock.exports.active["input:entry#Bakery.reviews"]);
        let types = plan
            .functions
            .iter()
            .filter_map(|function| {
                let instructions = &function.body.instructions;
                instructions.iter().find_map(|step| match &step.operation {
                    Operation::InstanceCreate { bindings, .. } => {
                        Some((function, bindings[&input]))
                    }
                    _ => None,
                })
            })
            .map(|(function, value)| {
                // A shared collection is a parameter of the handler.
                let step = (value.0 as usize).checked_sub(function.body.parameters.len())?;
                function.body.instructions.get(step)?.result
            })
            .collect::<Vec<_>>();
        assert_eq!(types.len(), 1, "{reviews}: {types:?}");
        let record =
            types[0].is_some_and(|ty| matches!(plan.types[ty.0 as usize], TypeDef::Record { .. }));
        assert_eq!(record, written, "{list} {reviews}");
    }
}

#[test]
fn two_handlers_write_first_rows_of_one_type() {
    let call = |rows: &str| {
        format!(
            r#"const bakery: InstanceRef<Shown> = Bakery({{ name: "Rye", reviews: {rows} }});
  s.bakeries.push({{ bakery }});"#
        )
    };
    let mut shop = bakery("Default<Review[], []>", &call("[{ text }]"));
    let source = shop.modules.values_mut().next().unwrap();
    let second = format!(
        "const again = handler<{{ text: string }}, State>(({{ text }}, s) => {{ {} }});\nexport default",
        call("[{ text }, { text }]")
    );
    *source = source
        .replace("export default", &second)
        .replace("create: create(s),", "create: create(s), again: again(s),");
    let (_, plan) = linked(&shop);
    let written = plan.functions.iter().filter_map(|function| {
        let steps = &function.body.instructions;
        let created = steps.iter().find_map(|step| match &step.operation {
            Operation::InstanceCreate { bindings, .. } => Some(bindings),
            _ => None,
        })?;
        let mut results = created.values().filter_map(|value| {
            let step = (value.0 as usize).checked_sub(function.body.parameters.len())?;
            Some(steps[step].result?.0)
        });
        results.find(|&ty| matches!(plan.types[ty as usize], TypeDef::Record { .. }))
    });
    let written: Vec<_> = written.collect();
    assert_eq!(written.len(), 2);
    assert_eq!(written[0], written[1]);
}

#[test]
fn a_creation_names_what_to_write_instead_of_an_unsupported_list() {
    let create = |reviews: &str| {
        format!(
            r#"const bakery: InstanceRef<Shown> = Bakery({{ name: "Rye", reviews: {reviews} }});
  s.bakeries.push({{ bakery }});"#
        )
    };
    let verb = "Leave `reviews` out, and add the rows through a verb of the new instance.";
    for (list, call, rule, message) in [
        (
            "Default<Visit[], []>",
            create("[{ text, private: text }]"),
            "PLAN-61",
            format!("because `private` declares a policy or a scope. {verb}"),
        ),
        (
            "Confidential<Default<Review[], []>, Own>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because it declares a policy or a source of its own. {verb}"),
        ),
        (
            "PerUser<Default<Review[], []>>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because each person has their own rows in it. {verb}"),
        ),
        (
            "Default<Guest[], []>",
            create("s.bakeries.map((b) => ({ visitor: b.bakery }))"),
            "PLAN-61",
            format!("because `visitor` holds a reference, a file or collaborative text. {verb}"),
        ),
        // The creating pattern has no collection of these row types.
        (
            "Default<Dish[], []>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because `menu` holds a reference, a file or collaborative text. {verb}"),
        ),
        (
            "Default<Course[], []>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because `from` holds a reference, a file or collaborative text. {verb}"),
        ),
        (
            "Default<Reply[], []>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because `parent` holds a reference, a file or collaborative text. {verb}"),
        ),
        (
            "Default<Review[], []>",
            create("[...s.mine]"),
            "PLAN-61",
            "write the new rows out, as in `list.map((row) => ({ title: row.title }))`".into(),
        ),
        (
            "Default<Review[], []>",
            create("s.mine"),
            "PLAN-61",
            "the input `reviews` of `Bakery` cannot take the rows of `mine`, because it has a default"
                .into(),
        ),
        (
            "Review[] | null",
            create("s.mine"),
            "PLAN-61",
            "the input `reviews` of `Bakery` cannot take the rows of `mine`, because it can be absent or `null`"
                .into(),
        ),
        (
            "Other[]",
            create("s.mine"),
            "PLAN-61",
            "because its rows are `Other` and the rows of `mine` are `Review`".into(),
        ),
        (
            "Review[]",
            create("s.mine"),
            "PLAN-61",
            "a handler cannot pass `mine` by reference, because it has a default. To copy the rows, write `mine.map("
                .into(),
        ),
        (
            "Default<Review[], []>",
            "s.kinds.push({ make: Bakery.bind({}) });".into(),
            "PLAN-61",
            "a pattern reference cannot hold a list input, neither written out nor shared. Leave `reviews` out".into(),
        ),
        (
            "Default<Said[], []>",
            create("[{ text }]"),
            "PLAN-61",
            format!("because its rows are statements. {verb}"),
        ),
        (
            "Default<Review[], []>",
            format!("const rows: Review[] = [{{ text }}]; {}", create("rows")),
            "PLAN-61",
            "names a stored row, which only a collection creates".into(),
        ),
        (
            "Default<Review[], []>",
            create("[{}]"),
            "Type error",
            "missing required row field `text`".into(),
        ),
    ] {
        let mut shop = bakery(list, &call);
        let source = shop.modules.values_mut().next().unwrap();
        *source = source.replace(
            "interface Review ",
            "interface Other { text: string } interface Review ",
        );
        if list.ends_with("null") {
            *source = source.replace("s.reviews.length", "(s.reviews?.length ?? 0)");
        }
        let diagnostic = refused(&shop, rule);
        assert!(diagnostic.message.contains(&message), "{diagnostic:?}");
        assert_eq!(diagnostic.line, 19, "{diagnostic:?}");
    }

    // A list without a default takes the identity of the creator's list of the
    // same row type, so there can be only one.
    let mut shop = bakery("Review[]", &create("[{ text }]"));
    let source = shop.modules.values_mut().next().unwrap();
    *source = source.replace("mine: Default", "old: Default<Review[], []>; mine: Default");
    let diagnostic = refused(&shop, "PLAN-50");
    let message = "ambiguous row provider: `mine` and `old` hold rows of the same type";
    assert!(diagnostic.message.contains(message), "{diagnostic:?}");
    assert_eq!(diagnostic.line, 15, "{diagnostic:?}");

    // A view shows an instance and cannot give it rows.
    let mut shop = bakery("Default<Review[], []>", "s.mine.push({ text });");
    let source = shop.modules.values_mut().next().unwrap();
    *source = source.replace(
        "mine: s.mine.length",
        r#"[UI]: <Bakery name="Rye" reviews={[{ text: "Good" }]} />, mine: s.mine.length"#,
    );
    let diagnostic = refused(&shop, "PLAN-61");
    let message = "a view passes a stored collection here";
    assert!(diagnostic.message.contains(message), "{diagnostic:?}");
    assert_eq!(diagnostic.line, 22, "{diagnostic:?}");
}

#[test]
fn a_view_shares_a_stored_list_only_with_a_child_that_names_its_interface() {
    let page = |child: &str, own: &str| {
        request(&format!(
            r#"
import {{pattern, UI, type Default, type PatternState}} from '@commonfabric/pattern-language';
interface Link {{ url: string }}
interface Item {{ url: string }}
type Alias = {{ url: string }};
export const List = pattern((s: PatternState<{{ title: string; {child} }}>) => ({{ [UI]: <p>{{s.title}}</p> }}));
export const Page = pattern((s: PatternState<{{ {own} }}>) => ({{
  [UI]: <div>{{s.saved && <List title="Links"
    links={{s.saved}}/>}}</div>
}}));
"#
        ))
    };
    let assert_refused = |page: &CompileRequest, reason: &str, line: usize| {
        let diagnostic = refused(page, "PLAN-61");
        let message = format!(
            "the input `links` of `List` cannot take the rows of `saved`, because {reason}. To share the list, declare both as lists of the same `interface`"
        );
        assert!(diagnostic.message.contains(&message), "{diagnostic:?}");
        assert_eq!(diagnostic.line, line, "{diagnostic:?}");
    };
    let links = "saved: Default<Link[], []>";
    linked(&page("links: Link[]", links));
    linked(&page("links?: Link[]", "saved?: Link[]"));
    let types = "the rows of the two lists do not have the same `interface`";
    let interfaces = "its rows are `Link` and the rows of `saved` are `Item`";
    for (child, own, reason) in [
        (
            "links: { url: string }[]",
            "saved: Default<{ url: string }[], []>",
            types,
        ),
        ("links: Alias[]", "saved: Default<Alias[], []>", types),
        // The rows have no fields that could differ.
        ("links: {}[]", "saved: Default<{}[], []>", types),
        ("links: Link[]", "saved: Default<Item[], []>", interfaces),
        // The child takes the rows of `other`, which has a default.
        (
            "links: Link[]",
            "other: Default<Link[], []>; saved: Default<Item[], []>",
            interfaces,
        ),
        ("links: Default<Link[], []>", links, "it has a default"),
        ("links?: Link[]", links, "it can be absent or `null`"),
        ("links: Link[] | null", links, "it can be absent or `null`"),
        (
            "links: Link[]",
            "saved?: Link[]",
            "`saved` can be absent or `null`",
        ),
    ] {
        assert_refused(&page(child, own), reason, 9);
    }

    // A wish finds a list of another space.
    let mut wished = page("links: Link[]", r#"saved: Wish<Link[], "home", "links">"#);
    let source = wished.modules.values_mut().next().unwrap();
    *source = source
        .replace(
            "type PatternState}",
            "type PatternState, type Wish, isReady}",
        )
        .replace("s.saved &&", "isReady(s.saved) &&");
    let diagnostic = refused(&wished, "PLAN-61");
    let message = "because `saved` is a wish. Show its rows in this pattern";
    assert!(diagnostic.message.contains(message), "{diagnostic:?}");
    assert_eq!(diagnostic.line, 9, "{diagnostic:?}");

    let list = r#"import {pattern, UI, type PatternState} from '@commonfabric/pattern-language';
interface Link { url: string }
const List = pattern((s: PatternState<{ links: Link[] }>) => ({ [UI]: <p>{s.links.length}</p> }));
export default List;"#;
    let main = r#"import {pattern, UI, type Default, type PatternState} from '@commonfabric/pattern-language';
import List from './list.tsx';
interface Link { url: string }
export default pattern((s: PatternState<{ saved: Default<Link[], []> }>) => ({ [UI]: <div><List links={s.saved}/></div> }));"#;
    let mut files = request(main);
    files.modules.insert("list.tsx".into(), list.into());
    assert_refused(
        &files,
        "its rows are `Link` of list.tsx and the rows of `saved` are `Link` of main.tsx",
        4,
    );
}

#[test]
fn presentation_keys_bind_to_imports_and_keep_separate_template_roots() {
    use commonfabric_core_ir::plan::{UiTarget, ViewId};

    let src = r#"
import {pattern, type PatternState, UI as Display} from '@commonfabric/pattern-language';
export const Page = pattern((s: PatternState<{ count: number }>) => {
  const terminalView = <span>{s.count}</span>;
  const swiftView = <section>{s.count}</section>;
  return { terminal: s.count, [Display]: <div>{s.count}</div>,
    [Display.web]: <main>{s.count}</main>,
    [Display.terminal]: terminalView, [Display.swiftUI]: swiftView,
    [Display.kiosk]: <p>{s.count}</p> };
});
"#;
    let (compiled, plan) = accepted(&request(src));
    let lock = &compiled.updated_lock;
    assert_eq!(
        lock.root_view_id(),
        Some(lock.views.active["entry#Page.[UI]"])
    );
    assert_eq!(plan.interface.outputs.len(), 1);
    assert_eq!(
        lock.web_view_id("entry#Page"),
        Some(lock.views.active["entry#Page.[UI.web]"])
    );
    assert_ne!(lock.web_view_id("entry#Page"), lock.root_view_id());
    assert_eq!(plan.interface.presentations.len(), 4);
    for key in ["web", "terminal", "swiftUI", "kiosk"] {
        let target = UiTarget::member(key).unwrap();
        let view = ViewId(lock.views.active[&format!("entry#Page.{}", target.name())]);
        assert_eq!(plan.interface.presentations[&view], target);
        assert!(plan.views[&view].template.is_some());
    }
    let mut invalid = plan.clone();
    let mut views = plan.interface.presentations.keys();
    let other = *views.next().unwrap();
    invalid.interface.presentations.insert(
        other,
        plan.interface.presentations[views.next().unwrap()].clone(),
    );
    assert!(verify_plan(&invalid).is_err());
    for key in [r#"Display["terminal"]"#, "s.terminal", "Display._private"] {
        refused(
            &request(&src.replace("Display.terminal", key)),
            "Unresolved type",
        );
    }
    refused(
        &request(&src.replace("[Display.terminal]", r#""[UI.terminal]""#)),
        "PLAN-4",
    );
    refused(
        &request(&src.replace("Display.terminal", r#""[UI.terminal]""#)),
        "PLAN-4",
    );
    refused(
        &request(&src.replace("[Display.terminal]", "[Display.swiftUI]")),
        "Type error",
    );
    refused(
        &request(&src.replace(
            "const terminalView",
            "const Display = { terminal: 'x', swiftUI: 'y' }; const terminalView",
        )),
        "Unresolved type",
    );
}

#[test]
fn default_and_web_roots_project_the_title() {
    use commonfabric_core_ir::plan::{SinkClass, ViewId};
    let src = r#"
import {pattern, type PatternState, TITLE, UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    [TITLE]:s.title, [UI]:<p>{s.title}</p>, [UI.web]:<div>{s.title}</div>
}));
"#;
    let (app, plan) = accepted(&request(src));
    let default = ViewId(app.updated_lock.root_view_id().unwrap());
    let web = plan.interface.web_presentation().unwrap();
    assert_ne!(default, web);
    for id in [default, web] {
        let root = plan.views[&id].template.unwrap();
        assert!(
            plan.templates[&root]
                .holes
                .values()
                .any(|h| h.sink == SinkClass::Title)
        );
    }
}

#[test]
fn named_presentations_belong_to_pattern_results_and_can_mount_children() {
    let src = r#"
import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
export const Leaf=pattern((s:PatternState<{value:string}>)=>({
    [UI]:<span>{s.value}</span>, [UI.terminal]:<p>{s.value}</p>
}));
export const App=pattern((s:PatternState<{title:string}>)=>({
    [UI.terminal]:<Leaf value={s.title}/>
}));
"#;
    let (app, plan) = linked(&request(src));
    assert_eq!(plan.interface.presentations.len(), 1);
    assert_eq!(child_plan(&app, "Leaf").interface.presentations.len(), 1);
    let web_only = src.replace("[UI]:<span>", "[UI.web]:<span>");
    let (app, _) = linked(&request(&web_only));
    assert_eq!(child_plan(&app, "Leaf").interface.presentations.len(), 2);
    refused(
        &request(&src.replace("{title:string}", "{title:string; [UI.kiosk]:string}")),
        "Type error",
    );
    refused(
        &request(&src.replace(
            "[UI.terminal]:<Leaf value={s.title}/>",
            "nested:{[UI.terminal]:<span>{s.title}</span>}",
        )),
        "PLAN-61",
    );
}

#[test]
fn named_presentations_never_become_verbs() {
    let src = r#"
import {pattern,handler,UI,type PatternState} from '@commonfabric/pattern-language';
type State={count:number};
const increment=handler<void,State>((_,s)=>{s.count=s.count+1;});
export const App=pattern((s:PatternState<State>)=>({[UI.kiosk]:increment(s)}));
"#;
    let diagnostic = refused(&request(src), "Type error");
    assert!(diagnostic.message.contains("JSX"));
    refused(
        &request(&src.replace("increment(s)", "s.count")),
        "Type error",
    );
}

#[test]
fn presentation_lists_keep_their_own_lock_paths() {
    let src = r#"
import {pattern, UI, type PatternState} from '@commonfabric/pattern-language';
export const Page = pattern((s:PatternState<{items:{name:string}[]}>)=>({
    [UI]: <ul>{s.items.map(i=><li>{i.name}</li>)}</ul>
}));
"#;
    let lock = accepted(&request(src)).0.updated_lock;
    let mut updated = request(&src.replace(
        "[UI]:",
        "[UI.terminal]: <div>{s.items.map(i=><p>{i.name}</p>)}</div>, [UI]:",
    ));
    updated.lock = Some(lock.clone());
    updated.lock_mode = LockMode::Update;
    let next = accepted(&updated).0.updated_lock;
    for (path, id) in &lock.views.active {
        assert_eq!(next.views.active.get(path), Some(id));
    }
    assert_ne!(
        next.views.active["entry#Page.[UI.terminal]/list/0"],
        next.views.active["entry#Page.[UI]/list/0"]
    );
}

#[test]
fn instance_spread_can_embed_the_default_view_in_a_child() {
    let src = r#"
import {pattern,UI,type PatternState,type InstanceRef} from '@commonfabric/pattern-language';
type Page = {page:InstanceRef<{title:string}>};
export const Wrapper = pattern(({page}:PatternState<Page>)=>({...page}));
export const App = pattern((s:PatternState<Page>)=>({
    [UI]:<Wrapper page={s.page}/>
}));
"#;
    let (app, _) = linked(&request(src));
    let wrapper = child_plan(&app, "Wrapper");
    assert!(wrapper.interface.delegate_mount.is_some());
    assert!(wrapper.interface.queries.is_empty());
    let local = src.replace("...page", "...page, [UI]:<div>{page.title}</div>");
    let (app, _) = linked(&request(&local));
    assert!(
        child_plan(&app, "Wrapper")
            .interface
            .delegate_mount
            .is_none()
    );
}

#[test]
fn instance_spread_keeps_the_static_contract() {
    use commonfabric_core_ir::plan::{InputId, RefKind, TypeDef, UiTarget, ViewId};

    let src = r#"
import {pattern, type PatternState, type InstanceRef, UI as Display} from '@commonfabric/pattern-language';
type Input = {page: InstanceRef<{ count: number }>};
export const Wrapper = pattern(({page}: PatternState<Input>) => {
  const terminalView = <span>{page.count}</span>;
  const swiftView = <section>{page.count}</section>;
  return { ...page, [Display.terminal]: terminalView, [Display.swiftUI]: swiftView };
});
"#;
    let (compiled, plan) = accepted(&request(src));
    let lock = &compiled.updated_lock;
    let input = InputId(lock.exports.active["input:entry#Wrapper.page"]);
    assert_eq!(plan.interface.delegate, Some(input));
    let mount = plan.interface.delegate_mount.unwrap();
    assert!(plan.views[&mount].template.is_some());
    assert!(!plan.interface.presentations.contains_key(&mount));
    let TypeDef::Reference {
        kind: RefKind::Instance { interface },
    } = plan.types[plan.inputs[&input].ty.0 as usize]
    else {
        panic!()
    };
    assert_eq!(plan.interface.requires[&interface].outputs.len(), 1);
    assert!(plan.interface.outputs.is_empty());
    assert_eq!(lock.root_view_id(), None);
    for target in [
        UiTarget::member("terminal").unwrap(),
        UiTarget::member("swiftUI").unwrap(),
    ] {
        let view = ViewId(lock.views.active[&format!("entry#Wrapper.{}", target.name())]);
        assert_eq!(plan.interface.presentations[&view], target);
        assert!(plan.views[&view].template.is_some());
    }
    let mut invalid = plan.clone();
    invalid.interface.delegate = Some(InputId(u32::MAX));
    assert!(verify_plan(&invalid).is_err());
    for text in ["count: 5, ...page,", "...page, count: 5,"] {
        let (_, local) = accepted(&request(&src.replace("...page,", text)));
        assert_eq!(local.interface.delegate, Some(input));
        assert_eq!(local.interface.outputs.len(), 1);
    }
    let (_, curated) = accepted(&request(&src.replace("...page,", "count: page.count,")));
    assert_eq!(curated.interface.delegate, None);
    assert_eq!(curated.interface.outputs.len(), 1);
    refused(
        &request(&src.replace("...page,", "...page, ...page,")),
        "PLAN-61",
    );
    refused(
        &request(&src.replace("page.count", "page.notDeclared")),
        "Type error",
    );
    refused(
        &request(&src.replace("...page,", "...{ count: page.count },")),
        "PLAN-61",
    );
    let destructured_field = src
        .replace(
            "const terminalView",
            "const {count} = page; const terminalView",
        )
        .replace("page.count", "count");
    assert!(
        accepted(&request(&destructured_field))
            .1
            .interface
            .delegate
            .is_some()
    );
    let alias = src.replace(
        "return { ...page,",
        "const bound = page; return { ...bound,",
    );
    assert!(accepted(&request(&alias)).1.interface.delegate.is_some());
    let destructured = src.replace(
        "({page}: PatternState<Input>) => {",
        "(state: PatternState<Input>) => { const {page} = state;",
    );
    assert!(
        accepted(&request(&destructured))
            .1
            .interface
            .delegate
            .is_some()
    );
}

#[test]
fn a_wished_instance_list_rechecks_the_parent_guard() {
    let source = r#"import {pattern,UI,isReady,type PatternState,type Wish,type InstanceRef} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items:{title:string}[]}>;
type State = {board:Wish<Board,"home","board">};
export default pattern((s:PatternState<State>)=>({[UI]:<div>
    {isReady(s.board) && s.board.items.map(row=><p>{row.title}</p>)}
</div>}));"#;
    let (_, plan) = accepted(&request(source));
    let list = plan
        .queries
        .values()
        .find(|q| {
            q.nodes.iter().any(|n| {
                matches!(
                    n.operator,
                    commonfabric_core_ir::plan::Operator::Input { .. }
                )
            })
        })
        .unwrap();
    assert!(!list.guards.is_empty());
}

#[test]
fn a_narrowed_instance_array_can_supply_a_list() {
    let source = r#"import {pattern,UI,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items?:{title:string}[]}>;
export default pattern((s:PatternState<{board:Board}>)=>({[UI]:<div>
    {s.board.items !== undefined && s.board.items.map(row=><p>{row.title}</p>)}
</div>}));"#;
    accepted(&request(source));
}

// The engine binds a child's member inputs from the plan alone, so the plan
// has to name an instance input and an export of its contract.
#[test]
fn a_childs_member_inputs_match_its_instance_contract() {
    use commonfabric_core_ir::plan::{ExportFieldId, InputId, MemberInput};
    let source = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[],title:string,note?:string};
const Child = pattern((s:PatternState<{label:string,source:InstanceRef<Board>}>)=>({
    [UI]: <div>{s.label}{s.source.title}{s.source.items.map(row=><p>{row.title}</p>)}</div>
}));
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
    [UI]: <div>{s.board.items.slice(0,1).at(0)?.title ?? "empty"}<Child label="one" source={s.board}/></div>
}));
export default Page;
"#;
    let (app, parent) = linked(&request(source));
    assert!(parent.interface.member_inputs.is_empty());
    let (&interface, contract) = parent.interface.requires.iter().next().unwrap();
    for &field in contract.outputs.keys() {
        assert!(!parent.window_only(interface, field));
    }
    let child = child_plan(&app, "Child");
    let instance = InputId(app.updated_lock.exports.active["input:entry#Child.source"]);
    let label = InputId(app.updated_lock.exports.active["input:entry#Child.label"]);
    let members = &child.interface.member_inputs;
    assert_eq!(members.len(), 3);
    assert!(members.values().all(|m| m.instance == instance));
    let exports: Vec<_> = members.iter().map(|(&id, m)| (id, m.export)).collect();
    let verify = |id: InputId, instance: InputId, export: ExportFieldId| {
        let mut forged = child.clone();
        let member = MemberInput { instance, export };
        forged.interface.member_inputs.insert(id, member);
        verify_plan(&forged).is_ok()
    };
    for (i, &(id, export)) in exports.iter().enumerate() {
        assert!(verify(id, instance, export));
        assert!(!verify(id, instance, exports[(i + 1) % 3].1));
        assert!(!verify(id, instance, ExportFieldId(u32::MAX)));
        assert!(!verify(id, label, export));
        assert!(!verify(InputId(u32::MAX), instance, export));
    }
    let mut forged = child.clone();
    let contracts = std::mem::take(&mut forged.interface.requires);
    forged.interface.provides.extend(contracts);
    assert!(verify_plan(&forged).is_err());
}

// The child reads the whole list through the instance it receives, so the
// parent has to transfer more than its own window.
#[test]
fn a_record_can_pass_an_instance_to_a_child() {
    let source = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[]};
type Pair={board:InstanceRef<Board>};
const Child = pattern((s:PatternState<{pair:Pair}>)=>({
    [UI]: <p>{s.pair.board.items.map(row=>row.title).join(",")}</p>
}));
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>,pair:Pair}>)=>({
    [UI]: <div>{s.board.items.slice(0,1).at(0)?.title ?? "empty"}<Child pair={PASS}/></div>
}));
export default Page;
"#;
    for pass in ["s.pair", "{board:s.board}"] {
        let (_, plan) = linked(&request(&source.replace("PASS", pass)));
        let (&interface, contract) = plan.interface.requires.iter().next().unwrap();
        for &field in contract.outputs.keys() {
            assert!(!plan.window_only(interface, field), "{pass}");
        }
    }
}

#[test]
fn a_plain_instance_window_has_a_provider_source() {
    let (_, consumer) = accepted(&request(
        r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[]};
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
    [UI]: <p>{s.board.items.slice(0,1).at(0)?.title ?? "empty"}</p>
}));
"#,
    ));
    let (_, provider) = accepted(&request(
        r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{items:{title:string}[]}>)=>({
    items:s.items.map(row=>({title:row.title})), [UI]: <div>{s.items.map(item=><p>{item.title}</p>)}</div>
}));
"#,
    ));
    let reader = verify_plan(&consumer).unwrap();
    let source = verify_plan(&provider).unwrap();
    let (&interface, contract) = consumer.interface.requires.iter().next().unwrap();
    let (&field, required) = contract.outputs.iter().next().unwrap();

    assert!(consumer.window_only(interface, field));
    assert!(reader.array_result(required, &source).is_some());
    assert!(reader.accepts_minimum(contract, &source));
    use commonfabric_core_ir::plan::{Constant, Literal};
    for bad in [-1, 4097] {
        let mut altered = consumer.clone();
        let constant = altered
            .constants
            .iter_mut()
            .find(|c| {
                matches!(
                    c,
                    Constant::Value {
                        value: Literal::Int { value: 1 },
                        ..
                    }
                )
            })
            .unwrap();
        let Constant::Value { value, .. } = constant else {
            unreachable!()
        };
        *value = Literal::Int { value: bad };
        assert!(verify_plan(&altered).is_err());
    }
}

#[test]
fn an_interface_whose_list_or_query_mixes_record_types_is_refused_with_its_name() {
    const MIXED: &str = r#"{ kind: "text"; body: string } | { kind: "image"; width: number }"#;
    let source = |board: &str, field: &str| {
        format!(
            r#"import {{ type Available, type InstanceRef, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
interface Board {{ title: string; {board} }}
type State = {{ size: number; {field} }};
export default pattern((s: PatternState<State>) => ({{ size: s.size, [UI]: <p>{{s.size}}</p> }}));
"#
        )
    };
    let one = "board: InstanceRef<Board>";
    for (board, field, member) in [
        (format!("notes: ({MIXED})[]"), one, "board.notes"),
        (format!("notes?: ({MIXED})[]"), one, "board.notes"),
        (format!("notes: {{ body: {MIXED} }}[]"), one, "board.notes"),
        (format!("notes: Available<({MIXED})[]>"), one, "board.notes"),
        (format!("notes: Available<{MIXED}>[]"), one, "board.notes"),
        (format!("find: (n: number) => {MIXED}"), one, "board.find()"),
        (
            format!("find: (n: number) => ({MIXED})[]"),
            "boards: InstanceRef<Board>[]",
            "boards.find()",
        ),
        (
            format!("notes: ({MIXED})[]"),
            "rows: { board?: InstanceRef<Board> }[]",
            "rows.board.notes",
        ),
        (
            format!("find: (note: {MIXED}) => string"),
            one,
            "board.find()",
        ),
        (
            format!("notes: ({MIXED})[]"),
            "outer: InstanceRef<{ title: string; children: InstanceRef<Board>[] }>",
            "outer.children.notes",
        ),
    ] {
        let refusal = refused(&request(&source(&board, field)), "PLAN-14");
        assert_eq!((refusal.line, refusal.column), (4, 24), "{board}");
        assert_eq!(
            refusal.message,
            format!(
                "No instance can supply `{member}`, because it mixes record types. Declare one \
                 record type with a field that names the kind and optional fields for the rest, \
                 or one list or query for each record type."
            )
        );
    }
    for board in [
        r#"notes: { kind: "text" | "image"; body?: string; width?: number }[]"#.to_owned(),
        "texts: { body: string }[]; images: { width: number }[]".to_owned(),
        format!("note: {MIXED}"),
    ] {
        accepted(&request(&source(&board, one)));
    }
    // An event can be the only use of an interface.
    let event = source(&format!("notes: ({MIXED})[]"), "")
        .replace("import {", "import { handler,")
        .replace(
            "export default",
            "const open = handler<{ board: InstanceRef<Board> }, State>(({ board }, s) => { \
             s.size = board.title.length; });\nexport default",
        )
        .replace("({ size: s.size,", "({ size: s.size, open: open(s),");
    // One case of an event can be the only use too.
    let case = event
        .replace(
            "handler<{ board: InstanceRef<Board> }, State>",
            r#"handler<{ kind: "size"; size: number } | { kind: "open"; board: InstanceRef<Board> }, State>"#,
        )
        .replace(
            "({ board }, s) => { s.size = board.title.length; }",
            r#"(e, s) => { s.size = e.kind === "open" ? e.board.title.length : e.size; }"#,
        );
    for source in [event, case] {
        let refusal = refused(&request(&source), "PLAN-14");
        assert!(
            refusal
                .message
                .starts_with("No instance can supply `board.notes`"),
            "{refusal:?}"
        );
        assert_eq!(refusal.line, 4);
    }
}

// DATA-34, LANG-104, XSPACE-38. The two plans number the fields of a record
// apart, so an equal number says nothing about the field.
#[test]
fn a_reader_matches_the_fields_of_an_exported_record_by_name() {
    let provider = |value: &str| {
        accepted(&request(&format!(
            r#"
import {{pattern,type InstanceRef,type PatternState}} from "@commonfabric/pattern-language";
type Dry = {{kind:"dry";heat:number}};
type State = {{
    card:InstanceRef<{{title:string;count:number}}>;
    title:string;
    pair:[number,string];
    same:{{kind:"wash";load:number}}|Dry;
    wider:{{kind:"wash";load:number;rpm:number}}|Dry;
    maybe:{{load:number;name:string}}|null;
    more:{{dryer:boolean;load:number;name:string}}|null;
    other:{{liters:number;name:string}}|null;
}};
export const Page = pattern((s:PatternState<State>)=>({{ room: {value} }}));
"#
        )))
        .1
    };
    let reader = |ty: &str| {
        accepted(&request(&format!(
            r#"
import {{pattern,type InstanceRef,type PatternState}} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{{card:InstanceRef<{{room:{ty}}}>}}>)=>({{ room: s.card.room }}));
"#
        )))
        .1
    };
    let flat = "{load:number,name:string}";
    let nested = "{list:{load:number,name:string}[],on?:{load:number}}";
    let tagged = r#"{kind:"wash",load:number}|{kind:"dry",heat:number}"#;
    let held = format!("{{name:string,state:{tagged}}}");
    let held = held.as_str();
    let paired = "{pair:[number,string]}";
    let nullable = "{load:number,name:string}|null";
    let linked = "{card:InstanceRef<{title:string}>,name:string}";
    let rated = "{card:InstanceRef<{rating:number}>,name:string}";
    // Whether the contract holds, and whether the value has to be selected
    // from instead of copied whole.
    for (ty, value, fits, selects) in [
        (flat, "{load:7,name:s.title}", true, false),
        (flat, "{dryer:true,load:7,name:s.title}", true, true),
        (flat, "{load:7,name:s.title,size:3}", true, true),
        (flat, "{liters:7,name:s.title}", false, false),
        (flat, "{name:s.title}", false, false),
        (flat, r#"{load:"7",name:s.title}"#, false, false),
        (
            nested,
            "{list:[{a:1,load:7,name:s.title}],on:{b:1,load:2}}",
            true,
            true,
        ),
        (
            nested,
            "{list:[{a:1,name:s.title}],on:{b:1,load:2}}",
            false,
            false,
        ),
        (tagged, "s.same", true, false),
        (tagged, "s.wider", false, false),
        (held, "{name:s.title,state:s.same}", true, false),
        (held, "{extra:1,name:s.title,state:s.same}", true, true),
        (held, "{extra:1,name:s.title,state:s.wider}", false, false),
        (paired, "{pair:s.pair}", true, false),
        (paired, "{extra:1,pair:s.pair}", true, true),
        (paired, "{pair:{load:7,name:s.title}}", false, false),
        (flat, "s.pair", false, false),
        (nullable, "s.maybe", true, false),
        (nullable, "s.more", true, true),
        (nullable, "s.other", false, false),
        (nullable, "{load:7,name:s.title}", false, false),
        (flat, "s.maybe", false, false),
        (linked, "{card:s.card,name:s.title}", true, false),
        (linked, "{card:s.card,extra:1,name:s.title}", true, true),
        (rated, "{card:s.card,extra:1,name:s.title}", false, false),
    ] {
        let (consumer, source) = (reader(ty), provider(value));
        let (consumer, source) = (
            verify_plan(&consumer).unwrap(),
            verify_plan(&source).unwrap(),
        );
        let contract = consumer.interface.requires.values().next().unwrap();
        let field = contract.outputs.values().next().unwrap();
        assert_eq!(
            consumer.accepts_minimum(contract, &source),
            fits,
            "{ty} {value}"
        );
        assert_eq!(
            consumer.field_result(field, &source).is_some(),
            selects,
            "{ty} {value}"
        );
    }
}

#[path = "lowering/instances.rs"]
mod instances;

#[path = "lowering/loops.rs"]
mod loops;

#[path = "lowering/statements.rs"]
mod statements;

#[path = "lowering/part_handlers.rs"]
mod part_handlers;
#[path = "lowering/tab_lists.rs"]
mod tab_lists;
