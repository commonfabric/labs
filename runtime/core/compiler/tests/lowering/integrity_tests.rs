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
    request(&format!(
        r#"import {{ type CurrentPrincipal, type Default, handler, hasIntegrity, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
type Author = readonly [{{ kind: "authored-by"; subject: CurrentPrincipal }}];
interface Note {{ text: string; tag: string }}
type State = {{ mine: Default<string, "">; signed: Default<boolean, false>; notes: Default<Note[], []> }};
const judge = handler<void, State>((_, s) => {{ {handler} }});
export default pattern((s: PatternState<State>) => ({{ judge: judge(s), [UI]: <main>{shown}</main> }}));"#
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
    ] {
        let (_, plan) = accepted(&page(handler, shown));
        assert_eq!(comparisons(&plan), expected, "{handler} {shown}");
    }
}
