//! Replaces the refused plan of a followed release in two spaces, and restores
//! one of them from a backup from before that.

use super::*;
use crate::{
    connectors::{Connector, Delivery, Registry, Reply, SinkBinding},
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
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::SiteId,
    plan::{Constant, EffectId, Literal},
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
    let event = [30 + number; 32];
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
            last = match host.client.read_named(&address, Read::default()).await {
                Ok(read) => read.to_string(),
                Err(error) => format!("{error:?}"),
            };
            if last.contains(text) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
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

/// A registry with one binding for `plan`.
fn bound(plan: PlanHash) -> Registry {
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
    let spec = SinkSpec {
        sink_id: [7; 32],
        ceiling: vec![],
        integrity: vec![],
        response_confidentiality: vec![],
        repeatable: false,
        idempotent: true,
        max_retries: 0,
        max_response_bytes: 4096,
    };
    let binding = SinkBinding {
        plan,
        effect: EffectId(0),
        name: "save".into(),
        site: SiteId([1; 32]),
        grant: [7; 32],
        lifetime: Duration::from_secs(60),
        demand_installer: None,
    };
    let mut registry = Registry::default();
    registry.register(spec, Unused, vec![binding]).unwrap();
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

        // The binding names one plan, and could name any plan of the space.
        live.application.effects = Arc::new(bound(PROPOSALS.hash()));
        assert_eq!(
            wanted(&shared, rt, live, &page, Cause::Outdated).unwrap(),
            None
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
    let draft = host.create(None, 9).await;
    let draft = save(&mut host, draft, PAGE, None, 0).await;
    let lineage = draft["lineage"].as_str().unwrap().to_owned();
    earlier_greeting(&lineage);
    let first = release(&mut host, source, PAGE, draft["lock"].as_str(), 1).await;
    assert_ne!(first["plan_hash"], draft["plan_hash"]);
    let (id, plan) = (digest(&first["lineage"]), digest(&first["plan_hash"]));
    let publisher = Source {
        address: host.address(source),
        lineage: id,
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };

    let backup = root.path().join("backup.sqlite");
    let shared = host.shared.clone();
    let compiler = &shared.following.runtime().compiler;
    let mut followers = vec![];
    for n in [40, 50] {
        let permit = compiler.turn(false).await.unwrap();
        let space = host.create(Some(id), n).await;
        host.follow(space, &publisher, Mode::Review, n + 1).await;
        let address = host.address(space);
        let apply = Apply::Release(1);
        let applied = host.client.apply(&address, id, apply, [n + 2; 32]);
        committed(applied.await.unwrap());
        let verb = at(&address, Entity::SpaceInstance, vec!["instantiate".into()]);
        let args = json!({"lineage": lineage, "bindings": {}, "root": false});
        let (verb, event) = (verb.unwrap(), [n + 3; 32]);
        let mut confirm = |_: &Value| Ok(false);
        let made = host.client.call(&verb, args, event, &mut confirm);
        let made = committed(made.await.unwrap());
        let instance = made["instance"].as_str().unwrap();
        let path = instance.rsplit('/').next().unwrap().to_owned();
        shows(&mut host, space, &path, "good morning").await;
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
    let compiles = Arc::new(AtomicUsize::new(0));
    let count = compiles.clone();
    other_compiler::select(&lineage, &VERSION.to_string(), move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    REFUSED.lock().unwrap().insert(PlanHash(plan));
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
