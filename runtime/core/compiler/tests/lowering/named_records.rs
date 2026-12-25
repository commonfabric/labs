//! Checks an input that is a record of a named `interface`, where no list of
//! the program has rows of that `interface`.

use super::*;
use commonfabric_core_ir::plan::{RefKind, TypeDef};

/// A program with a `Part` that takes an `Item`. `state` is the state of the
/// page, `made` the statements of its handler, and `view` what it shows.
fn program(input: &str, state: &str, made: &str, view: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type Default, handler, type InstanceRef, isReady, type JSX, pattern, type PatternRef, type PatternState, UI, type Verb, type Wish }} from "@commonfabric/pattern-language";
interface Item {{ text: string; hidden: string }}
interface Line {{ title: string; item: Item }}
interface Shown {{ text: string }}
type Kind = PatternRef<{{ {input} }}, {{ [UI]: JSX.Element }}>;
type Page = InstanceRef<{{ add: Verb<{{ kind: Kind }}> }}>;
type Closed = InstanceRef<{{ add: Verb<{{ kind: PatternRef<{{}}, {{ [UI]: JSX.Element }}> }}> }}>;
const Part = pattern((s: PatternState<{{ {input} }}>) => ({{ text: s.item?.text ?? "none", [UI]: <p>{{s.item?.text ?? "none"}}</p> }}));
type State = {{ title: Default<string, "">; {state} }};
const make = handler<void, State>((_, s) => {{ {made} }});
export default pattern((s: PatternState<State>) => ({{ make: make(s), [UI]: <main>{{s.title}}{view}</main> }}));"#
    ))
}

const OWN: &str = r#"<Part item={{ text: s.title, hidden: "b" }} />"#;
const SENT: &str = "s.page.add({ kind: Part.bind({}) });";
const BOUND: &str = r#"s.page.add({ kind: Part.bind({ item: { text: s.title, hidden: "b" } }) });"#;
const MADE: &str = "made: Default<{ one: InstanceRef<Shown> }[], []>;";
const CREATED: &str = r#"const one: InstanceRef<Shown> = Part({ item: { text: s.title, hidden: "b" } }); s.made.push({ one });"#;

/// The programs that give the part a record, by name.
fn programs() -> Vec<(&'static str, CompileRequest)> {
    let (required, optional) = ("item: Item", "item?: Item");
    let lines = "lines: Default<Line[], []>;";
    let each = "{s.lines.map((line) => <Part item={line.item} />)}";
    let title = r#"s.title = "a";"#;
    let twice = format!("{{s.lines.map((line) => <p>{{line.title}}<Part /></p>)}}{OWN}");
    vec![
        ("sent, required", program(required, "page: Page;", SENT, "")),
        ("sent, optional", program(optional, "page: Page;", SENT, "")),
        ("shown, required", program(required, "", title, OWN)),
        ("shown, optional", program(optional, "", title, OWN)),
        ("from a row", program(required, lines, title, each)),
        ("created", program(required, MADE, CREATED, "")),
        ("bound", program(optional, "page: Closed;", BOUND, "")),
        // One use gives the item and another does not.
        ("shown twice", program(optional, lines, title, &twice)),
        // The item comes only inside another input.
        (
            "in a list",
            program(
                "item?: Item; lines: Line[]",
                lines,
                title,
                "<Part lines={s.lines} />",
            ),
        ),
        (
            "wished",
            program(
                required,
                r#"item: Wish<Item, "space", "item">;"#,
                title,
                "{isReady(s.item) && <Part item={s.item} />}",
            ),
        ),
    ]
}

/// Whether a plan has a type that refers to a row.
fn refers_to_rows(plan: &ExecutablePlan) -> bool {
    plan.types.iter().any(|ty| {
        matches!(
            ty,
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        )
    })
}

/// The relations that hold a row of an input instead of a list.
fn own_rows(compiled: &CompiledPlan) -> Vec<&String> {
    let relations = compiled.updated_lock.relations.active.keys();
    relations.filter(|path| path.ends_with("/row")).collect()
}

#[test]
fn a_part_takes_a_record_of_a_named_interface() {
    for (name, request) in programs() {
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = parity(&request)
        else {
            panic!("{name}: {:?}", parity(&request))
        };
        let own = own_rows(&compiled);
        assert!(own.is_empty(), "{name}: {own:?}");
    }
}

#[test]
fn a_part_takes_a_row_where_the_page_has_a_list_of_the_interface() {
    for (list, expected) in [("", false), ("items: Default<Item[], []>;", true)] {
        let state = format!("{list} page: Page;");
        let (_, plan) = linked(&program("item?: Item", &state, SENT, ""));
        assert_eq!(refers_to_rows(&plan), expected, "{list}");
    }
}

/// The rows of a wished list belong to another instance.
#[test]
fn a_part_takes_no_row_of_a_wished_list() {
    for input in ["item: Item", "item?: Item"] {
        let request = program(
            input,
            r#"items: Wish<Item[], "space", "items">;"#,
            r#"s.title = "a";"#,
            "{isReady(s.items) && s.items.map((row) => <Part item={row} />)}",
        );
        refused(&request, "PLAN-61");
    }
}

#[test]
fn the_installed_pattern_keeps_a_row_of_its_own() {
    let view = "<Part item={s.item} />";
    let (compiled, _) = linked(&program(
        "item: Item",
        "item: Item;",
        r#"s.title = "a";"#,
        view,
    ));
    let own = own_rows(&compiled);
    assert_eq!(own.len(), 1, "{own:?}");
}

/// The stored form of the input stays the same until a page gives it, so a save
/// of an unchanged page asks for no change of its lock. Nobody can give an input
/// that the contract of a bound part leaves out.
#[test]
fn a_part_keeps_a_row_of_its_own_where_no_page_gives_the_input() {
    const MAKES: &str = "const one: InstanceRef<Shown> = Part({}); s.made.push({ one });";
    let state = format!("{MADE} page: Closed;");
    for (made, view) in [("", "<Part />"), (MAKES, ""), (SENT, "")] {
        let made = format!(r#"s.title = "a"; {made}"#);
        let (compiled, _) = linked(&program("item?: Item", &state, &made, view));
        assert_eq!(own_rows(&compiled), ["entry#Part.item/row"], "{made}");
    }
}

#[test]
fn a_page_that_starts_to_give_the_input_retires_the_row_of_the_part() {
    let page = |list: &str, view: &str| program("item?: Item", list, r#"s.title = "a";"#, view);
    let before = linked(&page("", "<Part />")).0.updated_lock;
    let number = before.relations.active["entry#Part.item/row"];

    let mut request = page("", OWN);
    request.lock = Some(before);
    request.lock_mode = LockMode::Update;
    let after = linked(&request).0.updated_lock;
    assert_eq!(after.relations.retired, [number]);

    let mut request = page("others: Default<Line[], []>;", OWN);
    request.lock = Some(after);
    request.lock_mode = LockMode::Update;
    let later = linked(&request).0.updated_lock;
    assert_eq!(later.relations.retired, [number]);
    assert!(!later.relations.active.values().any(|id| *id == number));
}
