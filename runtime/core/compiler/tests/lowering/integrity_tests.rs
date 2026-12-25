//! Checks what `hasIntegrity` compiles to (LANG-91).

use super::*;
use commonfabric_core_ir::plan::Operation;

/// How many comparisons of a label the functions of `plan` have, also inside a
/// branch.
fn comparisons(plan: &ExecutablePlan) -> usize {
    fn count(block: &Block) -> usize {
        let each = |instruction: &Instruction| match &instruction.operation {
            Operation::LabelMeets { .. } => 1,
            Operation::If { yes, no, .. } => count(&yes.body) + count(&no.body),
            _ => 0,
        };
        block.instructions.iter().map(each).sum()
    }
    plan.functions.iter().map(|f| count(&f.body)).sum()
}

fn page(handler: &str, shown: &str) -> CompileRequest {
    source("s.signed = false;", handler, shown)
}

fn source(event: &str, handler: &str, shown: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type CurrentPrincipal, type Default, handler, hasIntegrity, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
type Author = readonly [{{ kind: "authored-by"; subject: CurrentPrincipal }}];
interface Note {{ text: string; tag: string }}
interface Pin {{ note: Note }}
interface Draft {{ title?: string; note?: string }}
type State = {{ mine: Default<string, "">; signed: Default<boolean, false>; count: Default<number, 0>; notes: Default<Note[], []>; pins: Default<Pin[], []>; drafts: Default<Draft[], []>; last?: Note }};
const keep = handler<{{ note: Note }}, State>(({{ note }}, s) => {{ {event} }});
const judge = handler<void, State>((_, s) => {{ {handler} }});
export default pattern((s: PatternState<State>) => ({{ judge: judge(s), keep: keep(s), [UI]: <main>{shown}</main> }}));"#
    ))
}

#[test]
fn a_view_and_a_handler_compare_the_label_of_a_value() {
    let shown = "{hasIntegrity<Author>(s.mine) ? 'signed' : 'open'}";
    for (handler, shown, expected) in [
        ("s.signed = false;", shown, 1),
        ("s.signed = hasIntegrity<Author>(s.mine);", "", 1),
        // One comparison for each field of a row.
        (
            "s.signed = false;",
            "{s.notes.map((note) => <p>{hasIntegrity<Author>(note) ? 'whole' : 'part'}</p>)}",
            2,
        ),
        (
            "s.signed = false;",
            "{s.notes.map((note) => <p>{hasIntegrity<Author>(note.text) ? 'whole' : 'part'}</p>)}",
            1,
        ),
        // A record inside a record is not a value of its own.
        (
            "s.signed = hasIntegrity<Author>({ a: { b: s.mine, c: s.mine }, d: s.mine });",
            "",
            3,
        ),
        // An optional field is compared if it has a value.
        (
            "s.signed = false;",
            "{s.drafts.map((draft) => <p>{hasIntegrity<Author>(draft) ? 'whole' : 'part'}</p>)}",
            2,
        ),
    ] {
        let (_, plan) = accepted(&page(handler, shown));
        assert_eq!(comparisons(&plan), expected, "{handler} {shown}");
    }
}

/// The label of a reference says who chose a row, and not who wrote it.
#[test]
fn a_row_behind_a_field_or_in_a_list_is_not_tested_by_its_reference() {
    let message = "does not support a value that holds rows yet";
    for value in ["{ choice: note }", "[note]", "{ a: { b: [note] } }"] {
        let event = format!("s.signed = hasIntegrity<Author>({value});");
        refused_with(&source(&event, "s.signed = false;", ""), message, value);
    }
    for value in ["s.last", "s.notes"] {
        let shown = format!("{{hasIntegrity<Author>({value}) ? 'whole' : 'part'}}");
        refused_with(&page("s.signed = false;", &shown), message, value);
    }
    let shown = "{s.pins.map((pin) => <p>{hasIntegrity<Author>(pin) ? 'whole' : 'part'}</p>)}";
    refused_with(&page("s.signed = false;", shown), message, "a stored row");
}

/// Each refused value has a form that tests the rows themselves.
#[test]
fn a_row_is_tested_where_the_program_names_it() {
    accepted(&source(
        "s.signed = hasIntegrity<Author>(note);",
        "s.count = s.notes.filter((note) => hasIntegrity<Author>(note)).length;",
        "",
    ));
    for shown in [
        "{s.notes.filter((note) => hasIntegrity<Author>(note)).map((note) => <p>{note.text}</p>)}",
        "{s.notes.filter((note) => !hasIntegrity<Author>(note.text)).map((note) => <p>{note.text}</p>)}",
        "{s.pins.map((pin) => <p>{hasIntegrity<Author>(pin.note) ? 'whole' : 'part'}</p>)}",
        "{s.last !== undefined && hasIntegrity<Author>(s.last) ? 'whole' : 'part'}",
    ] {
        accepted(&page("s.signed = false;", shown));
    }
}

/// The answer about a private value is as private as the value.
#[test]
fn an_answer_about_a_private_value_is_not_stored_as_public() {
    let source = r#"import { handler, hasIntegrity, pattern, type Confidential, type PatternState } from "@commonfabric/pattern-language";
type Team = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }];
type Author = readonly [{ kind: "authored-by"; subject: "alice" }];
type State = { secret: Confidential<string, Team>; visible: boolean };
const copy = handler<void, State>((_, s) => { s.visible = hasIntegrity<Author>(s.secret); });
export default pattern((s: PatternState<State>) => ({ copy: copy(s) }));"#;
    let diagnostic = refused(&request(source), "D18");
    assert!(diagnostic.message.contains("alice"));
}
