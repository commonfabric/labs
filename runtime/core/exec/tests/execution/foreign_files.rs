//! Checks which files of another space a run would store (EFFECT-56), and what
//! the use of a file tells about it.

use super::json::App;
use super::*;
use commonfabric_core_exec::runtime::{Change as Edit, Run, Staged};
use commonfabric_core_store::schema::{
    BlobRef,
    outcome::{Disposition, Reason, ReasonClass, Unsupported},
};

const HERE: [u8; 32] = [1; 32];
const ELSEWHERE: [u8; 32] = [3; 32];

const SOURCE: &str = r#"
import {handler, pattern, type BlobRef, type PatternState} from '@commonfabric/pattern-language';
type State = {file?: BlobRef};
const store = handler<{file: BlobRef}, State>(({file}, s) => { s.file = file; });
const clear = handler<{file: BlobRef}, State>(({file}, s) => { s.file = file; s.file = undefined; });
export default pattern((s: PatternState<State>) => ({file: s.file, store: store(s), clear: clear(s)}));
"#;

fn run(app: &mut App, handler: &str, space: [u8; 32]) -> Run {
    let file = BlobRef {
        space,
        hash: [2; 32],
        media_type: "image/png".into(),
        size: 1,
        upload: None,
    };
    let file = Datum::new(Value::Blob(Box::new(file)), app.labels.public());
    let (run, _) = app.send(handler, Value::Record([(0, file)].into()), "alice");
    assert!(run.result.is_ok(), "{handler}: {:?}", run.result);
    run
}

/// Returns `run` with other changes.
fn changed(run: &Run, changes: Vec<Edit>) -> Run {
    let staged = &run.changes[0];
    let changes = changes.into_iter().map(|change| Staged {
        change,
        ..staged.clone()
    });
    Run {
        changes: changes.collect(),
        ..run.clone()
    }
}

#[test]
fn a_run_stores_only_the_files_that_its_changes_leave() {
    let mut app = App::new(SOURCE);
    let stored = run(&mut app, "store", ELSEWHERE);
    let own = run(&mut app, "store", HERE);
    let cleared = run(&mut app, "clear", ELSEWHERE);
    assert_eq!(cleared.changes.len(), 2);
    let Edit::Set(key, field, file) = &stored.changes[0].change else {
        panic!("{:?}", stored.changes)
    };
    let row = Row {
        existence: app.labels.public(),
        fields: [(*field, file.clone())].into(),
    };
    let create = Edit::Create(key.clone(), row);
    let clear = cleared.changes[1].change.clone();
    let created = changed(&stored, vec![create.clone()]);
    let emptied = changed(&stored, vec![create.clone(), clear]);
    let removed = changed(&stored, vec![create, Edit::Remove(key.clone())]);
    for (name, run, expected) in [
        ("stored", &stored, 1),
        ("own", &own, 0),
        ("cleared", &cleared, 0),
        ("created", &created, 1),
        ("created and emptied", &emptied, 0),
        ("created and removed", &removed, 0),
    ] {
        let files = run.foreign_files(&HERE, app.plan()).count();
        assert_eq!(files, expected, "{name}");
    }
}

#[test]
fn only_a_reader_of_the_file_learns_why_its_event_is_refused() {
    let mut app = App::new(SOURCE);
    let own = run(&mut app, "store", HERE);
    let stored = run(&mut app, "store", ELSEWHERE);
    let Edit::Set(key, field, file) = &stored.changes[0].change else {
        panic!("{:?}", stored.changes)
    };
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut file = file.clone();
    file.label = private;
    let secret = changed(&stored, vec![Edit::Set(key.clone(), *field, file)]);
    let policy = Disposition::Refused {
        reason: Reason::new(ReasonClass::Unsupported(Unsupported::File)),
    };
    for (run, viewer, expected) in [
        (&own, "alice", None),
        (&stored, "bob", Some(policy.clone())),
        (&secret, "alice", Some(policy)),
        (&secret, "bob", Some(Disposition::Undisclosed)),
    ] {
        assert_eq!(app.refuse_foreign_files(run, &HERE, viewer), expected);
    }
}

/// Whether a run reaches its memory limit is visible, also to a reader who may
/// not know the file whose type it uses.
#[test]
fn the_memory_of_a_run_does_not_tell_how_long_the_type_of_a_file_is() {
    // These copies fill nearly all of the memory, and a text fills the rest.
    let copies = "length += list.slice().length;".repeat(127);
    let mut app = App::new(&format!(
        r#"
import {{handler, pattern, type BlobRef, type Default, type PatternState}} from '@commonfabric/pattern-language';
type State = {{length: Default<number, 0>}};
const use = handler<{{file: BlobRef; list: boolean[]; rest: number}}, State>(({{file, list, rest}}, s) => {{
  let length = 0;
  {copies}
  s.length = length + "x".repeat(rest).length + file.type.length;
}});
export default pattern((s: PatternState<State>) => ({{length: s.length, use: use(s)}}));
"#
    ));
    let mut fits = |media_type: &str, rest: u32| {
        let file = BlobRef {
            space: HERE,
            hash: [2; 32],
            media_type: media_type.into(),
            size: 1,
            upload: None,
        };
        let public = app.labels.public();
        let file = Datum::new(Value::Blob(Box::new(file)), public.clone());
        let element = Datum::new(Value::Bool(true), public.clone());
        let list = Datum::new(Value::Array(vec![element; 4096]), public.clone());
        let rest = Datum::new(Value::Number(Number::new(rest.into())), public);
        let event = Value::Record([(0, file), (1, list), (2, rest)].into());
        match app.send("use", event, "alice").0.result {
            Ok(_) => true,
            Err(failed) => {
                assert_eq!(failed.fault, RunFault::ResourceLimit);
                false
            }
        }
    };
    let longest = format!("a/{}", "b".repeat(253));
    let (mut most, mut too_much) = (0_u32, 300_000);
    while most + 1 < too_much {
        let rest = most.midpoint(too_much);
        match fits(&longest, rest) {
            true => most = rest,
            false => too_much = rest,
        }
    }
    assert!(most > 0);
    assert!(fits("a/b", most));
    assert!(!fits("a/b", too_much));
}
