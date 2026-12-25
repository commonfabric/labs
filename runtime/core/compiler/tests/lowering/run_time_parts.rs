//! Checks what a page can hand to a part that it chooses at run time, through a
//! `PatternRef`. The part can belong to another program, where a relation number
//! stands for another relation. The server does not compare the numbers. It
//! relies on the compiler to bind no rows of the page to such a part.

use super::*;
use commonfabric_core_ir::plan::Binding;

/// A page whose view is `view` and whose handler has the statements `body`. The
/// reference `s.kind` and the pattern `Part` take the inputs `given`.
fn page(given: &str, body: &str, view: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type Default, handler, pattern, type PatternRef, type PatternState, UI, type Writable }} from "@commonfabric/pattern-language";
interface Item {{ text: string; hidden: string }}
type Kind = PatternRef<{{ {given} }}, {{ title: string }}>;
type State = {{ title: Default<string, "">; draft: Writable<string>; items: Default<Item[], []>; kind: Kind; kinds: Default<{{ kind: Kind }}[], []> }};
export const Part = pattern((s: PatternState<{{ {given} }}>) => ({{ title: "part", [UI]: <p>part</p> }}));
const add = handler<void, State>((_, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ add: add(s), names: s.items.map((i) => i.text), [UI]: {view} }}));"#
    ))
}

const BIND: &str = "s.kinds.push({ kind: Part.bind({}) });";

#[test]
fn a_part_chosen_at_run_time_gets_single_values_and_fields() {
    for (given, input) in [
        ("text: string", "text={s.title}"),
        ("item: { text: string }", "item={{ text: s.title }}"),
        ("text: Writable<string>", "text={s.draft}"),
    ] {
        let response = parity(&page(given, BIND, &format!("<s.kind {input}/>")));
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{given}: {response:?}")
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let mut roots = plan.templates.values().map(|template| &template.root);
        let bindings = roots.find_map(|root| match root {
            TemplateNode::Application { bindings, .. } => Some(bindings),
            _ => None,
        });
        let bindings = bindings.expect("the page's part");
        assert_eq!(bindings.len(), 1, "{given}");
        assert!(
            bindings
                .values()
                .all(|binding| matches!(binding, Binding::Column { .. } | Binding::Input { .. })),
            "{given}: {bindings:?}"
        );
    }
}

#[test]
fn a_pattern_reference_takes_no_list() {
    refused_with(
        &page("items: Item[]", BIND, "<p>page</p>"),
        "a pattern reference cannot hold a list input",
        "a list input",
    );
}

#[test]
fn a_part_chosen_at_run_time_takes_no_row_of_the_page() {
    let nested = |input: &str| {
        format!(
            "<div>{{s.items.map((i) => <p>{{s.kinds.map((r) => <r.kind {input}/>)}}</p>)}}</div>"
        )
    };
    let first = "<s.kind item={s.items.at(0)}/>";
    for (case, given, view, message) in [
        (
            "the row of an outer list",
            "item: Item",
            nested("item={i}"),
            "cannot capture `i` here",
        ),
        (
            "a record of the row of an outer list",
            "item: { text: string }",
            nested("item={{ text: i.text }}"),
            "cannot capture `i` here",
        ),
        (
            "a found row with a field that the part does not name",
            "item?: { text: string }",
            first.into(),
            "Incompatible values",
        ),
    ] {
        refused_with(&page(given, BIND, &view), message, case);
    }
}
