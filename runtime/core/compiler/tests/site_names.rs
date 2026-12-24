//! Checks that a request, and a child applied through a reference, keep their
//! identifiers when other sites are added, removed or moved (PLAN-12).
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::*;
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
    taken.take_site_names(named, &BTreeMap::new());
    assert_eq!(&taken, named);

    // An author can decide about a site by the number that the lock shows.
    let decision = Edits {
        retire: vec!["entry#default/request/0".into()],
        ..Default::default()
    };
    let mut taken = old.clone();
    taken.take_site_names(named, &[("relations".to_owned(), decision)].into());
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
    taken.take_site_names(&names, &BTreeMap::new());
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

    let mut taken = old;
    taken.take_site_names(&named, &BTreeMap::new());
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
    old.take_site_names(&named, &BTreeMap::new());
    assert_eq!(old, named);
}
