//! Checks how the rows that a handler adds to a list are numbered, and what
//! their numbers reveal.

use super::{json::App, *};
use commonfabric_core_exec::runtime::{Change as Edit, Run};
use commonfabric_core_ir::identity::content_hash;
use commonfabric_core_store::schema::outcome::{Disposition, Reason, ReasonClass};
use commonfabric_core_store::schema::projection::Place;

const PUBLIC: &str = "Default<{ text: string }[], []>";
const PRIVATE: &str = r#"Confidential<Default<{ text: string }[], []>,
    readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }]>"#;

/// Runs `body`, in which `text` is private to Alice and `s.notes` has this
/// type. Returns the numbers of the new rows in the outcome for `viewer`, or
/// the outcome if it names none.
fn numbers(notes: &str, body: &str, sent: &str, viewer: &str) -> Result<Vec<u64>, Disposition> {
    let (_, _, outcome) = send(notes, body, sent, viewer);
    match outcome {
        Ok(Disposition::Committed { minted, .. }) => {
            let ids: BTreeSet<_> = minted.iter().map(|row| row.id).collect();
            assert_eq!(ids.len(), minted.len());
            let mut numbers: Vec<_> = minted.iter().map(|row| row.ordinal).collect();
            numbers.sort();
            Ok(numbers)
        }
        Ok(outcome) | Err(outcome) => Err(outcome),
    }
}

/// Runs `body` as `numbers()` does.
fn send(
    notes: &str,
    body: &str,
    sent: &str,
    viewer: &str,
) -> (App, Run, Result<Disposition, Disposition>) {
    let mut app = App::new(&format!(
        r#"
        import {{handler, pattern, type Confidential, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out: Default<string, "">; notes: {notes} }};
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            const add = (note: string) => {{ s.notes.push({{ text: note }}); }};
            {body}
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
        "#
    ));
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        ..Default::default()
    };
    let private = app.labels.intern(private).unwrap();
    let event = Datum::new(Value::Text(sent.into()), private);
    let (run, outcome) = app.outcome("load", Value::Record([(0, event)].into()), viewer);
    (app, run, outcome)
}

/// A gap in the numbers would tell that a private condition added a row. So
/// would the row itself in a public list.
#[test]
fn an_outcome_names_no_rows_after_a_private_condition() {
    let direct = r#"if (text === "yes") s.notes.push({ text: "a" }); s.notes.push({ text: "b" });"#;
    // The rows of the function come from two places.
    let called = r#"if (text === "yes") add("a"); add("b");"#;
    let split = r#"for (const part of text.split(",")) add(part); add("b");"#;
    let left = r#"for (const n of [1, 2, 3]) { if (n > text.length) break; add("a"); } add("b");"#;
    let returned = r#"add("a"); if (text === "yes") return; add("b");"#;
    for (body, sent, rows) in [
        (direct, "yes", 2),
        (direct, "no", 1),
        (called, "yes", 2),
        (called, "no", 1),
        (split, "a,b", 3),
        (left, "no", 3),
        (returned, "yes", 1),
        (returned, "no", 2),
    ] {
        let all: Vec<_> = (0..rows).collect();
        assert_eq!(
            numbers(PRIVATE, body, sent, "alice"),
            Ok(all),
            "{body} {sent}"
        );
        let refused = Disposition::Refused {
            reason: Reason::new(ReasonClass::Policy),
        };
        assert_eq!(
            numbers(PUBLIC, body, sent, "alice"),
            Err(refused),
            "{body} {sent}"
        );
        for list in [PRIVATE, PUBLIC] {
            let hidden = Err(Disposition::Undisclosed);
            assert_eq!(numbers(list, body, sent, "bob"), hidden, "{body} {sent}");
        }
    }
}

#[test]
fn every_push_to_a_list_has_its_own_number() {
    let push = |text: &str| format!(r#"s.notes.push({{ text: "{text}" }});"#);
    let [a, b, c] = ["a", "b", "c"].map(push);
    let body = format!(r#"if (s.out === "") {{ {a} {b} }} else {{ {c} }} {c} add("d");"#);
    assert_eq!(numbers(PUBLIC, &body, "yes", "bob"), Ok(vec![0, 1, 2, 3]));
}

/// Lists each instruction of a block and of the blocks in it. The way to an
/// instruction has the arm and the count of the instructions up to there, for
/// each block from the outermost.
fn steps<'a>(block: &'a Block, way: &[u32], found: &mut Vec<(Vec<u32>, &'a Operation)>) {
    for (step, count) in block.instructions.iter().zip(1..) {
        let way = [way, &[count]].concat();
        found.push((way.clone(), &step.operation));
        let mut inner = Vec::new();
        step.operation.push_blocks(&mut inner);
        for (block, arm) in inner.into_iter().zip(0..) {
            steps(block, &[way.as_slice(), &[arm]].concat(), found);
        }
    }
}

/// The place of a step in a function whose call has the place `caller`.
fn place(caller: &[u8; 32], way: &[u32]) -> [u8; 32] {
    let mut bytes = caller.to_vec();
    bytes.extend(way.iter().flat_map(|step| step.to_le_bytes()));
    content_hash(&bytes)
}

/// CLIENT-46: the server and a page must give a row the same place. Blocks and
/// calls that ended before the row leave nothing in its place.
#[test]
fn a_new_row_is_named_by_the_instructions_that_lead_to_it() {
    let body = r#"
        if (text === "") { add("none"); }
        if (text !== "") {
            if (text === "yes") {
                add("a");
                if (text.length > 1) { s.notes.push({ text: "b" }); } else { add("none"); }
                add("c");
            }
            s.notes.push({ text: "d" });
            add("e");
        }
        for (const n of [1, 2]) { if (n > 1) { add("f"); } }
        s.notes.push({ text: "g" });
        add("h");"#;
    let (app, run, outcome) = send(PRIVATE, body, "yes", "alice");
    assert!(outcome.is_ok(), "{outcome:?}");
    let plan = app.plan();
    let verified = verify_plan(plan).unwrap();
    let root = &verified.hash().0;
    let entry = plan.handlers.values().next().unwrap().function;
    let of = |function: FunctionId| {
        let mut found = Vec::new();
        let body = &plan.functions[function.0 as usize].body;
        steps(body, &[0], &mut found);
        found
    };
    let mut seen = Vec::new();
    for staged in &run.changes {
        let Edit::Create(key, row) = &staged.change else {
            continue;
        };
        let creation = run.observations.allocations[&key.id];
        let site = &staged.site;
        let mut way = vec![0];
        for block in site.block_path.chunks(2) {
            way.extend([block[0] + 1, block[1]]);
        }
        way.push(site.instruction + 1);
        let (_, step) = of(site.function)
            .into_iter()
            .find(|(found, _)| *found == way)
            .unwrap();
        assert!(matches!(step, Operation::RowCreate { site, .. } if *site == creation.site));
        let callers = if site.function == entry {
            vec![*root]
        } else {
            let calls = of(entry).into_iter().filter(|(_, step)| {
                matches!(step, Operation::Call { function, .. } if *function == site.function)
            });
            calls.map(|(way, _)| place(root, &way)).collect()
        };
        let places = callers.iter().map(|caller| Place::new(place(caller, &way)));
        let found = places
            .filter(|place| creation.place == Some(*place))
            .count();
        let Value::Text(text) = &*row.fields.values().next().unwrap().value else {
            panic!("a row without text")
        };
        // The passes of a loop share their instructions.
        let in_loop = *text == Text::from("f");
        assert_eq!(found, usize::from(!in_loop), "{text:?}");
        assert_eq!(creation.place.is_none(), in_loop);
        seen.push((text.clone(), creation.place));
    }
    let texts: Vec<_> = seen.iter().map(|(text, _)| text.clone()).collect();
    assert_eq!(
        texts,
        ["a", "b", "c", "d", "e", "f", "g", "h"].map(Text::from)
    );
    for (at, (_, place)) in seen.iter().enumerate() {
        assert!(seen[..at].iter().all(|(_, other)| other != place));
    }
}
