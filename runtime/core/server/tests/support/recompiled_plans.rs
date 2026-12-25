//! What a server does with a refused plan whose stored source it can compile
//! with a later compiler.

use super::{
    instance_bindings::instance,
    refused_plans::{App, Desk, PAGE, PARENT, linked, replace},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::space_instance::{
    CompiledSave, Recompile, SaveCondition, SaveRequest, SaveResult as Kept, Session, SpaceInstance,
};
use commonfabric_core_ir::plan::{
    Constant, ExecutablePlan, LineageId, Literal, PlanHash, decode_executable, executable_hash,
};
use commonfabric_core_server::{
    directory::system::{PROPOSALS, PROPOSALS_SOURCE},
    source::other_compiler,
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    history::HOST,
};
use commonfabric_core_verify::{REFUSED, UNDECLARED};
use serde_json::json;

fn retitle(plan: &mut ExecutablePlan, from: &str, to: &str) {
    let before = plan.clone();
    for constant in &mut plan.constants {
        if let Constant::Value {
            value: Literal::String { value },
            ..
        } = constant
            && *value == from.into()
        {
            *value = to.into();
        }
    }
    assert_ne!(*plan, before);
}

/// The title that rows get from the plans of an older compiler.
fn earlier_title(plan: &mut ExecutablePlan) {
    retitle(plan, "added", "earlier");
}

/// Saves `source` as the second version of `app` with an older compiler.
/// It has every fix for installed patterns.
async fn save_with_older_compiler(desk: &mut Desk, app: App, source: &str) -> App {
    let version = commonfabric_core_compiler::last_installed_fix().to_string();
    other_compiler::select(&app.lock.lineage, &version, earlier_title);
    saved(desk, app, source).await
}

/// Saves `source` as the second version of `app`, and ends the use of another
/// compiler.
async fn saved(desk: &mut Desk, app: App, source: &str) -> App {
    let saved = replace(desk, &app, source).await;
    other_compiler::clear(&app.lock.lineage);
    let SaveResult::Accepted { plan_hash, .. } = saved.0 else {
        panic!("{saved:?}")
    };
    App {
        plan: PlanHash(plan_hash),
        ..app
    }
}

impl Desk {
    /// Waits until the page of `app` opens.
    async fn runs_again(&self, app: &App) {
        let runs = async {
            loop {
                let mut tab = self.tab(1).await;
                let (space, instance) = app.address;
                let page = exchange(&mut tab, subscription(space, instance, app.page)).await;
                if let Ok(ServerMessage::First(_)) = ServerMessage::decode(&page) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        let limit = std::time::Duration::from_secs(180);
        tokio::time::timeout(limit, runs).await.unwrap();
    }
}

fn lineage(app: &App) -> LineageId {
    LineageId(hex_bytes(&app.lock.lineage))
}

fn hex_bytes(text: &str) -> [u8; 32] {
    std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
}

/// Opens the files of the space while no server runs.
async fn between_servers<T>(desk: Desk, work: impl FnOnce(&mut SpaceInstance) -> T) -> (Desk, T) {
    let Desk {
        dir,
        server,
        owner,
        space,
        events,
    } = desk;
    drop(owner);
    server.stop().await;
    let path = sharded_path(&dir.path().join("directory/data"), space.0);
    let store = Store::open(path.join("space.sqlite")).unwrap();
    let mut files = SpaceInstance::open(store, true).unwrap();
    let result = work(&mut files);
    drop(files);
    let server = Server::start(dir.path(), 99).await;
    let owner = server.connect(1).await;
    let desk = Desk {
        dir,
        server,
        owner,
        space,
        events,
    };
    (desk, result)
}

/// Saves the plan of `app` in another version of an older compiler, with files
/// that `edit` has changed.
fn save_with_other_files(
    space: &mut SpaceInstance,
    app: App,
    edit: impl FnOnce(&mut SourceFiles),
) -> App {
    let running = space.running(lineage(&app)).unwrap();
    let stored = space.installed_source(app.plan).unwrap().unwrap();
    let mut files = stored.files.unwrap();
    let previous = PlanLock::parse(std::str::from_utf8(&files.lock).unwrap()).unwrap();
    let previous = previous.upgrade_snapshot().unwrap();
    edit(&mut files);
    let lock = PlanLock::parse(std::str::from_utf8(&files.lock).unwrap()).unwrap();
    let lock = lock.upgrade_snapshot().unwrap();
    let bytes = space.executable_bytes(app.plan).unwrap().unwrap();
    let mut plan = decode_executable(&bytes).unwrap();
    retitle(&mut plan, "earlier", "earliest");
    let session = Session {
        principal: running.actor,
        session_signing_key: [0; 32],
        acts_for: false,
    };
    let request = SaveRequest {
        client_event_id: &[9; 32],
        expected_plan_hash: None,
        condition: SaveCondition::Revision(running.revision),
        check: false,
        branch: None,
        now_ms: 1,
    };
    let compiled = CompiledSave {
        plans: &[SourcePlan {
            plan: &plan,
            entry: &stored.entry,
            export: &stored.export,
            debug: None,
        }],
        files: &files,
        compiler_version: "1",
        lock: &lock,
        previous_lock: Some((running.bundle_id, &previous)),
        recompiled: None,
        consumers: &[],
        diagnostics: vec![],
    };
    let saved = space.save(session, request, || Ok(compiled)).unwrap();
    let Kept::Saved(saved) = saved else {
        panic!("{saved:?}")
    };
    App {
        plan: saved.plan_hash,
        ..app
    }
}

/// Reads a copy of the files of the space. The server goes on meanwhile.
fn read_copy<T>(desk: &Desk, read: impl FnOnce(&SpaceInstance) -> T) -> T {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("space.sqlite");
    let path = sharded_path(&desk.dir.path().join("directory/data"), desk.space.0);
    rusqlite::Connection::open(path.join("space.sqlite"))
        .unwrap()
        .execute("VACUUM INTO ?", [copy.to_str().unwrap()])
        .unwrap();
    read(&SpaceInstance::open(Store::open(copy).unwrap(), true).unwrap())
}

/// Reads copies until `read` finds something.
async fn found<T>(desk: &Desk, read: impl Fn(&SpaceInstance) -> Option<T>) -> T {
    let search = async {
        loop {
            if let Some(result) = read_copy(desk, &read) {
                return result;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    };
    let limit = std::time::Duration::from_secs(180);
    tokio::time::timeout(limit, search).await.unwrap()
}

/// Waits until the last try to compile the plan of `app` again has ended.
async fn ended(desk: &Desk, app: &App) -> Recompile {
    let last = |space: &SpaceInstance| space.recompile(lineage(app)).unwrap();
    found(desk, |space| {
        last(space).filter(|last| last.refused.is_some())
    })
    .await
}

#[tokio::test]
async fn a_refused_plan_is_replaced_by_what_a_later_compiler_gives() {
    let source = PAGE.replace("NAME", "neighbor m");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root m")).await;
    let app = desk.install(&source).await;
    desk.works(&app, 0).await;
    let source = source.replace("neighbor m", "neighbor m, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;
    desk.works(&app, 1).await;
    // The server applies rules of its own to this plan, and only to it.
    let lock = PROPOSALS.compiled.updated_lock.to_json().unwrap();
    let first = options(desk.next(), Condition::First);
    let lock = Some(lock.into_bytes());
    let (proposals, _) = save(&mut desk.owner, desk.space, PROPOSALS_SOURCE, lock, first).await;
    let hash = PROPOSALS.hash().0;
    assert!(
        matches!(proposals, SaveResult::Accepted { plan_hash, .. } if plan_hash == hash),
        "{proposals:?}"
    );

    desk = desk.stricter(app.plan).await;
    desk.runs_again(&app).await;
    desk.works(&app, 2).await;
    desk.works(&root, 0).await;

    let (mut desk, running) = between_servers(desk, |space| {
        let running = space.running(lineage(&app)).unwrap();
        let old = space.installed_source(app.plan).unwrap().unwrap();
        let new = space.installed_source(running.plan_hash).unwrap().unwrap();
        let older = commonfabric_core_compiler::last_installed_fix().to_string();
        assert_eq!(old.compiler_version, older);
        let version = commonfabric_core_compiler::VERSION.to_string();
        assert_eq!(new.compiler_version, version);
        assert_eq!((new.bundle_hash, new.bytes), (old.bundle_hash, old.bytes));
        running
    })
    .await;
    // The owner's versions are 1 and 2.
    assert_eq!((running.actor, running.revision), (HOST, 3));
    assert_ne!(running.plan_hash, app.plan);
    desk.works(&app, 3).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_plan_that_links_a_refused_one_is_replaced_with_it() {
    let source = PARENT
        .replace("NAME", "parent q")
        .replace("({[UI]:<b>", "({label:\"added\", [UI]:<b>");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root q")).await;
    let app = desk.install(&source).await;
    let source = source.replace("parent q", "parent q, second");
    other_compiler::select_with_links(&app.lock.lineage, "1", earlier_title);
    let app = saved(&mut desk, app, &source).await;
    desk.works(&app, 0).await;

    let import = linked(&desk, &app);
    desk = desk.stricter(import).await;
    desk.runs_again(&app).await;
    desk.works(&app, 1).await;
    desk.works(&root, 0).await;
    let (desk, running) =
        between_servers(desk, |space| space.running(lineage(&app)).unwrap()).await;
    assert_eq!(running.actor, HOST);
    let app = App {
        plan: running.plan_hash,
        ..app
    };
    assert_ne!(linked(&desk, &app), import);
    desk.server.stop().await;
}

#[tokio::test]
async fn a_version_that_an_owner_saves_during_the_compile_stays() {
    use std::sync::{Mutex, mpsc};

    let source = PAGE.replace("NAME", "neighbor r");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root r")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor r", "neighbor r, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;

    // The first compile from here on waits until the test lets it go on.
    let (started, starts) = mpsc::channel();
    let (go, goes) = mpsc::channel::<()>();
    let held = Mutex::new(Some((started, goes)));
    let version = commonfabric_core_compiler::VERSION.to_string();
    other_compiler::select(&app.lock.lineage, &version, move |_| {
        let held = held.lock().unwrap().take();
        if let Some((started, goes)) = held {
            started.send(()).unwrap();
            goes.recv().unwrap();
        }
    });
    desk = desk.stricter(app.plan).await;
    desk.withheld(&app).await;
    let limit = std::time::Duration::from_secs(180);
    tokio::task::spawn_blocking(move || starts.recv_timeout(limit).unwrap())
        .await
        .unwrap();
    desk.works(&root, 0).await;
    let source = source.replace("second", "third");
    let lock = app.lock.to_json().unwrap().into_bytes();
    let options = options(desk.next(), Condition::ExpectedRevision(2));
    let (saved, _) = save(&mut desk.owner, desk.space, &source, Some(lock), options).await;
    let SaveResult::Accepted { plan_hash, .. } = saved else {
        panic!("{saved:?}")
    };
    go.send(()).unwrap();
    desk.works(&app, 0).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    desk.works(&root, 1).await;
    let (desk, running) =
        between_servers(desk, |space| space.running(lineage(&app)).unwrap()).await;
    assert_eq!((running.plan_hash.0, running.revision), (plan_hash, 3));
    assert_ne!(running.actor, HOST);
    other_compiler::clear(&app.lock.lineage);
    desk.server.stop().await;
}

#[tokio::test]
async fn a_server_does_not_repeat_a_try_that_gave_no_plan() {
    let source = PAGE.replace("NAME", "neighbor n");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root n")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor n", "neighbor n, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;

    // Nothing can be compared with the old plan, so none can replace it.
    UNDECLARED.lock().unwrap().insert(app.plan);
    desk = desk.stricter(app.plan).await;
    desk.withheld(&app).await;
    let first = ended(&desk, &app).await;
    let reason = first.refused.as_deref().unwrap();
    assert!(reason.contains("cannot be compared"), "{reason}");
    assert_eq!((first.plan, first.starts), (app.plan, 1));

    // The next server finds the result and leaves the plan alone.
    UNDECLARED.lock().unwrap().remove(&app.plan);
    let mut desk = desk.restart().await;
    desk.withheld(&app).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let second = read_copy(&desk, |space| space.recompile(lineage(&app)).unwrap());
    assert_eq!(second, Some(first.clone()));
    desk.works(&root, 0).await;
    desk.withheld(&app).await;

    // After three compiles without an answer, the next one waits for a day.
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let unfinished = |time_ms| Recompile {
        starts: 3,
        time_ms,
        refused: None,
        ..first.clone()
    };
    let write = |entry: Recompile| {
        let lineage = lineage(&app);
        move |space: &mut SpaceInstance| space.record_recompile(lineage, &entry).unwrap()
    };
    let (mut desk, ()) = between_servers(desk, write(unfinished(now))).await;
    desk.withheld(&app).await;
    desk.works(&root, 1).await;
    let (desk, last) = between_servers(desk, |space| space.recompile(lineage(&app)).unwrap()).await;
    assert_eq!(last, Some(unfinished(now)));
    let two_days = 2 * 24 * 60 * 60 * 1000;
    let (mut desk, ()) = between_servers(desk, write(unfinished(now - two_days))).await;
    desk.runs_again(&app).await;
    desk.works(&app, 0).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_bundle_is_compiled_and_kept_as_it_was_stored() {
    let source = PAGE.replace("NAME", "neighbor t");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root t")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor t", "neighbor t, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;

    // A publisher's lock can be formatted otherwise.
    let (desk, app) = between_servers(desk, |space| {
        save_with_other_files(space, app, |files| files.lock.extend(b"\n\n"))
    })
    .await;
    let mut desk = desk.stricter(app.plan).await;
    desk.runs_again(&app).await;
    desk.works(&app, 0).await;
    desk.works(&root, 0).await;
    let (desk, ()) = between_servers(desk, |space| {
        let running = space.running(lineage(&app)).unwrap();
        assert_eq!(running.actor, HOST);
        let [old, new] = [app.plan, running.plan_hash].map(|plan| {
            space
                .installed_source(plan)
                .unwrap()
                .unwrap()
                .files
                .unwrap()
        });
        assert!(old.lock.ends_with(b"\n\n"));
        assert_eq!(new, old);
    })
    .await;
    desk.server.stop().await;
}

/// A page with two requests, each of which adds a row once.
const REQUESTS: &str = r#"
import {pattern,handler,once,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
const say = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
export const Page = pattern((s:PatternState<State>)=>{
    const speak = say(s);
    const first = once(speak,{text:"one"});
    const second = once(speak,{text:"two"});
    return {add:add(s), speak, count:s.items.length, [UI]:<p>NAME {s.items.length}{s.draft}
        {first.pending ? "a" : "b"}{second.pending ? "c" : "d"}</p>};
});
"#;

/// An older lock numbers the requests by their order. The server compiles the
/// stored source with it unchanged. This includes a source with two requests of
/// the same name, which a new pattern cannot have (PLAN-12).
#[tokio::test]
async fn requests_keep_their_state_under_a_lock_that_numbers_them() {
    let alike = REQUESTS
        .replace("const first = once(speak,{text:\"one\"});", "")
        .replace("const second = once(speak,{text:\"two\"});", "")
        .replace("{first.pending", "{once(speak,{text:\"one\"}).pending")
        .replace("{second.pending", "{once(speak,{text:\"two\"}).pending");
    assert!(!alike.contains("const first") && !alike.contains("second"));
    for (name, stored) in [("x", REQUESTS), ("y", &alike)] {
        let title = |version: &str| format!("neighbor {name}{version}");
        let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", &format!("root {name}"))).await;
        let app = desk.install(&REQUESTS.replace("NAME", &title(""))).await;
        let source = REQUESTS.replace("NAME", &title(", second"));
        let app = save_with_older_compiler(&mut desk, app, &source).await;
        // The first commit makes the server send the two requests.
        desk.add(&app).await;
        desk.works(&app, 3).await;

        let stored = stored.replace("NAME", &title(", second"));
        let (desk, app) = between_servers(desk, |space| {
            save_with_other_files(space, app, |files| {
                let lock = String::from_utf8(files.lock.clone()).unwrap();
                let numbered = lock
                    .replace("/const:first/once:say", "/request/0")
                    .replace("/const:second/once:say", "/request/1");
                assert!(PlanLock::parse(&numbered).unwrap().numbers_sites());
                files.lock = numbered.into_bytes();
                let entry = files.entry.clone();
                files.modules.insert(entry, stored.into_bytes());
            })
        })
        .await;
        let mut desk = desk.stricter(app.plan).await;
        desk.runs_again(&app).await;
        // A request that lost its entry, or got that of the other one, would
        // add its row again.
        desk.works(&app, 4).await;
        desk.works(&root, 0).await;
        let (desk, ()) = between_servers(desk, |space| {
            let running = space.running(lineage(&app)).unwrap();
            assert_eq!(running.actor, HOST);
            let [old, new] = [app.plan, running.plan_hash]
                .map(|plan| space.installed_source(plan).unwrap().unwrap());
            assert_eq!((new.bundle_hash, new.bytes), (old.bundle_hash, old.bytes));
            assert_eq!(new.files, old.files);
        })
        .await;
        desk.server.stop().await;
    }
}

#[tokio::test]
async fn a_source_that_no_longer_compiles_changes_nothing() {
    let source = PAGE.replace("NAME", "neighbor u");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root u")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor u", "neighbor u, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;
    let (desk, app) = between_servers(desk, |space| {
        save_with_other_files(space, app, |files| {
            let entry = files.entry.clone();
            files.modules.insert(entry, b"const = ;".to_vec());
        })
    })
    .await;
    let mut desk = desk.stricter(app.plan).await;
    desk.withheld(&app).await;
    let reason = ended(&desk, &app).await.refused.unwrap();
    assert!(reason.starts_with("main.tsx:1:"), "{reason}");
    desk.withheld(&app).await;
    desk.works(&root, 0).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_server_whose_settings_name_plans_by_their_hashes_replaces_none() {
    let source = PAGE.replace("NAME", "neighbor z");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root z")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor z", "neighbor z, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;

    REFUSED.lock().unwrap().insert(app.plan);
    let plan = hex::encode(app.plan.0);
    let [settings, files, moved] = ["creation.json", "directory", "spaces"];
    for named in [
        // The operator asks for a press before anybody adds a row to this page.
        json!({"reviewed_actions": [{
            "plan": plan,
            "verb": app.lock.exports.active["verb:entry#Page.add"],
            "template": hex::encode([2; 32]),
            "action": "Add",
            "purpose": "add a row",
            "inputs": {},
        }]}),
        json!({"require_plan_endorsement": true, "endorsed_plans": [plan]}),
    ] {
        desk = desk
            .restart_after(|dir| {
                // A test server with settings has its files in another folder.
                if !dir.join(moved).exists() {
                    fs::rename(dir.join(files), dir.join(moved)).unwrap();
                    std::os::unix::fs::symlink(moved, dir.join(files)).unwrap();
                }
                fs::write(dir.join(settings), named.to_string()).unwrap();
            })
            .await;
        desk.withheld(&app).await;
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        desk.withheld(&app).await;
        let last = read_copy(&desk, |space| space.recompile(lineage(&app)).unwrap());
        assert_eq!(last, None);
    }

    // Without the settings, the next server replaces the plan.
    desk = desk
        .restart_after(|dir| {
            fs::remove_file(dir.join(settings)).unwrap();
            fs::remove_file(dir.join(files)).unwrap();
            fs::rename(dir.join(moved), dir.join(files)).unwrap();
        })
        .await;
    desk.runs_again(&app).await;
    desk.works(&app, 0).await;
    desk.works(&root, 0).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_plan_is_not_replaced_for_its_age() {
    let source = PAGE.replace("NAME", "neighbor v");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root v")).await;
    let app = desk.install(&source).await;
    let source = source.replace("neighbor v", "neighbor v, second");
    let app = save_with_older_compiler(&mut desk, app, &source).await;
    let source = PAGE.replace("NAME", "neighbor w");
    let refused = desk.install(&source).await;
    let source = source.replace("neighbor w", "neighbor w, second");
    let refused = save_with_older_compiler(&mut desk, refused, &source).await;

    // The server looks at all plans of the space before it replaces one.
    desk = desk.stricter(refused.plan).await;
    desk.runs_again(&refused).await;
    desk.works(&app, 0).await;
    desk.works(&root, 0).await;
    let (desk, ()) = between_servers(desk, |space| {
        assert_eq!(space.running(lineage(&app)).unwrap().plan_hash, app.plan);
        assert_eq!(space.recompile(lineage(&app)).unwrap(), None);
    })
    .await;
    desk.server.stop().await;
}

/// The compiler has a list of fixes that installed patterns get (LIFE-99). The
/// compile gives another plan, the same one, or one that the space does not take.
#[tokio::test]
async fn a_plan_from_before_a_fix_is_compiled_again_once() {
    for (name, refusal) in [
        ("1", None),
        ("2", Some("the same plan")),
        ("3", Some("cannot be compared")),
    ] {
        let source = PAGE.replace("NAME", &format!("neighbor y{name}"));
        let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", &format!("root y{name}"))).await;
        let app = desk.install(&source).await;
        let source = source.replace("neighbor", "second neighbor");
        let same = refusal == Some("the same plan");
        let edit = move |plan: &mut ExecutablePlan| {
            if !same {
                earlier_title(plan);
            }
        };
        other_compiler::select(&app.lock.lineage, "0.0.0", edit);
        let app = saved(&mut desk, app, &source).await;
        if refusal == Some("cannot be compared") {
            UNDECLARED.lock().unwrap().insert(app.plan);
        }

        // The server looks at the plan once a page uses it. It runs meanwhile.
        let mut desk = desk.restart().await;
        let (_tab, reply) = desk.page(&app).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        let state = |space: &SpaceInstance| {
            let running = space.running(lineage(&app)).unwrap();
            (running, space.recompile(lineage(&app)).unwrap())
        };
        if let Some(refusal) = refusal {
            let last = ended(&desk, &app).await;
            assert!(last.refused.as_ref().unwrap().contains(refusal), "{last:?}");
            assert_eq!(read_copy(&desk, state).0.plan_hash, app.plan);
            UNDECLARED.lock().unwrap().remove(&app.plan);

            // An older compiler with every fix has given this answer as well.
            let fix = commonfabric_core_compiler::last_installed_fix();
            let rules = last.build.split_once('.').unwrap().1;
            let build = format!("{fix}.{rules}");
            let earlier = Recompile { build, ..last };
            let write = |space: &mut SpaceInstance| {
                space.record_recompile(lineage(&app), &earlier).unwrap();
            };
            (desk, ()) = between_servers(desk, write).await;
        } else {
            found(&desk, |space| {
                Some(state(space)).filter(|(running, _)| running.actor == HOST)
            })
            .await;
            assert_ne!(read_copy(&desk, state).0.plan_hash, app.plan);
            desk = desk.restart().await;
        }

        // The next server leaves the plan alone.
        let before = read_copy(&desk, state);
        desk.works(&app, 0).await;
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        assert_eq!(read_copy(&desk, state), before);
        desk.works(&root, 0).await;
        desk.server.stop().await;
    }
}

#[tokio::test]
async fn an_outdated_plan_is_replaced_once() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root s")).await;
    let source = include_str!("../../../exec/tests/fixtures/response-input/main.tsx");
    let lock = include_str!("../../../exec/tests/fixtures/response-input/root.lock");
    let digits = include_str!("../../../exec/tests/fixtures/response-input/plan.hex");
    let digits: String = digits.split_whitespace().collect();
    let bytes: Vec<_> = (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
        .collect();
    let old = decode_executable(&bytes).unwrap();
    let hash = executable_hash(&old).unwrap();
    let lock = PlanLock::parse(lock).unwrap();
    let as_before = || {
        let old = old.clone();
        other_compiler::select(&lock.lineage, "1", move |plan| *plan = old.clone());
    };
    let bytes = lock.to_json().unwrap().into_bytes();
    as_before();
    // The space does not have the source of this lock yet. The save names the
    // plan that it expects, because the lock numbers the request (PLAN-12).
    let first = SourceMessage::SavePattern {
        request_id: 4,
        space: desk.space.0.to_vec(),
        expected_plan_hash: Some(hash.0),
        lock_mode: LockMode::Check,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(bytes.clone()),
        },
    };
    let condition = options(desk.next(), Condition::First);
    let (first, _) = save_message(&mut desk.owner, first, condition).await;
    other_compiler::clear(&lock.lineage);
    assert!(
        matches!(first, SaveResult::Accepted { plan_hash, .. } if plan_hash == hash.0),
        "{first:?}"
    );
    let n = desk.next();
    let address = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
    let page = lock.views.active["entry#default.[UI]"];
    let lineage = LineageId(hex_bytes(&lock.lineage));

    // The server finds the plan when a page needs it. The page opens before
    // and after the server has replaced it.
    shows(&desk, address, page).await;
    let running = |space: &SpaceInstance| space.running(lineage).unwrap();
    let installed = found(&desk, |space| {
        Some(running(space)).filter(|saved| saved.actor == HOST)
    })
    .await;
    assert_ne!(installed.plan_hash, hash);
    shows(&desk, address, page).await;
    let [old, new] = read_copy(&desk, |space| {
        [hash, installed.plan_hash].map(|plan| space.installed_source(plan).unwrap().unwrap())
    });
    assert_eq!((new.bundle_hash, new.bytes), (old.bundle_hash, old.bytes));

    // An owner goes back to the old plan. The server leaves it there.
    as_before();
    let condition = options(desk.next(), Condition::ExpectedRevision(installed.revision));
    let (back, _) = save(&mut desk.owner, desk.space, source, Some(bytes), condition).await;
    other_compiler::clear(&lock.lineage);
    assert!(
        matches!(back, SaveResult::Accepted { plan_hash, .. } if plan_hash == hash.0),
        "{back:?}"
    );
    for _ in 0..2 {
        desk = desk.restart().await;
        shows(&desk, address, page).await;
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let (saved, last) = read_copy(&desk, |space| {
            (running(space), space.recompile(lineage).unwrap())
        });
        assert_eq!(saved.plan_hash, hash);
        assert_ne!(saved.actor, HOST);
        // No further compile was started for it.
        assert_eq!(last.unwrap().starts, 1);
    }
    desk.works(&root, 0).await;
    desk.server.stop().await;
}

/// Checks that a page opens in a new browser.
async fn shows(desk: &Desk, (space, instance): Space, view: u32) {
    let mut tab = desk.tab(1).await;
    let reply = exchange(&mut tab, subscription(space, instance, view)).await;
    let reply = ServerMessage::decode(&reply);
    assert!(matches!(reply, Ok(ServerMessage::First(_))), "{reply:?}");
}
