//! Checks what a view can pass to a pattern whose list requires an author.

use super::*;
use commonfabric_core_kernel::{IntegrityAtom, join_integrity};

/// A page that shows `given`, where `Part` takes `input`.
fn page(input: &str, given: &str) -> CompileRequest {
    page_with(input, "", given)
}

/// The same page with statements before what it returns.
fn page_with(input: &str, statements: &str, given: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type AuthoredByCurrentUser, type CurrentPrincipal, type Default, handler, pattern, type PatternState, type RequiresIntegrity, UI, type WriteAuthorizedBy }} from "@commonfabric/pattern-language";
type Author = readonly [{{ kind: "authored-by"; subject: CurrentPrincipal }}];
type For = readonly [{{ kind: "authored-for"; subject: CurrentPrincipal }}];
type Subject = readonly [{{ kind: "represents-principal"; subject: CurrentPrincipal }}];
type Review = readonly [{{ type: "https://commonfabric.org/cfc/atom/PolicyCertified"; policy: "review" }}];
type Own<T> = AuthoredByCurrentUser<WriteAuthorizedBy<T, typeof write>>;
const Part = pattern((s: PatternState<{{ given: {input} }}>) => ({{ [UI]: <p>{{s.given.length}}</p> }}));
interface Item {{ text: RequiresIntegrity<string, Author>; open: boolean }}
type State = {{ items: Default<Item[], []>; text: Own<Default<string, "">>; texts: Own<Default<string[], []>>; open: Default<boolean, false> }};
const write = handler<{{ text: string }}, Pick<State, "text" | "texts">>(({{ text }}, s) => {{ s.text = text; s.texts = [text]; }});
export default pattern((s: PatternState<State>) => {{ {statements} return {{ write: write(s), [UI]: <main>{given}</main> }}; }});"#
    ))
}

const LIST: &str = "RequiresIntegrity<string[], Author>";
const ELEMENTS: &str = "RequiresIntegrity<string, Author>[]";

#[test]
fn a_view_cannot_pass_a_list_that_it_makes_where_an_author_is_required() {
    let made = [
        "[s.text]",
        "[]",
        "s.open ? [s.text] : []",
        "s.texts.filter((text) => text !== '')",
        "s.texts.slice(0, 1)",
        "s.texts.map((text) => text.trim())",
        "s.texts.concat([s.text])",
        "s.texts.flat()",
        "s.texts.flatMap((text) => [text])",
        "s.texts.toReversed()",
        "s.texts.toSorted()",
        "s.texts.toSpliced(0, 1)",
        "s.texts.with(0, s.text)",
        "s.texts.values()",
        "Array.from(s.texts)",
        "Array.from(new Set(s.texts))",
        "s.text.split(' ')",
        "Object.keys({ name: s.text })",
        "Object.values({ name: s.text })",
        "JSON.parse(s.text) as string[]",
    ];
    for given in made {
        for input in [
            LIST,
            ELEMENTS,
            "RequiresIntegrity<string[], For>",
            "RequiresIntegrity<string[], Subject>",
        ] {
            let error = refused(
                &page(input, &format!("<Part given={{{given}}} />")),
                "PLAN-61",
            );
            assert!(
                error.message.contains("`given` requires integrity"),
                "{error:?}"
            );
            assert_eq!(error.line, 11, "{error:?}");
        }
    }
}

#[test]
fn a_constant_is_judged_by_the_list_that_it_names() {
    let given = "<Part given={mine} />";
    let made = "const mine = s.texts.filter((text) => text !== '');";
    let error = refused(&page_with(LIST, made, given), "PLAN-61");
    assert!(
        error.message.contains("`given` requires integrity"),
        "{error:?}"
    );
    linked(&page_with(LIST, "const mine = s.texts;", given));
}

/// The compiler refuses only what the kernel does not carry over either.
#[test]
fn only_a_certificate_passes_from_several_values_to_a_computed_one() {
    let name = || String::from("somebody");
    for (atom, passes) in [
        (
            IntegrityAtom::PolicyCertified {
                policy_id: name(),
                enforcer: None,
            },
            true,
        ),
        (
            IntegrityAtom::RepresentsPrincipal { subject: name() },
            false,
        ),
        (
            IntegrityAtom::AuthoredBy {
                sender: name(),
                message_id: None,
            },
            false,
        ),
        (
            IntegrityAtom::AuthoredFor {
                principal: name(),
                delegate: name(),
            },
            false,
        ),
    ] {
        let label = [atom];
        assert_eq!(
            !join_integrity(&label, &label).is_empty(),
            passes,
            "{label:?}"
        );
    }
}

#[test]
fn a_view_can_pass_a_stored_list_and_a_single_value() {
    for (input, given) in [
        (LIST, "<Part given={s.texts} />"),
        (LIST, "<Part given={s.open ? s.texts : []} />"),
        (LIST, "<Part given={s.texts ?? []} />"),
        (ELEMENTS, "<Part given={s.texts} />"),
        (
            "RequiresIntegrity<string, Author>",
            "{[s.text].map((text) => <Part given={text} />)}",
        ),
    ] {
        linked(&page(input, given));
    }
}

/// The compiler cannot know whether all the values are certified.
#[test]
fn a_view_can_pass_a_list_that_it_makes_where_a_certificate_is_required() {
    let input = "RequiresIntegrity<string[], Review>";
    linked(&page(input, "<Part given={[s.text]} />"));
}

/// Each row has its own labels, so a list of rows is no value with one author.
/// An input cannot require integrity of whole rows, and a view cannot pass rows
/// that it chose. Neither refusal is the one for a list of values.
#[test]
fn a_list_of_rows_is_not_refused_as_a_value_without_an_author() {
    let chosen = [
        "s.items.filter((item) => item.open)",
        "s.items.slice(0, 1)",
        "[{ text: s.text, open: true }]",
    ];
    let inputs = [
        ("RequiresIntegrity<Item, Author>[]", "PLAN-50"),
        ("RequiresIntegrity<Item[], Author>", "PLAN-50"),
        ("Item[]", "PLAN-61"),
    ];
    for (input, rule) in inputs {
        for given in chosen {
            let error = refused(&page(input, &format!("<Part given={{{given}}} />")), rule);
            assert!(!error.message.contains("requires integrity"), "{error:?}");
        }
    }
    linked(&page("Item[]", "<Part given={s.items} />"));
}
