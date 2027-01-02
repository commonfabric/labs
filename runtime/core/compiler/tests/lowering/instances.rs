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
fn the_uses_of_one_pattern_in_a_handler_share_an_entry() {
    let site = "entry#run/instance:entry#Shop";
    let one = "const one: Ref = Shop({ name: text }); s.shops.push({ shop: one });";
    let other =
        "const two: Ref = Shop({ name: 'b', reviews: [{ text }] }); s.shops.push({ shop: two });";
    let alone = linked(&shops("", one)).0.updated_lock;
    for body in [
        format!("if (text === 'a') {{ {one} }} else {{ {other} }}"),
        format!("if (text === 'a') {{ {other} return; }} {one}"),
        format!("{one} s.make = Shop.bind({{}});"),
        format!("const open = () => {{ {other} }}; if (text === 'a') open(); else {{ {one} }}"),
    ] {
        let (compiled, plan) = linked(&shops("", &body));
        let sites = &compiled.updated_lock.derived_sites.active;
        assert_eq!(sites[site], alone.derived_sites.active[site], "{body}");
        assert_eq!(plan.sub_plans.len(), 1, "{body}");
    }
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

/// The entry in the lock holds only the pattern, so it stays the same when the
/// handler creates the pattern in another place too.
#[test]
fn several_places_in_a_handler_can_create_one_pattern() {
    let first = "const shop: Ref = Shop({ name: text }); s.shops.push({ shop });";
    let second = "const other: Ref = Shop({ name: 'b' }); s.shops.push({ shop: other });";
    let (one, _) = linked(&shops("", first));
    for (body, places) in [
        (format!("{first} {second}"), 2),
        (format!("{second} {first}"), 2),
        (
            format!("if (text === 'a') {{ {first} }} else {{ {second} }}"),
            2,
        ),
        (
            format!("const x = () => {{ {first} }}; const y = () => {{ {second} }}; x(); y();"),
            2,
        ),
        (format!("s.make = Shop.bind({{}}); {first}"), 1),
    ] {
        let mut request = shops("", &body);
        request.lock = Some(one.updated_lock.clone());
        request.lock_mode = LockMode::Update;
        let (compiled, plan) = linked(&request);
        let mut created = 0;
        for function in &plan.functions {
            function.body.operations(&mut |op| {
                created += usize::from(matches!(op, Operation::InstanceCreate { .. }));
            });
        }
        assert_eq!((created, plan.sub_plans.len()), (places, 1), "{body}");
        assert_eq!(
            compiled.updated_lock.derived_sites, one.updated_lock.derived_sites,
            "{body}"
        );
    }
}

/// Another person can see that an instance exists, so its creation must not
/// depend on private data.
#[test]
fn a_function_in_a_handler_cannot_create_an_instance_for_private_data() {
    let create = "const shop: Ref = Shop({ name: text });";
    let other = create.replace("const shop", "const other");
    for body in [
        format!("if (s.secret === 'a') {{ {create} }}"),
        format!("const open = () => {{ {create} }}; if (s.secret === 'a') open();"),
        format!("const open = () => {{ if (s.secret === 'a') return; {create} }}; open();"),
        // The first place depends on nothing private.
        format!("{create} if (s.secret === 'a') {{ {create} }}"),
        format!("{create} if (s.secret === 'a') return; {other}"),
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

/// The view of a created instance is part of the interface only if the author
/// writes it there.
#[test]
fn a_handler_creates_a_pattern_that_fits_its_interface() {
    let source = |shown: &str, output: &str| {
        request(&format!(
            r#"import {{ type Default, handler, type InstanceRef, type JSX, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
interface Shown {{ {shown} }}
type State = {{ cards: Default<{{ card: InstanceRef<Shown> }}[], []> }};
const Card = pattern((s: PatternState<{{ name: string }}>) => ({{ {output} }}));
const add = handler<{{ name: string }}, State>(({{ name }}, s) => {{
  const card: InstanceRef<Shown> = Card({{ name }}); s.cards.push({{ card }});
}});
export default pattern((s: PatternState<State>) => ({{ add: add(s), [UI]: <ul>{{s.cards.map((c) => <li>{{c.card}}</li>)}}</ul> }}));"#
        ))
    };
    for (shown, output) in [
        ("title: string", "title: s.name"),
        ("title: string", "title: s.name, [UI]: <b>{s.name}</b>"),
        ("title: string; [UI]?: JSX.Element", "title: s.name"),
        ("title?: string", "[UI]: <b>{s.name}</b>"),
    ] {
        linked(&source(shown, output));
    }
    for (shown, output, reason) in [
        (
            "title: string; [UI]: JSX.Element",
            "title: s.name",
            "gives no `[UI]`",
        ),
        (
            "title: string",
            "name: s.name, [UI]: <b>{s.name}</b>",
            "gives no `title`",
        ),
        (
            "title: number",
            "title: s.name",
            "`title` does not have the type that this interface asks for: String is not \
             assignable to Number",
        ),
        // The missing `note` is optional, so it is not the reason.
        (
            "note?: string; title: number",
            "title: s.name",
            "`title` does not have the type",
        ),
    ] {
        let found = refused(&source(shown, output), "Type error");
        assert_eq!(found.line, 6, "{found:?}");
        assert!(found.message.contains(reason), "{found:?}");
    }
}

/// A reference to a pattern takes the inputs that its type names.
#[test]
fn a_pattern_that_does_not_fit_its_reference_names_the_input() {
    let source = |passes: &str, takes: &str| {
        request(&format!(
            r#"import {{ type Default, handler, pattern, type PatternRef, type PatternState }} from "@commonfabric/pattern-language";
type Maker = PatternRef<{{ {passes} }}, {{ title: string }}>;
type State = {{ make: Maker }};
export const Card = pattern((s: PatternState<{{ {takes} }}>) => ({{ title: 'card' }}));
const set = handler<void, State>((_, s) => {{
  s.make = Card.bind({{}});
}});
export default pattern((s: PatternState<State>) => ({{ set: set(s) }}));"#
        ))
    };
    linked(&source(
        "name: string",
        "name: string; count: Default<number, 0>",
    ));
    for (passes, takes, reason) in [
        ("name: string", "count: Default<number, 0>", "no such input"),
        (
            "name: string",
            "name: string; count: number",
            "needs `count`",
        ),
        (
            "name: string",
            "name: number",
            "input `name` does not have the type that this interface passes: String is not \
             assignable to Number",
        ),
        (
            "name: Default<string, ''>",
            "name: string",
            "can leave it out",
        ),
    ] {
        let found = refused(&source(passes, takes), "Type error");
        assert_eq!(found.line, 6, "{found:?}");
        assert!(found.message.contains(reason), "{found:?}");
    }
    // The type of a reference that passes nothing can be `void`.
    let nothing = source("", "count: Default<number, 0>").modules["main.tsx"].replace(
        "PatternRef<{  }, { title: string }>",
        "PatternRef<void, { title: number }>",
    );
    assert!(nothing.contains("PatternRef<void"), "{nothing}");
    let found = refused(&request(&nothing), "Type error");
    assert!(
        found.message.contains("`title` does not have the type"),
        "{found:?}"
    );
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

#[test]
fn create_space_links_the_root_separately_from_a_local_instance() {
    use commonfabric_core_ir::plan::SubPlanMode;
    let source = r#"
import { createSpace, handler, pattern, type Default, type InstanceRef, type PatternState, type Verb } from "@commonfabric/pattern-language";
type RoomState = { seats: Default<number, 0> };
const invite = handler<{}, RoomState>((_, s) => { s.seats = s.seats + 1; });
export const Room = pattern((s: PatternState<RoomState>) => ({ invite: invite(s) }));
type RoomRef = InstanceRef<{ invite: Verb<{}> }>;
type List = { rooms: Default<{ room: RoomRef }[], []> };
const add = handler<void, List>((_, s) => {
  const room = createSpace(Room);
  room.invite({});
  s.rooms.push({ room });
  const local: RoomRef = Room({});
  s.rooms.push({ room: local });
});
export default pattern((s: PatternState<List>) => ({ add: add(s) }));"#;
    let seeded = source.replace(
        "seats: Default<number, 0>",
        "seats: Default<number, 0>; rows: Default<{ guest: string }[], [{ guest: \"Ada\" }]>",
    );
    refused_with(
        &request(&seeded),
        "declares starting rows",
        "a local instance cannot have starting rows",
    );
    let seeded = seeded.replace(
        "const local: RoomRef = Room({});",
        "const local: RoomRef = createSpace(Room);",
    );
    linked(&request(&seeded));
    let (_, plan) = linked(&request(source));
    assert_eq!(plan.sub_plans.len(), 2);
    for mode in [SubPlanMode::NewSpace, SubPlanMode::Once] {
        assert!(plan.sub_plans.values().any(|sub| sub.mode == mode));
    }
    refused_with(
        &request(&source.replace("createSpace(Room)", "createSpace(1)")),
        "root pattern",
        "a number cannot supply a plan",
    );
}
