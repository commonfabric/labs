//! Checks that a request, a search, required integrity, a `fetch` and a `push`
//! in a handler, and a child or an instance made through a reference keep their
//! identifiers when other sites are added, removed or moved (PLAN-12).
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::*;
use commonfabric_core_ir::plan::{Operator, decode_hashed_executable};
use lock::Edits;
use std::collections::BTreeMap;

const NOTES: &str = r#"import {handler, llmDialog, once, pattern, UI, type Default, type PatternRef, type PatternState} from "@commonfabric/pattern-language";
type Editor = PatternRef<{}, {title: string}>;
type State = {left: Editor; right: Editor; log: Default<string, "">};
const say = handler<{text: string}, State>(({text}, s) => { s.log = `${s.log}${text};`; });
const keep = handler<{text: string}, State>(({text}, s) => { s.log = text; });
export default pattern((s: PatternState<State>) => {
  const speak = say(s);
  const store = keep(s);
  BODY
});"#;

/// The source of a pattern with these statements, which show `shown`.
fn notes(statements: &[&str], shown: &str) -> String {
    let result = format!("return {{speak, store, [UI]: <div>{shown}</div>}};");
    let body = [statements, &[result.as_str()]].concat().join("\n  ");
    NOTES.replace("BODY", &body)
}

const FIRST: &str = r#"const first = once(speak, {text: "one"});"#;
const SECOND: &str = r#"const second = once(speak, {text: "two"});"#;
const THIRD: &str = r#"const third = once(store, {text: "three"});"#;

fn requests(statements: &[&str]) -> String {
    let names = statements.iter().map(|s| s.split(' ').nth(1).unwrap());
    let shown: String = names.map(|n| format!("{{{n}.pending}}")).collect();
    notes(statements, &shown)
}

fn compile(source: &str, lock: Option<&PlanLock>, lock_mode: LockMode) -> CompileResponse {
    compile_with(source, lock, lock_mode, &[])
}

fn compile_with(
    source: &str,
    lock: Option<&PlanLock>,
    lock_mode: LockMode,
    edits: &[(&str, Edits)],
) -> CompileResponse {
    compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: lock.cloned(),
        edits: edits
            .iter()
            .map(|(section, edits)| (section.to_string(), edits.clone()))
            .collect(),
        lock_mode,
        limits: Limits::default(),
    })
}

/// Returns the plan. VIEW-11 is a notice about the cost of a list.
fn compiled(response: CompileResponse) -> Box<CompiledPlan> {
    match response {
        CompileResponse::Analyzed {
            executable: Some(plan),
            diagnostics,
            ..
        } if diagnostics.iter().all(|d| d.rule == "VIEW-11") => plan,
        response => panic!("{response:?}"),
    }
}

fn first(source: &str) -> Box<CompiledPlan> {
    compiled(compile(source, None, LockMode::Init))
}

fn update(source: &str, lock: &PlanLock) -> PlanLock {
    compiled(compile(source, Some(lock), LockMode::Update)).updated_lock
}

/// Returns the message of the only diagnostic, which must cite `rule`.
fn refused(response: CompileResponse, rule: &str) -> String {
    let CompileResponse::Rejected(errors) = response else {
        panic!("{response:?}")
    };
    let [error] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    assert_eq!(error.rule, rule, "{}", error.message);
    error.message.clone()
}

/// Every name in the lock that belongs to `site`, with its number.
fn numbers(lock: &PlanLock, site: &str) -> BTreeMap<String, u32> {
    let mut found = BTreeMap::new();
    for (section, scope) in [
        ("relation", &lock.relations),
        ("site", &lock.derived_sites),
        ("handler", &lock.handlers),
        ("view", &lock.views),
        ("export", &lock.exports),
        ("policy", &lock.policies),
    ] {
        for (name, &id) in &scope.active {
            if name.contains(site) {
                found.insert(format!("{section} {name}"), id);
            }
        }
    }
    found
}

/// The same lock with sites that are numbered by their order.
fn numbered(lock: &PlanLock, sites: &[(&str, &str)]) -> PlanLock {
    let mut json = lock.to_json().unwrap();
    for (name, number) in sites {
        assert!(json.contains(name), "{name} is not in {json}");
        json = json.replace(name, number);
    }
    PlanLock::parse(&json).unwrap()
}

const FIRST_SITE: &str = "/const:first/once:say";
const SECOND_SITE: &str = "/const:second/once:say";
const THIRD_SITE: &str = "/const:third/once:keep";

#[test]
fn a_request_keeps_its_numbers_when_others_come_go_or_move() {
    let base = first(&requests(&[FIRST, SECOND])).updated_lock;
    assert_eq!(numbers(&base, FIRST_SITE).len(), 5);
    assert_eq!(numbers(&base, SECOND_SITE).len(), 5);
    for others in [
        [THIRD, FIRST, SECOND],
        [FIRST, THIRD, SECOND],
        [FIRST, SECOND, THIRD],
    ] {
        let next = update(&requests(&others), &base);
        for site in [FIRST_SITE, SECOND_SITE] {
            assert_eq!(numbers(&next, site), numbers(&base, site));
        }
        assert_eq!(numbers(&next, THIRD_SITE).len(), 5);
    }
    let swapped = requests(&[SECOND, FIRST]);
    let swapped = compiled(compile(&swapped, Some(&base), LockMode::Check));
    assert_eq!(swapped.updated_lock, base);
}

/// The marker of a request can be private. A later request that got its
/// identifiers would read that marker.
#[test]
fn a_removed_request_leaves_its_numbers_to_no_other() {
    let base = first(&requests(&[FIRST, SECOND])).updated_lock;
    let next = update(&requests(&[SECOND]), &base);
    assert_eq!(numbers(&next, SECOND_SITE), numbers(&base, SECOND_SITE));
    assert!(numbers(&next, FIRST_SITE).is_empty());
    let retired = [
        &next.relations,
        &next.derived_sites,
        &next.handlers,
        &next.views,
    ]
    .map(|scope| &scope.retired);
    for id in numbers(&base, FIRST_SITE).values() {
        assert!(retired.iter().any(|ids| ids.contains(id)), "{id}");
    }
}

#[test]
fn an_author_decides_once_for_a_request_that_is_replaced() {
    let base = first(&requests(&[FIRST, SECOND])).updated_lock;
    let source = requests(&[THIRD, SECOND]);
    let message = refused(compile(&source, Some(&base), LockMode::Update), "PLAN-11");
    assert!(message.contains(FIRST_SITE) && message.contains(THIRD_SITE));
    assert!(!message.contains(SECOND_SITE), "{message}");

    let [from, to] = [FIRST_SITE, THIRD_SITE].map(|site| format!("entry#default{site}"));
    let decide = |edits: Edits| {
        let edits = [("relations", edits)];
        let response = compile_with(&source, Some(&base), LockMode::Update, &edits);
        compiled(response).updated_lock
    };
    let renamed = decide(Edits {
        renames: vec![(from.clone(), to)],
        ..Default::default()
    });
    let values = |lock: &PlanLock, site| numbers(lock, site).into_values().collect::<Vec<_>>();
    assert_eq!(values(&renamed, THIRD_SITE), values(&base, FIRST_SITE));

    let retired = decide(Edits {
        retire: vec![from],
        ..Default::default()
    });
    let old = values(&base, FIRST_SITE);
    assert!(
        values(&retired, THIRD_SITE)
            .iter()
            .all(|id| !old.contains(id))
    );
}

#[test]
fn a_dialog_keeps_its_transcript_and_handlers_when_another_goes() {
    let cook = r#"const cook = llmDialog({system: "cook"});"#;
    let tax = r#"const tax = llmDialog({system: "tax"});"#;
    let base = first(&requests(&[cook, tax])).updated_lock;
    let next = update(&requests(&[tax]), &base);
    let site = "/const:tax/llmDialog";
    assert_eq!(numbers(&base, site).len(), 12);
    assert_eq!(numbers(&next, site), numbers(&base, site));
}

#[test]
fn requests_that_share_a_name_need_constants() {
    let shown = r#"{once(speak, {text: "one"}).pending}{once(speak, {text: "two"}).pending}"#;
    let message = refused(compile(&notes(&[], shown), None, LockMode::Init), "PLAN-12");
    assert!(
        message.contains("a constant with its own name"),
        "{message}"
    );

    let message = refused(
        compile(&notes(&[], "<s.left/><s.left/>"), None, LockMode::Init),
        "PLAN-12",
    );
    assert!(message.contains("`const First = s.editor`"), "{message}");
    let constants = ["const First = s.left;", "const Second = s.left;"];
    first(&notes(&constants, "<First/><Second/>"));
}

#[test]
fn a_child_keeps_its_site_when_another_reference_is_applied() {
    let one = notes(&[], "<s.right/>");
    let two = notes(&[], "<s.left/><s.right/>");
    let base = first(&one).updated_lock;
    let site = "/key:[UI]/slot:right";
    assert_eq!(numbers(&base, site).len(), 1);
    assert_eq!(numbers(&update(&two, &base), site), numbers(&base, site));

    let left = "const left = s.left({});";
    let right = "const right = s.right({});";
    let base = first(&notes(&[right], "{right.title}")).updated_lock;
    let next = update(&notes(&[left, right], "{left.title}{right.title}"), &base);
    let site = "/const:right/call:right";
    assert_eq!(numbers(&base, site).len(), 1);
    assert_eq!(numbers(&next, site), numbers(&base, site));
}

#[test]
fn a_stored_source_keeps_a_lock_that_numbers_its_sites() {
    let source = notes(
        &[FIRST, SECOND, "const child = s.left({});"],
        "{first.pending}{second.pending}{child.title}<s.right/>",
    );
    let plan = first(&source);
    let named = &plan.updated_lock;
    let old = numbered(
        named,
        &[
            (FIRST_SITE, "/request/0"),
            (SECOND_SITE, "/request/1"),
            ("/const:child/call:left", "/call:0"),
            ("/key:[UI]/slot:right", "/slot:1"),
        ],
    );
    assert!(old.numbers_sites() && !named.numbers_sites());

    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    assert_eq!(stored.plan_hash, plan.plan_hash);

    let names = compiled(compile(&source, Some(&old), LockMode::NameSites));
    assert_eq!(&names.updated_lock, named);
    assert_eq!(names.plan_hash, plan.plan_hash);
    let mut taken = old.clone();
    taken.take_site_names(&old, named, &BTreeMap::new());
    assert_eq!(&taken, named);

    // An author can decide about a site by the number that the lock shows.
    let decision = Edits {
        retire: vec!["entry#default/request/0".into()],
        ..Default::default()
    };
    let mut taken = old.clone();
    taken.take_site_names(&old, named, &[("relations".to_owned(), decision)].into());
    assert_eq!(numbers(&taken, "/request/0"), numbers(&old, "/request/0"));
    assert_eq!(numbers(&taken, SECOND_SITE), numbers(named, SECOND_SITE));

    // Only the caller knows that a source belongs to the lock. Without that, the
    // numbers can stand for other requests than the ones in the source.
    let message = refused(compile(&source, Some(&old), LockMode::Check), "PLAN-11");
    assert!(message.contains("Update it once"), "{message}");
    let message = refused(compile(&source, Some(&old), LockMode::Update), "PLAN-11");
    assert!(message.contains("/request/0"), "{message}");
}

/// An earlier compiler accepted two requests with one name. Such a source still
/// names the others, and the author decides about these two.
#[test]
fn a_stored_source_names_no_requests_that_it_does_not_tell_apart() {
    let third = r#"const third = once(speak, {text: "three"});"#;
    let next = requests(&[FIRST, SECOND, third]);
    let named = first(&next).updated_lock;
    let old = numbered(
        &named,
        &[
            (FIRST_SITE, "/request/0"),
            (SECOND_SITE, "/request/1"),
            ("/const:third/once:say", "/request/2"),
        ],
    );
    let stored = notes(
        &[FIRST],
        r#"{first.pending}{once(speak, {text: "two"}).pending}{once(speak, {text: "three"}).pending}"#,
    );
    let same = compiled(compile(&stored, Some(&old), LockMode::Stored));
    assert_eq!(same.updated_lock, old);

    let names = compiled(compile(&stored, Some(&old), LockMode::NameSites)).updated_lock;
    let mut taken = old.clone();
    taken.take_site_names(&old, &names, &BTreeMap::new());
    assert_eq!(numbers(&taken, FIRST_SITE), numbers(&named, FIRST_SITE));
    for site in ["/request/1", "/request/2"] {
        assert_eq!(numbers(&taken, site), numbers(&old, site));
    }
    let message = refused(compile(&next, Some(&taken), LockMode::Update), "PLAN-11");
    assert!(message.contains("/request/1"), "{message}");
    assert!(!message.contains("/request/0"), "{message}");
}

/// A plan from an earlier compiler reads the response through an input. The
/// input keeps its number when the request gets its name.
#[test]
fn a_stored_source_names_the_input_of_a_response() {
    let source = include_str!("../../exec/tests/fixtures/response-input/main.tsx");
    let lock = include_str!("../../exec/tests/fixtures/response-input/root.lock");
    let old = PlanLock::parse(lock).unwrap();
    let named = compiled(compile(source, Some(&old), LockMode::NameSites)).updated_lock;
    let input =
        |lock: &PlanLock, site: &str| lock.exports.active[&format!("response:entry#default{site}")];
    assert_eq!(
        input(&named, "/const:page/fetchText"),
        input(&old, "/request/0")
    );
    assert!(!named.numbers_sites());

    let mut taken = old.clone();
    taken.take_site_names(&old, &named, &BTreeMap::new());
    assert_eq!(taken, named);
    assert_eq!(update(source, &named), named);
}

/// The lock does not show which request had the number, also if there is one.
#[test]
fn a_number_goes_to_no_request_without_the_source_of_the_lock() {
    let base = first(&requests(&[FIRST])).updated_lock;
    let old = numbered(&base, &[(FIRST_SITE, "/request/0")]);
    for source in [FIRST, SECOND] {
        for lock_mode in [LockMode::Check, LockMode::Update] {
            refused(
                compile(&requests(&[source]), Some(&old), lock_mode),
                "PLAN-11",
            );
        }
    }
    let [from, to] = ["/request/0", FIRST_SITE].map(|site| format!("entry#default{site}"));
    let decision = Edits {
        renames: vec![(from, to)],
        ..Default::default()
    };
    let edits = [("relations", decision)];
    let named = compile_with(&requests(&[FIRST]), Some(&old), LockMode::Update, &edits);
    assert_eq!(compiled(named).updated_lock, base);
}

/// A pattern with `body`, which declares what `shown` reads.
fn lists(body: &str, shown: &str) -> String {
    format!(
        r#"import {{handler, once, pattern, UI, type Default, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{text: string}}
interface Visit {{text: string}}
type State = {{tasks: Default<Task[], []>; visits: Default<Visit[], []>; log: Default<string, "">}};
const say = handler<{{text: string}}, State>(({{text}}, s) => {{ s.log = text; }});
const Card = pattern((s: PatternState<{{title: boolean; note: boolean}}>) => ({{
  both: s.title && s.note,
  [UI]: <p>{{s.title ? "yes" : "no"}}</p>,
}}));
export default pattern((s: PatternState<State>) => {{
  const speak = say(s);
  {body}
  return {{speak, {shown}}};
}});"#
    )
}

const WAITING: &str = "once(speak, {text: row.text}, {key: row.text}).pending";

/// The numbers of `site` in the lock of `source`. There is at least one.
fn named(source: &str, site: &str) -> (PlanLock, BTreeMap<String, u32>) {
    let lock = first(source).updated_lock;
    let found = numbers(&lock, &format!("entry#default{site}"));
    assert!(!found.is_empty(), "{site} is not in {lock:?}");
    (lock, found)
}

#[test]
fn a_name_has_the_lists_and_the_properties_around_a_request() {
    let list = |name: &str, rows: &str| {
        format!("{name}: s.{rows}.map((row) => ({{text: row.text, waiting: {WAITING}}}))")
    };
    let [tasks, visits] = [list("all", "tasks"), list("all", "visits")];
    let site = "/key:all/map:tasks/key:waiting/once:say";
    let (base, found) = named(&lists("", &tasks), site);

    // Another list is another request, also in a property of the same name.
    let response = compile(&lists("", &visits), Some(&base), LockMode::Update);
    let message = refused(response, "PLAN-11");
    assert!(message.contains("map:visits"), "{message}");

    // An expression that chooses a list has the names of all its sources.
    let either = tasks.replace("s.tasks", "(s.more ?? s.tasks)");
    let either = lists("", &either).replace("type State = {", "type State = {more?: Task[]; ");
    named(&either, "/key:all/map:more,tasks/key:waiting/once:say");

    // One list can have a request in two properties.
    let both = format!("{tasks}, {}", list("again", "tasks"));
    assert_eq!(numbers(&update(&lists("", &both), &base), site), found);
}

/// The verb of `every` is its second argument.
#[test]
fn a_name_has_the_verb_that_a_repeated_call_sends() {
    let every = |period: &str| format!("const again = every({period}, speak, {{text: \"one\"}});");
    let source = |period: &str| {
        lists(&every(period), "again").replace("{handler, once,", "{every, handler, once,")
    };
    let site = "/const:again/every:say";
    let (base, found) = named(&source("{hours: 1}"), site);
    assert_eq!(
        numbers(&update(&source("{minutes: 5}"), &base), site),
        found
    );
}

// Two callbacks often use the same names inside.
#[test]
fn a_name_has_every_constant_around_a_request() {
    let list = |name: &str| {
        format!(
            "const {name} = s.tasks.map((row) => {{ const sent = {WAITING}; return {{text: row.text, sent}}; }});"
        )
    };
    let site = "/const:left/map:tasks/const:sent/once:say";
    let (base, found) = named(&lists(&list("left"), "left"), site);
    let response = compile(
        &lists(&list("right"), "right"),
        Some(&base),
        LockMode::Update,
    );
    let message = refused(response, "PLAN-11");
    assert!(message.contains("const:right"), "{message}");
    let both = lists(&format!("{}{}", list("right"), list("left")), "left, right");
    assert_eq!(numbers(&update(&both, &base), site), found);
}

#[test]
fn a_name_has_the_input_or_the_attribute_that_a_request_supplies() {
    let sent = |text: &str| format!("once(speak, {{text: \"{text}\"}}).pending");
    let card = |title: &str, note: &str| {
        let element = format!("[UI]: <div><Card title={{{title}}} note={{{note}}}/></div>");
        lists("", &element)
    };
    let site = "/key:[UI]/key:title/once:say";
    let (base, found) = named(&card(&sent("title"), "false"), site);
    let response = compile(&card("false", &sent("note")), Some(&base), LockMode::Update);
    let message = refused(response, "PLAN-11");
    assert!(message.contains("key:note"), "{message}");
    let both = card(&sent("title"), &sent("note"));
    assert_eq!(numbers(&update(&both, &base), site), found);

    let body = format!("const both = {{first: {}, log: s.log}};", sent("one"));
    named(&lists(&body, "both"), "/const:both/key:first/once:say");
}

/// A property name can hold the characters that separate the parts of a path.
#[test]
fn a_property_name_does_not_look_like_a_path() {
    let sent = r#"once(speak, {text: "one"}).pending"#;
    let both = |value: &str| lists(&format!("const both = {{{value}}};"), "both");
    let nested = both(&format!("a: {{b: {sent}}}"));
    let one = both(&format!(r#""a/key:b": {sent}"#));
    let (base, _) = named(&one, "/const:both/key:a%2Fkey%3Ab/once:say");
    named(&nested, "/const:both/key:a/key:b/once:say");
    let message = refused(compile(&nested, Some(&base), LockMode::Update), "PLAN-11");
    assert!(message.contains("key:a/key:b"), "{message}");

    // Nor does it look like the number of a request.
    let (lock, _) = named(
        &both(&format!(r#""x/request/0": {sent}"#)),
        "/const:both/key:x%2Frequest%2F0/once:say",
    );
    assert!(!lock.numbers_sites());
}

#[test]
fn a_reference_has_the_name_that_the_source_gives_it() {
    let apply = |tag: &str| notes(&["const {left: Left, right: Right} = s;"], tag);
    let base = first(&apply("<Left/>")).updated_lock;
    assert_eq!(numbers(&base, "/key:[UI]/slot:Left").len(), 1, "{base:?}");
    let response = compile(&apply("<Right/>"), Some(&base), LockMode::Update);
    let message = refused(response, "PLAN-11");
    assert!(message.contains("slot:Right"), "{message}");

    // A row and the state can have a reference in the same field.
    let rooms = |list: &str, shown: &str| {
        notes(&[], &format!("{{{list}.map((room) => {shown})}}")).replace(
            "type State = {",
            "interface Room {left: Editor}\ntype State = {rooms: Default<Room[], []>; ",
        )
    };
    let base = first(&rooms("s.rooms", "<room.left/>")).updated_lock;
    let site = "/map:rooms/slot:room.left";
    assert_eq!(numbers(&base, site).len(), 1, "{base:?}");
    let response = compile(
        &rooms("s.rooms", "<s.left/>"),
        Some(&base),
        LockMode::Update,
    );
    let message = refused(response, "PLAN-11");
    assert!(message.contains("map:rooms/slot:left"), "{message}");
    // Each of these lists has the rows of `rooms`.
    for list in [
        "Array.from(s.rooms)",
        "[...s.rooms]",
        "s.rooms.filter((room) => s.log === \"\")",
        "(s.log === \"\" ? s.rooms : [])",
    ] {
        let lock = first(&rooms(list, "<room.left/>")).updated_lock;
        assert_eq!(numbers(&lock, site), numbers(&base, site), "{list}");
    }

    let either = "const child = (s.log === \"\" ? s.left : s.right)({});";
    let response = compile(&notes(&[either], "{child.title}"), None, LockMode::Init);
    let message = refused(response, "PLAN-12");
    assert!(message.contains("give each case its own"), "{message}");
    first(&apply("{s.log === \"\" ? <Left/> : <Right/>}"));
}

#[test]
fn the_name_of_the_state_does_not_matter() {
    let source = notes(
        &[FIRST, "const child = s.left({});"],
        "{child.title}<s.right/>",
    );
    let base = first(&source).updated_lock;
    let renamed = source
        .replace("s: PatternState", "room: PatternState")
        .replace("s.left", "room.left")
        .replace("s.right", "room.right")
        .replace("say(s)", "say(room)")
        .replace("keep(s)", "keep(room)");
    assert_ne!(renamed, source);
    let same = compiled(compile(&renamed, Some(&base), LockMode::Check));
    assert_eq!(same.updated_lock, base);
}

/// A name has the handler itself, not the constant that binds it.
#[test]
fn a_request_can_bind_its_handler_in_place() {
    let base = first(&notes(&[FIRST], "{first.pending}")).updated_lock;
    let in_place = FIRST.replace("speak", "say(s)");
    let same = notes(&[&in_place], "{first.pending}");
    let same = compiled(compile(&same, Some(&base), LockMode::Check));
    assert_eq!(same.updated_lock, base);
}

#[test]
fn a_directory_named_like_a_site_does_not_hide_a_number() {
    let path = "lib/request/form.tsx";
    let form = requests(&[FIRST]).replace("export default pattern", "export const Form = pattern");
    let entry = r#"import {pattern, UI, type PatternRef, type PatternState} from "@commonfabric/pattern-language";
import {Form} from "./lib/request/form.tsx";
type Editor = PatternRef<{}, {title: string}>;
export default pattern((s: PatternState<{left: Editor; right: Editor; log: string}>) => ({
  [UI]: <Form left={s.left} right={s.right} log={s.log}/>,
}));"#;
    let plan = compiled(compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), entry.into()), (path.into(), form)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    }));
    let named = plan.updated_lock;
    assert!(!named.numbers_sites());
    let mut old = numbered(&named, &[(FIRST_SITE, "/request/0")]);
    assert!(old.numbers_sites());
    let stored = old.clone();
    old.take_site_names(&stored, &named, &BTreeMap::new());
    assert_eq!(old, named);
}

const CALLS: &str = r#"import {handler, nearest, once, pattern, requireIntegrity, searchText, UI, type CurrentPrincipal, type Default, type InstanceRef, type PatternRef, type PatternState, type Vector} from "@commonfabric/pattern-language";
interface Card {title: string}
interface Made {card: InstanceRef<Card>}
interface Copied {card: InstanceRef<Card>}
interface Item {title: string; note: string; x: Vector<"numbers">}
type Maker = PatternRef<{title: string}, Card>;
type Evidence = readonly [{kind: "authored-by"; subject: CurrentPrincipal}];
type State = {
  make: Maker; other: Maker; one?: InstanceRef<Card>; two?: InstanceRef<Card>;
  cards: Made[]; more: Copied[]; items: Item[]; target: Vector<"numbers">;
  text: Default<string, "">; log: Default<string, "">;
};
const say = handler<{text: string}, State>(({text}, s) => { s.log = text; });
const add = handler<{title: string}, State>(({title}, s) => { MAKE });
export default pattern((s: PatternState<State>) => {
  const speak = say(s);
  BODY
  return {speak, add: add(s), cards: s.cards, more: s.more, [UI]: <div>SHOWN</div>};
});"#;

/// The source of a pattern with these statements, whose handler `add` runs
/// `make`. The page shows every list that a statement declares.
fn calls(make: &str, statements: &[&str]) -> String {
    let mut shown = String::new();
    for statement in statements {
        let name = statement.split(' ').nth(1).unwrap();
        shown += &match name {
            "first" => "{first.pending}".to_owned(),
            "child" => "{child.title}".to_owned(),
            _ => format!("{{{name}.map((text) => <p>{{text}}</p>)}}"),
        };
    }
    CALLS
        .replace("MAKE", make)
        .replace("BODY", &statements.join("\n  "))
        .replace("SHOWN", &shown)
}

const CHILD: &str = "const child = s.other({title: s.text});";
const TITLES: &str = "const titles = searchText(s.items, s.text, {fields: (row) => [row.title]}).slice(0, 3).map((hit) => hit.row.title);";
const NOTES_FOUND: &str = "const notes = searchText(s.items, s.text, {fields: (row) => [row.note]}).slice(0, 3).map((hit) => hit.row.title);";
const NEAR: &str = "const near = nearest(s.items, (row) => row.x, s.target).slice(0, 3).map((hit) => hit.row.title);";
const NEAREST: &str = "const closest = nearest(s.items, (row) => row.x, s.target).slice(0, 1).map((hit) => hit.row.title);";
const SIGNED: &str = "const signed = s.items.map((row) => requireIntegrity<Evidence>(row.title));";
const SIGNED_NOTES: &str =
    "const signedNotes = s.items.map((row) => requireIntegrity<Evidence>(row.note));";
const LATEST: &str = "const latest = s.items.slice(-3).map((row) => row.title);";
const MAKE: &str = "s.cards.push({card: s.make({title})});";
const MAKE_MORE: &str = "s.more.push({card: s.make({title})});";

const TITLES_SITE: &str = "entry#default/const:titles/searchText:items";
const NEAR_SITE: &str = "entry#default/const:near/nearest:items";
const SIGNED_SITE: &str = "entry#default/const:signed/map:items/requireIntegrity:row.title";
const MAKE_SITE: &str = "entry#add/push:cards/key:card/call:make";

#[test]
fn a_call_keeps_its_number_when_a_request_or_a_child_is_added() {
    for (statement, site) in [
        (TITLES, TITLES_SITE),
        (NEAR, NEAR_SITE),
        (SIGNED, SIGNED_SITE),
        (LATEST, MAKE_SITE),
    ] {
        let base = first(&calls(MAKE, &[statement])).updated_lock;
        assert_eq!(numbers(&base, site).len(), 1, "{site} is not in {base:?}");
        assert!(!base.numbers_sites());
        for others in [
            &[FIRST, statement][..],
            &[CHILD, statement],
            &[LATEST, statement],
            &[FIRST, CHILD, statement],
        ] {
            if others[..others.len() - 1].contains(&statement) {
                continue;
            }
            let next = update(&calls(MAKE, others), &base);
            assert_eq!(numbers(&next, site), numbers(&base, site));
        }
    }
}

#[test]
fn calls_that_change_places_keep_their_numbers() {
    let both = |one, two| [[one, two].concat(), [two, one].concat()];
    let [made, turned] = both(MAKE, MAKE_MORE);
    for (one, two) in [
        (TITLES, NOTES_FOUND),
        (NEAR, NEAREST),
        (SIGNED, SIGNED_NOTES),
    ] {
        let source = calls(&made, &[one, two]);
        let base = first(&source).updated_lock;
        // The name of the state does not matter, in the pattern or the handler.
        let mut renamed = source;
        for (from, to) in [
            (" s.", " board."),
            (";s.", ";board."),
            ("(s.", "(board."),
            ("{s.", "{board."),
            ("(s)", "(board)"),
            (", s)", ", board)"),
            ("(s:", "(board:"),
        ] {
            renamed = renamed.replace(from, to);
        }
        let renamed = compiled(compile(&renamed, Some(&base), LockMode::Check));
        assert_eq!(renamed.updated_lock, base);
        let swapped = calls(&turned, &[two, one]);
        let swapped = compiled(compile(&swapped, Some(&base), LockMode::Check));
        assert_eq!(swapped.updated_lock, base);
        // A call that goes leaves its number to no other.
        let next = update(&calls(MAKE_MORE, &[two]), &base);
        let site = "entry#add/push:more/key:card/call:make";
        assert_eq!(numbers(&next, site), numbers(&base, site));
        assert!(numbers(&next, MAKE_SITE).is_empty());
        for id in numbers(&base, MAKE_SITE).values() {
            assert!(next.derived_sites.retired.contains(id));
        }
    }
}

/// The name that a handler gives a list of its state does not matter.
#[test]
fn a_call_in_a_push_has_the_name_of_the_field() {
    let base = first(&calls(MAKE, &[])).updated_lock;
    assert_eq!(numbers(&base, MAKE_SITE).len(), 1);
    let named = "const {cards: list} = s; list.push({card: s.make({title})});";
    let named = compiled(compile(&calls(named, &[]), Some(&base), LockMode::Check));
    assert_eq!(named.updated_lock, base);
}

#[test]
fn calls_that_share_a_name_need_constants() {
    let search = |fields: &str| {
        format!(
            "{{searchText(s.items, s.text, {{fields: (row) => [row.{fields}]}}).slice(0, 3).map((hit) => <p>{{hit.row.title}}</p>)}}"
        )
    };
    let shown = format!("<div>{}\n{}</div>", search("title"), search("note"));
    let source = calls("", &[]).replace("<div></div>", &shown);
    let message = refused(compile(&source, None, LockMode::Init), "PLAN-12");
    let line = source.lines().position(|l| l.starts_with("{searchText"));
    let line = line.unwrap() + 1;
    let place = format!("`searchText` here from the one at line {line}, column 2.");
    assert!(message.contains(&place), "{message}");
    assert!(
        message.contains("`const first = searchText(...)`"),
        "{message}"
    );
    first(&calls("", &[TITLES, NOTES_FOUND]));

    let branches = |one: &str, two: &str| {
        calls(
            &format!("if (title === \"\") {{ {one} }} else {{ {two} }}"),
            &[],
        )
    };
    let set = "s.one = s.make({title});";
    let response = compile(&branches(set, set), None, LockMode::Init);
    let message = refused(response, "PLAN-12");
    assert!(message.contains("tell `make` here"), "{message}");
    assert!(
        message.contains("the constant inside each branch"),
        "{message}"
    );
    first(&branches(
        "const blank = s.make({title}); s.one = blank;",
        "const card = s.make({title}); s.one = card;",
    ));

    // Each field that a handler sets has a name of its own.
    let two = calls("s.one = s.make({title}); s.two = s.make({title});", &[]);
    let lock = first(&two).updated_lock;
    for site in ["entry#add/set:one/call:make", "entry#add/set:two/call:make"] {
        assert_eq!(numbers(&lock, site).len(), 1, "{lock:?}");
    }
    let either = "s.one = (title === \"\" ? s.make : s.other)({title});";
    let lock = first(&calls(either, &[])).updated_lock;
    assert_eq!(numbers(&lock, "/set:one/call:make,other").len(), 1);
}

/// The handler makes an instance in two cases of a `switch`. The helper `find`,
/// which the pattern calls twice, searches in a case and after a `return`.
#[test]
fn calls_in_a_switch_and_after_a_return_have_their_own_names() {
    let source = |more: [&str; 2], [card, copy]: [&str; 2], [all, some]: [&str; 2]| {
        let search = |text: &str| {
            format!("searchText(s.items, {text}, {{fields: (row) => [row.title]}}).length")
        };
        let make = format!(
            "switch (title) {{ {} case \"card\": {{ {card} break; }} case \"copy\": {{ {copy} break; }} default: s.log = title; }}",
            more[0],
        );
        let find = format!(
            "const speak = say(s);
  const find = (text: string): number => {{
    switch (text) {{ {} case \"all\": {{ {} }} }}
    if (text === \"\") return 0;
    {}
  }};
  const one = find(s.text);
  const two = find(s.log);",
            more[1],
            all.replace("SEARCH", &search("s.log")),
            some.replace("SEARCH", &search("text")),
        );
        calls(&make, &[])
            .replace("const speak = say(s);", &find)
            .replace("<div></div>", "<div>{one}{two}</div>")
    };
    let made = [
        "const card = s.make({title}); s.one = card;",
        "const copy = s.make({title}); s.one = copy;",
    ];
    let found = [
        "const all = SEARCH; return all;",
        "const some = SEARCH; return some;",
    ];

    let base = first(&source(["", ""], made, found)).updated_lock;
    for site in [
        "entry#add/const:card/call:make",
        "entry#add/const:copy/call:make",
        "entry#default/const:find/const:all/searchText:items",
        "entry#default/const:find/const:some/searchText:items",
    ] {
        assert_eq!(numbers(&base, site).len(), 1, "{site} is not in {base:?}");
    }
    let more = [
        "case \"none\": s.log = \"\"; break;",
        "case \"none\": return 0;",
    ];
    let next = compile(&source(more, made, found), Some(&base), LockMode::Check);
    assert_eq!(compiled(next).updated_lock, base);

    // Without constants the calls of one field or one helper share a name.
    let alike = ["s.one = s.make({title});"; 2];
    let response = compile(&source(["", ""], alike, found), None, LockMode::Init);
    let message = refused(response, "PLAN-12");
    assert!(message.contains("tell `make` here"), "{message}");
    let alike = ["return SEARCH;"; 2];
    let response = compile(&source(["", ""], made, alike), None, LockMode::Init);
    let message = refused(response, "PLAN-12");
    assert!(message.contains("tell `searchText` here"), "{message}");
}

/// The numbers are the ones that version 15 of the compiler gave this source.
#[test]
fn a_stored_source_names_the_calls_that_its_lock_numbers() {
    let last = TITLES.replace("slice(0, 3)", "slice(-3)");
    let statements = [CHILD, LATEST, FIRST, &last, NEAR, SIGNED];
    let source = calls(&[MAKE, MAKE_MORE].concat(), &statements);
    let plan = first(&source);
    let named = &plan.updated_lock;
    let mut old = numbered(
        named,
        &[
            ("/const:child/call:other", "/call:0"),
            (FIRST_SITE, "/request/0"),
            (TITLES_SITE, "entry#default/searchText/3"),
            (NEAR_SITE, "entry#default/nearest/4"),
            (SIGNED_SITE, "entry#default/integrity/5"),
            (MAKE_SITE, "entry#add/dynamic:7"),
            (
                "entry#add/push:more/key:card/call:make",
                "entry#add/dynamic:9",
            ),
        ],
    );
    // A slice that counts from the end of a list also had a number.
    let slices = [("entry#default/slice/1", 1), ("entry#default/slice/4", 4)];
    for (name, id) in slices {
        old.derived_sites.active.insert(name.into(), id);
    }
    assert!(old.numbers_sites());

    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    assert_eq!(stored.plan_hash, plan.plan_hash);
    let names = compiled(compile(&source, Some(&old), LockMode::NameSites)).updated_lock;
    let mut taken = old.clone();
    taken.take_site_names(&old, &names, &BTreeMap::new());
    assert!(!taken.numbers_sites());
    for (name, id) in slices {
        assert_eq!(taken.derived_sites.active.remove(name), Some(id));
    }
    assert_eq!(&taken, named);

    // Without that source the author decides, but not about a slice.
    let mut old = numbered(named, &[(TITLES_SITE, "entry#default/searchText/3")]);
    old.derived_sites.active.insert(slices[0].0.into(), 1);
    let message = refused(compile(&source, Some(&old), LockMode::Update), "PLAN-11");
    assert!(message.contains("searchText/3"), "{message}");
    assert!(!message.contains("slice"), "{message}");
    let old = numbered(named, &[(SIGNED_SITE, "entry#default/integrity/5")]);
    assert!(old.numbers_sites());
    let message = refused(compile(&source, Some(&old), LockMode::Check), "PLAN-11");
    assert!(message.contains("other calls by their order"), "{message}");
}

/// A stored pattern can have two calls of one name, and nobody is there to give
/// them constants when a server compiles it again. The numbers are the ones
/// that version 15 of the compiler gave this source.
#[test]
fn a_stored_source_keeps_the_numbers_of_calls_that_share_a_name() {
    let again = SIGNED.replace("signed", "again");
    let pairs = [TITLES, NOTES_FOUND, NEAR, NEAREST, SIGNED, &again];
    let statements = [&[CHILD, FIRST], &pairs[..]].concat();
    let make = |none: &str, some: &str| {
        let make = format!("if (title === \"\") {{ {none} }} else {{ {some} }}");
        calls(&make, &statements)
    };
    let constants = make(
        "const blank = s.make({title: \"none\"}); s.one = blank;",
        "const card = s.make({title}); s.one = card;",
    );
    let mut source = make(
        "s.one = s.make({title: \"none\"});",
        "s.one = s.make({title});",
    );
    // The view makes each call in place instead of using a constant.
    for statement in pairs {
        let (name, value) = statement["const ".len()..].split_once(" = ").unwrap();
        let value = value.trim_end_matches(';');
        source = source
            .replace(statement, "")
            .replace(&format!("{{{name}.map("), &format!("{{{value}.map("));
    }
    refused(compile(&source, None, LockMode::Init), "PLAN-12");

    let named = &first(&constants).updated_lock;
    let old = numbered(
        named,
        &[
            ("/const:child/call:other", "/call:0"),
            (FIRST_SITE, "/request/0"),
            (TITLES_SITE, "entry#default/searchText/2"),
            ("/const:notes/searchText:items", "/searchText/3"),
            (NEAR_SITE, "entry#default/nearest/4"),
            ("/const:closest/nearest:items", "/nearest/5"),
            (SIGNED_SITE, "entry#default/integrity/6"),
            (
                "/const:again/map:items/requireIntegrity:row.title",
                "/integrity/7",
            ),
            ("/const:blank/call:make", "/dynamic:8"),
            ("/const:card/call:make", "/dynamic:9"),
        ],
    );
    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);

    // The next save gives the child and the request their names. The author
    // then says which number each of the other calls has.
    let names = compiled(compile(&source, Some(&old), LockMode::NameSites));
    assert_eq!(names.plan_hash, stored.plan_hash);
    let mut taken = old.clone();
    taken.take_site_names(&old, &names.updated_lock, &BTreeMap::new());
    assert_eq!(numbers(&taken, FIRST_SITE), numbers(named, FIRST_SITE));
    let message = refused(compile(&source, Some(&taken), LockMode::Update), "PLAN-12");
    assert!(message.contains("a constant with its own"), "{message}");
    let message = refused(
        compile(&constants, Some(&taken), LockMode::Update),
        "PLAN-11",
    );
    assert!(message.contains("searchText/2"), "{message}");
}

/// A search over a filtered list reads an index that has the identifier of the
/// search.
#[test]
fn searches_over_filtered_lists_keep_their_indexes() {
    let search = |test: &str| {
        format!(
            "searchText(s.items.filter((row) => {test}), s.text, {{fields: (row) => [row.title]}}).map((hit) => hit.row.title)"
        )
    };
    let [blank, same] = ["row.note === \"\"", "row.note === s.text"].map(search);
    let names = [("blank", &blank), ("same", &same)];
    let [one, two] = names.map(|(name, search)| format!("const {name} = {search};"));
    // The number of values that each search compares, with its index.
    let indexes = |plan: &CompiledPlan| {
        let (plan, _) = decode_hashed_executable(&plan.plan_bytes).unwrap();
        let nodes = plan.queries.values().flat_map(|query| &query.nodes);
        let sources = nodes.filter_map(|node| match &node.operator {
            Operator::IndexedSearch { sources, .. } => Some(&sources[0]),
            _ => None,
        });
        let indexes = sources.map(|source| (source.parts.len(), source.index.0));
        indexes.collect::<BTreeMap<_, _>>()
    };

    let base = first(&calls("", &[&one, &two]));
    let lock = &base.updated_lock;
    let sites = ["blank", "same"].map(|name| {
        let site = format!("entry#default/const:{name}/searchText:items");
        (lock.derived_sites.active[&site], site)
    });
    let [(blank_id, blank_site), (same_id, same_site)] = &sites;
    let expected = BTreeMap::from([(0, *blank_id), (1, *same_id)]);
    assert_eq!(indexes(&base), expected);

    let turned = calls("", &[FIRST, &two, &one]);
    let turned = compiled(compile(&turned, Some(lock), LockMode::Update));
    assert_eq!(indexes(&turned), expected);

    // A stored source can have both without constants. It keeps the numbers,
    // and with them the indexes.
    let old = numbered(
        lock,
        &[
            (blank_site, "entry#default/searchText/0"),
            (same_site, "entry#default/searchText/1"),
        ],
    );
    let mut alike = calls("", &[&one, &two]);
    for ((name, search), statement) in names.into_iter().zip([&one, &two]) {
        alike = alike
            .replace(statement, "")
            .replace(&format!("{{{name}.map("), &format!("{{{search}.map("));
    }
    refused(compile(&alike, None, LockMode::Init), "PLAN-12");
    let stored = compiled(compile(&alike, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    assert_eq!(indexes(&stored), expected);
}

#[test]
fn a_list_that_is_cut_from_its_end_has_no_entry() {
    let twice =
        "const latest = [...s.items.slice(-3), ...s.items.slice(-5)].map((row) => row.title);";
    let lock = first(&calls("", &[twice])).updated_lock;
    assert!(numbers(&lock, "slice").is_empty());

    let mut old = lock.clone();
    old.derived_sites
        .active
        .insert("entry#default/slice/0".into(), 7);
    assert!(!old.numbers_sites());
    for lock_mode in [LockMode::Check, LockMode::Stored] {
        let same = compiled(compile(&calls("", &[twice]), Some(&old), lock_mode));
        assert_eq!(same.updated_lock, old);
    }
    // The author has no decision to make about it.
    let next = update(&calls("", &[FIRST, twice]), &old);
    assert!(numbers(&next, "slice").is_empty());
    assert_eq!(next.derived_sites.retired, [7]);
}

/// Both patterns run the one handler, whose calls have one name each.
#[test]
fn a_handler_of_two_patterns_has_one_name_for_a_call() {
    let source = calls(MAKE, &[FIRST]).replace(
        "export default",
        "const Quick = pattern((s: PatternState<State>) => ({add: add(s), [UI]: <p>{s.log}</p>}));\nexport default",
    );
    let shown = "<Quick make={s.make} other={s.other} one={s.one} two={s.two} cards={s.cards} \
                 more={s.more} items={s.items} target={s.target} text={s.text} \
                 log={s.log}/>";
    let source = source.replace("<div>{first", &format!("<div>{shown}{{first"));
    let alone = source.replace(FIRST, "").replace("{first.pending}", "");
    first(&alone);
    let named = "export const Tag = pattern((s: PatternState<Card>) => ({title: s.title, [UI]: <p>{s.title}</p>}));\nconst add = ";
    let direct = source.replace("const add = ", named).replace(
        MAKE,
        "const tag: InstanceRef<Card> = Tag({title}); s.cards.push({card: tag});",
    );
    first(&direct);
    let plan = first(&source);
    let named = &plan.updated_lock;
    let id = numbers(named, MAKE_SITE);
    assert_eq!(id.len(), 1);
    let id = *id.values().next().unwrap();

    // The number of a call depended on the other sites of each pattern.
    let mut old = numbered(named, &[(MAKE_SITE, "entry#add/dynamic:1")]);
    old.derived_sites
        .active
        .insert("entry#add/dynamic:2".into(), 7);
    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    let names = compiled(compile(&source, Some(&old), LockMode::NameSites)).updated_lock;
    let mut taken = old.clone();
    taken.take_site_names(&old, &names, &BTreeMap::new());
    assert!(!taken.numbers_sites());
    let mut found = vec![taken.derived_sites.active[MAKE_SITE]];
    found.extend(&taken.derived_sites.retired);
    found.sort_unstable();
    assert_eq!(found, [7, id]);
    assert_eq!(update(&source, &taken), taken);
}

/// The path of a module can look like a number, before the `#` of a name and
/// after what applies one of its patterns.
#[test]
fn a_directory_of_a_child_does_not_look_like_a_number() {
    let path = "lib/slice/1/nearest/2/cards.tsx";
    let cards = r#"import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {title: string};
export const Card = pattern((s: PatternState<State>) => ({[UI]: <b>{s.title}</b>}));
export const Tile = pattern((s: PatternState<State>) => ({[UI]: <i>{s.title}</i>}));"#;
    let compile = |child: &str, lock: Option<&PlanLock>, lock_mode| {
        let entry = format!(
            r#"import {{pattern, UI, type PatternState}} from "@commonfabric/pattern-language";
import {{{child}}} from "./{path}";
export default pattern((s: PatternState<{{title: string}}>) => ({{[UI]: <{child} title={{s.title}}/>}}));"#
        );
        compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), entry), (path.into(), cards.into())].into(),
            lock: lock.cloned(),
            edits: Default::default(),
            lock_mode,
            limits: Limits::default(),
        })
    };
    let base = compiled(compile("Card", None, LockMode::Init)).updated_lock;
    assert!(!base.numbers_sites());
    let message = refused(compile("Tile", Some(&base), LockMode::Update), "PLAN-11");
    assert!(message.contains("cards.tsx#Card"), "{message}");
}

/// A pattern whose handler `save` has this body.
fn saves(body: &str) -> String {
    format!(
        r#"import {{fetch, handler, pattern, UI, type Default, type PatternState}} from "@commonfabric/pattern-language";
type State = {{hook: Default<string, "/hook">; item: Default<string, "">; text: Default<string, "">}};
const ROOT = "/api";
const SAVE = "/save";
const save = handler<{{text: string}}, State>(({{text}}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{save: save(s), [UI]: <p>{{s.item}}</p>}}));"#
    )
}

/// A `fetch` that sends `text` to `url`.
fn post(url: &str) -> String {
    format!(r#"fetch({{method: "POST", url: {url}, body: text}});"#)
}

#[test]
fn a_fetch_in_a_handler_has_its_method_and_its_address_as_name() {
    for (body, name) in [
        (post(r#""/save""#), "fetch:POST:%2Fsave"),
        (post("SAVE"), "fetch:POST:%2Fsave"),
        (
            post("SAVE").replace("POST", "DELETE"),
            "fetch:DELETE:%2Fsave",
        ),
        (
            post("`${ROOT}/items/${s.item}?key=secret`"),
            "fetch:POST:%2Fapi%2Fitems%2F{.item}?1cd1504249f8f66b",
        ),
        (
            post(r##""/items/" + text + "#secret""##),
            "fetch:POST:%2Fitems%2F{@.text}?9249eaebfdc179b7",
        ),
        // The value can already have a query.
        (
            post(r#"s.item + "&key=secret""#),
            "fetch:POST:{.item}?4f529163f7b8d60c",
        ),
        (post(r#""/a=secret""#), "fetch:POST:%2Fa?1c72be8b974b6d29"),
        (post("s.hook"), "fetch:POST:{.hook}"),
        // A value can also end in the middle of a query.
        (
            post(r#"s.hook + "secret""#),
            "fetch:POST:{.hook}?c948978f9073112a",
        ),
        (
            post("`/a/${s.item}secret`"),
            "fetch:POST:%2Fa%2F{.item}?6182ead9754f2b67",
        ),
        (
            post(r#"s.hook + (text === "" ? "secret" : "/save")"#),
            "fetch:POST:{.hook}{|%2Fsave}?61ed411366f1dbf9",
        ),
        (
            post(r#""https://me:secret@example.com/save""#),
            "fetch:POST:?087548a68cbb628c",
        ),
        // The field can give the protocol.
        (
            post("`${s.item}//me:secret@example.com/save`"),
            "fetch:POST:{.item}?c95ab1280e7f4254",
        ),
        // This text ends inside a password.
        (
            post("`https://me:secret${s.item}@example.com/save`"),
            "fetch:POST:?6a92d86884cdcb3f",
        ),
        (
            post("`https://example.com/${s.item}`"),
            "fetch:POST:https%3A%2F%2Fexample%2Ecom%2F{.item}",
        ),
        // A query can follow the host directly.
        (
            post("`https://example.com?key=secret${s.item}`"),
            "fetch:POST:https%3A%2F%2Fexample%2Ecom?387d28cfacc4c588",
        ),
        (
            post("`https://${s.item}/save`"),
            "fetch:POST:https%3A%2F%2F{.item}%2Fsave",
        ),
        (
            post("`/items/${text.length - 1}/done`"),
            "fetch:POST:%2Fitems%2F{}?375951e7787baae8",
        ),
        (
            post(r#"["/a", "/secret"].join("")"#),
            "fetch:POST:{join()}?0a1722104165e88c",
        ),
        (
            format!("const url = s.hook.trim(); {}", post("url")),
            "fetch:POST:{hook}?d378e5db4786c8bd",
        ),
        (
            post("`/items/${s.item}/done`"),
            "fetch:POST:%2Fitems%2F{.item}%2Fdone",
        ),
        (post(r#""/{item}""#), "fetch:POST:%2F%7Bitem%7D"),
        (
            post(r#"text === "" ? "/blank?secret" : SAVE"#),
            "fetch:POST:{%2Fblank|%2Fsave}?9c3de7d3cae1fdcd",
        ),
        (
            post(r#""/api" + (text === "" ? "/blank" : SAVE)"#),
            "fetch:POST:%2Fapi{%2Fblank|%2Fsave}?92333dfad13aa1ed",
        ),
        (
            post(r#"s.hook || SAVE"#),
            "fetch:POST:{{.hook}|%2Fsave}?b85353fbb6093b61",
        ),
        (
            format!("const version = 1; {}", post("`/v${version}`")),
            "fetch:POST:%2Fv1",
        ),
        (
            post(&format!("\"/{}\"", "a".repeat(200))),
            "fetch:POST:%2Faaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?f06031c9caad5c19",
        ),
        (
            format!("const path = `${{SAVE}}/all`; {}", post("path")),
            "fetch:POST:%2Fsave%2Fall",
        ),
        (
            format!("const send = () => {{ {} }}; send();", post("SAVE")),
            "const:send/fetch:POST:%2Fsave",
        ),
    ] {
        let lock = first(&saves(&body)).updated_lock;
        let site = format!("entry#save/{name}");
        let found: Vec<_> = numbers(&lock, "fetch:").into_keys().collect();
        let expected = [
            format!("handler {site}/receive"),
            format!("relation {site}"),
            format!("site {site}"),
        ];
        assert_eq!(found, expected, "{body}");
        assert!(!lock.to_json().unwrap().contains("secret"), "{body}");
    }
}

#[test]
fn a_fetch_keeps_its_numbers_when_another_one_is_added_or_moved() {
    let [one, two] = ["SAVE", r#""/audit""#].map(post);
    let base = first(&saves(&one)).updated_lock;
    let both = update(&saves(&[&*two, &one].concat()), &base);
    let kept = |lock: &PlanLock| numbers(lock, "/fetch:POST:%2Fsave");
    assert_eq!(kept(&base).len(), 3);
    assert_eq!(kept(&both), kept(&base));
    let turned = saves(&[one, two.clone()].concat());
    let turned = compiled(compile(&turned, Some(&both), LockMode::Check));
    assert_eq!(turned.updated_lock, both);
    // A call that goes leaves its numbers to no other.
    let left = update(&saves(&two), &both);
    assert!(kept(&left).is_empty());
    assert_eq!(
        numbers(&left, "/fetch:POST:%2Faudit"),
        numbers(&both, "/fetch:POST:%2Faudit")
    );
}

#[test]
fn a_fetch_to_another_address_is_another_call() {
    let source = saves(&post("SAVE"));
    let base = first(&source).updated_lock;
    let moved = source.replace(r#"SAVE = "/save""#, r#"SAVE = "/other""#);
    let message = refused(compile(&moved, Some(&base), LockMode::Update), "PLAN-11");
    assert!(message.contains("fetch:POST:%2Fsave"), "{message}");
    let query = |text: &str| saves(&post(&format!("`/save?draft=${{text}}&{text}`")));
    let queried = first(&query("a=1")).updated_lock;
    assert!(!queried.to_json().unwrap().contains("a=1"));
    for changed in ["a=2", "a=1&b=1"] {
        let response = compile(&query(changed), Some(&queried), LockMode::Update);
        refused(response, "PLAN-11");
    }
    // The same address in another form is the same call.
    let same = saves(&post(r#"`/${"sa" + "ve"}`"#));
    let same = compiled(compile(&same, Some(&base), LockMode::Check));
    assert_eq!(same.updated_lock, base);
}

/// An expression in an address counts as it is written, whatever it is.
#[test]
fn fetches_to_different_addresses_have_different_names() {
    let numbers = |one: &str, two: &str| [one, two].map(|n| format!("`/p/${{{n}}}`"));
    let choice = |one: &str, two: &str| format!("\"/\" + (text === \"\" ? {one} : {two})");
    for [one, two] in [
        numbers("1 + 1", "11"),
        numbers("2 * 3", "2 * 4"),
        numbers("-1", "-2"),
        numbers("text.length - 1", "text.length - 2"),
        numbers("text.length - 1", "text.length * 1"),
        numbers("!true", "!false"),
        numbers("1e21", "\"1000000000000000000000\""),
        [
            choice("\"item\"", "\"hook\""),
            choice("s.item", "s.hook") + ".trim()",
        ],
        [choice("SAVE", "\"\""), choice("SAVE", "\"|\"")],
        ["", "a"].map(|with| format!("text === \"{with}\" ? \"/a\" : \"/b\"")),
        ["||", "??"].map(|or| format!("[s.hook].at(0) {or} SAVE")),
        ["s.hook.trim()", "s.hook"].map(String::from),
        // An event chooses the first address, and the state the second one.
        ["text", "s.text"].map(String::from),
        ["`/${text}`", "`/${s.text}`"].map(String::from),
        ["s.hook.trim()", "s.hook.toLowerCase()"].map(String::from),
        ["item()", "s.item"].map(String::from),
        ["`/${text}`.slice(1)", "`/${text}`.slice(2)"].map(String::from),
        ["page({of: text, at: 1})", "page({of: text, at: 2})"].map(String::from),
        ["page({of: text, at: 1})", "page({of: s.item, at: 1})"].map(String::from),
        [r#"[text, "/a"].join("")"#, r#"[text, "/b"].join("")"#].map(String::from),
        [r#"["/a", "b"].join("")"#, r#"["/a b"].join("")"#].map(String::from),
        [0, 1].map(|n| format!(r#"[{{to: text}}, {{to: "/b"}}].at({n})?.to ?? SAVE"#)),
        ["/a", "/b"].map(|to| format!(r#"[{{to: "{to}"}}].at(0)?.to ?? SAVE"#)),
        ["/a", "/b"].map(|to| format!(r#"[text].find((t) => t === "{to}") ?? SAVE"#)),
        [
            r#"[{to: text, or: "/a"}].at(0)?.to ?? SAVE"#,
            r#"[{to: text, or: "/a"}].at(0)?.or ?? SAVE"#,
        ]
        .map(String::from),
    ] {
        let body = [&*one, &two].map(post).concat();
        let page = "const page = (q: {of: string; at: number}) => `/${q.of}/${q.at}`;";
        let body = format!("const item = () => \"/a\"; {page} {body}");
        let lock = first(&saves(&body)).updated_lock;
        let sites = lock.derived_sites.active.into_keys();
        let names = sites.filter(|site| site.contains("/fetch:"));
        assert_eq!(names.count(), 2, "{one} and {two}");
    }
}

/// The digest covers the whole address, so it also differs for a part that the
/// name leaves out.
#[test]
fn addresses_that_look_the_same_in_the_lock_have_different_names() {
    let long = |end: &str| format!("\"/{}{end}\"", "a".repeat(130));
    let pairs = [
        ["\"/a?key=1\"", "\"/a?key=2\""],
        ["s.hook + \"one\"", "s.hook + \"two\""],
        ["`${s.hook}one/a`", "`${s.hook}one/b`"],
        ["`/${text.length - 1}/a`", "`/${text.length - 1}/b`"],
        [
            "s.hook + (text === \"\" ? \"one\" : \"\")",
            "s.hook + (text === \"\" ? \"\" : \"one\")",
        ],
        [
            "\"https://me:one@a.example/\"",
            "\"https://me:one@b.example/\"",
        ],
    ]
    .map(|pair| pair.map(String::from));
    for [one, two] in pairs.into_iter().chain([[long("1"), long("2")]]) {
        let body = [&*one, &two].map(post).concat();
        let lock = first(&saves(&body)).updated_lock;
        let sites = lock.derived_sites.active.into_keys();
        let names: Vec<_> = sites.filter(|site| site.contains("/fetch:")).collect();
        let [one, two] = &names[..] else {
            panic!("{names:?}")
        };
        let shown = |name: &str| name.split('?').next().unwrap().to_owned();
        assert_eq!(shown(one), shown(two));
    }
}

/// An expression in an address counts as it is written, but its layout does not.
/// Neither does the name of the state, or of a constant that it uses.
#[test]
fn an_address_keeps_its_name_in_another_layout() {
    let body = |address: &str| {
        let page = "const page = (q: {of: string; at: number}) => `/${q.of}/${q.at}`;";
        saves(&format!("{page} {}", post(address)))
    };
    let base = first(&body("page({of: SAVE + \"/\", at: text.length - 1})")).updated_lock;
    for other in [
        "page({\n  // The last page\n  of: SAVE + \"/\",\n  at: text.length\n    - 1,\n})",
        "page({of:SAVE+'/',at:text.length-1})",
    ] {
        let other = body(other).replace("SAVE", "PATH");
        let other = other.replace("}, s)", "}, state)");
        let kept = compiled(compile(&other, Some(&base), LockMode::Check));
        assert_eq!(kept.updated_lock, base);
    }
}

/// The method and the address of the only `fetch` in a handler with this body.
fn fetch_name(body: &str) -> String {
    let lock = first(&saves(body)).updated_lock;
    assert!(!lock.to_json().unwrap().contains("secret"), "{body}");
    let mut sites = lock.derived_sites.active.into_keys();
    let site = sites.find(|site| site.contains("/fetch:")).unwrap();
    site.split("/fetch:").last().unwrap().to_owned()
}

/// A variable counts with everything that the handler puts in it.
#[test]
fn a_fetch_follows_the_values_of_a_variable() {
    let with = |start: &str, url: &str| start.to_owned() + &post(url);
    let to = |start: &str| with(start, "to");
    let page = |step: &str| with(&format!("let page = 1; {step} "), "`/${page}`");
    let list = |change: &str| {
        let start = format!("const parts: string[] = []; {change} ");
        with(&start, r#"parts.join("")"#)
    };
    let map = |to: &str| {
        let start = format!(r#"const all = new Map<string, string>(); all.set("a", "{to}"); "#);
        with(&start, r#"all.get("a") ?? SAVE"#)
    };
    let inner = |part: &str| {
        let send = format!("const send = ({{{part}: to}}: {{one: string; two: string}}) =>");
        format!(
            r#"{send} {{ {} }}; send({{one: "/a", two: "/b"}});"#,
            to("")
        )
    };
    let each = |list: &str, part: &str| format!("for (const {part} of {list}) {{ {} }}", to(""));
    let rows = r#"[{one: "/a", two: "/b"}]"#;
    let both = |step: &str| {
        with(
            &format!(r#"let a = "/a"; let b = "/b"; {step} a = b; "#),
            "a",
        )
    };
    let picked = |[name, other]: [&str; 2]| {
        let pick = "const pick = (q: {to: string; cc: string}) => q.to;";
        let start = format!(r#"{pick} const {name} = "/a"; "#);
        with(&start, &format!("pick({{{name}, {other}: SAVE}})"))
    };
    for [one, two] in [
        // A constant that only gives a value another name
        ["text", "s.text"].map(|from| to(&format!("const to = {from}; "))),
        ["one", "two"].map(inner),
        ["/a", "/secret"].map(|value| to(&format!(r#"let to = "{value}"; "#))),
        ["/a", "/secret"].map(|value| to(&format!(r#"let to = ""; to = "{value}"; "#))),
        ["/a", "/secret"].map(|value| to(&format!(r#"let to = ""; (to) = "{value}"; "#))),
        ["page++;", "page--;"].map(page),
        ["page++;", ""].map(page),
        ["page += 1;", "page -= 1;"].map(page),
        ["b = a + b;", "b = b + a;"].map(both),
        // A list can also change through another name.
        ["/a", "/secret"].map(|to| list(&format!(r#"parts.push("{to}");"#))),
        ["/a", "/secret"].map(|to| list(&format!(r#"const same = parts; same.push("{to}");"#))),
        ["/a", "/secret"].map(|to| {
            let add = format!(r#"const add = (to: string[]) => {{ to.push("{to}"); }};"#);
            list(&format!("{add} add(parts);"))
        }),
        ["/a", "/secret"].map(map),
        ["/a", "/secret"].map(|to| each(&format!(r#"["{to}"]"#), "to")),
        ["{one: to}", "{two: to}"].map(|part| each(rows, part)),
        // `{to}` is short for `{to: to}`.
        [["to", "cc"], ["cc", "to"]].map(picked),
    ] {
        assert_ne!(fetch_name(&one), fetch_name(&two), "{one} and {two}");
    }

    let base = r#"let to = "/a"; if (text === "") to = "/b"; "#;
    let name = fetch_name(&to(base));
    assert!(name.starts_with("POST:{to}?"), "{name}");
    // The name does not say when the handler assigns a value.
    for same in [
        base.replace("===", "!=="),
        format!("let other = 1; {base} other++; "),
    ] {
        assert_eq!(fetch_name(&to(&same)), name, "{same}");
    }
}

/// A constant that takes a part of a value counts by the value.
#[test]
fn a_constant_that_takes_a_part_has_the_name_of_its_value() {
    let names = ["{to}", "{to, more}", "{more, to}", "{more: to}"].map(|taken| {
        let record = r#"[{to: "/a", more: "/b"}].at(0) ?? {to: "/a", more: "/b"}"#;
        let body = format!("const {taken} = {record}; {}", post("to"));
        let lock = first(&saves(&body)).updated_lock;
        let mut sites = lock.derived_sites.active.into_keys();
        sites.find(|site| site.contains("/fetch:")).unwrap()
    });
    assert!(names[0].contains("/fetch:POST:{to}?"), "{names:?}");
    assert_eq!(names[0], names[1]);
    assert_eq!(names[0], names[2]);
    assert_ne!(names[0], names[3]);
}

/// The compiler does not read what a function returns or what a record holds.
#[test]
fn an_address_can_change_in_a_function_or_a_record_and_keep_its_name() {
    for (declaration, address, name) in [
        ("const to = () => \"/a\";", "to()", "{to()}?"),
        ("const to = {save: \"/a\"};", "to.save", "{to.save}"),
    ] {
        let source = saves(&format!("{declaration} {}", post(address)));
        let base = first(&source).updated_lock;
        let site = format!("entry#save/fetch:POST:{name}");
        let mut sites = base.derived_sites.active.keys();
        assert!(sites.any(|key| key.starts_with(&site)), "{base:?}");
        let moved = source.replace("\"/a\"", "\"/b\"");
        let moved = compiled(compile(&moved, Some(&base), LockMode::Check));
        assert_eq!(moved.updated_lock, base, "{declaration}");
    }
}

/// Each constant is twice as long as the one before it.
#[test]
fn a_long_address_has_a_short_name() {
    let name = |text: &str| {
        let doubled = |n: usize| format!("const a{} = a{n} + a{n}; ", n + 1);
        let constants = (0..40).map(doubled).collect::<String>();
        let body = format!("const a0 = \"{text}\"; {constants}{}", post("a40"));
        let lock = first(&saves(&body)).updated_lock;
        let sites = lock.derived_sites.active.into_keys();
        let mut names = sites.filter(|site| site.contains("/fetch:"));
        names.next().unwrap()
    };
    assert_eq!(name("/ab").len(), name("/cd").len());
    assert!(name("/ab").len() < 200);
    assert_ne!(name("/ab"), name("/cd"));
}

/// The compiler follows each constant of an address inside the one before it.
#[test]
fn an_address_cannot_follow_a_chain_of_many_constants() {
    let chain = |length: usize| {
        let next = |n: usize| format!("const a{} = a{n}; ", n + 1);
        let constants = (0..length).map(next).collect::<String>();
        saves(&format!(
            "const a0 = \"/ab\"; {constants}{}",
            post(&format!("a{length}"))
        ))
    };
    first(&chain(100));
    let message = refused(compile(&chain(1000), None, LockMode::Init), "D16");
    assert!(message.contains("too many constants"), "{message}");
}

/// Each list counts with every change, for every `fetch`. So the comments in a
/// change are read many times.
#[test]
fn the_comments_in_an_address_count_as_work() {
    let lists = |make: fn(usize) -> String, between: &str| {
        let lists: Vec<_> = (0..20).map(make).collect();
        lists.join(between)
    };
    let declared = lists(|n| format!("const l{n}: string[] = [];"), " ");
    let url = lists(|n| format!("l{n}.join(\"\")"), " + ");
    let body = |comments: usize| {
        let send = |n| format!("const f{n} = () => {{ {} }}; f{n}();", post("url"));
        let calls: String = (0..10).map(send).collect();
        let comments = "/**/".repeat(comments);
        saves(&format!(
            "{declared} l0.push({comments}\"/a\"); const url = {url}; {calls}"
        ))
    };
    first(&body(1));
    let message = refused(compile(&body(8000), None, LockMode::Init), "D16");
    assert!(message.contains("work budget"), "{message}");
}

/// The numbers are the ones that earlier compilers gave these calls.
#[test]
fn a_stored_source_names_the_fetches_that_its_lock_numbers() {
    let [one, two] = ["SAVE", r#""/audit""#].map(post);
    let source = saves(&[one, two].concat());
    let plan = first(&source);
    let named = &plan.updated_lock;
    let old = numbered(
        named,
        &[
            ("/fetch:POST:%2Fsave", "/fetch/0"),
            ("/fetch:POST:%2Faudit", "/fetch/1"),
        ],
    );
    assert!(old.numbers_sites());
    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    assert_eq!(stored.plan_hash, plan.plan_hash);
    let names = compiled(compile(&source, Some(&old), LockMode::NameSites)).updated_lock;
    let mut taken = old.clone();
    taken.take_site_names(&old, &names, &BTreeMap::new());
    assert_eq!(&taken, named);
}

/// A stored pattern can send to one address in both branches of an `if`. It keeps
/// running. Its author learns what to write with the next save.
#[test]
fn fetches_that_share_a_name_need_functions() {
    let branches =
        |one: &str, two: &str| saves(&format!("if (text === \"\") {{ {one} }}\nelse {{ {two} }}"));
    let send = |name: &str| format!("const {name} = () => {{ {} }}; {name}();", post("SAVE"));
    let functions = branches(&send("first"), &send("second"));
    let named = &first(&functions).updated_lock;
    let old = numbered(
        named,
        &[
            ("/const:first/fetch:POST:%2Fsave", "/fetch/0"),
            ("/const:second/fetch:POST:%2Fsave", "/fetch/1"),
        ],
    );
    let source = branches(&post("SAVE"), &post(r#""/save""#));
    let stored = compiled(compile(&source, Some(&old), LockMode::Stored));
    assert_eq!(stored.updated_lock, old);
    let names = compiled(compile(&source, Some(&old), LockMode::NameSites)).updated_lock;
    let mut taken = old.clone();
    taken.take_site_names(&old, &names, &BTreeMap::new());
    assert_eq!(taken, old);

    for lock in [None, Some(&taken)] {
        let mode = lock.map_or(LockMode::Init, |_| LockMode::Update);
        let message = refused(compile(&source, lock, mode), "PLAN-12");
        assert!(
            message.contains("`fetch` here from the one at line"),
            "{message}"
        );
        assert!(
            message.contains("`const first = () => { fetch(...); };`, and call it as `first()`"),
            "{message}"
        );
    }
    // The author then says which number each call has.
    let message = refused(
        compile(&functions, Some(&taken), LockMode::Update),
        "PLAN-11",
    );
    assert!(message.contains("fetch/0"), "{message}");
}

/// A name takes every character that JavaScript allows in an identifier, such
/// as a combining mark, a connector and a joiner, and not only letters and
/// digits.
#[test]
fn a_shorthand_property_names_the_whole_identifier() {
    for name in ["to", "a\u{301}", "a\u{203f}b", "a\u{200d}b"] {
        let call = |object: &str| {
            let pick = format!("const pick = (q: {{{name}: string}}) => q.{name};");
            let body = format!(r#"{pick} const {name} = s.text; "#);
            fetch_name(&(body + &post(&format!("pick({object})"))))
        };
        assert_eq!(
            call(&format!("{{{name}}}")),
            call(&format!("{{{name}: {name}}}")),
            "{name:?}"
        );
    }
}

/// The rows of an event have one count for each list, so every `push` to the
/// list has the site that a lock with a single one records.
#[test]
fn pushes_to_one_list_share_their_site() {
    let source = |body: &str| {
        format!(
            r#"import {{handler, pattern, type PatternState}} from "@commonfabric/pattern-language";
type State = {{notes: {{text: string}}[]; log: {{text: string}}[]}};
const save = handler<{{text: string}}, State>(({{text}}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{save: save(s), notes: s.notes.length, log: s.log.length}}));"#
        )
    };
    let [note, none] = ["text", r#""none""#].map(|t| format!("s.notes.push({{text: {t}}});"));
    let log = "s.log.push({text});";
    let base = first(&source(&[&note, log].concat())).updated_lock;
    for body in [
        format!("if (text) {{ {note} }} else {{ {none} }} {log}"),
        format!("{none} {log} {note} {note}"),
        format!(
            "const one = () => {{ {none} }}; const two = () => {{ {note} }}; one(); two(); {log}"
        ),
    ] {
        let plan = compiled(compile(&source(&body), Some(&base), LockMode::Check));
        assert_eq!(plan.updated_lock, base, "{body}");
    }
}
