//! Runs functions with and without the results of earlier calls. The runs have
//! to agree in everything that a run reports. A build with debug assertions
//! also computes each repeated call and compares what it leaves behind.

use super::*;
use crate::{World, cfc::Session, eval::Evaluator};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::identity::SpaceIdentity;
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, MemoPosition, PolicyRef, TransformedBy, make_principal,
};
use commonfabric_core_verify::VerifiedPlan;

const FUEL: u64 = 1_000_000;

/// Has enough work to be kept.
const WORDS: &str = r#"
const words = (text: string, count: number): string[] => {
  const found: string[] = [];
  for (let i = 0; i < count; i++) found.push(text.slice(i % 3));
  return found;
};
"#;

/// Compiles a pattern that shows `whole(state.text)`.
fn compiled(functions: &str) -> ExecutablePlan {
    let source = format!(
        r#"
import {{pattern, type PatternState}} from "@commonfabric/pattern-language";
{WORDS}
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
        panic!("{response:?}")
    };
    decode_executable(&compiled.plan_bytes).unwrap()
}

/// The function that the pattern itself calls.
fn whole(plan: &ExecutablePlan) -> FunctionId {
    let called = |function: &commonfabric_core_ir::plan::Function| {
        let mut called = Vec::new();
        function.body.operations(&mut |operation| match operation {
            Operation::Call { function, .. }
            | Operation::ArraySort {
                compare: function, ..
            } => called.push(*function),
            _ => {}
        });
        called
    };
    let all: Vec<_> = plan.functions.iter().flat_map(called).collect();
    let outer = (0..plan.functions.len() as u32)
        .map(FunctionId)
        .filter(|id| !all.contains(id))
        .flat_map(|id| called(&plan.functions[id.0 as usize]))
        .collect::<Vec<_>>();
    assert!(!outer.is_empty(), "the pattern calls no function");
    outer[0]
}

/// One text argument, the control label of the call and its fuel.
#[derive(Clone)]
struct Call {
    text: Datum,
    branch: TimedLabel,
    fuel: u64,
}

/// Makes the same calls with and without a store, and compares them.
fn runs(
    plan: &VerifiedPlan<'_>,
    calls: &[Call],
    labels: &mut LabelDictionary,
) -> (Vec<Run>, CallCounts) {
    let session = Session::authenticated(
        "reader".into(),
        labels.public(),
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
    let plain = Evaluator::new(plan, &world, &session, &identity, &bindings, &authority).as_view();
    let store = RepeatedCalls::default();
    let kept = plain.with_repeated_calls(&store);
    let function = whole(plan.executable());
    let mut run = |evaluator: &Evaluator<'_>| {
        let positions = Positions::default();
        let mut runs = Vec::new();
        for call in calls {
            let origin = ExecutionOrigin::Query {
                branch: call.branch.clone(),
                legacy_reasons: false,
                inputs: QueryInputs {
                    positions: Some(positions.clone()),
                    ..Default::default()
                },
            };
            let args = vec![call.text.clone()];
            let run = evaluator.function_in(function, args, &[], origin, labels, call.fuel);
            runs.push(run.unwrap().0);
        }
        runs
    };
    let (expected, runs) = (run(&plain), run(&kept));
    assert_eq!(runs, expected);
    (runs, store.counts())
}

/// Calls `whole` once with a public text.
fn once(functions: &str, text: &str) -> (Value, CallCounts) {
    let plan = compiled(functions);
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let call = public_call(text, &labels);
    let (runs, counts) = runs(&verified, &[call], &mut labels);
    let result = runs[0].result.as_ref().unwrap();
    ((*result.value).clone(), counts)
}

fn public_call(text: &str, labels: &LabelDictionary) -> Call {
    Call {
        text: Datum::new(Value::Text(text.into()), labels.public()),
        branch: labels.public(),
        fuel: FUEL,
    }
}

fn number(value: f64) -> Value {
    Value::Number(Number::new(value))
}

fn readers(facts: &[Atom]) -> Label {
    Label {
        confidentiality: vec![facts.to_vec()],
        integrity: vec![],
    }
}

fn authored(by: &str) -> Label {
    Label {
        confidentiality: vec![],
        integrity: vec![IntegrityAtom::AuthoredBy {
            sender: by.into(),
            message_id: None,
        }],
    }
}

#[test]
fn an_equal_call_of_the_same_paint_is_computed_once() {
    let whole = r#"const whole = (text: string): number => {
        let sum = 0;
        for (let i = 0; i < 10; i++) sum += words(text, 20 + i % 2).length;
        return sum;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(205.));
    // The function itself and two different calls.
    assert_eq!((counts.computed, counts.repeated), (3, 8));
    assert!(counts.repeated_fuel > 0);
}

#[test]
fn a_caller_can_change_a_list_that_a_repeated_call_returns() {
    let whole = r#"const whole = (text: string): number => {
        const first = words(text, 20);
        first.push("more");
        const second = words(text, 20);
        const before = second.length;
        second.push("and"); second.push("more");
        const third = words(text, 20);
        return ((first.length * 100 + before) * 100 + second.length) * 100 + third.length;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(21_202_220.));
    assert_eq!(counts.repeated, 2);
}

/// A change of a list costs more while a record holds its content too.
#[test]
fn a_repeated_result_keeps_which_of_its_parts_are_the_same_list() {
    let whole = r#"
    const parts = (text: string): { list: string[]; again: string[]; index: Map<string, number> } => {
        const list = words(text, 20);
        const index = new Map<string, number>();
        for (const word of list) index.set(word, word.length);
        return { list, again: list, index };
    };
    const whole = (text: string): number => {
        const first = parts(text);
        first.list.push("more");
        first.index.set("other", 1);
        const second = parts(text);
        const before = second.again.length * 100 + second.index.size;
        second.list.push("more");
        second.index.set("other", 1);
        return (before * 100 + second.again.length) * 100 + second.index.size;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(20_032_104.));
    assert_eq!(counts.repeated, 1);
}

#[test]
fn calls_that_differ_only_in_a_label_are_computed_separately() {
    let plan = compiled(
        r#"
    const part = (item: { text: string; other: string }): number =>
        words(item.text, 20).length + item.other.length;
    const whole = (text: string): number => part({ text, other: "x" }) + part({ text, other: "x" });"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let user = |name: &str| Atom::User(name.into());
    let mut call = |text: Label, branch: Label| Call {
        text: Datum::new(Value::Text("abc".into()), labels.intern(text).unwrap()),
        branch: labels.intern(branch).unwrap(),
        fuel: FUEL,
    };
    let evidence = Label {
        confidentiality: vec![vec![Atom::ModulePolicy(Box::new(PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }))]],
        integrity: vec![IntegrityAtom::TransformedBy(TransformedBy {
            chain: vec![commonfabric_core_kernel::Operation::CustodySeal],
        })],
    };
    let calls: Vec<_> = [
        (Label::default(), Label::default()),
        (readers(&[user("reader")]), Label::default()),
        (Label::default(), readers(&[user("reader")])),
        (authored("alice"), Label::default()),
        (Label::default(), authored("alice")),
        (evidence, Label::default()),
        // Two deadlines are the same class of label, but not the same label.
        (readers(&[Atom::Expires(20)]), Label::default()),
        (readers(&[Atom::Expires(30)]), Label::default()),
        (Label::default(), readers(&[Atom::Expires(30)])),
    ]
    .into_iter()
    .map(|(text, branch)| call(text, branch))
    .collect();
    let count = calls.len() as u64;
    let twice = [&calls[..], &calls[..]].concat();
    let (runs, counts) = runs(&verified, &twice, &mut labels);
    for (at, run) in runs.iter().enumerate() {
        let result = run.result.as_ref().unwrap();
        assert_eq!(*result.value, number(42.));
        for other in &runs[..at % calls.len()] {
            assert_ne!((&result.label, &run.branch_label), {
                let other_result = other.result.as_ref().unwrap();
                (&other_result.label, &other.branch_label)
            });
        }
    }
    // The first run of each computes `whole`, one `part` and one `words`. The
    // second one repeats `whole`.
    assert_eq!((counts.computed, counts.repeated), (3 * count, 2 * count));
}

/// The fault, its label and the fuel do not depend on what an earlier call
/// computed, wherever the fuel ends.
#[test]
fn a_run_with_too_little_fuel_stops_where_a_computed_one_does() {
    let plan = compiled(
        r#"const whole = (text: string): number => {
            const first = words(text, 4).length;
            return first + words(text, 4).length + words(text, 4).length;
        };"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let mut call = public_call("abc", &labels);
    call.text.label = labels
        .intern(readers(&[Atom::User("reader".into())]))
        .unwrap();
    let (complete, counts) = runs(&verified, &[call.clone()], &mut labels);
    assert_eq!(counts.repeated, 2);
    let used = complete[0].fuel_used;
    for fuel in 0..=used {
        call.fuel = fuel;
        let (runs, _) = runs(&verified, &[call.clone()], &mut labels);
        assert_eq!(runs[0].result.is_ok(), fuel == used, "{fuel}");
    }
}

#[test]
fn a_failed_call_fails_again() {
    let whole = r#"
    const checked = (text: string): number => {
        const found = words(text, 20);
        if (found.length === 20) throw new Error("full");
        return found.length;
    };
    const whole = (text: string): number => {
        let sum = 0;
        if (text === "abc") sum = checked(text);
        if (text === "abc") sum = checked(text);
        return words(text, 21).length;
    };"#;
    let (result, counts) = once(whole, "abc");
    assert_eq!(result, number(21.));
    // `checked` runs twice, and its second run repeats the call of `words`.
    assert_eq!((counts.computed, counts.repeated), (3, 1));
}

/// The call depth decides whether a call of a call still runs.
#[test]
fn a_result_stands_in_only_for_calls_that_are_not_deeper() {
    let mut functions =
        String::from("const f0 = (text: string): number => words(text, 20).length;\n");
    for depth in 1..5 {
        let inner = depth - 1;
        functions += &format!("const f{depth} = (text: string): number => f{inner}(text) + 1;\n");
    }
    functions +=
        "const whole = (text: string): number => f1(text) + f4(text) + f1(text) + f0(text);";
    let (result, counts) = once(&functions, "abc");
    assert_eq!(result, number(20. * 4. + 6.));
    assert!(counts.repeated >= 2, "{counts:?}");
}

#[test]
fn a_short_call_and_one_with_a_local_list_are_computed() {
    let whole = r#"
    const short = (text: string): number => text.length + 1;
    const count = (list: string[]): number => {
        let sum = 0;
        for (const item of list) sum += item.length;
        return sum;
    };
    const whole = (text: string): number => {
        const list = words(text, 20);
        const first = count(list);
        list.push("abc");
        return (first * 100 + count(list)) * 100 + short(text) + short(text);
    };"#;
    let (result, counts) = once(whole, "a");
    // Only the slice from the start is not empty.
    assert_eq!(result, number(71_004.));
    assert_eq!(counts.repeated, 0);
}

/// Copies of a value behave as the original does, also where a list holds
/// itself.
#[test]
fn a_collection_that_something_else_holds_is_not_copied() {
    let public = LabelDictionary::new().public();
    let list = |items: Vec<Datum>| Datum::new(Value::Array(items), public.clone());
    let alias = |cell: &Collection| {
        let mut datum = cell.borrow().datum.clone();
        datum.alias = Some(Rc::downgrade(cell));
        datum
    };
    let text = Datum::new(Value::Text("a".into()), public.clone());
    let cell: Collection = Rc::new(RefCell::new(LocalCollection::new(list(vec![text]))));
    let result = alias(&cell);
    let (copy, cells) = Copies::of(&result, 8).unwrap();
    assert_eq!(copy, result);
    assert_eq!(cells.len(), 1);
    assert!(!Rc::ptr_eq(&cells[0], &cell));
    assert!(!Rc::ptr_eq(&copy.value, &result.value));
    assert_eq!(
        Rc::strong_count(&copy.value),
        Rc::strong_count(&result.value)
    );
    assert!(Copies::of(&result, 1).is_none());
    let snapshot = cell.borrow().datum.value.clone();
    assert!(Copies::of(&result, 8).is_none());
    drop(snapshot);
    // The new content holds the old one by an alias of the same list.
    let content = list(vec![result]);
    cell.borrow_mut().datum = content;
    let result = alias(&cell);
    let (copy, cells) = Copies::of(&result, 8).unwrap();
    assert_eq!(cells.len(), 1);
    assert!(Aligned::default().values(&copy, &result));
}
