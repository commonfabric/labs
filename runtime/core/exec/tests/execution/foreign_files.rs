//! Checks which files of another space a run would store (EFFECT-56).

use super::json::App;
use super::*;
use commonfabric_core_exec::runtime::{Change as Edit, Run, Staged};
use commonfabric_core_store::schema::{
    BlobRef,
    outcome::{Disposition, Reason, ReasonClass},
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
    // A session's own value is never stored.
    let mut relation = app.plan().clone();
    relation.relations.get_mut(&key.relation).unwrap().scope = Scope::PerSession;
    let mut column = app.plan().clone();
    let used = FieldUse {
        relation: key.relation,
        field: *field,
    };
    column
        .interface
        .field_scopes
        .insert(used, Scope::PerSession);
    for plan in [relation, column] {
        assert_eq!(stored.foreign_files(&HERE, &plan).count(), 0);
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
        reason: Reason::new(ReasonClass::Policy),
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
