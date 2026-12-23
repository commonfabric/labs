//! What the checker accepts of `Temporal`, and what the plan holds for it.

use super::*;
use commonfabric_core_ir::plan::{IndexDef, Operation, TypeDef};

const USES: &str = include_str!("../../../workloads/tests/dates/uses.ts");

fn event(body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{decode, handler, pattern, type Default, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ title: string; due: Temporal.Instant; day?: Temporal.PlainDate }}
type State = {{ tasks: Default<Task[], []>; text: Default<string, "">; next?: Temporal.Instant; n: Default<number, 0>; is: Default<boolean, false> }};
const run = handler<{{ at: Temporal.Instant; day: Temporal.PlainDate; zoned: Temporal.ZonedDateTime; days: number }}, State>(({{ at, day, zoned, days }}, s, context) => {{
  {body}
}});
export default pattern((s: PatternState<State>) => ({{ run: run(s), count: s.tasks.length, next: s.next }}));"#
    ))
}

#[test]
fn a_pattern_uses_every_member_of_temporal() {
    let mut request = request(
        r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
import {dates, instants, localTimes, zonedTimes} from "./uses.ts";
export default pattern((s: PatternState<{ms: number; zone: string; count: number}>) => ({
  instants: instants(s.ms, s.zone, s.count), dates: dates(s.ms, s.zone, s.count),
  localTimes: localTimes(s.ms, s.zone, s.count), zonedTimes: zonedTimes(s.ms, s.zone, s.count),
}));"#,
    );
    request.modules.insert("uses.ts".into(), USES.into());
    accepted(&request);
}

#[test]
fn a_field_holds_the_plain_value_of_a_date() {
    let (_, plan) = accepted(&event(
        "s.tasks.push({ title: day.toString(), due: at, day }); s.next = zoned.toInstant();",
    ));
    let task = plan
        .relations
        .values()
        .find(|relation| relation.fields.len() == 3)
        .unwrap();
    let types: Vec<_> = task
        .fields
        .values()
        .map(|field| &plan.types[field.ty.ty.0 as usize])
        .collect();
    assert!(types.contains(&&TypeDef::Number), "{types:?}");
    assert!(!format!("{types:?}").contains("Record"), "{types:?}");
}

#[test]
fn a_sort_by_time_uses_an_index() {
    for (order, sorted) in [
        ("Temporal.Instant.compare(a.due, b.due)", true),
        ("Temporal.Instant.compare(b.due, a.due)", true),
        ("a.title.length - b.title.length", false),
    ] {
        let source = format!(
            r#"import {{pattern, type Default, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ title: string; due: Temporal.Instant }}
export default pattern((s: PatternState<{{ tasks: Default<Task[], []> }}>) => ({{
  first: s.tasks.toSorted((a, b) => {order}).slice(-5),
}}));"#
        );
        let (_, plan) = accepted(&request(&source));
        let mut indexes = plan.relations.values().flat_map(|r| r.indexes.values());
        let ordered = indexes.any(|index| matches!(index, IndexDef::Ordered { .. }));
        assert_eq!(ordered, sorted, "{order}");
    }
}

#[test]
fn only_a_sort_replaces_a_comparison_by_a_difference() {
    let (_, plan) = accepted(&event("s.n = Temporal.Instant.compare(at, at);"));
    let handler = plan.handlers.values().next().unwrap();
    let body = &plan.functions[handler.function.0 as usize].body;
    let subtracts = |step: &commonfabric_core_ir::plan::Instruction| {
        matches!(step.operation, Operation::NumberArithmetic { .. })
    };
    assert!(!body.instructions.iter().any(subtracts));
}

#[test]
fn a_value_of_temporal_is_accepted_where_the_standard_gives_the_same() {
    for body in [
        "s.text = Temporal.Instant.fromEpochMilliseconds(context.time * 1000).toString();",
        "if (s.next !== undefined) s.text = s.next.toString();",
        "s.text = (s.next ?? at).toString();",
        "s.is = at.equals(s.next ?? at);",
        "const due = decode<Temporal.Instant>(s.text); if (due.status === \"fulfilled\") s.next = due.value; else s.text = due.reason;",
        "const read = decode<Temporal.ZonedDateTime>(s.text); s.n = read.status === \"fulfilled\" ? read.value.hour : -1;",
        "s.n = s.tasks.filter((task) => Temporal.Instant.compare(task.due, at) < 0).length;",
        "s.n = [day, day.add({ days: 1 })].toSorted((a, b) => Temporal.PlainDate.compare(b, a)).length;",
        "s.is = [day].some((other) => other.equals(day));",
        "s.text = new Temporal.PlainDate(2026, 12, days).toString();",
        "s.n = day.year === 2020 ? day.year : day.month;",
        "for (const task of s.tasks) if (task.day !== undefined) s.n += task.day.until(day).days;",
        "const by = { hours: days }; s.next = at.subtract(by);",
        "const by = days > 1 ? { days: 1 } : { days: 2 }; s.next = zoned.add(by).toInstant();",
        "const by: { days: number; hours?: number } = { days }; s.next = zoned.add(by).toInstant();",
        "const Temporal = { year: 2026 }; s.n = Temporal.year;",
    ] {
        accepted(&event(body));
    }
}

#[test]
fn a_use_that_would_differ_from_the_standard_is_refused() {
    let mut wrong = Vec::new();
    for (body, message) in [
        (
            "s.is = at < at;",
            "`<` cannot use two values of Temporal.Instant. Use `Temporal.Instant.compare`",
        ),
        ("s.is = at === at;", "Use `equals`"),
        ("s.is = day !== day;", "Use `equals`"),
        (
            "s.is = zoned === zoned;",
            "Use `Temporal.ZonedDateTime.compare`",
        ),
        ("s.n = at - at;", "Subtract their `epochMilliseconds`"),
        ("s.n = day - day;", "Use `until` or `since`"),
        (
            "if (s.next) s.n = 1;",
            "Compare one that can be absent with `undefined`",
        ),
        ("s.n = s.next ? 1 : 0;", "is always true"),
        ("s.is = !s.next;", "is always true"),
        ("s.is = Boolean(at);", "is always true"),
        ("while (s.next) s.n = 1;", "is always true"),
        ("s.next = s.next || at;", "is always true"),
        ("s.is = [day].includes(day);", "Use `some` with `equals`"),
        ("s.n = [day].indexOf(day);", "Use `some` with `equals`"),
        (
            "s.text = [day].join();",
            "Use `map` with `toString()` first",
        ),
        (
            "s.text = [[day]].join();",
            "Use `map` with `toString()` first",
        ),
        (
            "s.n = [day].toSorted().length;",
            "Use `toSorted((a, b) => Temporal.PlainDate.compare(a, b))`",
        ),
        ("s.text = `${day}`;", "`toString()`"),
        ("s.text = JSON.stringify(day);", "`toString()`"),
        ("s.text = JSON.stringify({ day });", "plain data"),
        ("s.text = String(day);", "invalid scalar conversion"),
        ("s.n = at + 1;", "invalid operands"),
        ("s.n = at;", "Instant is not assignable to Number"),
        ("s.next = days;", "Number is not assignable to Optional"),
        ("s.next = day;", "PlainDate is not assignable to Optional"),
        ("s.n = new Map<Temporal.Instant, number>().size;", "key"),
        (
            "s.n = zoned.instant;",
            "Temporal.ZonedDateTime has no `instant`",
        ),
        ("s.text = day.toLocaleString();", "Put the text together"),
        (
            "s.next = Temporal.Now.instant();",
            "Temporal has no `Now` in a pattern",
        ),
        (
            "s.next = Temporal.Instant.from({});",
            "Record is not assignable to String",
        ),
        ("s.next = at.add({ days: 1 });", "unexpected field days"),
        ("s.next = at.add();", "wrong number of arguments"),
        ("s.next = at.add({});", "This duration is empty"),
        (
            "const by = { hours: 1, days: 1 }; s.next = at.add(by);",
            "`days` has no effect here",
        ),
        (
            "const by: { is: \"a\"; hours: number } | { is: \"b\" } = days > 1 ? { is: \"a\", hours: 1 } : { is: \"b\" }; s.next = at.add(by);",
            "Write one duration, not a choice",
        ),
        ("s.n = day.until(day, 1).days;", "wrong number of arguments"),
        (
            "const x: Temporal.Duration = { days: 1 }; s.n = x.days;",
            "Write a duration as a record",
        ),
        (
            "const page: { items: unknown[] } = JSON.parse(s.text); for (const item of page.items) decode<{ at: Temporal.Instant }>(item);",
            "decode reads booleans, numbers, strings",
        ),
    ] {
        match parity(&event(body)) {
            CompileResponse::Rejected(errors)
                if errors[0].message.contains(message) && errors[0].line == 5 => {}
            CompileResponse::Rejected(errors) => wrong.push(format!("{body}: {:?}", errors[0])),
            _ => wrong.push(format!("accepted {body}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_view_shows_the_text_of_a_date_and_not_its_number() {
    let view = |child: &str| {
        request(&format!(
            r#"import {{handler, pattern, UI, type Default, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ title: string; due: Temporal.Instant }}
type State = {{ tasks: Default<Task[], []>; day?: Temporal.PlainDate; days: Temporal.PlainDate[] }};
const clear = handler<void, State>((_, s) => {{ s.day = undefined; }});
export default pattern((s: PatternState<State>) => ({{
  clear: clear(s),
  [UI]: <p>{{{child}}}</p>,
}}));"#
        ))
    };
    for shown in [
        "s.day === undefined ? \"\" : s.day.toString()",
        "s.tasks.map((task) => <i>{task.due.toString()}</i>)",
        "s.days.map((day) => day.toString())",
    ] {
        accepted(&view(shown));
    }
    let CompileResponse::Rejected(errors) = parity(&view(
        "<button onClick={s.day ? clear(s) : undefined}>Clear</button>",
    )) else {
        panic!("accepted a date as a condition");
    };
    assert!(errors[0].message.contains("is always true"), "{errors:?}");
    for refused in [
        "s.day",
        "s.days",
        "s.tasks.map((task) => task.due)",
        "s.tasks.map((task) => <i>{task.due}</i>)",
    ] {
        let CompileResponse::Rejected(errors) = parity(&view(refused)) else {
            panic!("accepted {refused}");
        };
        let message = &errors[0].message;
        assert!(
            message.contains("with `toString()`"),
            "{refused}: {message}"
        );
    }
}

#[test]
fn a_date_can_be_presence() {
    accepted(&request(
        r#"import {handler, pattern, type Default, type PatternState, type Presence} from "@commonfabric/pattern-language";
type State = { reads: Presence<Temporal.PlainDate>; at: Presence<Temporal.ZonedDateTime>; n: Default<number, 0> };
const look = handler<{ day: Temporal.PlainDate }, State>(({ day }, s) => { s.reads = day; });
export default pattern((s: PatternState<State>) => ({ look: look(s), n: s.n }));"#,
    ));
}

/// The functions that read a text are large, and an importer reads several.
#[test]
fn every_use_of_a_date_function_calls_the_same_function() {
    let functions = |uses: usize| {
        let read = "s.n += decode<Temporal.Instant>(s.text).status.length;";
        let (_, plan) = accepted(&event(&read.repeat(uses)));
        plan.functions.len()
    };
    assert_eq!(functions(1), functions(40));
}
