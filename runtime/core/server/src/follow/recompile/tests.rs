//! Replaces the refused plan of a followed release in two spaces, and restores
//! one of them from a backup from before that.

use super::*;
use crate::{
    directory::{Directory, layout},
    source::other_compiler,
};
use commonfabric_core_address::Entity;
use commonfabric_core_client::{
    Condition, Read, Save, SourceBundle, at, parse_lenient,
    releases::{Apply, Audience, Mode, Publish, Source},
};
use commonfabric_core_ir::plan::{Constant, Literal};
use commonfabric_core_store::history::HOST;
use commonfabric_core_verify::REFUSED;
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
        event_id: [20 + number; 32],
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
    let address = host.address(space);
    let options = Publish {
        audience: (number == 1).then_some(Audience::Everyone),
        base: u64::from(number) - 1,
        offer_source: true,
    };
    let lineage = digest(&saved["lineage"]);
    let event = [30 + number; 32];
    let published = host
        .client
        .publish(&address, lineage, options, event, |_| {});
    committed(published.await.unwrap());
    saved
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_followed_plan_is_replaced_and_comes_back_after_a_restore() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let draft = host.create(None, 9).await;
    let draft = save(&mut host, draft, PAGE, None, 0).await;
    let lineage = draft["lineage"].as_str().unwrap().to_owned();
    // An older compiler gives the plan of the release. It has another text, so
    // that this build does not give the plan that it refuses.
    other_compiler::select(&lineage, "1", |plan| {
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
    let first = release(&mut host, source, PAGE, draft["lock"].as_str(), 1).await;
    assert_ne!(first["plan_hash"], draft["plan_hash"]);
    let (id, plan) = (digest(&first["lineage"]), digest(&first["plan_hash"]));
    let publisher = Source {
        address: host.address(source),
        lineage: id,
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };

    let mut followers = vec![];
    for n in [40, 50] {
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
        host.wait_for_compiler(space, plan, "1").await;
        followers.push((space, path));
    }
    host.stop().await;
    let (restored, path) = followers[0].clone();
    let file = layout::locate(&root.path().join("spaces/data"), restored).unwrap();
    let backup = root.path().join("backup.sqlite");
    rusqlite::Connection::open(file.join("space.sqlite"))
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();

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
