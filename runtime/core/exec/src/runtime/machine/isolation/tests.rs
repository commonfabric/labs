use super::*;
use crate::{World, cfc::Session};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::identity::SpaceIdentity;
use commonfabric_core_kernel::{Atom, Clearance, MemoPosition, make_principal};

/// Compiles the functions of a pattern that shows `whole(state.text)`.
fn compiled(functions: &str) -> ExecutablePlan {
    compile(functions).unwrap_or_else(|response| panic!("{response:?}"))
}

fn compile(functions: &str) -> Result<ExecutablePlan, CompileResponse> {
    let source = format!(
        r#"
import {{pattern, isUnavailable, type Available, type PatternState}} from "@commonfabric/pattern-language";
type Shape = {{ type: "list"; list: string[] }} | {{ type: "none" }};
const first = (text: string): string => {{
  if (text === "") throw new Error("empty");
  return text.slice(0, 1);
}};
{functions}
export const Work = pattern((s: PatternState<{{ text: string }}>) => ({{ shown: whole(s.text) }}));
"#
    );
    let response = compile_in_process(&CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        return Err(response);
    };
    Ok(decode_executable(&compiled.plan_bytes).unwrap())
}

/// Runs `whole` as the expression of a view, where a failure stays within the
/// statement that caused it.
fn run(body: &str, text: &str) -> Value {
    shown(body, text, vec![], |_| ()).0
}

/// Runs `whole`, as changed by `edit`, in the same way for a text with these
/// limits. Returns the value and whether everybody may read it.
fn shown(
    body: &str,
    text: &str,
    confidentiality: Vec<Vec<Atom>>,
    edit: impl Fn(&mut Block),
) -> (Value, bool) {
    let mut plan = compiled(&format!(
        "const whole = (text: string): number => {{ {body} }};"
    ));
    let whole = whole(&plan);
    edit(&mut plan.functions[whole.0 as usize].body);
    evaluated(&plan, whole, text, confidentiality, |result, public| {
        ((*result.value).clone(), result.label == *public)
    })
}

/// The function `whole`, which is the only one with variables.
fn whole(plan: &ExecutablePlan) -> FunctionId {
    let whole = plan.functions.iter().position(|f| !f.locals.is_empty());
    FunctionId(whole.unwrap() as u32)
}

fn evaluated<T>(
    plan: &ExecutablePlan,
    function: FunctionId,
    text: &str,
    confidentiality: Vec<Vec<Atom>>,
    look: impl FnOnce(&Datum, &TimedLabel) -> T,
) -> T {
    let verified = commonfabric_core_verify::verify_plan(plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "reader".into(),
        public.clone(),
        Clearance::new(
            &make_principal(0, &[Atom::User("reader".into())]),
            &[],
            MemoPosition::default(),
        ),
        vec![1],
        vec![],
        0,
    );
    let (world, identity) = (World::default(), SpaceIdentity::new(&[7; 32]));
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let limit = commonfabric_core_kernel::Label {
        confidentiality,
        integrity: vec![],
    };
    let limit = labels.intern(limit).unwrap();
    let text = Datum::new(Value::Text(text.into()), limit);
    let run = evaluator.capture_function(function, vec![text], &mut labels, 100_000);
    let run = run.unwrap();
    // One that ran out of fuel has no value, under the label of all that it
    // read (LABEL-117).
    let ended = || Datum::new(Value::Undefined, run.fuel_label.clone());
    look(&run.result.unwrap_or_else(|_| ended()), &public)
}

/// What an expression branched on is in the label of what it could have
/// decided, also for a text with which it decided nothing (LABEL-31).
#[test]
fn a_condition_stays_with_the_expression_and_what_it_can_change() {
    let start = r#"let n = 1; let kept = 3; const list = ["a"];"#;
    let counts = r#"const c = ["f", "g"].map((one) => { if (one === text) n = 2; return one; });"#;
    let adds =
        r#"const c = ["f", "g"].map((one) => { if (one === text) list.push("x"); return one; });"#;
    for (step, shows, public) in [
        (r#"const c = text === "f" ? 1 : 2;"#, "kept", true),
        (r#"const c = text === "f" ? 1 : 2;"#, "c + kept", false),
        (r#"const c = first(text);"#, "kept", true),
        // It fails for one of the texts, and nothing needs its result.
        (r#"first(text);"#, "kept", true),
        (counts, "n", false),
        (counts, "kept", true),
        (adds, "list.length", false),
        (adds, "kept", true),
        // The statement has no result.
        (r#"if (text === "f") n = 2;"#, "n", false),
        (r#"while (n < text.length) n = n + 1;"#, "n", false),
        // The rest runs for one of the texts alone.
        (r#"if (text === "f") return 7;"#, "kept", false),
        (r#"if (text === "f") throw new Error("f");"#, "kept", false),
        (
            r#"for (const one of ["f", "g"]) { if (one === text) return 7; }"#,
            "kept",
            false,
        ),
    ] {
        let body = format!("{start} {step} return {shows};");
        for text in ["f", "", "other"] {
            let limits = vec![vec![Atom::User("reader".into())]];
            let (_, seen) = shown(&body, text, limits, |_| ());
            assert_eq!(seen, public, "{body} {text}");
        }
    }
}

/// A condition can choose a list that is changed later, whatever the condition
/// was. Then each list that it could have chosen depends on it. What is public
/// is the same for all texts.
#[test]
fn a_condition_covers_each_collection_that_it_could_have_chosen() {
    let lists = r#"let none = 0; const a = ["b"]; const c = ["b"];"#;
    let chosen = r#"text === "f" ? a : c"#;
    let maps = r#"const all = new Map<string, string[]>(); all.set("f", a);"#;
    for step in [
        format!("const l = {chosen}; l.push(\"x\");"),
        format!("({chosen}).push(\"x\");"),
        // The change stands in a block of its own, which does not get both lists.
        format!("const l = {chosen}; const n = c.length === 1 ? l.push(\"x\") : 0;"),
        format!("const l = {chosen}; const n = [1, 2].map((one) => one === 1 ? l.push(\"x\") : 0);"),
        format!("const l = {chosen}; const n = none === 0 ? l.push(\"x\") : 0;"),
        format!("const l = {chosen}; const n = none === 0 ? (none === 0 ? l.push(\"x\") : 0) : 0;"),
        format!("const box = {{ l: {chosen} }}; const n = none === 0 ? box.l.push(\"x\") : 0;"),
        format!("const box = [{chosen}]; const n = none === 0 ? box.map((one) => one.push(\"x\")).length : 0;"),
        format!("const l = none === 0 ? ({chosen}) : c; const n = none === 0 ? l.push(\"x\") : 0;"),
        format!("const l = none === 0 ? ({chosen}) : c; const n = none === 0 ? [1].map((one) => l.push(\"x\")).length : 0;"),
        r#"const all = [c, a]; const some = all.slice(text === "f" ? 1 : 0); const n = none === 0 ? (some[0] ?? c).push("x") : 0;"#.into(),
        format!("{maps} const l = all.get(text) ?? c; const n = none === 0 ? l.push(\"x\") : 0;"),
        format!("{maps} const l = all.get(text); const n = none === 0 ? (l !== undefined ? l.push(\"x\") : 0) : 0;"),
        r#"let l = c; const n = text === "f" ? 1 : 2; if (text === "f") l = a; l.push("x");"#.into(),
        r#"const l = (text === "f" ? a : undefined) ?? c; l.push("x");"#.into(),
        r#"const l = text === "f" ? a : []; l.push("x");"#.into(),
        r#"const l = [["f"], ["o"]].map((one) => one[0] === text ? a : c); l.forEach((one) => { one.push("x"); });"#.into(),
        r#"a.push("f"); const all = [a, c]; const l = all.find((one) => one.length === 2 && text === "f") ?? c; l.push("x");"#.into(),
        r#"const all = [c, a]; const l = all[text === "f" ? 1 : 0] ?? c; l.push("x");"#.into(),
        r#"const all = [c, a]; const l = all[text === "f" ? 1 : 0]; const n = l !== undefined ? l.push("x") : 0;"#.into(),
        r#"const all = [c, a]; for (const one of all.slice(text === "f" ? 1 : 0)) one.push("x");"#.into(),
        r#"const all = [c, a]; if (text === "f") all.reverse(); const l = all[0] ?? c; l.push("x");"#.into(),
        format!("const box = {{ l: {chosen} }}; const again = box.l; again.push(\"x\");"),
        format!("const box = [{chosen}]; for (const one of box) one.push(\"x\");"),
        format!("const box = [c]; box[0] = {chosen}; for (const one of box) one.push(\"x\");"),
        r#"const box = text === "f" ? { l: a } : { l: c }; box.l.push("x");"#.into(),
        // The text is the key, and no condition chooses.
        format!("{maps} const l = all.get(text); const n = l !== undefined ? l.push(\"x\") : 0;"),
        format!("{maps} const l = all.get(text); if (l !== undefined) l.push(\"x\");"),
        format!("{maps} const l = all.get(text) ?? c; l.push(\"x\");"),
    ] {
        for shows in ["a.length", "c.length", "a.length + c.length"] {
            let body = format!("{lists} {step} return {shows};");
            let seen = ["f", "o", ""].map(|text| {
                let limits = vec![vec![Atom::User("reader".into())]];
                shown(&body, text, limits, |_| ())
            });
            assert!(seen.iter().all(|(_, public)| !public), "{body} {seen:?}");
        }
    }
    // A choice that nothing changes later leaves the lists alone, and so does
    // one of a number.
    for step in [
        format!("const l = {chosen}; const n = l.length;"),
        r#"const n = text === "f" ? 1 : 2; c.push("x");"#.into(),
    ] {
        let body = format!("{lists} {step} return a.length;");
        for text in ["f", "o", ""] {
            let limits = vec![vec![Atom::User("reader".into())]];
            let (value, public) = shown(&body, text, limits, |_| ());
            assert!(public, "{body} {text}");
            assert_eq!(value, Value::Number(Number::new(1.into())), "{body}");
        }
    }
}

/// A block can get the chosen list alone. A change in it still covers the lists
/// that were not chosen.
#[test]
fn a_change_in_a_block_covers_the_lists_of_the_blocks_around_it() {
    let body = r#"let none = 0; const a = ["b"]; const c = ["b"]; const l = text === "f" ? a : c; const n = none === 0 ? l.push("x") : 0; return a.length;"#;
    let alone = |block: &mut Block| {
        let ifs = block.instructions.iter_mut().rev();
        let mut ifs = ifs.filter_map(|instruction| match &mut instruction.operation {
            Operation::If { yes, .. } => Some(yes),
            _ => None,
        });
        let arm = ifs.next().expect("the change");
        let count = arm.arguments.len() as u32;
        let list = arm
            .body
            .instructions
            .iter()
            .find_map(|i| match i.operation {
                Operation::ArrayPush { array, .. } => Some(array),
                _ => None,
            });
        let list = list.expect("the list");
        arm.arguments = vec![arm.arguments[list.0 as usize]];
        arm.body.parameters = vec![arm.body.parameters[list.0 as usize]];
        let moved = |id: ValueId| match id == list {
            true => ValueId(0),
            false => ValueId(id.0 + 1 - count),
        };
        for instruction in &mut arm.body.instructions {
            match &mut instruction.operation {
                Operation::Constant { .. } => {}
                Operation::ArrayPush { array, value } => {
                    (*array, *value) = (moved(*array), moved(*value));
                }
                Operation::ArrayLen { array } => *array = moved(*array),
                Operation::Convert { value, .. } => *value = moved(*value),
                other => panic!("{other:?}"),
            }
        }
        let Exit::Yield { value: Some(value) } = &mut arm.body.exit else {
            panic!("{:?}", arm.body.exit)
        };
        *value = moved(*value);
    };
    for text in ["f", "o"] {
        let limits = vec![vec![Atom::User("reader".into())]];
        assert!(!shown(body, text, limits, alone).1, "{text}");
    }
}

/// A failure makes the lists unavailable that its expression could have
/// changed. Which ones those are depends on what chose them.
#[test]
fn a_failure_covers_the_lists_that_it_could_have_reached() {
    let start = r#"let none = 0; const a = ["b"]; const c = ["b"];"#;
    let change = r#"const n = none === 0 ? l.push("x".repeat(none - 1)) : 0;"#;
    let maps = r#"const all = new Map<string, string[]>(); all.set("f", a);"#;
    for step in [
        format!(r#"const l = text === "f" ? a : c; {change}"#),
        format!(r#"{maps} const l = all.get(text) ?? []; {change}"#),
        format!(r#"const box = {{ l: text === "f" ? a : c }}; const l = box.l; {change}"#),
    ] {
        let body = format!("{start} {step} return a.length;");
        for text in ["f", "o"] {
            let limits = vec![vec![Atom::User("reader".into())]];
            let seen = shown(&body, text, limits, |_| ());
            assert!(!seen.1, "{body} {text} {seen:?}");
        }
    }
}

/// The language has no variable without a first value, so one that a condition
/// did not assign reads as that value.
#[test]
fn a_condition_covers_a_variable_that_only_it_assigns() {
    let body = r#"let x: string | undefined = undefined; const c = ["f", "g"].map((one) => { if (one === text) x = one; return one; }); return x === undefined ? 1 : 2;"#;
    for text in ["f", "o"] {
        let limits = vec![vec![Atom::User("reader".into())]];
        assert!(!shown(body, text, limits, |_| ()).1, "{text}");
    }
}

/// A plan can end the function in a block that also gives a result. The
/// compiler makes no such block today.
#[test]
fn a_condition_covers_the_rest_if_its_expression_can_end_the_function() {
    let body = r#"let kept = 3; const c = text === "f" ? 7 : 2; return kept + 1;"#;
    let ends = |block: &mut Block| {
        let mut arms = block.instructions.iter_mut();
        let yes = arms.find_map(|instruction| match &mut instruction.operation {
            Operation::If { yes, .. } => Some(&mut yes.body),
            _ => None,
        });
        let yes = yes.expect("the condition");
        let Exit::Yield { value } = yes.exit.clone() else {
            panic!("{:?}", yes.exit)
        };
        yes.exit = Exit::Return { value };
    };
    let number = |n: i32| Value::Number(Number::new(n.into()));
    for (text, early, late) in [("f", 7, 4), ("other", 4, 4)] {
        let limits = || vec![vec![Atom::User("reader".into())]];
        assert_eq!(shown(body, text, limits(), |_| ()), (number(late), true));
        assert_eq!(shown(body, text, limits(), ends), (number(early), false));
    }
}

#[test]
fn a_failed_statement_makes_only_the_variables_unavailable_that_it_can_change() {
    let start = r#"let n = 1; let kept = 3; let list = ["a"]; let other = ["b"];"#;
    let step = r#"if (first(text) === "f") { n = 2; list.push("c"); }"#;
    for (shown, good, bad) in [
        ("n", 2, None),
        ("kept", 3, Some(3)),
        ("list.length", 2, None),
        ("other.length", 1, Some(1)),
    ] {
        let body = format!("{start} {step} other = [\"b\"]; return {shown};");
        let number = |n: i32| Value::Number(Number::new(n.into()));
        assert_eq!(run(&body, "fig"), number(good), "{shown}");
        let failed = Value::Reason(UnavailableReason::Error);
        assert_eq!(run(&body, ""), bad.map_or(failed, number), "{shown}");
    }
}

/// A failure inside a loop ends there if the loop goes on in the same way
/// without it. Where a jump depends on the failed value, everything that the
/// loop can change is unavailable, or the result where the jump is a `return`.
#[test]
fn a_failure_in_a_loop_reaches_what_its_jumps_decide() {
    let start = "let n = 1; let kept = 3; let i = 0;";
    let assigns = r#"if (i === 1) continue; if (first(text) === "f") n = 2;"#;
    let breaks = r#"if (first(text) === "f") break; n = 2;"#;
    let skips = r#"if (first(text) === "f") continue; n = 2;"#;
    let returns = r#"if (first(text) === "f") return 7;"#;
    for (step, shown, good, bad) in [
        (assigns, "n", 2, None),
        (assigns, "i", 2, Some(2)),
        (assigns, "kept", 3, Some(3)),
        (breaks, "n", 1, None),
        (breaks, "i", 1, None),
        (breaks, "kept", 3, Some(3)),
        (skips, "n", 1, None),
        (skips, "kept", 3, Some(3)),
        (returns, "kept", 7, None),
    ] {
        let number = |n: i32| Value::Number(Number::new(n.into()));
        let failed = Value::Reason(UnavailableReason::Error);
        for body in [
            format!("{start} while (i < 2) {{ i = i + 1; {step} }} return {shown};"),
            format!("{start} do {{ i = i + 1; {step} }} while (i < 2); return {shown};"),
            format!("{start} for (; i < 2; ) {{ i = i + 1; {step} }} return {shown};"),
        ] {
            assert_eq!(run(&body, "fig"), number(good), "{body}");
            let bad = bad.map_or(failed.clone(), number);
            assert_eq!(run(&body, ""), bad, "{body}");
        }
    }
}

/// The types that the tests below use, added to a compiled plan.
struct Types {
    plan: ExecutablePlan,
    text: TypeId,
    list: TypeId,
    lists: TypeId,
    record: TypeId,
}

fn types() -> Types {
    let mut plan = compiled("const whole = (text: string): string => text;");
    let mut add = |ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let text = add(TypeDef::String);
    let list = add(TypeDef::Array { element: text });
    let lists = add(TypeDef::Array { element: list });
    let field = |ty| FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    };
    let record = add(TypeDef::Record {
        fields: [(0, field(text)), (1, field(list))].into(),
    });
    Types {
        plan,
        text,
        list,
        lists,
        record,
    }
}

fn block(instructions: Vec<Instruction>, exit: Exit) -> Block {
    Block {
        parameters: vec![],
        result: None,
        instructions,
        exit,
    }
}

const DONE: Exit = Exit::Yield { value: None };
const LIST: ValueId = ValueId(0);
const OTHER: ValueId = ValueId(1);
const NUMBER: ValueId = ValueId(2);

fn effect(operation: Operation) -> Instruction {
    Instruction {
        result: None,
        operation,
    }
}

/// Reports whether an operation can change the list in `LIST`.
fn changes(plan: &ExecutablePlan, operation: &Operation) -> bool {
    Changes::new(plan).operation(operation, &[true, false, false], None)
}

#[test]
fn each_operation_that_writes_to_a_collection_changes_it() {
    use Operation::*;
    let Types { plan, .. } = types();
    let writes: [fn(ValueId, ValueId) -> Operation; 15] = [
        |array, value| ArrayPush { array, value },
        |array, value| ArraySet {
            array,
            index: NUMBER,
            value,
        },
        |array, value| ArrayFill {
            array,
            value,
            start: NUMBER,
            end: None,
        },
        |array, value| ArraySplice {
            array,
            start: NUMBER,
            delete: NUMBER,
            insert: vec![value],
        },
        |array, value| ArraySort {
            array,
            compare: FunctionId(0),
            captures: vec![value],
        },
        |map, value| MapSet {
            map,
            key: NUMBER,
            value,
        },
        |map, key| MapSet {
            map,
            key,
            value: NUMBER,
        },
        |set, value| SetAdd { set, value },
        |array, _| ArrayPop { array },
        |array, _| ArrayShift { array },
        |array, _| ArrayReverse { array },
        |map, _| MapDelete { map, key: NUMBER },
        |map, _| MapClear { map },
        |set, _| SetDelete { set, value: NUMBER },
        |set, _| SetClear { set },
    ];
    for (index, write) in writes.into_iter().enumerate() {
        assert!(changes(&plan, &write(LIST, OTHER)), "{index}");
        // Another collection can hold the list from then on.
        assert_eq!(changes(&plan, &write(OTHER, LIST)), index < 8, "{index}");
        assert!(!changes(&plan, &write(OTHER, NUMBER)), "{index}");
    }
    let local = LocalId(0);
    assert!(changes(&plan, &LocalSet { local, value: LIST }));
    assert!(!changes(
        &plan,
        &LocalSet {
            local,
            value: OTHER
        }
    ));
    for read in [
        ArrayLen { array: LIST },
        MapSize { map: LIST },
        SetValues { set: LIST },
    ] {
        assert!(!changes(&plan, &read));
    }
}

#[test]
fn a_change_counts_in_each_block_that_the_collection_reaches() {
    use Operation::*;
    let Types { plan, .. } = types();
    // Each block empties its first parameter.
    let clear = || block(vec![effect(ArrayPop { array: ValueId(0) })], DONE);
    let arm = |value, body| Arm {
        arguments: vec![value],
        body,
    };
    for (value, expected) in [(LIST, true), (OTHER, false)] {
        let run = || Box::new(arm(value, clear()));
        let skip = || Box::new(arm(value, block(vec![], DONE)));
        let condition = NUMBER;
        for operation in [
            Block { arm: run() },
            If {
                condition,
                yes: run(),
                no: skip(),
            },
            If {
                condition,
                yes: skip(),
                no: run(),
            },
            Switch {
                value: NUMBER,
                arms: [(0, *skip()), (1, *run())].into(),
                default: None,
            },
            Switch {
                value: NUMBER,
                arms: Default::default(),
                default: Some(run()),
            },
            Loop {
                initial: vec![value],
                body: Box::new(clear()),
            },
        ] {
            assert_eq!(changes(&plan, &operation), expected, "{operation:?}");
        }
    }
}

#[test]
fn a_loop_that_starts_again_with_the_collection_counts_as_a_change() {
    let Types { plan, .. } = types();
    let start = |kind, value| Branch {
        depth: 0,
        kind,
        arguments: vec![value],
    };
    let again = |value| start(BranchKind::Continue, value);
    let leave = || start(BranchKind::Leave, ValueId(0));
    let condition = ValueId(1);
    // The loop starts with `initial`, and its body can start it again with its
    // first or its second parameter.
    let run = |initial: [ValueId; 1], exit| {
        let body = Box::new(block(vec![], exit));
        let initial = [&initial[..], &[LIST]].concat();
        changes(&plan, &Operation::Loop { initial, body })
    };
    let either = |yes, no| Exit::BranchIf { condition, yes, no };
    assert!(run(
        [OTHER],
        Exit::Branch {
            target: again(ValueId(1))
        }
    ));
    assert!(run([OTHER], either(leave(), again(ValueId(1)))));
    assert!(run([OTHER], either(again(ValueId(1)), leave())));
    assert!(!run(
        [OTHER],
        Exit::Branch {
            target: again(ValueId(0))
        }
    ));
    assert!(!run(
        [LIST],
        Exit::Branch {
            target: again(ValueId(1))
        }
    ));
    assert!(!run([OTHER], either(leave(), leave())));
}

#[test]
fn a_value_that_can_hold_the_collection_is_followed() {
    use Operation::*;
    let Types {
        mut plan,
        text,
        list,
        lists,
        record,
    } = types();
    let mut add = |ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let optional = add(TypeDef::Optional { value: list });
    let available = add(TypeDef::Available { value: list });
    let union = add(TypeDef::Union {
        cases: [(0, text), (1, list)].into(),
    });
    let texts = add(TypeDef::Union {
        cases: [(0, text)].into(),
    });
    let map = add(TypeDef::Map {
        key: text,
        value: list,
    });
    let set = add(TypeDef::Set { element: text });
    let get = |ty| {
        (
            RecordGet {
                record: LIST,
                field: 0,
            },
            ty,
        )
    };
    let slice = |ty| {
        let slice = ArraySlice {
            array: LIST,
            start: NUMBER,
            end: None,
        };
        (slice, ty)
    };
    let local = LocalId(3);
    for ((operation, ty), held) in [
        (get(list), true),
        (get(record), true),
        (get(optional), true),
        (get(available), true),
        (get(union), true),
        (get(map), true),
        (get(text), false),
        (get(texts), false),
        // A new collection holds the elements, not the list that had them.
        (slice(list), false),
        (slice(lists), true),
        (slice(map), true),
        (slice(set), false),
        ((LocalGet { local }, list), false),
    ] {
        let made = Instruction {
            result: Some(ty),
            operation,
        };
        // The new value comes after the three that the block receives.
        let pop = effect(ArrayPop { array: ValueId(3) });
        let arm = Arm {
            arguments: vec![LIST, OTHER, NUMBER],
            body: block(vec![made, pop], DONE),
        };
        let changed = changes(&plan, &Block { arm: Box::new(arm) });
        assert_eq!(changed, held, "{:?}", plan.types[ty.0 as usize]);
    }

    // The same block changes what the variable holds.
    let made = Instruction {
        result: Some(list),
        operation: LocalGet { local },
    };
    let pop = effect(ArrayPop { array: ValueId(0) });
    let arm = Arm {
        arguments: vec![],
        body: block(vec![made, pop], DONE),
    };
    let operation = Block { arm: Box::new(arm) };
    for (index, held) in [(3, true), (4, false)] {
        let changed = Changes::new(&plan).operation(&operation, &[], Some(LocalId(index)));
        assert_eq!(changed, held);
    }
}

/// What the analysis cannot decide counts as a change, or as a guard.
#[test]
fn a_call_that_cannot_be_followed_counts() {
    use Operation::*;
    let Types { mut plan, .. } = types();
    let call = |function, value| Call {
        function,
        arguments: vec![value],
    };
    let guards = |plan: &ExecutablePlan, function| {
        let (calls, steps) = Default::default();
        Guards { plan, calls, steps }.call(function, &[true])
    };
    let missing = FunctionId(plan.functions.len() as u32 + 100);
    assert!(changes(&plan, &call(missing, LIST)));
    assert!(!changes(&plan, &call(missing, OTHER)));
    assert!(guards(&plan, missing));

    let mut add = |instructions| {
        let mut function = plan.functions[0].clone();
        function.body = block(instructions, DONE);
        plan.functions.push(function);
        FunctionId(plan.functions.len() as u32 - 1)
    };
    let next = FunctionId(add(vec![]).0 + 1);
    let own = add(vec![effect(call(next, ValueId(0)))]);
    assert_eq!(own, next);
    // Each function calls the one before it.
    let deep = (0..MAX_CALLS).fold(add(vec![]), |last, _| {
        add(vec![effect(call(last, ValueId(0)))])
    });
    let long = add(vec![
        effect(ArrayLen { array: ValueId(0) });
        MAX_STEPS as usize + 1
    ]);
    // The second call comes after the limit.
    let after = add(vec![
        effect(call(long, ValueId(0))),
        effect(call(long, ValueId(0))),
    ]);
    assert!(changes(&plan, &call(own, LIST)));
    assert!(changes(&plan, &call(deep, LIST)));
    assert!(changes(&plan, &call(long, LIST)));
    // A function that calls itself asks nothing new the second time.
    assert!(!guards(&plan, own));
    assert!(guards(&plan, deep));
    assert!(guards(&plan, after));
}

#[test]
fn a_guard_counts_in_each_block_that_the_parameter_reaches() {
    use Operation::*;
    let Types { plan, .. } = types();
    let ask = || {
        let is = ReasonIs {
            value: ValueId(0),
            reason: UnavailableReason::Error,
        };
        block(vec![effect(is)], DONE)
    };
    let keep = || {
        let (local, value) = (LocalId(0), ValueId(0));
        block(vec![effect(LocalSet { local, value })], DONE)
    };
    let guards = |operation| {
        let (calls, steps) = Default::default();
        let plan = &plan;
        let mut guards = Guards { plan, calls, steps };
        guards.block(&block(vec![effect(operation)], DONE), &[true, false])
    };
    for (value, expected) in [(ValueId(0), true), (ValueId(1), false)] {
        let run = |body| Arm {
            arguments: vec![value],
            body,
        };
        for operation in [
            Block {
                arm: Box::new(run(ask())),
            },
            Block {
                arm: Box::new(run(keep())),
            },
            Switch {
                value: ValueId(1),
                arms: [(0, run(ask()))].into(),
                default: None,
            },
            Loop {
                initial: vec![value],
                body: Box::new(ask()),
            },
        ] {
            assert_eq!(guards(operation), expected);
        }
    }
}

/// What a person sees of the result who may not read the text, for each text.
/// Nothing where the language refuses the function.
fn seen_by_others(body: &str, texts: &[&str]) -> Option<Vec<String>> {
    let plan = compile(&format!(
        r#"
const add = (to: string[], text: string): number => {{ if (text === "f") to.push("x"); return 0; }};
const more = (to: string[] | undefined): number => {{ if (to !== undefined) to.push("x"); return 0; }};
const pick = (one: string[], other: string[], text: string): string[] => text === "f" ? one : other;
const fails = (to: string[], n: number): number => {{ if (n > 0) throw new Error("t"); to.push("x"); return 0; }};
type Shown = {{ a: number, b: number, c: number, first: number, last: number }};
const whole = (text: string): Shown => {{ {body} }};"#
    ));
    let plan = plan.ok()?;
    let function = whole(&plan);
    let seen = texts.iter().map(|text| {
        let limits = vec![vec![Atom::User("reader".into())]];
        evaluated(&plan, function, text, limits, public_part)
    });
    Some(seen.collect())
}

/// Writes small functions at random from ways to choose, change and read lists.
struct Bodies {
    state: u64,
    lists: usize,
    numbers: usize,
}

impl Bodies {
    /// A number below `limit`.
    fn below(&mut self, limit: usize) -> usize {
        // Knuth's generator, whose high bits are the better ones.
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.state >> 33) as usize % limit
    }

    fn condition(&mut self, depth: usize) -> String {
        match self.below(5) {
            0 | 1 => "text === \"f\"".into(),
            2 => "none === 0".into(),
            3 => format!("{} > 1", self.number(depth)),
            _ => format!("{}.length > 1", self.list(depth)),
        }
    }

    fn list(&mut self, depth: usize) -> String {
        let named = self.below(self.lists);
        let named = ["a", "b", "c"]
            .get(named)
            .map_or_else(|| format!("l{named}"), |s| s.to_string());
        if depth == 0 {
            return named;
        }
        let depth = depth - 1;
        match self.below(9) {
            0 | 1 => format!(
                "({} ? {} : {named})",
                self.condition(depth),
                self.list(depth)
            ),
            2 => format!("(all.get(text) ?? {named})"),
            3 => format!("(both.find((one) => {}) ?? {named})", self.condition(0)),
            4 => format!("(both[{}] ?? {named})", self.number(depth)),
            5 => format!("pick({}, {named}, text)", self.list(depth)),
            6 => format!("({{ l: {} }}).l", self.list(depth)),
            7 => "[\"n\"]".into(),
            _ => named,
        }
    }

    fn number(&mut self, depth: usize) -> String {
        let named = format!("n{}", self.below(self.numbers));
        if depth == 0 {
            return named;
        }
        let depth = depth - 1;
        match self.below(10) {
            0 => format!(
                "({} ? {} : {named})",
                self.condition(depth),
                self.number(depth)
            ),
            1 | 2 => format!("{}.length", self.list(depth)),
            3 | 4 => format!("{}.push(\"x\")", self.list(depth)),
            5 => "more(all.get(text))".into(),
            6 => format!(
                "add({}, {})",
                self.list(depth),
                ["text", "\"f\""][self.below(2)]
            ),
            7 => format!("\"x\".repeat({} - 1).length", self.number(depth)),
            8 => format!("fails({}, {named})", self.list(depth)),
            _ => format!("both.map((one) => {}).length", self.number(depth)),
        }
    }

    fn statement(&mut self, depth: usize, top: bool) -> String {
        match self.below(if depth == 0 { 4 } else { 9 }) {
            0 if top => {
                let list = self.list(2);
                self.lists += 1;
                format!("const l{}: string[] = {list};", self.lists - 1)
            }
            1 if top => {
                let number = self.number(2);
                self.numbers += 1;
                format!("let n{} = {number};", self.numbers - 1)
            }
            0 | 2 => format!("{}.push(\"x\");", self.list(1)),
            1 | 3 => format!("n{} = {};", self.below(self.numbers), self.number(1)),
            4 | 5 => {
                format!(
                    "if ({}) {{ {} }}",
                    self.condition(1),
                    self.statement(depth - 1, false)
                )
            }
            6 => format!(
                "for (const one of {}) {{ {} }}",
                self.list(1),
                self.statement(depth - 1, false)
            ),
            7 => format!("if ({}) throw new Error(\"t\");", self.condition(1)),
            _ => format!("if ({}) return {};", self.condition(1), self.shown()),
        }
    }

    fn shown(&self) -> String {
        let numbers = (0..self.numbers).map(|n| format!("n{n}"));
        let parts = ["a.length", "b.length", "c.length"].map(String::from);
        let sum = numbers.collect::<Vec<_>>();
        // One record type for every return.
        let last = &sum[sum.len() - 1];
        format!(
            "{{ a: {}, b: {}, c: {}, first: n0, last: {last} }}",
            parts[0], parts[1], parts[2]
        )
    }

    fn body(&mut self) -> String {
        (self.lists, self.numbers) = (3, 1);
        let start = r#"let none = 0; const a = ["b"]; const b = ["b"]; const c = ["b"]; let n0 = 1; const both = [a, b]; const all = new Map<string, string[]>(); all.set("f", a);"#;
        let count = 1 + self.below(4);
        let steps: Vec<_> = (0..count).map(|_| self.statement(2, true)).collect();
        format!("{start} {} return {};", steps.join(" "), self.shown())
    }
}

/// What a person sees who may not read the text: the public parts.
fn public_part(value: &Datum, public: &TimedLabel) -> String {
    if value.label != *public {
        return "#".into();
    }
    match &*value.value {
        Value::Record(fields) => {
            let fields = fields
                .iter()
                .map(|(id, field)| format!("{id}: {}", public_part(field, public)));
            fields.collect::<Vec<_>>().join(", ")
        }
        other => format!("{other:?}"),
    }
}

#[test]
fn a_person_without_the_text_sees_the_same_for_all_texts() {
    let mut bodies = Bodies {
        state: 20_261_225,
        lists: 3,
        numbers: 1,
    };
    let (mut ran, mut different) = (0, Vec::new());
    for _ in 0..600 {
        let body = bodies.body();
        let Some(seen) = seen_by_others(&body, &["f", "o"]) else {
            continue;
        };
        ran += 1;
        if seen[0] != seen[1] {
            different.push(format!("{body}\n    {seen:?}"));
        }
    }
    different.sort_by_key(String::len);
    let first: Vec<_> = different.iter().take(5).collect();
    assert!(first.is_empty(), "{} of {ran}: {first:#?}", different.len());
    // The language refuses the others, for what they change.
    assert!(ran > 500, "{ran}");
}
