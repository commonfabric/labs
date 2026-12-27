//! T-FOLLOW-5/6/13. Observe durable pages across a process kill without
//! putting a fault injection switch in the shipping server.
#![cfg(not(target_arch = "wasm32"))]

#[path = "support/release_cli.rs"]
mod release_cli;
use commonfabric_core_exec::upgrade::COMPARISON;
use commonfabric_core_identity::releases::SignedStatement;
use commonfabric_core_store::{binding::Store, space::follow::Refusal};
use release_cli::{Server, database, did, setup};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::process::Stdio;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn count(db: &Connection, name: &str) -> usize {
    db.query_row(&format!("SELECT count(*) FROM {name}"), [], |r| r.get(0))
        .unwrap()
}

// Only the fixture is bulk-loaded. Clone the server's inline row, retaining
// its owner and label classes. Every client event uses the signed listener.
fn populate(path: &Path, lineage: &str, rows: usize) -> String {
    let db = Connection::open(path).unwrap();
    let mut stmt = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name GLOB ?")
        .unwrap();
    let table = stmt
        .query_map([format!("r_{lineage}_*")], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .find(|name| count(&db, name) == 1)
        .expect("Missing seeded relation");
    let columns: String = db
        .query_row(
            "SELECT group_concat(name) FROM pragma_table_info(?) WHERE name!='id'",
            [&table],
            |r| r.get(0),
        )
        .unwrap();
    db.execute_batch(&format!(
        "WITH RECURSIVE n(i) AS (VALUES(2) UNION ALL SELECT i+1 FROM n WHERE i<{rows})
       INSERT INTO {table} SELECT randomblob(32),{columns} FROM (SELECT * FROM {table} LIMIT 1), n"
    ))
    .unwrap();
    assert_eq!(count(&db, &table), rows);
    table
}

fn copying(db: &Connection, table: &str, old: Option<&str>) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let sql = "SELECT name FROM sqlite_schema
                 WHERE type='table' AND name GLOB ? AND name NOT GLOB '*_dirty'";
        let mut stmt = db.prepare(sql).unwrap();
        for entry in stmt
            .query_map([format!("{table}_g*")], |r| r.get::<_, String>(0))
            .unwrap()
        {
            let name = entry.unwrap();
            if Some(name.as_str()) != old && count(db, &name) > 0 {
                return name;
            }
        }
        assert!(Instant::now() < deadline, "No migration page committed");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until the server closes a space, whose lock it holds until then.
fn parks(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while let Err(error) = Store::open(path) {
        assert!(Instant::now() < deadline, "{error}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const CODE: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));"#;

/// Publishes a list, and returns its source space, a space that follows it,
/// and the reply that saved it.
fn follower(s: &Server, root: &Path, code: &str, audience: &str) -> (String, String, Value) {
    let create = || {
        s.call(1, &["create"])["address"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let source = create();
    let space = create();
    fs::write(root.join("main.tsx"), code).unwrap();
    let first = s.call(1, &["save", &source, "main.tsx", "--first"]);
    let lineage = first["lineage"].as_str().unwrap();
    fs::write(root.join("lock"), first["lock"].as_str().unwrap()).unwrap();
    s.call(1, &["publish", &source, lineage, "--audience", audience]);
    follow(s, 1, &source, &space, lineage);
    (source, space, first)
}

fn follow(s: &Server, owner: u8, source: &str, space: &str, lineage: &str) {
    s.call(
        owner,
        &[
            "follow",
            space,
            lineage,
            "--source",
            source,
            "--publisher",
            &did(1),
            "--mode",
            "auto",
            "--hold-ms",
            "0",
        ],
    );
}

/// Appends one row to the list, and returns the arguments of that call.
fn append(s: &Server, app: &str) -> String {
    let description = s.call(1, &["describe", app]);
    let event = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap()["event"]["record"][0]["name"]
        .as_str()
        .unwrap();
    let args = json!({event:"item"}).to_string();
    s.call(1, &["call", &format!("{app}/add"), &args]);
    args
}

/// Adds a field to every row in the next release of the list.
fn release(s: &Server, root: &Path, source: &str, lineage: &str, number: u32) -> Value {
    let fields: String = (1..number)
        .map(|n| format!(";extra{n}:Default<number,{n}>"))
        .collect();
    let code = CODE.replace("{title:string}[]", &format!("{{title:string{fields}}}[]"));
    release_code(s, root, source, lineage, number, &code)
}

/// Saves `code` and publishes it as release `number`.
fn release_code(
    s: &Server,
    root: &Path,
    source: &str,
    lineage: &str,
    number: u32,
    code: &str,
) -> Value {
    fs::write(root.join("main.tsx"), code).unwrap();
    let revision = (number - 1).to_string();
    let saved = s.call(
        1,
        &[
            "save",
            source,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            &revision,
        ],
    );
    s.call(1, &["publish", source, lineage, "--base", &revision]);
    let lock = saved["lock"].as_str().unwrap();
    fs::write(root.join("lock"), lock).unwrap();
    saved
}

/// A list with the text of a person's private field in each row. The text brings
/// the label of that person. The rule of the list alone keeps nobody out,
/// because in a read `CurrentPrincipal` is the reader.
const PRIVATE: &str = r#"import {handler,pattern,type Confidential,type CurrentPrincipal,type Default,type PatternState,type PerSpace,type PerUser} from '@commonfabric/pattern-language';
type Private<T> = Confidential<T,readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:CurrentPrincipal}]>;
interface Note {title:string}
type State = {draft:PerUser<Private<Default<string,''>>>; items:PerSpace<Private<Default<Note[],[]>>>};
const write = handler<{title:string},Pick<State,'draft'>>(({title},s)=>{s.draft=title;});
const append = handler<void,State>((_,s)=>{s.items.push({title:s.draft});});
export const List = pattern((s:PatternState<State>)=>({
    write:write(s),
    add:append(s),
    titles:s.items.map(i=>({title:i.title}))
}));"#;

/// A release copies the rows of a list for a new field and a new index. No
/// person takes part in that, so `CurrentPrincipal` names nobody, and each row
/// keeps the readers that it has.
#[test]
fn a_release_keeps_a_private_list_private() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let s = Server::start(root, &cli);
    let (source, space, first) = follower(&s, root, PRIVATE, "everyone");
    let lineage = first["lineage"].as_str().unwrap();
    s.wake(&source, lineage, &json!({"current":1}));
    s.call(1, &["grant", &space, &did(2), "writer", "--confirm-stdin"]);
    let app = s.call(1, &["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let title = json!({"title":"first"}).to_string();
    s.call(1, &["call", &format!("{app}/write"), &title]);
    s.call(1, &["call", &format!("{app}/add"), "{}"]);
    let private = |s: &Server, app: &str| {
        for (person, reads) in [(1, true), (2, false)] {
            s.call(person, &["describe", app]);
            let titles = format!("{app}/titles");
            let output = s
                .command(person, &["read", &titles, "--named"])
                .output()
                .unwrap();
            let read: Value = serde_json::from_slice(&output.stdout).unwrap();
            if reads {
                assert!(output.status.success(), "{read}");
                assert_eq!(read["status"], "first", "{read}");
                let edits = read["edits"].as_array().unwrap();
                let update = edits.iter().find(|edit| edit["op"] == "update").unwrap();
                assert_eq!(update["fields"]["titles"]["title"], "first", "{read}");
            } else {
                assert!(!output.status.success(), "{read}");
                assert_eq!(read["status"], "refused", "{read}");
                assert_eq!(read["class"], "not-found", "{read}");
                assert!(read.get("edits").is_none(), "{read}");
            }
        }
    };
    private(&s, &app);

    // Each release uses its predecessor as its base.
    let field = PRIVATE.replace(
        "{title:string}\n",
        "{title:string; done:Default<boolean,false>}\n",
    );
    assert_ne!(field, PRIVATE);
    release_code(&s, root, &source, lineage, 2, &field);
    s.wake(&source, lineage, &json!({"current":1}));
    private(&s, &app);
    let index = field.replace("s.items.map", "s.items.filter(i=>i.title === 'first').map");
    assert_ne!(index, field);
    let last = release_code(&s, root, &source, lineage, 3, &index);
    s.wake(&source, lineage, &json!({"current":1}));
    assert_eq!(
        s.call(1, &["describe", &app])["plan_hash"],
        last["plan_hash"]
    );
    private(&s, &app);
    drop(s);
    let s = Server::start(root, &cli);
    private(&s, &s.address(&app));
}

/// FOLLOW-24. The release is one that this server accepts, as if an earlier
/// server had refused it.
#[test]
fn a_follow_tries_a_release_again_that_an_earlier_comparison_refused() {
    check_refusals(&[(COMPARISON, "refused"), (COMPARISON - 1, "current")]);
}

#[test]
fn a_follow_retries_a_release_refused_by_comparison_two() {
    check_refusals(&[(2, "current")]);
}

fn check_refusals(cases: &[(u32, &str)]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let s = Server::start(root, &cli);
    let (source, space, first) = follower(&s, root, CODE, "everyone");
    let lineage = first["lineage"].as_str().unwrap();
    s.wake(&source, lineage, &json!({"current":1}));
    drop(s);

    // Publish with the follower closed so it cannot take the release before
    // the fixture records the refusal.
    let s = Server::start(root, &cli);
    release(&s, root, &s.address(&source), lineage, 2);
    drop(s);

    let catalog = Store::open(database(root, &source)).unwrap();
    let key = first["lineage"].as_str().map(hex::decode).unwrap().unwrap();
    let statements = catalog
        .list_release_statements(key.try_into().unwrap())
        .unwrap();
    let release = SignedStatement::decode_stored(&statements.last().unwrap().bytes).unwrap();
    let release = release.digest().unwrap();
    catalog.park().unwrap();
    for &(comparison, state) in cases {
        let mut db = Store::open(database(root, &space)).unwrap();
        let follow = db.list_follows().unwrap()[0];
        assert_eq!(follow.installed_number, 1);
        let id = follow.follow_id;
        let refusal = Refusal {
            reason: "guard".into(),
            changes: None,
            difference: None,
        };
        db.refuse_release(id, release, comparison, refusal).unwrap();
        db.park().unwrap();
        // The second start finds what the first one kept.
        for _ in 0..2 {
            let s = Server::start(root, &cli);
            s.wake(&s.address(&source), lineage, &json!({state:1}));
        }
    }
}

/// FOLLOW-17 with an idle limit that parks a space at the first turn between
/// two pages of a migration, and after every command.
#[test]
fn t_follow_5_idle_limit_does_not_interrupt_upgrades() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let parking = json!({"idle_ms":0,"sweep_ms":1}).to_string();
    fs::write(root.join("spaces/parking.json"), parking).unwrap();
    let s = Server::start(root, &cli);
    let (source, space, first) = follower(&s, root, CODE, "everyone");
    let lineage = first["lineage"].as_str().unwrap();
    let current = json!({"current":1});
    s.wake(&source, lineage, &current);
    let app = s.call(1, &["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    append(&s, &app);
    drop(s);
    let path = database(root, &space);
    populate(&path, lineage, 2_000);

    let s = Server::start(root, &cli);
    let source = s.address(&source);
    // Each release installs from the one before, so the upgrades need two
    // events and two migrations.
    release(&s, root, &source, lineage, 2);
    let last = release(&s, root, &source, lineage, 3);
    s.wake(&source, lineage, &current);
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "upgrade_records"), 3);
    assert_eq!(count(&db, "release_spares"), 0);
    let app = s.address(&app);
    assert_eq!(
        s.call(1, &["describe", &app])["plan_hash"],
        last["plan_hash"]
    );
    drop(db);
    parks(&path);
}

/// A source that cannot be read leaves nothing to continue, so the space
/// parks and the operator learns the state.
#[test]
fn t_follow_12_unavailable_source_does_not_keep_a_space_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let parking = json!({"idle_ms":0,"sweep_ms":1}).to_string();
    fs::write(root.join("spaces/parking.json"), parking).unwrap();
    let s = Server::start(root, &cli);
    let (source, space, first) = follower(&s, root, CODE, "members");
    let lineage = first["lineage"].as_str().unwrap();
    s.wake(&source, lineage, &json!({"current":1}));
    // Another owner follows as a member of the source, and then leaves it.
    s.call(1, &["grant", &space, &did(2), "owner", "--confirm-stdin"]);
    s.call(1, &["grant", &source, &did(2), "reader", "--confirm-stdin"]);
    follow(&s, 2, &source, &space, lineage);
    s.wake(&source, lineage, &json!({"current":1}));
    s.call(1, &["revoke", &source, &did(2), "--confirm-stdin"]);
    s.wake(&source, lineage, &json!({"unavailable":1}));
    parks(&database(root, &space));
}

#[test]
fn t_follow_5_6_13_large_release_interleaves_writers_and_resumes_after_kill() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let s = Server::start(root, &cli);
    let (source, space, first) = follower(&s, root, CODE, "everyone");
    let path = database(root, &space);
    let lineage = first["lineage"].as_str().unwrap();
    s.wake(&source, lineage, &json!({"current":1}));
    let apps: Vec<_> = (0..3)
        .map(|_| {
            s.call(1, &["instantiate", &space, lineage])["instance"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let args = append(&s, &apps[0]);
    for n in 2..=11 {
        s.call(1, &["grant", &space, &did(n), "writer", "--confirm-stdin"]);
    }
    drop(s);
    let table = populate(&path, lineage, 100_000);
    let s = Server::start(root, &cli);
    let source = s.address(&source);
    let updated = CODE.replace(
        "{title:string}[]",
        "{title:string;priority:Default<number,1>}[]",
    );
    fs::write(root.join("main.tsx"), updated).unwrap();
    let second = s.call(
        1,
        &[
            "save",
            &source,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            "1",
        ],
    );
    for _ in 0..4 {
        s.call(1, &["publish", &source, lineage, "--base", "1"]);
    }
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "upgrade_records"), 1);
    let mut wake = s
        .command(1, &["wake-followers", &source, lineage])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let interrupted = copying(&db, &table, None);
    assert_eq!(
        s.call(2, &["describe", &s.address(&apps[1])])["plan_hash"],
        first["plan_hash"]
    );
    assert!((1..100000).contains(&count(&db, &interrupted)));
    drop(s);
    let _ = wake.wait();
    drop(db);
    let s = Server::start(root, &cli);
    let source = s.address(&source);
    let wake = s
        .command(1, &["wake-followers", &source, lineage])
        .spawn()
        .unwrap();
    let db = Connection::open(&path).unwrap();
    let active = copying(&db, &table, Some(&interrupted));
    let add = format!("{}/add", s.address(&apps[1]));
    std::thread::scope(|scope| {
        for n in 2..=11 {
            let (s, add, args) = (&s, &add, &args);
            scope.spawn(move || s.call(n, &["call", add, args]));
        }
    });
    assert!(count(&db, &active) < 100_000);
    assert_eq!(count(&db, "upgrade_records"), 1);
    let _ = wake.wait_with_output().unwrap();
    // A slow machine needs more time than one command waits. The row count
    // below shows that the copy went on from where the last command left it.
    let deadline = Instant::now() + Duration::from_secs(1_800);
    let out = loop {
        let out = s
            .command(1, &["wake-followers", &source, lineage])
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        if reply["states"] != json!({"unfinished":1}) || Instant::now() > deadline {
            break out;
        }
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(count(&db, "upgrade_records"), 2);
    assert_eq!(count(&db, &active), 100_010);
    assert_eq!(count(&db, "release_spares"), 0);
    let sql = format!("SELECT count(*) FROM {active} GROUP BY owner ORDER BY count(*)");
    let sizes = db
        .prepare(&sql)
        .unwrap()
        .query_map([], |row| row.get::<_, usize>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(sizes, [10, 100_000]);
    for app in &apps {
        assert_eq!(
            s.call(1, &["describe", &s.address(app)])["plan_hash"],
            second["plan_hash"]
        );
    }
}
