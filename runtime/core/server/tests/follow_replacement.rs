//! T-FOLLOW-15. A deprecation's replacement map installs the replacement's
//! lineage beside the deprecated one (FOLLOW-56 to FOLLOW-58), and a restore
//! from before the installation installs it again (FOLLOW-46).
#![cfg(not(target_arch = "wasm32"))]

#[path = "support/release_cli.rs"]
mod release_cli;
use commonfabric_core_exec::space_instance::SpaceInstance;
use commonfabric_core_identity::{
    SigningKey,
    releases::{Action, SignedStatement, Statement},
};
use commonfabric_core_server::directory::Directory;
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use release_cli::{Server, database, did, setup};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const LIST: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));
"#;

// The replacement declares a verb, `mark`, that no pair of a map names.
const SUCCESSOR: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
const mark = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),mark:mark(s),count:s.items.length}));
"#;

/// Creates a space for principal `n` and returns its address.
fn create(s: &Server<'_>, n: u8) -> String {
    s.call(n, &["create"])["address"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Saves `file` as the first pattern of a new space of principal `n` and
/// publishes its lineage to everyone.
fn publication(s: &Server<'_>, n: u8, file: &str) -> (String, Value) {
    let space = create(s, n);
    let saved = s.call(n, &["save", &space, file, "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    s.call(n, &["publish", &space, lineage, "--audience", "everyone"]);
    (space, saved)
}

/// Follows principal 1's publication of `lineage` in `space`, as principal 1
/// and with no hold.
fn follow(s: &Server<'_>, space: &str, source: &str, lineage: &str, mode: &str) {
    let publisher = did(1);
    let args = ["follow", space, lineage, "--source", source, "--publisher"];
    s.call(
        1,
        &[&args[..], &[&publisher, "--mode", mode, "--hold-ms", "0"]].concat(),
    );
}

/// Signs a deprecation of `lineage` that points to the lineage `to.1` of
/// the space `to.0`, with `map` if there is one.
fn deprecate(s: &Server<'_>, source: &str, lineage: &str, to: (&str, &str), map: Option<Value>) {
    let args = ["deprecate", source, lineage, "--note", "moved"];
    let pointer = ["--replacement-source", to.0, "--replacement-lineage", to.1];
    let map = map.map(|m| m.to_string());
    let map = map.iter().flat_map(|m| ["--replacement-map", m.as_str()]);
    s.call(1, &[&args[..], &pointer, &map.collect::<Vec<_>>()].concat());
}

/// Returns the fields of each row a read returned.
fn rows(read: &Value) -> Vec<Map<String, Value>> {
    read["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["op"] == "update")
        .map(|e| e["fields"].as_object().unwrap().clone())
        .collect()
}

/// Returns each lineage the space holds, with the plan it runs.
fn lineages(s: &Server<'_>, space: &str) -> BTreeMap<String, Value> {
    rows(&s.call(1, &["read", &format!("{space}/~space/lineages")]))
        .into_iter()
        .map(|r| (r["1"].as_str().unwrap().into(), r["2"].clone()))
        .collect()
}

/// Returns the addresses of the instances the space holds.
fn instances(s: &Server<'_>, space: &str) -> Value {
    s.call(1, &["read", &format!("{space}/~space/instances")])["rows"].clone()
}

/// Returns the follows of one lineage, active or ended. Field 4 is the
/// lineage.
fn follows(s: &Server<'_>, space: &str, lineage: &str) -> Vec<Map<String, Value>> {
    rows(&s.call(1, &["follows", space]))
        .into_iter()
        .filter(|r| r["4"] == lineage)
        .collect()
}

/// Returns the one item of `items`, and panics unless there is exactly one.
fn only<T: std::fmt::Debug>(items: Vec<T>) -> T {
    let [item] = items.try_into().unwrap();
    item
}

/// Reads the `count` output of an instance.
fn count(s: &Server<'_>, instance: &str) -> Value {
    let read = s.call(1, &["read", &format!("{instance}/count")]);
    only(rows(&read)).values().next().unwrap().clone()
}

/// Returns the hash of the plan an instance runs.
fn plan(s: &Server<'_>, instance: &str) -> Value {
    s.call(1, &["describe", instance])["plan_hash"].clone()
}

/// Returns the export ID the lock of a save assigned to the verb `name`.
fn verb(saved: &Value, name: &str) -> u64 {
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let ids = lock["exports"]["active"].as_object().unwrap();
    let suffix = format!(".{name}");
    let named = ids
        .iter()
        .filter(|(k, _)| k.starts_with("verb:") && k.ends_with(&suffix));
    only(named.collect()).1.as_u64().unwrap()
}

/// Calls a verb as principal `n`, with the argument name the compiler
/// assigned, and returns whether the call committed.
fn call(s: &Server<'_>, n: u8, instance: &str, verb: &str, extra: &[&str]) -> bool {
    let description = s.call(1, &["describe", instance]);
    let export = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == verb)
        .unwrap();
    let name = export["event"]["record"][0]["name"].as_str().unwrap();
    let path = format!("{instance}/{verb}");
    let arguments = json!({name: "item"}).to_string();
    let args = [&["call", &path, &arguments][..], extra].concat();
    s.command(n, &args).output().unwrap().status.success()
}

/// Decodes the deprecation a follow shows to owners (field 20).
fn deprecation(follow: &Map<String, Value>) -> SignedStatement {
    let bytes = hex::decode(follow["20"].as_str().unwrap()).unwrap();
    SignedStatement::decode_stored(&bytes).unwrap()
}

/// Applies the deprecation with `digest` as principal 1, an owner, and
/// returns whether the apply committed.
fn apply(s: &Server<'_>, space: &str, lineage: &str, digest: &str) -> bool {
    let args = ["apply", space, lineage, "--deprecation", digest];
    s.command(1, &args).output().unwrap().status.success()
}

/// Returns the digest an owner names to apply the deprecation a follow shows.
fn digest(follow: &Map<String, Value>) -> String {
    hex::encode(deprecation(follow).digest().unwrap())
}

/// Returns the digest of principal `n`'s DID, as a view shows it.
fn principal(n: u8) -> String {
    hex::encode(SigningKey::from_seed(&[n; 32]).did().digest())
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Writes both patterns, and lets principals 1 and 2 create `spaces`
/// spaces each.
fn prepare(root: &Path, spaces: u32) {
    let creation = root.join("creation.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&creation).unwrap()).unwrap();
    for n in [1, 2] {
        config["creators"][did(n)] = spaces.into();
    }
    fs::write(creation, config.to_string()).unwrap();
    fs::write(root.join("list.tsx"), LIST).unwrap();
    fs::write(root.join("successor.tsx"), SUCCESSOR).unwrap();
}

/// The followed publisher's map installs under `auto` at once and under
/// `review` at the owner's `apply`. The deprecated lineage keeps its
/// instance, its rows and its releases, and a scope naming its verb admits
/// the paired verb alone.
#[test]
fn a_map_the_followed_publisher_signed_installs_the_replacement_beside_the_deprecated_lineage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    prepare(root, 5);
    let s = Server::start(root, &cli);
    let (source, first) = publication(&s, 1, "list.tsx");
    let lineage = first["lineage"].as_str().unwrap();
    let (next, other) = publication(&s, 1, "successor.tsx");
    let replacement = other["lineage"].as_str().unwrap();
    let auto = create(&s, 1);
    follow(&s, &auto, &source, lineage, "auto");
    let review = create(&s, 1);
    follow(&s, &review, &source, lineage, "review");
    s.call(1, &["wake-followers", &source, lineage]);
    s.call(1, &["apply", &review, lineage, "1"]);
    let deprecated = BTreeMap::from([(lineage.to_owned(), first["plan_hash"].clone())]);
    assert_eq!(lineages(&s, &auto), deprecated);
    assert_eq!(lineages(&s, &review), deprecated);
    let app = s.call(1, &["instantiate", &auto, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(call(&s, 1, &app, "add", &[]));
    let before = instances(&s, &auto);
    let pointer = (next.as_str(), replacement);

    // FOLLOW-49. A pointer without a map installs nothing, and owners see it.
    deprecate(&s, &source, lineage, pointer, None);
    s.call(1, &["wake-followers", &source, lineage]);
    assert_eq!(lineages(&s, &auto), deprecated);
    assert_eq!(lineages(&s, &review), deprecated);
    let shown = deprecation(&only(follows(&s, &auto, lineage)));
    let Statement::Publication(p) = shown.statement else {
        panic!("Expected a publication statement")
    };
    let Action::Deprecate {
        note,
        replacement: Some(to),
    } = p.action
    else {
        panic!("Expected a deprecation with a pointer")
    };
    assert_eq!(note, "moved");
    assert_eq!(hex::encode(to.lineage), replacement);
    assert!(to.map.is_none());

    let map = json!({
        "publisher": did(1),
        "number": 1,
        "verbs": [[verb(&first, "add"), verb(&other, "add")]],
    });
    deprecate(&s, &source, lineage, pointer, Some(map));
    s.call(1, &["wake-followers", &source, lineage]);
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    assert_eq!(lineages(&s, &auto), both);
    assert_eq!(instances(&s, &auto), before);
    assert_eq!(plan(&s, &app), first["plan_hash"]);
    assert_eq!(count(&s, &app), json!(1.0));
    // FOLLOW-58. The new follow takes the deprecated follow's issuer,
    // mode, hold and keeping of source, and names the map's release.
    let old = only(follows(&s, &auto, lineage));
    let new = only(follows(&s, &auto, replacement));
    for field in ["1", "3", "6", "8", "9", "10"] {
        assert_eq!(new[field], old[field], "field {field}");
    }
    assert_eq!(new["11"], hex::encode(1u64.to_le_bytes()));
    assert_ne!(new["7"], old["7"]);
    // FOLLOW-57. Under `review` the map waits for an owner.
    assert_eq!(lineages(&s, &review), deprecated);

    let shown = only(follows(&s, &review, lineage));
    assert!(!apply(&s, &review, lineage, &"00".repeat(32)));
    assert_eq!(lineages(&s, &review), deprecated);
    assert!(apply(&s, &review, lineage, &digest(&shown)));
    assert_eq!(lineages(&s, &review), both);
    let reviewed = only(follows(&s, &review, replacement));
    assert_eq!(reviewed["8"], shown["8"]);
    assert_ne!(reviewed["8"], new["8"]);
    // An applied map installs once.
    assert!(!apply(&s, &review, lineage, &digest(&shown)));
    assert_eq!(only(follows(&s, &review, replacement))["7"], reviewed["7"]);

    // A scope that names the deprecated verb admits its pair, and no
    // verb of the replacement without a pair.
    let successor = s.call(1, &["instantiate", &auto, replacement])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(count(&s, &successor), json!(0.0));
    let home = s.call(1, &["create", "--home"]);
    let expires = (now() + 600_000).to_string();
    let issue = ["delegation", "issue", home["address"].as_str().unwrap()];
    let link = ["--acts-for", "--expires", &expires, "--out", "paired"];
    s.call(1, &[&issue[..], &[&did(3)], &link].concat());
    let scope = json!({"role": "owner", "verbs": [[lineage, "add"]]}).to_string();
    let delegated = ["--delegation", "paired", "--scope", &scope];
    assert!(!call(&s, 3, &successor, "mark", &delegated));
    assert_eq!(count(&s, &successor), json!(0.0));
    assert!(call(&s, 3, &successor, "add", &delegated));
    assert_eq!(count(&s, &successor), json!(1.0));
    assert_eq!(count(&s, &app), json!(1.0));
    let scope = json!({"role": "owner", "verbs": [[replacement, "mark"]]}).to_string();
    let named = ["--delegation", "paired", "--scope", &scope];
    assert!(call(&s, 3, &successor, "mark", &named));
    assert_eq!(count(&s, &successor), json!(2.0));

    // FOLLOW-49. The deprecated lineage goes on taking releases, and the
    // map does not install a second time.
    fs::write(root.join("lock"), first["lock"].as_str().unwrap()).unwrap();
    fs::write(
        root.join("list.tsx"),
        LIST.replace("({title})", "({title:title+'!'})"),
    )
    .unwrap();
    let update = ["--lock", "lock", "--update-lock", "--revision", "1"];
    let later = s.call(1, &[&["save", &source, "list.tsx"][..], &update].concat());
    assert_ne!(later["plan_hash"], first["plan_hash"]);
    s.call(1, &["publish", &source, lineage]);
    s.call(1, &["wake-followers", &source, lineage]);
    assert_eq!(plan(&s, &app), later["plan_hash"]);
    assert_eq!(count(&s, &app), json!(1.0));
    let mut upgraded = both.clone();
    upgraded.insert(lineage.to_owned(), later["plan_hash"].clone());
    assert_eq!(lineages(&s, &auto), upgraded);
    assert_eq!(only(follows(&s, &auto, replacement))["7"], new["7"]);
    s.stop();
}

/// FOLLOW-57. A map that names a publication of a publisher the space
/// does not follow installs nothing under `auto` until an owner applies it.
#[test]
fn a_map_naming_another_publishers_publication_waits_for_an_owner_apply() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    prepare(root, 2);
    let s = Server::start(root, &cli);
    let (source, first) = publication(&s, 1, "list.tsx");
    let lineage = first["lineage"].as_str().unwrap();
    let (next, other) = publication(&s, 2, "successor.tsx");
    let replacement = other["lineage"].as_str().unwrap();
    let space = create(&s, 1);
    follow(&s, &space, &source, lineage, "auto");
    s.call(1, &["wake-followers", &source, lineage]);
    let deprecated = BTreeMap::from([(lineage.to_owned(), first["plan_hash"].clone())]);
    assert_eq!(lineages(&s, &space), deprecated);

    let map = json!({"publisher": did(2), "number": 1});
    deprecate(&s, &source, lineage, (&next, replacement), Some(map));
    s.call(1, &["wake-followers", &source, lineage]);
    assert_eq!(lineages(&s, &space), deprecated);
    assert!(follows(&s, &space, replacement).is_empty());

    let shown = only(follows(&s, &space, lineage));
    assert!(apply(&s, &space, lineage, &digest(&shown)));
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    assert_eq!(lineages(&s, &space), both);
    let new = only(follows(&s, &space, replacement));
    assert_eq!(shown["6"], principal(1));
    assert_eq!(new["6"], principal(2));
    assert_eq!(new["1"], shown["1"]);
    s.stop();
}

/// FOLLOW-46. A space restored from a backup taken before its replacement
/// was installed installs the replacement again, from the input the server
/// retained, and keeps the rows of the backup.
#[test]
fn a_restore_from_before_the_replacement_installs_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    prepare(root, 3);
    let s = Server::start(root, &cli);
    let (source, first) = publication(&s, 1, "list.tsx");
    let lineage = first["lineage"].as_str().unwrap();
    let (next, other) = publication(&s, 1, "successor.tsx");
    let replacement = other["lineage"].as_str().unwrap();
    let space = create(&s, 1);
    follow(&s, &space, &source, lineage, "auto");
    s.call(1, &["wake-followers", &source, lineage]);
    let app = s.call(1, &["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(call(&s, 1, &app, "add", &[]));
    let path = database(root, &space);
    let backup = root.join("before-replacement.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let map = json!({"publisher": did(1), "number": 1});
    deprecate(&s, &source, lineage, (&next, replacement), Some(map));
    s.call(1, &["wake-followers", &source, lineage]);
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    assert_eq!(lineages(&s, &space), both);
    let installed = only(follows(&s, &space, replacement));
    assert!(call(&s, 1, &app, "add", &[]));
    assert_eq!(count(&s, &app), json!(2.0));
    s.stop();

    // The lineages the stored space holds, read while no server runs.
    let held = || {
        let core = SpaceInstance::open(Store::open(&path).unwrap(), true).unwrap();
        let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
        let views = core.lineages(owner).unwrap();
        let held = views.iter().map(|v| hex::encode(v.lineage.0));
        (core.space_id(), held.collect::<BTreeSet<_>>())
    };
    let (id, before) = held();
    assert_eq!(before, both.keys().cloned().collect());
    Directory::restore_backup(&root.join("spaces"), id, &backup, false).unwrap();
    assert_eq!(held().1, BTreeSet::from([lineage.to_owned()]));
    let s = Server::start(root, &cli);
    let space = s.address(&space);
    s.call(1, &["wake-followers", &s.address(&next), replacement]);
    assert_eq!(lineages(&s, &space), both);
    let restored = only(follows(&s, &space, replacement));
    assert_eq!(restored["7"], installed["7"]);
    assert_eq!(restored["11"], installed["11"]);
    assert_eq!(count(&s, &s.address(&app)), json!(1.0));
    s.stop();
}
