//! Checks the instances that a handler creates in a function, and their names in
//! the lock.

use super::*;

/// A pattern whose handler `run` has the statements `body`. `top` is the source
/// before the handler. The handler can create a `Shop` or a `Cafe`, or use the
/// reference `s.make`.
fn shops(top: &str, body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ type Confidential, type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, UI }} from "@commonfabric/pattern-language";
interface Shown {{ total: number }}
type Ref = InstanceRef<Shown>;
type Inner = {{ name: string; reviews: Default<{{ text: string }}[], []> }};
export const Shop = pattern((s: PatternState<Inner>) => ({{ total: s.reviews.length, [UI]: <p>{{s.name}}</p> }}));
export const Cafe = pattern((s: PatternState<Inner>) => ({{ total: s.reviews.length + 1, [UI]: <b>{{s.name}}</b> }}));
type Team = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type State = {{ secret: Confidential<string, Team>; shops: Default<{{ shop: Ref }}[], []>; words: Default<{{ text: string }}[], []>; make: PatternRef<{{ name: string }}, Shown> }};
{top}
const run = handler<{{ text: string }}, State>(({{ text }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ run: run(s), totals: s.shops.map((row) => row.shop.total) }}));"#
    ))
}

#[test]
fn a_function_in_a_handler_can_create_an_instance() {
    let shop = "entry#run/instance:entry#Shop";
    let cafe = "entry#run/instance:entry#Cafe";
    let push = "const open = (name: string) => { const shop: Ref = MAKE({ name }); s.shops.push({ shop }); };";
    let declared =
        "function open(name: string) { const shop: Ref = MAKE({ name }); s.shops.push({ shop }); }";
    let give =
        "const open = (name: string): Ref => { const shop: Ref = MAKE({ name }); return shop; };";
    // Each call of a function has a function of its own in the plan.
    for (body, calls) in [
        (format!("{push} open(text);"), 1),
        (format!("{declared} open(text);"), 1),
        (format!("{give} s.shops.push({{ shop: open(text) }});"), 1),
        (format!("{give} open(text);"), 1),
        (
            format!("{push} if (text === 'a') open('b'); else open(text);"),
            2,
        ),
        (
            format!("{push} switch (text) {{ case 'a': open('b'); break; default: open(text); }}"),
            2,
        ),
        (
            format!(
                "{push} for (const word of s.words) {{ if (word.text === text) {{ open(text); break; }} }}"
            ),
            1,
        ),
        (
            format!("{push} const twice = (name: string) => {{ open(name); }}; twice(text);"),
            1,
        ),
    ] {
        // The name contains the constant that holds a function, and not the
        // name of a declared function.
        let made = if body.starts_with("function") {
            "entry#run/const:shop/call:make"
        } else {
            "entry#run/const:open/const:shop/call:make"
        };
        for (make, site) in [("Shop", shop), ("s.make", made)] {
            let body = body.replace("MAKE", make);
            let (compiled, plan) = linked(&shops("", &body));
            let mut found = 0;
            for function in &plan.functions {
                function.body.operations(&mut |op| {
                    found += usize::from(matches!(
                        op,
                        Operation::InstanceCreate { .. } | Operation::InstanceCreateRef { .. }
                    ));
                });
            }
            let sites = &compiled.updated_lock.derived_sites.active;
            assert!(sites.contains_key(site), "{body}: {sites:?}");
            assert_eq!((found, plan.sub_plans.len()), (calls, 1), "{body}");
        }
    }

    // Each function has a pattern of its own.
    let three =
        "const open = (name: string): Ref => { const shop: Ref = Shop({ name }); return shop; };
  const brew = (name: string): Ref => { const shop: Ref = Cafe({ name }); return shop; };
  const make = (name: string): Ref => { const shop: Ref = s.make({ name }); return shop; };
  s.shops.push({ shop: text === 'a' ? open(text) : text === 'b' ? brew(text) : make(text) });";
    let (compiled, plan) = linked(&shops("", three));
    let sites = &compiled.updated_lock.derived_sites.active;
    let named = [shop, cafe, "entry#run/const:make/const:shop/call:make"].map(|site| sites[site]);
    assert_eq!(plan.sub_plans.len(), 3);
    assert!(
        named
            .iter()
            .all(|&id| plan.sub_plans.contains_key(&SubPlanUseId(id)))
    );
}

#[test]
fn a_function_in_a_handler_can_bind_a_pattern() {
    let bind = "const keep = () => { s.make = Shop.bind({}); };";
    let twice = format!("{bind} if (text === 'a') keep(); else keep();");
    let (compiled, plan) = linked(&shops("", &twice));
    let sites = &compiled.updated_lock.derived_sites.active;
    assert!(
        sites.contains_key("entry#run/instance:entry#Shop"),
        "{sites:?}"
    );
    assert_eq!(plan.sub_plans.len(), 1);
}

/// Another person can see that an instance exists, so its creation must not
/// depend on private data.
#[test]
fn a_function_in_a_handler_cannot_create_an_instance_for_private_data() {
    let create = "const shop: Ref = Shop({ name: text });";
    for body in [
        format!("if (s.secret === 'a') {{ {create} }}"),
        format!("const open = () => {{ {create} }}; if (s.secret === 'a') open();"),
        format!("const open = () => {{ if (s.secret === 'a') return; {create} }}; open();"),
    ] {
        let found = refused(&shops("", &body), "D18");
        assert_eq!(found.line, 10, "{body}: {found:?}");
    }
}

#[test]
fn a_function_outside_a_handler_cannot_create_an_instance() {
    let create =
        |call: &str| format!("const shop: Ref = {call}({{ name }}); s.shops.push({{ shop }});");
    for body in [
        create("Shop"),
        create("s.make"),
        "s.make = Shop.bind({});".into(),
    ] {
        let top = format!(
            "function open(s: PatternState<Pick<State, 'shops' | 'make'>>, name: string): void {{ {body} }}"
        );
        let found = refused(&shops(&top, "open(s, text);"), "PLAN-61");
        assert_eq!(found.line, 9, "{found:?}");
        assert!(
            found
                .message
                .contains("Declare the function in the handler"),
            "{found:?}"
        );
    }
}

#[test]
fn an_instance_needs_a_pattern_that_the_compiler_can_follow() {
    let create = "const shop: Ref = make({ name: text }); s.shops.push({ shop });";
    for body in [
        format!(
            "const open = (make: PatternRef<{{ name: string }}, Shown>) => {{ {create} }}; open(s.make);"
        ),
        format!("const make = text === 'a' ? Shop : Cafe; {create}"),
    ] {
        let found = refused(&shops("", &body), "PLAN-4");
        assert_eq!(found.line, 10, "{body}: {found:?}");
        assert!(found.message.contains("which pattern"), "{found:?}");
    }
}

/// A field that may be absent takes a bound pattern where it is bound, as a
/// required field does.
#[test]
fn a_handler_binds_a_pattern_into_an_optional_field() {
    for body in [
        "s.latest = Label.bind({ team: s.team });",
        "s.latest = other ? Label.bind({ team: s.team }) : undefined;",
        "s.rows.push({ label: Label.bind({ team: s.team }) });",
        "const row = s.rows.at(0); if (row !== undefined) row.label = Label.bind({ team: s.team });",
        "s.kept.push({ label: Label.bind({ team: s.team }) });",
    ] {
        let source = format!(
            r#"import {{ type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, UI }} from "@commonfabric/pattern-language";
type Team = InstanceRef<{{ name: string }}>;
type Shown = PatternRef<{{}}, {{ title: string }}>;
const Label = pattern((s: PatternState<{{ team: Team }}>) => ({{ title: s.team.name, [UI]: <b>{{s.team.name}}</b> }}));
type State = {{ team: Team; latest?: Shown; rows: Default<{{ label?: Shown }}[], []>; kept: Default<{{ label: Shown }}[], []> }};
const run = handler<{{ other: boolean }}, State>(({{ other }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ run: run(s), [UI]: <p>{{s.latest === undefined ? null : <s.latest />}}</p> }}));"#
        );
        linked(&request(&source));
    }
}
