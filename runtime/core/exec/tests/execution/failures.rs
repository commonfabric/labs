//! Checks what remains of a row when a computation in it fails (VIEW-79).
use super::row_labels::{PUBLIC, Tasks};
use super::*;
use commonfabric_core_exec::{Reference, client::views::Field};

/// `first` throws for an empty text. Each function below keeps, changes or
/// only reads a collection around such a failure.
const FUNCTIONS: &str = r#"
const first = (text: string): string => {
  if (text === "") throw new Error("empty");
  return text.slice(0, 1);
};
const shown = (text: Available<string>): string => isUnavailable(text) ? "?" : text;
const nested = (text: Available<string>, open: boolean): string => open ? `[${shown(text)}]` : "";
const kind = (rank: number): Kind => {
  if (rank > 5) return { type: "plain" };
  return { type: "marked", mark: "!" };
};
const chosen = (kind: Kind, text: Available<string>): string => {
  switch (kind.type) {
    case "plain": return "plain";
    case "marked": return isUnavailable(text) ? "?" : `${text}${kind.mark}`;
  }
};
const repeated = (texts: string[], text: Available<string>): string => {
  let out = "";
  for (const one of texts) out += isUnavailable(text) ? `${one}?` : `${one}${text}`;
  return out;
};
const constant = (text: string, other: string): string => other === "" ? text : "same";
const add = (to: string[], word: string): void => { to.push(word); };
const fill = (to: string[], word: string): number => { to.push("draft"); return first(word).length; };
const size = (of: readonly string[]): number => of.length;
"#;

/// Renders a task `t` with the statements `body`, which can call `functions`
/// too. Returns the first value that a task with the text "fig" shows, and the
/// one that a task with an empty text shows.
fn run(functions: &str, body: &str) -> [Option<String>; 2] {
    let functions = format!("{FUNCTIONS}{functions}");
    let list = format!("{{ [UI]: <main>{{s.tasks.map((t) => {{ {body} }})}}</main> }}");
    let mut tasks = Tasks::with_functions(&functions, &list);
    tasks.insert(1, PUBLIC, "fig", None);
    tasks.insert(2, PUBLIC, "", None);
    let rows = tasks.view().unwrap().rows;
    let texts = rows.iter().map(|row| {
        let Value::Record(fields) = &*row.record.value else {
            return row
                .record
                .reason()
                .map(|_| None)
                .expect("a record or a reason");
        };
        shown(fields.values().next().unwrap())
    });
    texts.collect::<Vec<_>>().try_into().unwrap()
}

/// The text of a displayed value, or nothing for a failed one.
fn shown(value: &Datum) -> Option<String> {
    match &*value.value {
        Value::Text(text) => Some(String::from_utf8(text.index_key().to_vec()).unwrap()),
        Value::Number(number) => Some(f64::from_bits(number.bits()).to_string()),
        Value::Reason(UnavailableReason::Error) => None,
        value => panic!("{value:?}"),
    }
}

#[test]
fn a_function_that_guards_its_argument_receives_a_failed_one() {
    for (value, good, bad) in [
        ("shown(first(t.text))", "f", Some("?")),
        ("nested(first(t.text), t.rank > 0)", "[f]", Some("[?]")),
        // The arm that runs does not read the failed value.
        ("nested(first(t.text), t.rank > 5)", "", Some("")),
        ("chosen(kind(t.rank), first(t.text))", "f!", Some("?")),
        (
            r#"repeated(["a", "b"], first(t.text))"#,
            "afbf",
            Some("a?b?"),
        ),
        (r#"constant(first(t.text), t.text + "x")"#, "same", None),
        ("first(t.text)", "f", None),
        (r#"t.rank > 5 ? first(t.text) : "few""#, "few", Some("few")),
        (
            r#"isUnavailable(first(t.text)) ? "?" : "ok""#,
            "ok",
            Some("?"),
        ),
    ] {
        let body = format!("return <i>{{{value}}}</i>;");
        assert_eq!(
            run("", &body),
            [Some(good.into()), bad.map(Into::into)],
            "{value}"
        );
    }
}

#[test]
fn a_failure_takes_along_a_list_that_it_could_have_changed() {
    let guarded = r#"const n = first(t.text) === "f" ? change(list) : 0;"#;
    for (change, statement, good) in [
        ("", "add(list, first(t.text));", "2"),
        ("", "fill(list, t.text);", "2"),
        (r#"list.push("b");"#, guarded, "2"),
        (r#"add(list, "b");"#, guarded, "2"),
        (r#"const same = list; same.push("b");"#, guarded, "2"),
        (
            r#"const box = { same: list }; box.same.push("b");"#,
            guarded,
            "2",
        ),
        (
            r#"let same = ["x"]; same = list; same.push("b");"#,
            guarded,
            "2",
        ),
        (
            r#"for (const one of ["x", "y"]) list.push(one);"#,
            guarded,
            "3",
        ),
        (
            r#"if (list.length > 5) { list.push("a"); } else { list.push("b"); }"#,
            guarded,
            "2",
        ),
        (
            r#"switch (kind(list.length).type) { case "plain": list.push("a"); break; case "marked": list.push("b"); break; }"#,
            guarded,
            "2",
        ),
    ] {
        let body = format!(r#"const list = ["a"]; {statement} return <i>{{list.length}}</i>;"#);
        let functions =
            format!("const change = (list: string[]): number => {{ {change} return 0; }};");
        let shown = run(&functions, &body);
        assert_eq!(shown, [Some(good.into()), None], "{change} {statement}");
    }
}

#[test]
fn a_failure_leaves_a_list_that_it_only_read() {
    let guarded = r#"const n = first(t.text) === "f" ? read(list) : 0;"#;
    for (read, statement) in [
        (
            "return list.length;",
            "const n = read(list) + first(t.text).length;",
        ),
        ("return list.length;", guarded),
        (
            r#"const copy = [...list]; copy.push("b"); return copy.length;"#,
            guarded,
        ),
        ("return list.slice(0, 1).length;", guarded),
        (r#"return list.concat(["b"]).length;"#, guarded),
        (
            r#"let n = 0; for (const one of list) n += one.length; return n;"#,
            guarded,
        ),
        (
            r#"const seen = new Map<string, number>(); for (const one of list) seen.set(one, 1); return [...seen.keys()].length;"#,
            guarded,
        ),
    ] {
        let functions = format!("const read = (list: string[]): number => {{ {read} }};");
        let body =
            format!(r#"const list = ["a"]; {statement} return <i>{{list.length}}{{n}}</i>;"#);
        let shown = run(&functions, &body);
        assert_eq!(shown, [Some("1".into()), Some("1".into())], "{read}");
    }
}

#[test]
fn a_failure_takes_along_only_the_map_or_set_that_it_could_have_changed() {
    for (change, shown, good, failed) in [
        (r#"map.set("b", 2);"#, "map.keys()", "2", true),
        (r#"map.set("b", 2);"#, "set.values()", "1", false),
        (r#"map.delete("a");"#, "map.keys()", "0", true),
        (r#"set.add("b");"#, "set.values()", "2", true),
        (r#"set.add("b");"#, "map.keys()", "1", false),
        (r#"set.delete("a");"#, "set.values()", "0", true),
        (
            r#"const n = map.has("a") && set.has("a");"#,
            "map.keys()",
            "1",
            false,
        ),
    ] {
        let functions = format!(
            "const change = (map: Map<string, number>, set: Set<string>): number => {{ {change} return 0; }};"
        );
        let body = format!(
            r#"const map = new Map<string, number>(); map.set("a", 1);
            const set = new Set<string>(); set.add("a");
            const n = first(t.text) === "f" ? change(map, set) : 0;
            return <i>{{[...{shown}].length}}</i>;"#
        );
        let bad = (!failed).then(|| good.into());
        assert_eq!(run(&functions, &body), [Some(good.into()), bad], "{change}");
    }
}

/// Only the expression of a view goes on after a failure. A function ends at
/// the first call that throws, as in any TypeScript.
#[test]
fn a_function_ends_where_a_call_in_it_throws() {
    for (statements, good) in [
        ("first(text); return 1;", "1"),
        ("check(text); return 1;", "1"),
        ("return isUnavailable(first(text)) ? 1 : 2;", "2"),
        (
            r#"let n = 1; if (first(text) === "f") n = 2; return n;"#,
            "2",
        ),
        (
            r#"const box = { list: ["a"] }; if (first(text) === "f") box.list.push("b"); return box.list.length;"#,
            "2",
        ),
    ] {
        let functions = format!(
            r#"
const check = (text: string): void => {{ if (text === "") throw new Error("empty"); }};
const whole = (text: string): number => {{ {statements} }};
"#
        );
        let shown = run(&functions, "return <i>{whole(t.text)}</i>;");
        assert_eq!(shown, [Some(good.into()), None], "{statements}");
    }
    // A statement of the row function that only checks takes the row along.
    let check =
        r#"const check = (text: string): void => { if (text === "") throw new Error("empty"); };"#;
    let shown = run(check, r#"check(t.text); return <i>{"ok"}</i>;"#);
    assert_eq!(shown, [Some("ok".into()), None]);
}

/// A query inside a row function fails like any other part of its expression.
#[test]
fn a_query_that_fails_leaves_the_rest_of_its_row() {
    let found = r#"s.tasks.filter((u) => first(u.text) === "f").length"#;
    for (value, expected) in [
        (found.to_string(), None),
        (format!(r#"isUnavailable({found}) ? "?" : "ok""#), Some("?")),
        ("s.tasks.filter((u) => u.rank > 1).length".into(), Some("1")),
    ] {
        let shown = run("", &format!("return <i>{{{value}}}</i>;"));
        assert_eq!(
            shown,
            [expected; 2].map(|text| text.map(String::from)),
            "{value}"
        );
    }
}

/// Work that all rows share runs once. Where it fails, each row keeps the
/// values that do not use it.
#[test]
fn work_that_rows_share_fails_in_the_values_that_use_it() {
    const TOTAL: &str = r#"
const total = (tasks: readonly { text: string }[]): number => {
  let n = 0;
  for (const task of tasks) n += first(task.text).length;
  return n;
};
const above = (tasks: readonly { rank: number }[], least: number): number =>
  tasks.filter((task) => task.rank > least).length;
"#;
    for (value, bad) in [
        ("total(s.tasks) + t.rank", None),
        ("t.rank", Some("1")),
        (r#"isUnavailable(total(s.tasks)) ? "?" : "ok""#, Some("?")),
    ] {
        let functions = format!("{FUNCTIONS}{TOTAL}");
        // Above 64 parameters, the rows receive the last values in one record.
        for others in [0, 70] {
            let numbers = (0..others).map(|k| format!("<b>{{above(s.tasks, {k}) + t.rank}}</b>"));
            // The first and the last value use the shared work in every case.
            let list = format!(
                "{{ [UI]: <main>{{s.tasks.map((t) =>
                    <i>{{{value}}}{}{{total(s.tasks)}}</i>)}}</main> }}",
                numbers.collect::<String>()
            );
            let mut tasks = Tasks::with_functions(&functions, &list);
            assert!(format!("{:?}", tasks.plan.queries).contains("Shared {"));
            tasks.insert(1, PUBLIC, "fig", None);
            tasks.insert(2, PUBLIC, "", None);
            let rows = tasks.view().unwrap().rows;
            assert_eq!(rows.len(), 2);
            let Value::Record(fields) = &*rows[0].record.value else {
                panic!("{:?}", rows[0].record)
            };
            let mut fields = fields.values().map(shown);
            assert_eq!(fields.next().unwrap().as_deref(), bad, "{value}");
            assert_eq!(fields.next_back().unwrap(), None);
            let expected = (0..others).map(|k| Some((3 - k.min(2)).to_string()));
            assert!(fields.eq(expected), "{value} {others}");
        }
    }
}

/// A browser receives a failed field as its reason, under the field's label.
#[test]
fn a_failed_field_reaches_a_browser_as_its_reason() {
    // One field fails by itself. The other is a record of which a part failed.
    let list = r#"{ [UI]: <main>{s.tasks.map((t) => <i>{t.rank}{first(t.text)}</i>)}</main>,
        pairs: s.tasks.map((t) => ({ name: t.rank, v: first(t.text) })) }"#;
    let mut tasks = Tasks::with_functions(FUNCTIONS, list);
    tasks.insert(1, PUBLIC, "", None);
    let output = tasks.view().unwrap();
    let Value::Record(fields) = &*output.rows[0].record.value else {
        panic!("{:?}", output.rows[0].record);
    };
    let plan = tasks.plan.clone();
    let TypeDef::Row { fields: types } =
        &plan.types[plan.views.values().last().unwrap().row_type.0 as usize]
    else {
        panic!("a list has a row type");
    };
    let mut reasons = 0;
    for (id, datum) in fields.iter() {
        let ty = &types[&FieldId(*id)];
        let packed = Field::pack(&plan, ty, datum, &tasks.labels).unwrap();
        reasons += usize::from(packed.reason.is_some());
        assert_eq!(packed.reason.is_some(), packed.value.is_none());
        assert_eq!(
            packed.restore(&plan, ty, &mut tasks.labels).unwrap(),
            *datum
        );
        let mut wrong = packed.clone();
        wrong.labels.clear();
        assert!(wrong.reason.is_none() || wrong.restore(&plan, ty, &mut tasks.labels).is_err());
    }
    assert_eq!(reasons, 1);
}

// VIEW-79. A value that is not available is neither equal to another one nor
// different from it. A comparison with it fails, in both evaluators.
#[test]
fn a_comparison_with_an_unavailable_value_fails() {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let cases = [(0, Text::from("new")), (1, Text::from("done"))].into();
    let stage = plan_type(&mut plan, TypeDef::Enum { cases });
    let compared = [
        (boolean, FieldId(0), Value::Bool(false)),
        (stage, FieldId(1), Value::Enum(0)),
    ];
    let mut relation = plan.relations[&REL].clone();
    let def = relation.fields[&KEY].clone();
    relation.fields = compared
        .each_ref()
        .map(|(ty, id, _)| {
            let ty = field(*ty);
            (*id, FieldDef { ty, ..def.clone() })
        })
        .into();
    let fields = relation.fields.iter();
    let fields = fields.map(|(id, def)| (*id, def.ty.clone())).collect();
    relation.row_type = plan_type(&mut plan, TypeDef::Row { fields });
    let kind = RefKind::RowRef {
        row_type: relation.row_type,
    };
    let row_ref = plan_type(&mut plan, TypeDef::Reference { kind });
    let held = RelationId(1);
    plan.relations.insert(held, relation);
    // Each function reads its field from two rows and compares the values.
    let functions = compared.each_ref().map(|(ty, id, _)| {
        let mut body = PureBody::new(vec![row_ref, row_ref]);
        let [left, right] = [ValueId(0), ValueId(1)]
            .map(|row| body.add(*ty, Operation::RowGet { row, field: *id }));
        let equal = body.add(
            boolean,
            match id {
                FieldId(0) => Operation::BoolEq { left, right },
                _ => Operation::EnumEq { left, right },
            },
        );
        let function = body.finish(&mut plan, boolean, equal);
        let reads = &mut plan.functions[function.0 as usize].effects.reads;
        reads.through_parameters = [0, 1].map(|p| (ParameterId(p), [*id].into())).into();
        function
    });
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[42; 32]);
    let bindings = Default::default();
    let writers = Default::default();
    // Row 1 holds the values, and the others hold a reason in their place. The
    // viewer may read every row, each under another label.
    let mut readers = |names: &[&str]| {
        let clause = names.iter().map(|&name| Atom::User(name.into())).collect();
        let label = Label {
            confidentiality: vec![clause],
            integrity: vec![],
        };
        labels.intern(label).unwrap()
    };
    let refused = readers(&["reader"]);
    let pending = readers(&["reader", "other"]);
    let row_labels = [labels.public(), refused, pending];
    let mut world = world(&labels);
    world.existence.insert(held, labels.public());
    let row = |index| RowKey {
        relation: held,
        ..key(&identity, index)
    };
    let reasons = [UnavailableReason::Refused, UnavailableReason::Pending];
    for (index, reason) in [None].into_iter().chain(reasons.map(Some)).enumerate() {
        let fields = compared.iter().map(|(_, id, value)| {
            let value = reason.map_or_else(|| value.clone(), Value::Reason);
            (*id, Datum::new(value, row_labels[index].clone()))
        });
        let content = Row {
            existence: labels.public(),
            fields: fields.collect(),
        };
        world.rows.insert(row(index as u64 + 1), content);
    }
    for (_, id, _) in &compared {
        world.field_labels.insert((held, *id), labels.public());
    }
    let reference = oracle_world(&world);
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let env = Environment {
        origin: Default::default(),
        delegate: None,
        world: &reference,
        clearance: viewer.clearance(),
        reader: None,
        library: &BTreeMap::new(),
        identity: &identity,
        ingress: 0,
    };
    for function in functions {
        for left in 1..=3 {
            for right in 1..=3 {
                let args = [left, right].map(|index| {
                    let row = Reference::Row(row(index));
                    Datum::new(Value::Reference(row), labels.public())
                });
                let expected = args.iter().map(oracle_value).collect();
                let actual = evaluator
                    .function(function, args.to_vec(), &mut labels, 1_000)
                    .unwrap();
                let expected =
                    interpret(&plan, function, expected, &env, &mut labels, 1_000).unwrap();
                assert_eq!(actual.fuel_used, expected.fuel_used);
                assert_eq!(
                    format!("{:?}", actual.result),
                    format!("{:?}", expected.result)
                );
                if let Err(fault) = &actual.result {
                    let [left, right] = [left, right].map(|row| &row_labels[row as usize - 1]);
                    assert_eq!(fault.label, labels.join_ids(left, right).unwrap());
                }
                let answer = actual.result.map(|equal| (*equal.value).clone()).ok();
                let answers = (left, right) == (1, 1);
                assert_eq!(answer, answers.then_some(Value::Bool(true)));
            }
        }
    }
}

// VIEW-80. A value that can still arrive leaves a gap, as one that failed does.
// The failed one ranks first, also if it comes second. A refused one ends the
// view. A gap keeps the label of its reason (VIEW-83). `joined` stores `left` in
// a variable, which counts as a function that asks if `left` is available.
#[test]
fn a_value_that_can_still_arrive_leaves_a_gap_unless_another_one_failed() {
    use UnavailableReason::{Error, Refused, Syncing};
    use commonfabric_core_exec::availability::Reason;
    let compiled = compile_pattern(
        r#"
import { type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
type Note = InstanceRef<{ title: string }>;
const joined = (left: string, right: string): string => {
  let out = left;
  for (const one of [right]) out += one;
  return out;
};
export const Reader = pattern((s: PatternState<{ left: Note; right: Note }>) => ({
  both: s.left.title + s.right.title,
  called: joined(s.left.title, s.right.title),
  mapped: new Map<string, string>([[s.left.title, s.right.title]]).get("title") ?? "",
  written: JSON.stringify({ left: s.left.title, right: s.right.title }),
}));
"#,
    );
    let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
    let plan = verify_plan(&plan).unwrap();
    let queries: Vec<_> = plan.views.values().map(|view| view.query).collect();
    assert_eq!(queries.len(), 4);
    let exports = &compiled.updated_lock.exports.active;
    let titles = ["left", "right"]
        .map(|name| InputId(exports[&format!("member:{}.{name}.title", compiled.root)]));
    let identity = SpaceIdentity::new(&[42; 32]);
    let (bindings, writers) = Default::default();
    let cases = [
        (Some(Syncing), None, Some(Syncing)),
        (None, Some(Syncing), Some(Syncing)),
        (Some(Syncing), Some(Syncing), Some(Syncing)),
        (Some(Syncing), Some(Error), Some(Error)),
        (Some(Error), Some(Syncing), Some(Error)),
        (Some(Syncing), Some(Refused), None),
    ];
    let cases = cases.map(|case| queries.iter().map(move |&query| (query, case)));
    let cases = cases.into_iter().flatten();
    for ((query, (left, right, expected)), private) in
        cases.flat_map(|case| [(case, false), (case, true)])
    {
        let mut labels = LabelDictionary::new();
        let viewer = session(&labels, "reader", 0);
        let label = Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            integrity: vec![],
        };
        let label = match private {
            true => labels.intern(label).unwrap(),
            false => labels.public(),
        };
        let mut world = World::default();
        for parameter in &plan.queries[&query].parameters {
            let ParameterSource::Input { input } = parameter.source else {
                continue;
            };
            let reason = match titles.iter().position(|title| *title == input) {
                Some(0) => left,
                Some(_) => right,
                None => continue,
            };
            let value = reason.map_or_else(|| Value::Text("title".into()), Value::Reason);
            let label = match reason {
                Some(_) => label.clone(),
                None => labels.public(),
            };
            world
                .query_parameters
                .insert((query, parameter.id), Datum::new(value, label));
        }
        let evaluator = Evaluator::new(&plan, &world, &viewer, &identity, &bindings, &writers);
        let mut counters = EvalCounters::default();
        let outcome = evaluator.available_query(query, &[], &mut labels, 10_000, &mut counters);
        let case = format!("{query:?}: {left:?} and {right:?}, private: {private}");
        match (outcome, expected) {
            (Ok(output), Some(reason)) => {
                let Value::Record(fields) = &*output.rows[0].record.value else {
                    panic!("{case}: {:?}", output.rows[0].record)
                };
                let gap = fields.values().next().unwrap();
                assert_eq!(*gap.value, Value::Reason(reason), "{case}");
                let shown =
                    commonfabric_core_exec::cfc::readable(gap, viewer.clearance(), &mut labels);
                assert_eq!(shown.unwrap(), !private, "{case}");
            }
            // A view that depends on a reason that its reader may not know is
            // refused without it.
            (Err(unavailable), expected) if private || expected.is_none() => {
                assert_eq!(unavailable.reason, Reason::Refused, "{case}");
            }
            (outcome, _) => panic!("{case}: {:?}", outcome.map(|output| output.rows.len())),
        }
    }
}

/// A row can hold a pattern that was not resolved where the row is read. A guard
/// says so. What else uses the pattern is unavailable in a view (VIEW-79), and a
/// rule fails, since a comparison would answer for the pattern (VIEW-84).
#[test]
fn only_a_guard_uses_a_pattern_that_is_not_resolved() {
    for (test, view, rule) in [
        ("isUnavailable(u.kind)", Some("1"), Some("1")),
        ("!isUnavailable(u.kind)", Some("0"), Some("0")),
        ("u.kind === u.kind", None, None),
        ("u.kind === t.kind", None, None),
    ] {
        let mut tasks = Tasks::of(&format!(
            r#"
import {{isUnavailable, pattern, type Default, type PatternRef, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ rank: number; kind: PatternRef<{{}}, {{ title: string }}> }}
export const Work = pattern((s: PatternState<{{ tasks: Default<Task[], []> }}>) => ({{
  counted: s.tasks.map((t) => s.tasks.filter((u) => {test}).length),
}}));
"#
        ));
        tasks.insert_unresolved(1, "kind");
        let query = tasks.plan.views.values().next().unwrap().query;
        let verified = verify_plan(&tasks.plan).unwrap();
        let alice = session(&tasks.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let world = &tasks.world;
        let reader = Evaluator::new(&verified, world, &alice, &identity, &bindings, &authority);
        let mut read = |reader: &Evaluator<'_>| {
            let counts = &mut EvalCounters::default();
            let output = reader.query(query, &[], &mut tasks.labels, 65536, counts)?;
            let Value::Record(fields) = &*output.rows[0].record.value else {
                panic!("{:?}", output.rows[0].record)
            };
            Ok::<_, Refusal>(shown(fields.values().next().unwrap()))
        };
        assert_eq!(read(&reader.as_view()).unwrap().as_deref(), view, "{test}");
        let rule = rule.map(|count| Some(count.to_string()));
        assert_eq!(read(&reader), rule.ok_or(Refusal::Unavailable), "{test}");
    }
}

/// Only the place of a pattern that was not resolved goes without it. The rest of a
/// list shows. The type of a `Writable` field contains `undefined` itself.
#[test]
fn a_list_shows_the_other_fields_of_a_row_whose_pattern_is_not_resolved() {
    // An earlier compiler gave the last field a type that is optional itself.
    for (ty, kind, older) in [
        ("Kind", "t.kind", false),
        ("Kind | undefined", "t.kind", false),
        ("Writable<Kind | undefined>", "t.kind.get()", false),
        ("Writable<Kind | undefined>", "t.kind.get()", true),
    ] {
        let mut tasks = Tasks::of(&format!(
            r#"
import {{isUnavailable, pattern, type Default, type PatternRef, type PatternState, type Writable}} from "@commonfabric/pattern-language";
type Kind = PatternRef<{{}}, {{ title: string }}>;
interface Task {{ rank: number; kind: {ty} }}
export const Work = pattern((s: PatternState<{{ tasks: Default<Task[], []> }}>) => ({{
  rows: s.tasks.map((t) => ({{ rank: t.rank, gone: isUnavailable({kind}), kind: {kind} }})),
}}));
"#
        ));
        if older {
            assert_eq!(
                wrapped_fields::wrap_fields(&mut tasks.plan, false, |_| true),
                1
            );
        }
        tasks.insert_unresolved(1, "kind");
        let query = tasks.plan.views.values().next().unwrap().query;
        let verified = verify_plan(&tasks.plan).unwrap();
        let alice = session(&tasks.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let world = &tasks.world;
        let reader = Evaluator::new(&verified, world, &alice, &identity, &bindings, &authority);
        let counts = &mut EvalCounters::default();
        let output = reader
            .as_view()
            .query(query, &[], &mut tasks.labels, 65536, counts)
            .unwrap_or_else(|refusal| panic!("{ty}: {refusal:?}"));
        let Value::Record(outputs) = &*output.rows[0].record.value else {
            panic!("{ty}: {:?}", output.rows[0].record)
        };
        let Value::Record(row) = &*outputs.values().next().unwrap().value else {
            panic!("{ty}: {outputs:?}")
        };
        let values: Vec<_> = row.values().map(|field| &*field.value).collect();
        let shows = matches!(
            values[..],
            [
                Value::Bool(true),
                Value::Reason(UnavailableReason::Error),
                Value::Number(_)
            ]
        );
        assert!(shows, "{ty}: {values:?}");
    }
}
