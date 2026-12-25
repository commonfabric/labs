//! Checks which inputs a page can leave out where it applies a `PatternRef`, and
//! which attributes it can write as a literal.

use super::*;
use commonfabric_core_ir::plan::{Binding, InputId, PlanTable};

/// A page that applies a stored reference with the inputs `given` and the
/// attributes `attributes`. `add` is the body of its handler.
fn page_adding(add: &str, given: &str, own: &str, attributes: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, UI }} from "@commonfabric/pattern-language";
interface Item {{ text: string }}
type Kind = PatternRef<{{ {given} }}, {{ title: string }}>;
type State = {{ title: Default<string, "">; kinds: Default<{{ kind: Kind }}[], []> }};
export const Part = pattern((s: PatternState<{{ {own} }}>) => ({{ title: "part", [UI]: <p>part</p> }}));
const add = handler<void, State>((_, s) => {{ {add} }});
export default pattern((s: PatternState<State>) => ({{ add: add(s), [UI]: <main>{{s.kinds.map((row) => <row.kind {attributes}/>)}}</main> }}));"#
    ))
}

/// Such a page, which stores no reference itself. Its plan names no other plan,
/// so it can be verified alone.
fn page(given: &str, attributes: &str) -> CompileRequest {
    page_adding(r#"s.title = "added";"#, given, given, attributes)
}

/// The inputs that the page of `plan` binds for its part.
fn bound(plan: &mut ExecutablePlan) -> &mut PlanTable<InputId, Binding> {
    let mut nodes: Vec<_> = plan
        .templates
        .values_mut()
        .map(|template| &mut template.root)
        .collect();
    while let Some(node) = nodes.pop() {
        match node {
            TemplateNode::Application { bindings, .. } => return bindings,
            TemplateNode::Element { children, .. } => nodes.extend(children),
            _ => {}
        }
    }
    panic!("the page applies no part")
}

#[test]
fn a_page_can_leave_out_an_optional_input_of_a_reference() {
    for (given, attributes, count) in [
        ("text?: string", "", 0),
        ("item?: Item", "", 0),
        ("item?: InstanceRef<Item>", "", 0),
        ("item?: InstanceRef<Item>", "item={undefined}", 1),
        ("text?: string; more?: string", "text={s.title}", 1),
        ("text?: string", "text={undefined}", 1),
    ] {
        let (_, mut plan) = accepted(&page(given, attributes));
        assert_eq!(bound(&mut plan).len(), count, "{given} {attributes}");
    }
}

#[test]
fn an_optional_input_of_a_reference_takes_a_literal() {
    for (given, attributes) in [
        ("text?: string", r#"text="a""#),
        ("on?: boolean", "on"),
        (r#"tone: "calm" | "loud""#, r#"tone="loud""#),
        (r#"tone?: "calm" | "loud""#, r#"tone="loud""#),
    ] {
        let (_, mut plan) = accepted(&page(given, attributes));
        assert_eq!(bound(&mut plan).len(), 1, "{given} {attributes}");
    }
}

#[test]
fn an_optional_input_of_a_named_pattern_takes_a_literal() {
    accepted(&request(
        r#"import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
const Part = pattern((s: PatternState<{ tone?: "calm" | "loud" }>) => ({ [UI]: <p>{s.tone ?? "none"}</p> }));
export default pattern((_: PatternState<{}>) => ({ [UI]: <main><Part tone="loud" /></main> }));"#,
    ));
}

#[test]
fn a_page_gives_every_other_input_of_a_reference() {
    refused_with(
        &page("text: string", ""),
        "missing attribute text",
        "a required input",
    );
    let default = r#"text: Default<string, "a">"#;
    refused_with(
        &page(default, ""),
        "give the input `text` a value",
        "an input with a default",
    );
    // The verifier does not rely on the compiler for this.
    let (_, mut plan) = accepted(&page("text: string", "text={s.title}"));
    bound(&mut plan).clear();
    assert!(verify_plan(&plan).is_err());
}

#[test]
fn a_part_that_requires_an_input_fits_no_reference_that_can_leave_it_out() {
    let store = "s.kinds.push({ kind: Part.bind({}) });";
    refused_with(
        &page_adding(store, "text?: string", "text: string", ""),
        "PatternRef is not assignable to PatternRef",
        "a part that requires the input",
    );
}
