//! Replaces the refused plan of a followed release in two spaces, and restores
//! one of them from a backup from before that.

use super::*;
use crate::{
    connectors::{Connector, Delivery, Registry, Reply, test_service},
    directory::{
        Directory, layout,
        system::{PROPOSALS, PROPOSALS_SOURCE},
    },
    source::other_compiler,
};
use commonfabric_core_address::Entity;
use commonfabric_core_client::{
    Condition, Read, Save, SourceBundle, at, parse_lenient,
    releases::{Apply, Audience, Mode, Publish, Source},
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_identity::releases::{Replacement, ReplacementMap};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{Constant, Literal},
};
use commonfabric_core_store::history::HOST;
use commonfabric_core_verify::{PlanRejection, REFUSED};
use compare::tests::{Host, committed};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

const PAGE: &str = r#"
import {pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {title: Default<string, "">};
export const Page = pattern((s: PatternState<State>) => ({title: s.title, greeting: "hello"}));
"#;

/// Saves `text` in `space` as version `number`. A draft has the number zero.
async fn save(
    host: &mut Host,
    space: SpaceId,
    text: &str,
    lock: Option<&str>,
    number: u8,
) -> Value {
    let save = Save {
        update_lock: lock.is_some(),
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), text.into())].into(),
            lock: lock.map(|lock| lock.as_bytes().to_vec()),
        },
        condition: match number {
            0 | 1 => Condition::First,
            _ => Condition::Revision(u64::from(number) - 1),
        },
        check: false,
        edits: vec![],
        event_id: content_hash(&[text.as_bytes(), &[number]].concat()),
    };
    let address = host.address(space);
    committed(host.client.send_save(&address, save).await.unwrap())
}

/// Saves `text` in `space` and publishes it as release `number`.
async fn release(
    host: &mut Host,
    space: SpaceId,
    text: &str,
    lock: Option<&str>,
    number: u8,
) -> Value {
    let saved = save(host, space, text, lock, number).await;
    publish(host, space, digest(&saved["lineage"]), number).await;
    saved
}

/// Publishes the version that `space` runs as release `number`.
async fn publish(host: &mut Host, space: SpaceId, lineage: Hash, number: u8) {
    let address = host.address(space);
    let options = Publish {
        audience: (number == 1).then_some(Audience::Everyone),
        base: u64::from(number) - 1,
        offer_source: true,
    };
    let event = content_hash(&[&lineage[..], &[number]].concat());
    let published = host
        .client
        .publish(&address, lineage, options, event, |_| {});
    committed(published.await.unwrap());
}

fn digest(hash: &Value) -> Hash {
    crate::auth::decode_hex(hash.as_str().unwrap()).unwrap()
}

/// Waits until the instance at `path` in `space` shows `text`.
async fn shows(host: &mut Host, space: SpaceId, path: &str, text: &str) {
    let address = format!("{}/{path}/greeting", host.address(space));
    let address = parse_lenient(&address, None).unwrap();
    let mut last = String::new();
    let read = async {
        loop {
            // The first read can open the space and start recompilation.
            let changed = host.shared.following.compiler_changed.notified();
            last = match host.client.read_named(&address, Read::default()).await {
                Ok(read) => read.to_string(),
                Err(error) => format!("{error:?}"),
            };
            if last.contains(text) {
                return;
            }
            changed.await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(180), read).await;
    if result.is_err() {
        let turn = host.shared.turn(space).await;
        let live = turn.as_ref().ok().and_then(|turn| turn.slot.live.as_ref());
        let tries = live.map(|live| {
            let running = live.core.running_with_source();
            let last = running.map(|running| live.core.recompile(running.lineage));
            last.collect::<Vec<_>>()
        });
        panic!("{last}, {tries:?}");
    }
}

/// The version that `space` runs, and every plan that replaced another one.
async fn versions(host: &Host, space: SpaceId, lineage: Hash) -> (Saved, Vec<(Hash, Hash, bool)>) {
    let Ok(turn) = host.shared.turn(space).await else {
        panic!("closed gate")
    };
    let core = &turn.slot.live.as_ref().unwrap().core;
    let running = core.running(LineageId(lineage)).unwrap();
    let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
    let replaced = core.installations(owner).unwrap().into_iter();
    let replaced = replaced.map(|(old, new)| (old.0, new.plan_hash.0, new.actor == HOST));
    (running, replaced.collect())
}

#[test]
fn each_further_start_waits_longer() {
    let left = |starts, ago: Duration| {
        wait(&Recompile {
            plan: PlanHash([1; 32]),
            bundle: [2; 32],
            build: build(),
            starts,
            time_ms: now() as i64 - ago.as_millis() as i64,
            refused: None,
        })
    };
    let minute = Duration::from_secs(60);
    assert_eq!(left(0, Duration::ZERO), Some(Duration::ZERO));
    for (starts, limit) in [(1, minute), (2, 10 * minute)] {
        let next = left(starts, Duration::ZERO).unwrap();
        assert!(next <= limit && next > limit - minute / 2, "{next:?}");
        let nearly = limit - Duration::from_millis(500);
        assert_eq!(left(starts, nearly), Some(Duration::ZERO));
    }
    // The space does not wait for a day. It looks when it opens again.
    assert_eq!(left(3, Duration::ZERO), None);
    assert_eq!(left(4, 24 * 60 * minute), Some(Duration::ZERO));
}

#[test]
fn a_plan_is_offered_until_its_release_is_retracted_or_the_pattern_deprecated() {
    let release = |number, plan| {
        let action = Action::Release {
            plan: [plan; 32],
            subplans: vec![],
            lock: [0; 32],
            bundle: None,
            revision: number,
            base: 0,
            issued_at_ms: 1,
        };
        (number, action)
    };
    let retract = |target| {
        let action = Action::Retract {
            target,
            reason: String::new(),
            issued_at_ms: 1,
        };
        (target, action)
    };
    let deprecate = |number| {
        let action = Action::Deprecate {
            note: String::new(),
            replacement: None,
        };
        (number, action)
    };
    let plan = [1; 32];
    for (actions, offered) in [
        (vec![], false),
        (vec![release(1, 1)], true),
        // An owner can go back to an earlier release.
        (vec![release(1, 1), release(2, 2)], true),
        (vec![release(1, 1), release(2, 2), retract(2)], true),
        (vec![release(1, 1), release(2, 2), retract(1)], false),
        (vec![release(1, 1), deprecate(1)], false),
        (vec![release(1, 2), deprecate(1), release(2, 1)], true),
    ] {
        assert_eq!(offers(actions.clone(), plan), offered, "{actions:?}");
    }
}

fn named_service() -> Registry {
    struct Unused;
    impl Connector for Unused {
        fn sink_id(&self) -> Hash {
            [7; 32]
        }
        fn accepts(&self, _: &[u8]) -> bool {
            false
        }
        fn decodes(&self, _: &[u8]) -> bool {
            false
        }
        fn send(&mut self, _: Delivery<'_>) -> Reply {
            unreachable!()
        }
    }
    let mut registry = Registry::default();
    registry
        .register(
            "save",
            Duration::from_secs(60),
            test_service(7, false),
            Unused,
        )
        .unwrap();
    registry
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_that_something_names_by_its_hash_stays() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let draft = host.create(None, 9).await;
    let draft = save(&mut host, draft, PAGE, None, 0).await;
    let space = host.create(None, 10).await;
    // An older compiler gives the same plans.
    let supplied = &PROPOSALS.compiled.updated_lock;
    let lock = supplied.to_json().unwrap();
    for (text, lock) in [
        (PAGE, draft["lock"].as_str().unwrap()),
        (PROPOSALS_SOURCE, &lock),
    ] {
        let lineage = PlanLock::parse(lock).unwrap().lineage;
        other_compiler::select(&lineage, "1", |_| {});
        save(&mut host, space, text, Some(lock), 1).await;
        other_compiler::clear(&lineage);
    }
    let id = LineageId(digest(&draft["lineage"]));

    let shared = host.shared.clone();
    let rt = shared.following.runtime();
    let now = Some(Duration::ZERO);
    {
        let mut turn = shared.turn(space).await.ok().unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        let page = live.core.running(id).unwrap();
        assert_eq!(
            wanted(&shared, rt, live, &page, Cause::Outdated).unwrap(),
            now
        );

        let mut running = live.core.running_with_source();
        let proposals = running.find(|r| r.plan_hash == PROPOSALS.hash()).unwrap();
        assert_eq!(
            wanted(&shared, rt, live, &proposals, Cause::Outdated).unwrap(),
            None
        );

        // A service keeps its name when the compiler changes the plan.
        live.application.effects = Arc::new(named_service());
        assert_eq!(
            wanted(&shared, rt, live, &page, Cause::Outdated).unwrap(),
            now
        );
        live.application.effects = Default::default();
        assert_eq!(
            wanted(&shared, rt, live, &page, Cause::Outdated).unwrap(),
            now
        );
    }

    publish(&mut host, space, id.0, 1).await;
    let mut turn = shared.turn(space).await.ok().unwrap();
    let live = turn.slot.live.as_mut().unwrap();
    let page = live.core.running(id).unwrap();
    assert_eq!(
        wanted(&shared, rt, live, &page, Cause::Outdated).unwrap(),
        None
    );
    // Nobody can follow the release to a plan that the server refuses.
    let plans = &live.application.plans;
    plans.refuse(page.plan_hash, PlanRejection::SizeLimit);
    plans.take_unreplaced();
    assert_eq!(
        wanted(&shared, rt, live, &page, Cause::Refused).unwrap(),
        now
    );
    drop(turn);
    host.stop().await;
}

/// Gives the page a different greeting so a recompile changes its plan.
fn earlier_greeting(lineage: &str) {
    other_compiler::select(lineage, "0.0.0", |plan| {
        for constant in &mut plan.constants {
            if let Constant::Value {
                value: Literal::String { value },
                ..
            } = constant
                && *value == "hello".into()
            {
                *value = "good morning".into();
            }
        }
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_try_covers_the_same_fixes_after_an_unrelated_compiler_change() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let draft = host.create(None, 9).await;
    let draft = save(&mut host, draft, PAGE, None, 0).await;
    let space = host.create(None, 10).await;
    let lineage = draft["lineage"].as_str().unwrap();
    other_compiler::select(lineage, "0.0.0", |_| {});
    let saved = save(&mut host, space, PAGE, draft["lock"].as_str(), 1).await;
    other_compiler::clear(lineage);
    let mut turn = host.shared.turn(space).await.ok().unwrap();
    let live = turn.slot.live.as_mut().unwrap();
    let id = LineageId(digest(&saved["lineage"]));
    let page = live.core.running(id).unwrap();
    let mut entry = last(live, &page).unwrap();
    entry.build = format!("{}.{RULES}", last_installed_fix());
    entry.starts = 1;
    live.core.record_recompile(id, &entry).unwrap();
    assert!(unfixed(live).contains(&page.plan_hash));

    entry.refused = Some("This compiler gives the same plan".into());
    live.core.record_recompile(id, &entry).unwrap();
    assert!(!unfixed(live).contains(&page.plan_hash));

    entry.build = format!("0.{RULES}");
    live.core.record_recompile(id, &entry).unwrap();
    assert!(unfixed(live).contains(&page.plan_hash));
    drop(turn);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_published_during_a_compile_keeps_its_runnable_plan() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let draft = host.create(None, 9).await;
    let draft = save(&mut host, draft, PAGE, None, 0).await;
    let space = host.create(None, 10).await;
    let lineage = draft["lineage"].as_str().unwrap();
    earlier_greeting(lineage);
    let saved = save(&mut host, space, PAGE, draft["lock"].as_str(), 1).await;
    other_compiler::clear(lineage);
    let id = digest(&saved["lineage"]);
    let (page, _) = versions(&host, space, id).await;
    let shared = host.shared.clone();
    let Ok(Ok(compiled)) = ask(&shared, space, page, false).await else {
        panic!("The stored page must compile");
    };
    assert_ne!(compiled.1.plan_hash, page.plan_hash.0);

    publish(&mut host, space, id, 1).await;
    {
        let mut turn = shared.turn(space).await.ok().unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        assert_eq!(live.core.running(page.lineage), Some(page));
        let installed = finish(&shared, live, page, Ok(compiled), true, Cause::Unfixed).unwrap();
        assert_eq!(installed, None);
        assert_eq!(live.core.running(page.lineage), Some(page));
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_followed_plan_is_replaced_and_comes_back_after_a_restore() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let (first, publisher) = older_release(&mut host, source, 9).await;
    let lineage = first["lineage"].as_str().unwrap().to_owned();
    let (id, plan) = (publisher.lineage, digest(&first["plan_hash"]));
    let backup = root.path().join("backup.sqlite");
    let shared = host.shared.clone();
    let compiler = &shared.following.runtime().compiler;
    let mut followers = vec![];
    for n in [40, 50] {
        let permit = compiler.turn(false).await.unwrap();
        let (space, path) = follower(&mut host, &publisher, n).await;
        let address = host.address(space);
        if followers.is_empty() {
            // Take the backup after installation but before comparison.
            let turn = shared.turn(space).await.ok().unwrap();
            let core = &turn.slot.live.as_ref().unwrap().core;
            let running = core.running(LineageId(id)).unwrap();
            assert!(core.uncompared_release(&running).unwrap());
            let file = layout::locate(&root.path().join("spaces/data"), space).unwrap();
            rusqlite::Connection::open(file.join("space.sqlite"))
                .unwrap()
                .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
                .unwrap();
        }
        drop(permit);
        host.wait_for_compiler(space, plan, "0.0.0").await;
        {
            let turn = shared.turn(space).await.ok().unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            let running = live.core.running(LineageId(id)).unwrap();
            let version = live.core.compiler_version(&running).unwrap();
            assert_eq!(version.as_deref(), Some("0.0.0"));
            assert!(unfixed(live).is_empty());
        }
        if !followers.is_empty() {
            // A new follow keeps the installed plan until its first release.
            let stop = host.client.unfollow(&address, Some(id), [n + 4; 32]);
            committed(stop.await.unwrap());
            host.follow(space, &publisher, Mode::Review, n + 5).await;
        }
        followers.push((space, path));
    }
    host.stop().await;
    let (restored, path) = followers[0].clone();
    drop(shared);

    // This build refuses the plan, and its compiler gives another one.
    let compiles = refuse(&first);
    let mut host = Host::start(root.path()).await;
    let mut replacement = None;
    for (space, path) in &followers {
        shows(&mut host, *space, path, "hello").await;
        let (running, replaced) = versions(&host, *space, id).await;
        assert_eq!(running.actor, HOST);
        assert_eq!(replaced, [(plan, running.plan_hash.0, true)]);
        replacement = Some(running.plan_hash.0);
    }
    let replacement = replacement.unwrap();
    assert_ne!(replacement, plan);
    // The spaces share one compile.
    assert_eq!(compiles.load(Ordering::Relaxed), 1);

    // The follow goes on with the next release.
    other_compiler::clear(&lineage);
    let lock = first["lock"].as_str();
    let text = PAGE.replace("hello", "goodbye");
    let second = release(&mut host, source, &text, lock, 2).await;
    let second = digest(&second["plan_hash"]);
    let address = host.address(restored);
    let applied = host.client.apply(&address, id, Apply::Release(2), [60; 32]);
    committed(applied.await.unwrap());
    shows(&mut host, restored, &path, "goodbye").await;
    let history = [(plan, replacement, true), (replacement, second, false)];
    assert_eq!(versions(&host, restored, id).await.1, history);
    host.stop().await;

    // The record of the second release names the plan that the server made.
    let spaces = root.path().join("spaces");
    Directory::restore_backup(&spaces, restored, &backup, false).unwrap();
    let mut host = Host::start(root.path()).await;
    shows(&mut host, restored, &path, "goodbye").await;
    assert_eq!(versions(&host, restored, id).await.1, history);
    host.stop().await;
    REFUSED.lock().unwrap().remove(&PlanHash(plan));
}

/// Publishes the page with a greeting from an earlier compiler.
async fn older_release(host: &mut Host, space: SpaceId, event: u8) -> (Value, Source) {
    let draft = host.create(None, event).await;
    let draft = save(host, draft, PAGE, None, 0).await;
    let lineage = draft["lineage"].as_str().unwrap();
    earlier_greeting(lineage);
    let first = release(host, space, PAGE, draft["lock"].as_str(), 1).await;
    assert_ne!(first["plan_hash"], draft["plan_hash"]);
    let publisher = Source {
        address: host.address(space),
        lineage: digest(&first["lineage"]),
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };
    (first, publisher)
}

/// Creates a space that follows the older release, and an instance in
/// it. Returns the space and the instance's path.
async fn follower(host: &mut Host, publisher: &Source, event: u8) -> (SpaceId, String) {
    let id = publisher.lineage;
    let space = host.create(Some(id), event).await;
    host.follow(space, publisher, Mode::Review, event + 1).await;
    let address = host.address(space);
    let apply = Apply::Release(1);
    let applied = host.client.apply(&address, id, apply, [event + 2; 32]);
    committed(applied.await.unwrap());
    let verb = at(&address, Entity::SpaceInstance, vec!["instantiate".into()]);
    let args = json!({"lineage": hex(&id), "bindings": {}, "root": false});
    let (verb, event) = (verb.unwrap(), [event + 3; 32]);
    let mut confirm = |_: &Value| Ok(false);
    let made = host.client.call(&verb, args, event, &mut confirm);
    let made = committed(made.await.unwrap());
    let instance = made["instance"].as_str().unwrap();
    let path = instance.rsplit('/').next().unwrap().to_owned();
    shows(host, space, &path, "good morning").await;
    (space, path)
}

/// Copies the stored file of `space`. The server has stopped.
fn back_up(root: &std::path::Path, space: SpaceId) -> std::path::PathBuf {
    let file = layout::locate(&root.join("spaces/data"), space).unwrap();
    let backup = root.join("backup.sqlite");
    rusqlite::Connection::open(file.join("space.sqlite"))
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    backup
}

/// Refuses the plan of `first` from here on. Returns how often the compiler of
/// this build, which gives another plan, has compiled its source.
fn refuse(first: &Value) -> Arc<AtomicUsize> {
    let compiles = Arc::new(AtomicUsize::new(0));
    let count = compiles.clone();
    let lineage = first["lineage"].as_str().unwrap();
    other_compiler::select(lineage, &VERSION.to_string(), move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let plan = PlanHash(digest(&first["plan_hash"]));
    REFUSED.lock().unwrap().insert(plan);
    compiles
}

/// The plan that the stored replacement map of `lineage` starts at.
async fn mapped_from(host: &Host, space: SpaceId, lineage: Hash) -> Hash {
    let turn = host.shared.turn(space).await.ok().unwrap();
    let core = &turn.slot.live.as_ref().unwrap().core;
    let map = core.replacement_map(LineageId(lineage)).unwrap().unwrap();
    *map.first_chunk().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_space_with_a_recompiled_release_takes_the_replacement_pattern() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let (first, publisher) = older_release(&mut host, source, 9).await;
    let (id, plan) = (publisher.lineage, digest(&first["plan_hash"]));
    let (space, path) = follower(&mut host, &publisher, 40).await;
    host.wait_for_compiler(space, plan, "0.0.0").await;
    host.stop().await;
    let backup = back_up(root.path(), space);

    refuse(&first);
    let mut host = Host::start(root.path()).await;
    shows(&mut host, space, &path, "hello").await;
    let (running, _) = versions(&host, space, id).await;
    assert_ne!(running.plan_hash.0, plan);

    // The publisher's statement names the release, and so the refused plan.
    let other = host.create(None, 11).await;
    let text = PAGE.replace("hello", "welcome");
    let next = release(&mut host, other, &text, None, 1).await;
    let (next, wanted) = (digest(&next["lineage"]), digest(&next["plan_hash"]));
    let replacement = Replacement {
        source_space: MlDsa65Did::from_digest(other),
        lineage: next,
        map: Some(ReplacementMap {
            publisher: publisher.publisher.clone(),
            number: 1,
            sinks: vec![],
            verbs: vec![],
        }),
    };
    let address = host.address(source);
    let note = "Use the other one".into();
    let sent = host
        .client
        .deprecate(&address, id, note, Some(replacement), [60; 32]);
    committed(sent.await.unwrap());
    let statement = {
        let turn = host.shared.turn(source).await.ok().unwrap();
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let statements = store.list_release_statements(id).unwrap();
        SignedStatement::decode_stored(&statements.last().unwrap().bytes).unwrap()
    };
    let apply = Apply::Replacement(statement.digest().unwrap());
    let address = host.address(space);
    let applied = host.client.apply(&address, id, apply, [61; 32]);
    committed(applied.await.unwrap());
    assert_eq!(versions(&host, space, next).await.0.plan_hash.0, wanted);
    // The deprecated pattern keeps the plan that the server made. The pairs of
    // the map belong to the release that the publisher signed them for.
    assert_eq!(versions(&host, space, id).await.0, running);
    assert_eq!(mapped_from(&host, space, next).await, plan);
    host.stop().await;

    // A restored space gets both again.
    let spaces = root.path().join("spaces");
    Directory::restore_backup(&spaces, space, &backup, false).unwrap();
    let mut host = Host::start(root.path()).await;
    shows(&mut host, space, &path, "hello").await;
    // The old instance can show its greeting before the replacement is restored.
    let restored = async {
        loop {
            let changed = host.shared.following.compiler_changed.notified();
            {
                let turn = host.shared.turn(space).await.ok().unwrap();
                let core = &turn.slot.live.as_ref().unwrap().core;
                if let Some(running) = core.running(LineageId(next)) {
                    return running.plan_hash.0;
                }
            }
            changed.await;
        }
    };
    let plan_after_restore = tokio::time::timeout(Duration::from_secs(60), restored).await;
    assert_eq!(plan_after_restore.unwrap(), wanted);
    assert_eq!(mapped_from(&host, space, next).await, plan);
    host.stop().await;
    other_compiler::clear(first["lineage"].as_str().unwrap());
    REFUSED.lock().unwrap().remove(&PlanHash(plan));
}
