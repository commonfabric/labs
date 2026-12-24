//! Part of T-FOLLOW-15, through the shipped binaries: a pointer without a
//! map installs nothing, `deprecate` refuses a map naming an identifier
//! neither plan declares, a map installs the release it names under `auto`
//! or at an owner's `apply`, the new follow takes the first follow's
//! settings and issuer, a scope naming a deprecated verb admits its pair
//! alone, and the deprecated lineage keeps taking releases (FOLLOW-49,
//! FOLLOW-50, FOLLOW-56 to FOLLOW-58). A restore from before an installed
//! replacement installs it again (FOLLOW-46). Neither fixture declares a
//! sink, so a map pairing a sink with a verb, sink bindings, and statements
//! by hash are not covered here; `cf/tests/directory.rs` covers instances
//! and rows.
#![cfg(not(target_arch = "wasm32"))]

#[path = "support/release_cli.rs"]
mod release_cli;
use commonfabric_core_client::now;
use commonfabric_core_exec::space_instance::SpaceInstance;
use commonfabric_core_identity::{
    SigningKey,
    releases::{Action, SignedStatement, Statement},
};
use commonfabric_core_server::directory::Directory;
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use release_cli::{Server, database, did, follows as field, rows, setup, space_digest};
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

// The replacement declares `add` as well, which no pair of a map names, so
// a scope that matched verbs by name would admit it.
const SUCCESSOR: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
const mark = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),mark:mark(s),count:s.items.length}));
"#;

const HOUR: &str = "3600000";

/// Saves `file` as the first pattern of a new space of principal `n` and
/// publishes its lineage, with its source, to everyone.
fn publication(s: &Server<'_>, n: u8, file: &str) -> (String, Value) {
    let space = s.create(n);
    let saved = s.call(n, &["save", &space, file, "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let publish = ["publish", &space, lineage, "--audience", "everyone"];
    s.call(n, &[&publish[..], &["--offer-source"]].concat());
    (space, saved)
}

/// Saves `file` with `edit` applied as the next release of the lineage that
/// `first` saved in `space`, and publishes it.
fn release(
    s: &Server<'_>,
    root: &Path,
    space: &str,
    first: &Value,
    file: &str,
    edit: &str,
) -> Value {
    let path = root.join(file);
    let code = fs::read_to_string(&path).unwrap();
    fs::write(&path, code.replace("({title})", edit)).unwrap();
    let lock = root.join(format!("{file}.lock"));
    fs::write(&lock, first["lock"].as_str().unwrap()).unwrap();
    let lock = lock.to_str().unwrap();
    let update = ["--lock", lock, "--update-lock", "--revision", "1"];
    let saved = s.call(1, &[&["save", space, file][..], &update].concat());
    assert_ne!(saved["plan_hash"], first["plan_hash"]);
    let lineage = first["lineage"].as_str().unwrap();
    s.call(1, &["publish", space, lineage, "--offer-source"]);
    saved
}

/// Follows principal 1's publication of `lineage` in `space`, as principal
/// 1, with `settings` such as `["--mode", "auto", "--hold-ms", "0"]`.
fn follow(s: &Server<'_>, space: &str, source: &str, lineage: &str, settings: &[&str]) {
    let publisher = did(1);
    let args = ["follow", space, lineage, "--source", source, "--publisher"];
    s.call(1, &[&args[..], &[&publisher], settings].concat());
}

const AUTO: [&str; 4] = ["--mode", "auto", "--hold-ms", "0"];

/// Signs a deprecation of `lineage` that points to the lineage `to.1` of
/// the space `to.0`, with `map` if there is one.
fn deprecate(s: &Server<'_>, source: &str, lineage: &str, to: (&str, &str), map: Option<Value>) {
    s.call(1, &strs(&deprecating(source, lineage, to, map)));
}

/// Returns the arguments of the deprecation `deprecate()` signs.
fn deprecating(source: &str, lineage: &str, to: (&str, &str), map: Option<Value>) -> Vec<String> {
    let args = ["deprecate", source, lineage, "--note", "moved"];
    let pointer = ["--replacement-source", to.0, "--replacement-lineage", to.1];
    let map = map.map(|m| m.to_string());
    let map = map.iter().flat_map(|m| ["--replacement-map", m.as_str()]);
    let all = args.into_iter().chain(pointer).chain(map);
    all.map(String::from).collect()
}

/// Returns each lineage the space holds, with the plan it runs.
fn lineages(s: &Server<'_>, space: &str) -> BTreeMap<String, Value> {
    rows(&s.call(1, &["read", &format!("{space}/~space/lineages")]))
        .into_iter()
        .map(|r| (r["1"].as_str().unwrap().into(), r["2"].clone()))
        .collect()
}

/// Returns the follows of one lineage, active or ended.
fn follows(s: &Server<'_>, space: &str, lineage: &str) -> Vec<Map<String, Value>> {
    rows(&s.call(1, &["follows", space]))
        .into_iter()
        .filter(|r| r[field::LINEAGE] == lineage)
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

/// Returns the arguments that call `verb` of an instance, with the argument
/// name the compiler assigned.
fn invocation(s: &Server<'_>, instance: &str, verb: &str) -> Vec<String> {
    let description = s.call(1, &["describe", instance]);
    let export = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == verb)
        .unwrap();
    let name = export["event"]["record"][0]["name"].as_str().unwrap();
    let arguments = json!({name: "item"}).to_string();
    vec!["call".into(), format!("{instance}/{verb}"), arguments]
}

/// Like `invocation()`, except that the call goes through the delegation
/// `paired` with `scope`.
fn delegated(s: &Server<'_>, instance: &str, verb: &str, scope: &Value) -> Vec<String> {
    let mut args = invocation(s, instance, verb);
    let link = ["--delegation", "paired", "--scope", &scope.to_string()];
    args.extend(link.map(String::from));
    args
}

/// Issues the acts-for delegation `paired` from principal 1 to principal 3.
fn delegate(s: &Server<'_>) {
    let home = s.call(1, &["create", "--home"]);
    let expires = (now() + 600_000).to_string();
    let issue = ["delegation", "issue", home["address"].as_str().unwrap()];
    let link = ["--acts-for", "--expires", &expires, "--out", "paired"];
    s.call(1, &[&issue[..], &[&did(3)], &link].concat());
}

/// Returns a scope of the verb `verb` of `lineage` alone.
fn scope(lineage: &str, verb: &str) -> Value {
    json!({"role": "owner", "verbs": [[lineage, verb]]})
}

/// The outcome of a call a delegation's scope does not admit.
const SCOPE_REFUSAL: (&str, &str) = ("rejected", "not-found");

/// Returns the status and the reason class of a refused event.
fn outcome(reply: &Value) -> (&str, &str) {
    let text = |key: &str| reply[key].as_str().unwrap_or_else(|| panic!("{reply}"));
    (text("status"), text("class"))
}

/// Returns `args` as the string slices a command takes.
fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

/// Decodes the deprecation a follow shows to owners.
fn deprecation(follow: &Map<String, Value>) -> SignedStatement {
    let bytes = hex::decode(follow[field::DEPRECATION].as_str().unwrap()).unwrap();
    SignedStatement::decode_stored(&bytes).unwrap()
}

/// Returns the arguments of an owner's `apply` of the deprecation with
/// `digest`.
fn apply<'a>(space: &'a str, lineage: &'a str, digest: &'a str) -> [&'a str; 5] {
    ["apply", space, lineage, "--deprecation", digest]
}

/// Returns the digest an owner names to apply the deprecation a follow shows.
fn digest(follow: &Map<String, Value>) -> String {
    hex::encode(deprecation(follow).digest().unwrap())
}

/// Returns the digest of principal `n`'s DID, as a view shows it.
fn principal(n: u8) -> String {
    hex::encode(SigningKey::from_seed(&[n; 32]).did().digest())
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

/// The followed publisher's map installs the release it names: under
/// `auto` at once, and under `review` at an owner's `apply`, which a later
/// release of the replacement does not change. The new follow takes the
/// first follow's issuer, mode, hold and keeping of source.
#[test]
fn a_map_the_followed_publisher_signed_installs_its_release_beside_the_deprecated_lineage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    prepare(root, 8);
    let s = Server::start(root, &cli);
    let (source, first) = publication(&s, 1, "list.tsx");
    let lineage = first["lineage"].as_str().unwrap();
    let (next, other) = publication(&s, 1, "successor.tsx");
    let replacement = other["lineage"].as_str().unwrap();
    let auto = s.create(1);
    follow(&s, &auto, &source, lineage, &AUTO);
    let review = s.create(1);
    let reviewing = ["--mode", "review", "--hold-ms", HOUR, "--keep-source"];
    follow(&s, &review, &source, lineage, &reviewing);
    // The successor installed by hand, as for any new pattern (FOLLOW-50).
    let manual = s.create(1);
    follow(&s, &manual, &source, lineage, &AUTO);
    follow(&s, &manual, &next, replacement, &AUTO);
    s.wake(&source, lineage, &json!({"current": 2, "staged": 1}));
    s.wake(&next, replacement, &json!({"current": 1}));
    s.call(1, &["apply", &review, lineage, "1"]);
    let grant = |space: &str, n: u8, role: &str| {
        s.call(1, &["grant", space, &did(n), role, "--confirm-stdin"]);
    };
    grant(&review, 2, "owner");
    grant(&auto, 4, "writer");
    delegate(&s);
    let deprecated = BTreeMap::from([(lineage.to_owned(), first["plan_hash"].clone())]);
    let pointer = (next.as_str(), replacement);

    // FOLLOW-49. A pointer without a map installs nothing, and the follows
    // view shows it to owners and to no writer.
    deprecate(&s, &source, lineage, pointer, None);
    s.wake(&source, lineage, &json!({"current": 3}));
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
    let hidden = s.refusal(4, &["follows", &auto]);
    assert_eq!(hidden["status"], "not-found", "{hidden}");
    assert_eq!(hidden["message"], "No such visible export");
    // FOLLOW-50. Without a map, a scope naming the deprecated `add` does not
    // admit the successor's `add` of the same name, which its own scope does.
    let unpaired = s.instantiate(&manual, replacement);
    let call = delegated(&s, &unpaired, "add", &scope(lineage, "add"));
    assert_eq!(outcome(&s.refusal(3, &strs(&call))), SCOPE_REFUSAL);
    assert_eq!(count(&s, &unpaired), json!(0.0));
    let own = scope(replacement, "add");
    s.call(3, &strs(&delegated(&s, &unpaired, "add", &own)));
    assert_eq!(count(&s, &unpaired), json!(1.0));

    // FOLLOW-56. `deprecate` refuses a map pair that names an identifier
    // neither plan declares, or that names verbs as sinks. The deprecation
    // the space shows stays the one before, and nothing installs.
    let (add, mark) = (verb(&first, "add"), verb(&other, "mark"));
    let declared = [add, mark, verb(&other, "add")];
    let undeclared = (1..).find(|n| !declared.contains(n)).unwrap();
    let before = digest(&only(follows(&s, &auto, lineage)));
    for map in [
        json!({"publisher": did(1), "number": 1, "verbs": [[add, undeclared]]}),
        json!({"publisher": did(1), "number": 1, "sinks": [[add, mark]]}),
    ] {
        let args = deprecating(&source, lineage, pointer, Some(map));
        let refused = s.refusal(1, &strs(&args));
        assert_eq!(refused["status"], "refused", "{refused}");
    }
    s.wake(&source, lineage, &json!({"current": 3}));
    assert_eq!(lineages(&s, &auto), deprecated);
    assert_eq!(digest(&only(follows(&s, &auto, lineage))), before);
    assert!(follows(&s, &auto, replacement).is_empty());

    let map = json!({
        "publisher": did(1),
        "number": 1,
        "verbs": [[add, mark]],
    });
    deprecate(&s, &source, lineage, pointer, Some(map));
    s.wake(&source, lineage, &json!({"current": 3}));
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    assert_eq!(lineages(&s, &auto), both);
    let old = only(follows(&s, &auto, lineage));
    let new = only(follows(&s, &auto, replacement));
    for f in [field::ISSUER, field::ACTIVE, field::MODE, field::HOLD] {
        assert_eq!(new[f], old[f], "field {f}");
    }
    assert_eq!(new[field::KEEPS_SOURCE], old[field::KEEPS_SOURCE]);
    assert_eq!(new[field::PUBLISHER], principal(1));
    assert_eq!(
        new[field::INSTALLED_NUMBER],
        hex::encode(1u64.to_le_bytes())
    );
    assert_eq!(new[field::SOURCE], space_digest(&next));
    assert_ne!(new[field::FOLLOW_ID], old[field::FOLLOW_ID]);
    // FOLLOW-57. Under `review` the map waits for an owner.
    assert_eq!(lineages(&s, &review), deprecated);

    // A later release of the replacement leaves the map naming release 1.
    let later = release(
        &s,
        root,
        &next,
        &other,
        "successor.tsx",
        "({title:title+'?'})",
    );
    let shown = only(follows(&s, &review, lineage));
    let wrong = "00".repeat(32);
    // `refusal()` takes only an outcome the space printed, so a refused
    // event is what fails here, not the command line.
    let refused = s.refusal(2, &apply(&review, lineage, &wrong));
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(lineages(&s, &review), deprecated);
    s.call(2, &apply(&review, lineage, &digest(&shown)));
    assert_eq!(lineages(&s, &review), both);
    let reviewed = only(follows(&s, &review, replacement));
    // T-FOLLOW-15. The follow is the first follow's issuer's, not the
    // applying owner's.
    assert_eq!(reviewed[field::ISSUER], principal(1));
    assert_eq!(reviewed[field::SOURCE], space_digest(&next));
    for f in [field::MODE, field::HOLD, field::KEEPS_SOURCE] {
        assert_eq!(reviewed[f], shown[f], "field {f}");
    }
    assert_eq!(
        reviewed[field::HOLD],
        hex::encode(3_600_000u64.to_le_bytes())
    );
    assert_eq!(reviewed[field::KEEPS_SOURCE], true);
    assert_ne!(reviewed[field::MODE], new[field::MODE]);
    let refused = s.refusal(2, &apply(&review, lineage, &digest(&shown)));
    assert_eq!(refused["status"], "refused", "{refused}");
    let again = only(follows(&s, &review, replacement));
    assert_eq!(again[field::FOLLOW_ID], reviewed[field::FOLLOW_ID]);

    // The replacement's follow takes its later release under `auto`.
    s.wake(&next, replacement, &json!({"current": 2, "staged": 1}));
    let successor = s.instantiate(&auto, replacement);
    assert_eq!(plan(&s, &successor), later["plan_hash"]);
    assert_eq!(lineages(&s, &review)[replacement], other["plan_hash"]);

    // FOLLOW-58. A scope naming the deprecated `add` admits the paired
    // `mark`, and not the replacement's own `add`, which has no pair.
    let paired = scope(lineage, "add");
    s.call(3, &strs(&delegated(&s, &successor, "mark", &paired)));
    assert_eq!(count(&s, &successor), json!(1.0));
    let call = delegated(&s, &successor, "add", &paired);
    assert_eq!(outcome(&s.refusal(3, &strs(&call))), SCOPE_REFUSAL);
    assert_eq!(count(&s, &successor), json!(1.0));
    let own = scope(replacement, "add");
    s.call(3, &strs(&delegated(&s, &successor, "add", &own)));
    assert_eq!(count(&s, &successor), json!(2.0));

    // FOLLOW-49. The deprecated lineage goes on taking releases, and the
    // map does not install a second time.
    let app = s.instantiate(&auto, lineage);
    let upgraded = release(&s, root, &source, &first, "list.tsx", "({title:title+'!'})");
    s.wake(&source, lineage, &json!({"current": 2, "staged": 1}));
    assert_eq!(plan(&s, &app), upgraded["plan_hash"]);
    let last = only(follows(&s, &auto, replacement));
    assert_eq!(last[field::FOLLOW_ID], new[field::FOLLOW_ID]);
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
    let space = s.create(1);
    follow(&s, &space, &source, lineage, &AUTO);
    s.wake(&source, lineage, &json!({"current": 1}));
    let deprecated = BTreeMap::from([(lineage.to_owned(), first["plan_hash"].clone())]);
    assert_eq!(lineages(&s, &space), deprecated);

    let map = json!({"publisher": did(2), "number": 1});
    deprecate(&s, &source, lineage, (&next, replacement), Some(map));
    s.wake(&source, lineage, &json!({"current": 1}));
    assert_eq!(lineages(&s, &space), deprecated);
    assert!(follows(&s, &space, replacement).is_empty());

    let shown = only(follows(&s, &space, lineage));
    s.call(1, &apply(&space, lineage, &digest(&shown)));
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    assert_eq!(lineages(&s, &space), both);
    let new = only(follows(&s, &space, replacement));
    assert_eq!(shown[field::PUBLISHER], principal(1));
    assert_eq!(new[field::PUBLISHER], principal(2));
    assert_eq!(new[field::SOURCE], space_digest(&next));
    assert_eq!(new[field::ISSUER], shown[field::ISSUER]);
    s.stop();
}

/// FOLLOW-46. A space restored from a backup taken before its replacement
/// was installed installs the replacement again, whatever the mode, from
/// the input the server retained, and keeps the rows of the backup.
#[test]
fn a_restore_from_before_the_replacement_installs_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    prepare(root, 4);
    let s = Server::start(root, &cli);
    let (source, first) = publication(&s, 1, "list.tsx");
    let lineage = first["lineage"].as_str().unwrap();
    let (next, other) = publication(&s, 1, "successor.tsx");
    let replacement = other["lineage"].as_str().unwrap();
    let auto = s.create(1);
    follow(&s, &auto, &source, lineage, &AUTO);
    let review = s.create(1);
    follow(
        &s,
        &review,
        &source,
        lineage,
        &["--mode", "review", "--hold-ms", "0"],
    );
    s.wake(&source, lineage, &json!({"current": 1, "staged": 1}));
    s.call(1, &["apply", &review, lineage, "1"]);
    let app = s.instantiate(&auto, lineage);
    let add = |s: &Server<'_>, app: &str| s.call(1, &strs(&invocation(s, app, "add")));
    add(&s, &app);
    s.stop();
    let spaces = [&auto, &review].map(|space| {
        let path = database(root, space);
        let backup = path.with_extension("before-replacement");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
            .unwrap();
        (path, backup)
    });

    let s = Server::start(root, &cli);
    let [source, next, auto, review, app] =
        [&source, &next, &auto, &review, &app].map(|a| s.address(a));
    let map = json!({"publisher": did(1), "number": 1});
    deprecate(&s, &source, lineage, (&next, replacement), Some(map));
    s.wake(&source, lineage, &json!({"current": 2}));
    let shown = only(follows(&s, &review, lineage));
    s.call(1, &apply(&review, lineage, &digest(&shown)));
    let both = BTreeMap::from([
        (lineage.to_owned(), first["plan_hash"].clone()),
        (replacement.to_owned(), other["plan_hash"].clone()),
    ]);
    let installed = [&auto, &review].map(|space| {
        assert_eq!(lineages(&s, space), both);
        only(follows(&s, space, replacement))
    });
    add(&s, &app);
    assert_eq!(count(&s, &app), json!(2.0));
    s.stop();

    // Returns the lineages the stored space holds, read while no server runs.
    let held = |path: &Path| {
        let core = SpaceInstance::open(Store::open(path).unwrap(), true).unwrap();
        let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
        let views = core.lineages(owner).unwrap();
        let held = views.iter().map(|v| hex::encode(v.lineage.0));
        (core.space_id(), held.collect::<BTreeSet<_>>())
    };
    for (path, backup) in &spaces {
        let (id, before) = held(path);
        assert_eq!(before, both.keys().cloned().collect());
        Directory::restore_backup(&root.join("spaces"), id, backup, false).unwrap();
        assert_eq!(held(path).1, BTreeSet::from([lineage.to_owned()]));
    }
    let s = Server::start(root, &cli);
    s.wake(&s.address(&next), replacement, &json!({"current": 2}));
    for (space, installed) in [&auto, &review].into_iter().zip(&installed) {
        let space = s.address(space);
        assert_eq!(lineages(&s, &space), both);
        let restored = only(follows(&s, &space, replacement));
        assert_eq!(restored[field::FOLLOW_ID], installed[field::FOLLOW_ID]);
        assert_eq!(
            restored[field::INSTALLED_NUMBER],
            installed[field::INSTALLED_NUMBER]
        );
    }
    assert_eq!(count(&s, &s.address(&app)), json!(1.0));
    s.stop();
}
