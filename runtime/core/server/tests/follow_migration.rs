//! T-FOLLOW-5/6/13. Observe durable pages across a process kill without
//! putting a fault injection switch in the shipping server.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn did(n: u8) -> String {
    SigningKey::from_seed(&[n; 32]).did().to_string()
}

struct Server<'a> {
    child: Child,
    origin: String,
    root: &'a Path,
    cli: &'a Path,
}

impl Drop for Server<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl<'a> Server<'a> {
    fn start(root: &'a Path, cli: &'a Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .args(["--compile-mode", "in-process"])
            .arg(root.join("config.json"))
            .env_remove("CF_ROW_AUTHORITY")
            .env("TOKIO_WORKER_THREADS", "2")
            .env("CF_ROW_SIGNING_SEED_FILE", root.join("seed"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("{line}"));
        std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::stderr()));
        Self {
            child,
            origin: format!("ws://{addr}"),
            root,
            cli,
        }
    }
    fn address(&self, path: &str) -> String {
        format!(
            "cf://{}/{}",
            &self.origin[5..],
            path.splitn(4, '/').nth(3).unwrap()
        )
    }
    fn command(&self, n: u8, args: &[&str]) -> Command {
        let mut cmd = Command::new(self.cli);
        cmd.current_dir(self.root)
            .env_remove("CF_ROW_KEY_FILE")
            .env("CF_ROW_SEED", hex::encode([n; 32]))
            .env("CF_ROW_SERVER", &self.origin)
            .env("CF_ROW_DEPLOYMENT", did(9))
            .env("CF_ROW_JOURNAL", self.root.join(format!("journal-{n}")))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        cmd
    }
    fn call(&self, n: u8, args: &[&str]) -> Value {
        let mut child = self
            .command(n, args)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if args.contains(&"--confirm-stdin") {
            child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{args:?} {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

fn database(root: &Path, space: &str) -> PathBuf {
    let hash = hex::encode(
        space
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<MlDsa65Did>()
            .unwrap()
            .digest(),
    );
    root.join("spaces/data")
        .join(&hash[..2])
        .join(&hash[2..4])
        .join(hash)
        .join("space.sqlite")
}

fn count(db: &Connection, name: &str) -> usize {
    db.query_row(&format!("SELECT count(*) FROM {name}"), [], |r| r.get(0))
        .unwrap()
}

// Only the fixture is bulk-loaded. Clone the server's inline row, retaining
// its owner and label classes. Every client event uses the signed listener.
fn populate(path: &Path, lineage: &str) -> String {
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
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<99999)
       INSERT INTO {table} SELECT randomblob(32),{columns} FROM (SELECT * FROM {table} LIMIT 1), n"
    ))
    .unwrap();
    assert_eq!(count(&db, &table), 100_000);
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

#[test]
fn t_follow_5_6_13_large_release_interleaves_writers_and_resumes_after_kill() {
    let bin = Path::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
        .parent()
        .unwrap();
    let mut build = Command::new(env!("CARGO"));
    build.args(["build", "--locked", "-p", "commonfabric-core-cf-row"]);
    if bin.ends_with("release") {
        build.arg("--release");
    }
    assert!(build.status().unwrap().success());
    let cli = bin.join("cf-row");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("public")).unwrap();
    fs::create_dir(root.join("spaces")).unwrap();
    fs::write(root.join("seed"), [9; 32]).unwrap();
    fs::write(
        root.join("spaces/follow.json"),
        json!({"operators":[did(1)]}).to_string(),
    )
    .unwrap();
    let creation = json!({
        "creators":{did(1):4},"sender_role":true,
        "invitation_lifetime_ms":120000,"invitation_by_secret":true
    });
    let config = json!({
        "listen":"127.0.0.1:0","static_dir":root.join("public"),
        "data_dir":root,"server":did(9)
    });
    fs::write(root.join("creation.json"), creation.to_string()).unwrap();
    fs::write(root.join("config.json"), config.to_string()).unwrap();
    let s = Server::start(root, &cli);
    let create = || {
        s.call(1, &["create"])["address"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let source = create();
    let space = create();
    let path = database(root, &space);
    let code = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));"#;
    fs::write(root.join("main.tsx"), code).unwrap();
    let first = s.call(1, &["save", &source, "main.tsx", "--first"]);
    let lineage = first["lineage"].as_str().unwrap();
    fs::write(root.join("lock"), first["lock"].as_str().unwrap()).unwrap();
    s.call(1, &["publish", &source, lineage, "--audience", "everyone"]);
    s.call(
        1,
        &[
            "follow",
            &space,
            lineage,
            "--source",
            &source,
            "--publisher",
            &did(1),
            "--mode",
            "auto",
            "--hold-ms",
            "0",
        ],
    );
    s.call(1, &["wake-followers", &source, lineage]);
    let apps: Vec<_> = (0..3)
        .map(|_| {
            s.call(1, &["instantiate", &space, lineage])["instance"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let description = s.call(1, &["describe", &apps[0]]);
    let event = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap()["event"]["record"][0]["name"]
        .as_str()
        .unwrap();
    let args = json!({event:"item"}).to_string();
    s.call(1, &["call", &format!("{}/add", apps[0]), &args]);
    for n in 2..=11 {
        s.call(1, &["grant", &space, &did(n), "writer", "--confirm-stdin"]);
    }
    drop(s);
    let table = populate(&path, lineage);
    let s = Server::start(root, &cli);
    let source = s.address(&source);
    let updated = code.replace(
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
    let out = wake.wait_with_output().unwrap();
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
