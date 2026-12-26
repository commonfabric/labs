//! Checks that a property for public data is computed before the conditions on
//! private data that stand before it, and when it keeps its place.

use super::*;

/// Compiles a page and draws it from another pattern. Gives the plans of both.
fn plans(before: &str, body: &str) -> [ExecutablePlan; 2] {
    let page = r#"
import {type Confidential, type CurrentPrincipal, type Default, type MaxConfidentiality, pattern, type PatternState, type PerSpace, type PerUser, UI, type Wish} from '@commonfabric/pattern-language';
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Names = Default<string[], []>;
interface Item { name: string; rank: number }
interface State {
  note: PerUser<Confidential<Default<string, "">, Own>>;
  names: PerSpace<Names>;
  others: PerSpace<Names>;
  limited: PerSpace<MaxConfidentiality<Names, Own>>;
  item?: PerSpace<Item>;
  items: PerSpace<Default<Item[], []>>;
  wished?: Wish<string, "home", "title">;
}
const firstRow = (items: readonly Item[]): string => { for (const item of items) if (item.rank > 1) return item.name; return "none"; };
const strict = (text: string): string => { if (text === "z") throw new Error("z"); return text; };
const last = (names: readonly string[]): string => { let out = ""; for (const name of names) if (name !== "") out = name; return out; };
export const Page = pattern((s: PatternState<State>) => { BEFORE return { [UI]: <main>{s.note !== "" && <i>{s.note}</i>}BODY</main> }; });
"#
    .replace("BEFORE", before)
    .replace("BODY", body);
    let around = r#"
import {type Default, pattern, type PatternState, type PerSpace, UI} from '@commonfabric/pattern-language';
import {Page} from './page.tsx';
interface State { names: PerSpace<Default<string[], []>> }
export const Around = pattern((s: PatternState<State>) => ({ [UI]: <main><Page names={s.names} /></main> }));
"#;
    let alone = accepted(&request(&page)).1;
    let mut nested = request(around);
    nested.modules.insert("page.tsx".into(), page);
    let response = compile_in_process(&nested);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let [page] = compiled.links.as_slice() else {
        panic!("{} plans", compiled.links.len())
    };
    [alone, decode_hashed_executable(&page.plan_bytes).unwrap().0]
}

/// Whether the page computes its last value, which is the text of the button,
/// before its first one, which is the condition on the note.
fn first(plan: &ExecutablePlan) -> bool {
    let pages = plan.functions.iter().filter_map(|function| {
        let page = &function.body;
        let mut makers: Vec<_> = page.parameters.iter().map(|_| 0).collect();
        for (at, ins) in page.instructions.iter().enumerate() {
            makers.extend(ins.result.map(|_| at));
        }
        let fields = page.instructions.iter().rev().find_map(|ins| {
            if let Operation::RecordNew { fields } = &ins.operation {
                return Some(fields);
            }
            None
        })?;
        let at = |field: usize| makers[fields[field].value.0 as usize];
        (fields.len() > 2).then(|| at(fields.len() - 1) < at(0))
    });
    let pages: Vec<_> = pages.collect();
    assert_eq!(pages.len(), 1);
    pages[0]
}

#[test]
fn a_property_for_public_data_is_computed_first() {
    for (value, expected) in [
        // The pattern around it binds `names`, and could bind it to private
        // data. It leaves `others` to the page.
        (r#"s.names.join(", ")"#, [true, false]),
        (r#"s.others.join(", ")"#, [true, true]),
        ("last(s.others)", [true, true]),
        ("firstRow(s.items)", [true, true]),
        // Someone can write private data in it.
        (r#"s.limited.join(", ")"#, [false, false]),
        // What the wish or the reference leads to can be private.
        (r#"s.wished ?? """#, [false, false]),
        (r#"s.item?.name ?? """#, [false, false]),
    ] {
        let body = format!("<cf-copy-button text={{{value}}} />");
        let found = plans("", &body).map(|plan| first(&plan));
        assert_eq!(found, expected, "{value}");
    }
}

/// An assigned variable has its value at one place only.
#[test]
fn a_property_that_reads_a_variable_keeps_its_place() {
    let before = r#"let all = s.others.join(", ");"#;
    for (value, expected) in [(r#"[all].join("")"#, false), ("last(s.others)", true)] {
        let body = format!(
            "{{s.others.length > 0 && <div><b>{{all}}</b><i>{{s.note}}</i><cf-copy-button text={{{value}}} /></div>}}"
        );
        assert_eq!(
            plans(before, &body).map(|plan| first(&plan)),
            [expected; 2],
            "{value}"
        );
    }
}

/// A rule or a handler that reads the rows fails where the function does, also
/// if no value of the row needs it.
#[test]
fn a_function_that_can_fail_stays_beside_the_property() {
    let calls = ["cf-copy-button text", "p title"].map(|property| {
        let body = format!(
            r#"{{s.others.length > 0 && ["x"].map((n) => {{ strict(s.note); return <{property}={{n + s.others.join("")}} />; }})}}"#
        );
        plans("", &body).map(|plan| {
            let calls = |body: &Block| format!("{body:?}").matches("Call {").count();
            let calls: usize = plan.functions.iter().map(|f| calls(&f.body)).sum();
            assert!(calls > 0);
            calls
        })
    });
    assert_eq!(calls[0], calls[1]);
}
