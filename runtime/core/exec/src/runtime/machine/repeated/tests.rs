//! Runs functions with and without the results of earlier calls. The runs have
//! to agree in everything that a run reports. A build with debug assertions
//! also computes each repeated call and compares what it leaves behind.

use super::*;
use crate::{World, cfc::Session, eval::Evaluator};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::identity::SpaceIdentity;
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, MemoPosition, PolicyRef, make_principal,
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

/// Makes the same calls with and without a store, and compares them. A view
/// gives a failed call a reason as its value. Returns the runs of an evaluator
/// that does not.
fn runs(
    plan: &VerifiedPlan<'_>,
    calls: &[Call],
    labels: &mut LabelDictionary,
) -> (Vec<Run>, CallCounts) {
    compared(plan, calls, labels, true);
    compared(plan, calls, labels, false)
}

/// Makes the calls with and without a store, as a view or not.
fn compared(
    plan: &VerifiedPlan<'_>,
    calls: &[Call],
    labels: &mut LabelDictionary,
    view: bool,
) -> (Vec<Run>, CallCounts) {
    let session = Session::authenticated(
        "reader".into(),
        labels.public(),
        Clearance::new(
            &make_principal(0, &[Atom::User("reader".into())]),
            &[],
            MemoPosition::default(),
            None,
        ),
        vec![1],
        vec![],
        0,
    );
    let (world, identity) = (World::default(), SpaceIdentity::new(&[7; 32]));
    let (bindings, authority) = Default::default();
    let mut plain = Evaluator::new(plan, &world, &session, &identity, &bindings, &authority);
    if view {
        plain = plain.as_view();
    }
    let function = whole(plan.executable());
    let mut run = |evaluator: &Evaluator<'_>| {
        let positions = Positions::default();
        let mut runs = Vec::new();
        for call in calls {
            let origin = ExecutionOrigin::Query {
                branch: labels.observed(&call.branch).unwrap(),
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
    let store = RepeatedCalls::default();
    let runs = run(&plain.with_repeated_calls(&store));
    assert_eq!(runs, run(&plain));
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
        let sum = 0;
        for (let i = 0; i < 3; i++) {
            const list = words(text, 20);
            list.push("more");
            if (i > 0) list.push("and");
            sum = sum * 100 + list.length;
        }
        return sum;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(212_222.));
    assert_eq!(counts.repeated, 2);
}

/// A change of a list costs more while a record holds its content too.
#[test]
fn a_repeated_result_keeps_which_of_its_parts_are_the_same_list() {
    let whole = r#"
    const parts = (text: string): { list: string[]; again: string[] } => {
        const list = words(text, 20);
        return { list, again: list };
    };
    const whole = (text: string): number => {
        let sum = 0;
        for (let i = 0; i < 2; i++) {
            const found = parts(text);
            const before = found.again.length;
            found.list.push("more");
            sum = (sum * 100 + before) * 100 + found.again.length;
        }
        return sum;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(20_212_021.));
    assert_eq!(counts.repeated, 1);
}

/// An array holds a list by reference, also one that a `Map` held before. Each
/// use of a kept result has lists of its own.
#[test]
fn a_repeated_list_of_lists_has_its_own_lists() {
    let whole = r#"
    const grouped = (text: string): string[][] => {
        const groups = new Map<string, string[]>();
        for (const word of words(text, 20)) {
            const key = word.length > 4 ? "long" : "short";
            const group = groups.get(key) ?? [];
            group.push(word);
            groups.set(key, group);
        }
        return [...groups.values()];
    };
    const listed = (text: string): string[][] => {
        const list = words(text, 20);
        const lists = [list, list];
        list.push("last");
        return lists;
    };
    const whole = (text: string): number => {
        let sum = 0;
        for (let i = 0; i < 2; i++) {
            const groups = grouped(text);
            for (const group of groups) group.push("more");
            sum = sum * 100 + (groups[0] ?? []).length;
            const lists = listed(text);
            for (const list of lists) list.push("more");
            sum = sum * 100 + (lists[0] ?? []).length;
        }
        return sum;
    };"#;
    let (result, counts) = once(whole, "abcdef");
    assert_eq!(result, number(15_231_523.));
    // The second round repeats `grouped` and `listed`. In the first one, `words`
    // runs for each of them, since the control label differs.
    assert_eq!((counts.computed, counts.repeated), (5, 2));
}

#[test]
fn calls_that_differ_only_in_a_label_are_computed_separately() {
    let plan = compiled(
        r#"
    const part = (item: { text: string; other: string }): number =>
        words(item.text, 20).length + item.other.length;
    const whole = (text: string): number => part({ text, other: "x" });"#,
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
        integrity: vec![IntegrityAtom::TransformedBy(
            serde_json::from_str(r#"{"chain":["custody_seal"]}"#).unwrap(),
        )],
    };
    let calls: Vec<_> = [
        (Label::default(), Label::default()),
        (readers(&[user("reader")]), Label::default()),
        (Label::default(), readers(&[user("reader")])),
        (authored("alice"), Label::default()),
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
    for run in runs {
        assert_eq!(*run.result.unwrap().value, number(21.));
    }
    // The first run with each pair of labels computes the three functions, and
    // the second one repeats `whole`.
    assert_eq!((counts.computed, counts.repeated), (3 * count, count));
}

/// The fault, its label and the fuel do not depend on what an earlier call
/// computed, wherever the fuel ends.
#[test]
fn a_run_with_too_little_fuel_stops_where_a_computed_one_does() {
    let plan = compiled(
        r#"const whole = (text: string): number => {
            let sum = 0;
            for (let i = 0; i < 4; i++) sum += words(text, 8).length;
            return sum;
        };"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let mut call = public_call("abc", &labels);
    call.text.label = labels
        .intern(readers(&[Atom::User("reader".into())]))
        .unwrap();
    let (complete, counts) = runs(&verified, &[call.clone()], &mut labels);
    // The first call raises the control label, so the second one is not equal.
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
    let plan = compiled(
        r#"const whole = (text: string): number => {
            const found = words(text, 20);
            if (found.length === 20) throw new Error("full");
            return found.length;
        };"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let call = public_call("abc", &labels);
    let (runs, counts) = runs(&verified, &[call.clone(), call], &mut labels);
    assert!(runs.iter().all(|run| run.result.is_err()));
    // The second run of `whole` repeats the call of `words`.
    assert_eq!((counts.computed, counts.repeated), (1, 1));
}

/// The values of a view's function show that it did not end before. If a private
/// value decided that, they are private too, also in a repeated call (VIEW-79).
#[test]
fn a_repeated_row_keeps_the_label_of_what_could_have_ended_it() {
    let plan = compiled(
        r#"const whole = (text: string): { kept: string; word: string } => {
            const kept = "k";
            const word = words(text, 20).join("");
            if (text === "a") return { kept, word };
            return { kept, word: "none" };
        };"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let private = readers(&[Atom::User("reader".into())]);
    // The function returns early for the first text. For the second one it asks
    // what its statements can do, and is then computed each time.
    let reused = ["a", "b"].map(|text| {
        let mut call = public_call(text, &labels);
        call.text.label = labels.intern(private.clone()).unwrap();
        let twice = [call.clone(), call];
        let (runs, _) = compared(&verified, &twice[..1], &mut labels, true);
        let (again, counts) = compared(&verified, &twice, &mut labels, true);
        for run in runs.iter().chain(&again) {
            let Value::Record(fields) = &*run.result.as_ref().unwrap().value else {
                panic!("{run:?}")
            };
            assert_eq!(fields.len(), 2);
            assert!(fields.values().all(|field| field.label != labels.public()));
        }
        assert_eq!(counts.repeated, 1, "{text} {counts:?}");
        counts.repeated_fuel
    });
    // The second row repeats the whole function, or only the call of `words`.
    assert!(reused[0] > reused[1], "{reused:?}");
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
        let sum = 0;
        for (let i = 0; i < 3; i++) {
            sum = sum * 100 + count(list) + short(text);
            list.push("abc");
        }
        return sum;
    };"#;
    let (result, counts) = once(whole, "a");
    // Seven of the twenty words are not empty.
    assert_eq!(result, number(91_215.));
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

/// The deepest element of a list can be gone from it. A copy still has it, with
/// the copies of the collections that it is an alias of.
#[test]
fn a_copy_keeps_what_explains_the_depth_of_a_list() {
    let public = LabelDictionary::new().public();
    let datum = |value| Datum::new(value, public.clone());
    let cell = |value| Rc::new(RefCell::new(LocalCollection::new(datum(value))));
    let alias = |cell: &Collection| {
        let mut datum = cell.borrow().datum.clone();
        datum.alias = Some(Rc::downgrade(cell));
        datum
    };
    let map: Collection = cell(Value::Map(vec![]));
    let list: Collection = cell(Value::Array(vec![alias(&map)]));
    let evidence = list.borrow().deepest.clone().unwrap();
    let evidence = Rc::new(Value::Array(vec![evidence]));
    assert!(list.borrow().depth.set(evidence).is_ok());
    list.borrow_mut().datum.value = Rc::new(Value::Array(vec![]));
    let result = alias(&list);
    let (copy, cells) = Copies::of(&result, 16).unwrap();
    assert!(Aligned::default().values(&copy, &result));
    let [copied, inner] = &cells[..] else {
        panic!("{} collections", cells.len())
    };
    let deepest = copied.borrow().deepest.clone().unwrap();
    assert!(Rc::ptr_eq(
        &deepest.alias.unwrap().upgrade().unwrap(),
        inner
    ));
    assert!(!Rc::ptr_eq(inner, &map));
    assert!(copied.borrow().depth.get().is_some());
    // The map, the deepest element and the evidence hold the content. A write
    // to the map costs the same in the copy.
    assert_eq!(Rc::strong_count(&map.borrow().datum.value), 3);
    drop(deepest.value);
    assert_eq!(Rc::strong_count(&inner.borrow().datum.value), 3);
    // Another element of the same depth is another explanation.
    copied.borrow_mut().deepest = Some(datum(Value::Array(vec![])));
    assert!(!Aligned::default().values(&copy, &result));
}

/// A page can make another long text for each row, which only the kept calls
/// still hold.
#[test]
fn the_arguments_of_kept_calls_count_towards_the_limit_once() {
    let public = LabelDictionary::new().public();
    let datum = |value| Datum::new(value, public.clone());
    let totals = Totals::default();
    let text = datum(Value::Text("x".repeat(100_000).as_str().into()));
    assert!(totals.reserve(std::slice::from_ref(&text), 0));
    let first = totals.bytes.get();
    assert!(first >= ENTRY_BYTES + 100_000);
    assert!(totals.reserve(std::slice::from_ref(&text), 0));
    assert_eq!(totals.bytes.get(), first + ENTRY_BYTES);
    let list = datum(Value::Array(vec![text.clone(), text]));
    assert!(totals.reserve(std::slice::from_ref(&list), 0));
    let bytes = totals.bytes.get() - first - 2 * ENTRY_BYTES;
    assert!((1..100_000).contains(&bytes), "{bytes}");
}

/// A call can use the last byte. If even its last argument would take it
/// over the budget, none of the new call is kept.
#[test]
fn a_kept_call_must_fit_in_the_remaining_budget() {
    let text = Datum::new(Value::Text("task".into()), LabelDictionary::new().public());
    let args = std::slice::from_ref(&text);
    let allocated = 128;
    let cost = ENTRY_BYTES + allocated + text.value.allocation_bytes();
    let exact = Totals::default();
    exact.bytes.set(MAX_KEPT_BYTES - cost);
    assert!(exact.reserve(args, allocated));
    assert_eq!(exact.bytes.get(), MAX_KEPT_BYTES);
    assert!(!exact.reserve(&[], 0));

    let short = Totals::default();
    short.bytes.set(MAX_KEPT_BYTES - cost + 1);
    assert!(!short.reserve(args, allocated));
    assert!(short.held.borrow().is_empty());
    assert!(!short.reserve(&[], 0));
    assert!(!Totals::default().reserve(&[], usize::MAX));
}
