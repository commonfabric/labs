use super::*;
use crate::{World, cfc::Session};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::identity::{Id, SpaceIdentity};
use commonfabric_core_kernel::{Atom, Clearance, Label, MemoPosition, make_principal};

/// Compiles the functions of a pattern that shows `whole(state.text)`.
fn compiled(functions: &str) -> ExecutablePlan {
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
    compiled_source(source)
}

fn compiled_source(source: String) -> ExecutablePlan {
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
        panic!("{response:?}")
    };
    decode_executable(&compiled.plan_bytes).unwrap()
}

/// Runs `whole` as the expression of a view, where a failure stays within the
/// statement that caused it.
fn run(body: &str, text: &str) -> Value {
    let functions = format!("const whole = (text: string): number => {{ {body} }};");
    let (value, _) = run_whole(&functions, text, PUBLIC);
    (*value.value).clone()
}

const PUBLIC: Label = Label {
    confidentiality: vec![],
    integrity: vec![],
};

fn reader(public: &TimedLabel) -> Session {
    Session::authenticated(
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
    )
}

/// The result of `whole` for a text with this label, and the public label.
fn run_whole(functions: &str, text: &str, label: Label) -> (Datum, TimedLabel) {
    let plan = compiled(functions);
    let whole = plan.functions.iter().position(|f| !f.locals.is_empty());
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = reader(&public);
    let (world, identity) = (World::default(), SpaceIdentity::new(&[7; 32]));
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let text = Datum::new(Value::Text(text.into()), labels.intern(label).unwrap());
    let function = FunctionId(whole.unwrap() as u32);
    let run = evaluator.capture_function(function, vec![text], &mut labels, 100_000);
    (run.unwrap().result.unwrap(), public)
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

/// Which values of a record stay public beside a private text. The answer is the
/// same for two texts, or it would tell which one it was.
#[test]
fn the_values_of_a_record_take_the_label_of_what_a_statement_did_not_do() {
    let functions = r#"
const note = (text: string): void => {};
const add = (list: string[], text: string): string => { if (text === "a") list.push("b"); return "x"; };
type Shown = { kept: string; list: string[]; word: string };
"#;
    let private = Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        integrity: vec![],
    };
    for (statements, expected) in [
        ("", [true, true, true]),
        // An assignment cannot end the function.
        ("word = text;", [true, true, false]),
        ("word = add([], text);", [true, true, false]),
        (
            r#"if (first(text) === "a") word = "x";"#,
            [true, true, false],
        ),
        // The function ends here with other values.
        (
            r#"if (text === "a") return { kept, list, word };"#,
            [false, false, false],
        ),
        (
            r#"for (const one of [text]) if (one === "a") return { kept, list, word };"#,
            [false, false, false],
        ),
        (
            r#"if (text === "a") { return { kept, list, word }; } else { word = "x"; }"#,
            [false, false, false],
        ),
        // It ends here in any case, but not without the text.
        (
            "if (list.length > 0) { note(text); return { kept, list, word }; }",
            [false, false, false],
        ),
        // The function does not go on without the text.
        ("note(text);", [false, false, false]),
    ] {
        let whole = format!(
            r#"{functions}const whole = (text: string): Shown => {{ const kept = "k"; const list = ["a"]; let word = ""; word = "w"; {statements} return {{ kept, list, word }}; }};"#
        );
        let rows = whole.replace("): Shown =>", "): Shown[] =>").replace(
            "return { kept, list, word }",
            "return [{ kept, list, word }]",
        );
        let texts = ["a", "b"].into_iter();
        for (text, functions) in texts.flat_map(|text| [(text, &whole), (text, &rows)]) {
            let (shown, public) = run_whole(functions, text, private.clone());
            let row = match &*shown.value {
                Value::Array(rows) => &rows[0],
                _ => &shown,
            };
            let Value::Record(fields) = &*row.value else {
                panic!("{statements}: {shown:?}")
            };
            let open: Vec<_> = fields.values().map(|v| v.label == public).collect();
            assert_eq!(open, expected, "{text} {statements}");
        }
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
    Changes::new(&plan.functions, &plan.types).operation(operation, &[true, false, false], None)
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
        let changed = Changes::new(&plan.functions, &plan.types).operation(
            &operation,
            &[],
            Some(LocalId(index)),
        );
        assert_eq!(changed, held);
    }
}

/// The result of a block, a loop or a call holds the collection only if the code
/// in it gives that. Another list of the same type is changed freely.
#[test]
fn the_result_of_a_block_is_followed_from_what_it_gives() {
    use Operation::*;
    let Types { mut plan, list, .. } = types();
    let yields = |id| block(vec![], Exit::Yield { value: Some(id) });
    let both = || vec![LIST, OTHER, NUMBER];
    let arm = |id| {
        Box::new(Arm {
            arguments: both(),
            body: yields(id),
        })
    };
    let leaves = |id| {
        let target = Branch {
            depth: 0,
            kind: BranchKind::Leave,
            arguments: vec![id],
        };
        block(vec![], Exit::Branch { target })
    };
    let mut calls = |id| {
        let mut function = plan.functions[0].clone();
        function.body = block(vec![], Exit::Return { value: Some(id) });
        plan.functions.push(function);
        FunctionId(plan.functions.len() as u32 - 1)
    };
    let functions = [LIST, OTHER].map(&mut calls);
    let condition = NUMBER;
    for (id, function, held) in [(LIST, functions[0], true), (OTHER, functions[1], false)] {
        for made in [
            Block { arm: arm(id) },
            If {
                condition,
                yes: arm(OTHER),
                no: arm(id),
            },
            Switch {
                value: NUMBER,
                arms: [(0, *arm(OTHER)), (1, *arm(id))].into(),
                default: None,
            },
            Loop {
                initial: both(),
                body: Box::new(leaves(id)),
            },
            Call {
                function,
                arguments: both(),
            },
        ] {
            let name = format!("{made:?}");
            let made = Instruction {
                result: Some(list),
                operation: made,
            };
            let pop = effect(ArrayPop { array: ValueId(3) });
            let arm = Arm {
                arguments: both(),
                body: block(vec![made, pop], DONE),
            };
            let changed = changes(&plan, &Block { arm: Box::new(arm) });
            assert_eq!(changed, held, "{name}");
        }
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

#[test]
fn a_run_with_many_constants_reads_each_as_it_is_declared() {
    let declared = 100..140;
    let steps: String = declared
        .clone()
        .map(|n| format!("n = (n * 3 + {n}) % 9973; "))
        .collect();
    let body = format!("let n = text.length; for (let i = 0; i < 2; i++) {{ {steps} }} return n;");
    let expected = declared.clone().chain(declared);
    let expected = expected.fold(4, |n, constant| (n * 3 + constant) % 9973);
    assert_eq!(
        run(&body, "text"),
        crate::runtime::numeric::number(f64::from(expected))
    );
}

/// DATA-15. That a row is absent tells who can read it about the list of the row. So a value that
/// a person gets instead has the label that the plan declares for the list.
#[test]
fn a_read_through_an_absent_row_has_the_label_of_its_list() {
    let source = r#"
import {pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
interface Note { text: string }
const read = (note: Note): string => {
  let text = "start";
  text = note.text;
  return text;
};
export const Work = pattern((s: PatternState<{
  notes: Default<Note[], []>; pins: Default<{ note: Note }[], []>;
}>) => ({ shown: s.pins.map((pin) => ({ text: read(pin.note) })) }));
"#;
    let plan = compiled_source(source.into());
    let read = plan.functions.iter().position(|f| !f.locals.is_empty());
    let (&relation, _) = (plan.relations.iter())
        .find(|(_, def)| {
            def.fields
                .values()
                .any(|f| !matches!(plan.types[f.ty.ty.0 as usize], TypeDef::Reference { .. }))
        })
        .unwrap();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            integrity: vec![],
        })
        .unwrap();
    let session = reader(&public);
    let key = crate::RowKey {
        relation,
        id: Id::from_bytes([3; 32]),
    };
    let note = Datum::new(
        Value::Reference(crate::Reference::Row(key.clone())),
        public.clone(),
    );
    for declared in [&public, &private] {
        let mut world = World::default();
        world.existence.insert(relation, declared.clone());
        world.gone.insert(key.clone(), ());
        let identity = SpaceIdentity::new(&[7; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let function = FunctionId(read.unwrap() as u32);
        let run = evaluator.capture_function(function, vec![note.clone()], &mut labels, 100_000);
        let value = run.unwrap().result.unwrap();
        assert!(matches!(*value.value, Value::Reason(_)), "{value:?}");
        assert_eq!(&value.label, declared);
    }
}
