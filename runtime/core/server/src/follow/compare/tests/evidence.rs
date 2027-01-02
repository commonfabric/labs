//! Which functions of a saved pattern and of a followed release have evidence,
//! and when the copies that open pages use have it.

use super::{privacy::release, *};
use crate::{directory::layout, exec_core::fixture};
use commonfabric_core_client::{Entity, at};
use commonfabric_core_compiler::{PlanLock, VERSION};
use serde_json::json;
use socket::key;
use std::collections::BTreeSet;

#[allow(dead_code)]
#[expect(
    clippy::duplicate_mod,
    reason = "Shares the loopback browser protocol with the directory tests"
)]
#[path = "../../../../tests/support/socket.rs"]
mod socket;

/// A policy names the function `tally` and the handler `publish`.
const POLL: &str = include_str!("../../../../tests/fixtures/released-total.tsx");

/// The functions that have evidence, in the copy of a plan that the space keeps
/// or would verify now. Returns nothing if it `keeps` none.
async fn evidence(host: &Host, space: SpaceId, plan: Hash, kept: bool) -> Option<Vec<String>> {
    let plan = PlanHash(plan);
    let mut turn = host.shared.turn(space).await.ok().unwrap();
    turn.slot.wake(&host.shared, space).unwrap();
    let live = turn.slot.live.as_ref().unwrap();
    let plans = &live.application.plans;
    let copy = if kept {
        plans.current(plan, &[plan].into())?
    } else {
        let bytes = live.core.executable_bytes(plan).unwrap().unwrap();
        plans.plan(live.core.store(), plan, &bytes).unwrap()?
    };
    let plan = copy.verified();
    let named = |endorsed: bool| -> BTreeSet<String> {
        let functions = plan.interface.transformations.iter();
        functions
            .filter(|(id, _)| !endorsed || plan.endorsed_operation(**id).is_some())
            .map(|(_, op)| String::from_utf8(op.symbol.index_key().to_vec()).unwrap())
            .collect()
    };
    assert_eq!(named(false), ["publish".into(), "tally".into()].into());
    Some(named(true).into_iter().collect())
}

async fn has_evidence(host: &Host, space: SpaceId, plan: Hash) -> bool {
    let functions = evidence(host, space, plan, false).await.unwrap();
    assert!(
        functions.is_empty() || functions == ["tally"],
        "{functions:?}"
    );
    !functions.is_empty()
}

fn hash(value: &serde_json::Value) -> Hash {
    crate::auth::decode_hex(value.as_str().unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_plan_has_evidence_if_its_record_names_a_compiler() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let space = host.create(None, 10).await;
    let address = host.address(space);
    let saved = release(&mut host, &address, POLL, None, 11, 0).await;
    let plan = hash(&saved["plan_hash"]);
    assert!(has_evidence(&host, space, plan).await);
    host.stop().await;

    let current = VERSION.to_string();
    let file = layout::locate(&root.path().join("spaces/data"), space).unwrap();
    for (version, expected) in [
        (Some(current.as_str()), true),
        (Some("1"), true),
        (Some("0.0.0"), false),
        (Some("release"), false),
        (None, false),
    ] {
        let store = rusqlite::Connection::open(file.join("space.sqlite")).unwrap();
        let record = "UPDATE plans SET compiler_version = ? WHERE hash = ?";
        let changed = store.execute(record, rusqlite::params![version, plan]);
        assert_eq!(changed.unwrap(), 1);
        drop(store);
        let host = Host::start(root.path()).await;
        assert_eq!(
            has_evidence(&host, space, plan).await,
            expected,
            "{version:?}"
        );
        host.stop().await;
    }

    // A copy that the space keeps without evidence is not used once there is a
    // record.
    let host = Host::start(root.path()).await;
    assert!(!has_evidence(&host, space, plan).await);
    {
        let mut turn = host.shared.turn(space).await.ok().unwrap();
        let core = &mut turn.slot.live.as_mut().unwrap().core;
        let record = core.record_compiler(PlanHash(plan), &[], [0; 32], "1");
        record.unwrap();
    }
    assert_eq!(evidence(&host, space, plan, true).await, Some(vec![]));
    assert!(has_evidence(&host, space, plan).await);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_has_evidence_once_its_source_gives_its_plan() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let address = host.address(source);
    let first = release(&mut host, &address, POLL, None, 11, 0).await;
    let lineage = first["lineage"].as_str().unwrap();
    let (id, plan) = (hash(&first["lineage"]), hash(&first["plan_hash"]));
    let publisher = Source {
        address,
        lineage: id,
        publisher: key(1).did().clone(),
    };

    // This server's compiler gives another plan for the source.
    other_compiler::select(lineage, "1000", |plan| {
        for constant in &mut plan.constants {
            if let Constant::Value {
                value: Literal::String { value },
                ..
            } = constant
                && *value == "two".into()
            {
                *value = "three".into();
            }
        }
    });
    let space = host.create(Some(id), 15).await;
    host.follow(space, &publisher, Mode::Review, 16).await;
    let address = host.address(space);
    let apply = host.client.apply(&address, id, Apply::Release(1), [17; 32]);
    committed(apply.await.unwrap());
    let verb = at(&address, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
    let args = json!({"lineage": lineage, "bindings": {}, "root": false});
    let mut confirm = |_: &serde_json::Value| Ok(false);
    let made = host.client.call(&verb, args, [18; 32], &mut confirm);
    let made = committed(made.await.unwrap());
    let instance = parse_lenient(made["instance"].as_str().unwrap(), None).unwrap();
    let Some(Entity::Row(instance)) = instance.entity().cloned() else {
        panic!("{instance:?}")
    };
    assert_eq!(host.compared(plan).await, None);
    // The space that saved the plan has evidence, and does not share it.
    assert!(has_evidence(&host, source, plan).await);
    assert!(!has_evidence(&host, space, plan).await);
    host.stop().await;

    // The next build gives the plan, but has not compiled the source yet.
    other_compiler::clear(lineage);
    let host = Host::start(root.path()).await;
    let shared = host.shared.clone();
    let compiler = shared.following.runtime().compiler.turn(true).await;
    let lock = PlanLock::parse(first["lock"].as_str().unwrap()).unwrap();
    let view = lock.views.active["entry#Poll.[UI]"];
    let open = async || {
        let tab = socket::authenticate_url(format!("ws://{}/ws", host.authority), 1).await;
        socket::subscription(tab, space.to_vec(), instance.to_vec(), true, view).await
    };
    let page = open().await;
    assert!(!has_evidence(&host, space, plan).await);
    assert_eq!(evidence(&host, space, plan, true).await, Some(vec![]));
    let serves = async || {
        let turn = shared.turn(space).await.ok().unwrap();
        turn.slot.live.as_ref().unwrap().engine.is_some()
    };
    assert!(serves().await);

    // The engine that serves the page with this copy ends, and the next one
    // uses a copy with evidence.
    let compared = shared.following.compiler_changed.notified();
    drop(compiler);
    let compared = tokio::time::timeout(Duration::from_secs(60), compared);
    compared.await.unwrap();
    assert!(!serves().await);
    let again = open().await;
    let kept = evidence(&host, space, plan, true).await;
    assert_eq!(kept, Some(vec!["tally".into()]));
    drop((page, again, shared));
    host.stop().await;

    let host = Host::start(root.path()).await;
    assert!(has_evidence(&host, space, plan).await);
    host.stop().await;
}

/// The evidence itself stays on the server, so it does not keep a page from
/// opening that shows what such a function made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_shows_what_a_function_with_evidence_made() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let space = host.create(None, 10).await;
    let address = host.address(space);
    let saved = release(&mut host, &address, POLL, None, 11, 0).await;
    assert!(has_evidence(&host, space, hash(&saved["plan_hash"])).await);
    let verb = at(&address, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
    let args = json!({"lineage": saved["lineage"], "bindings": {}, "root": false});
    let mut confirm = |_: &serde_json::Value| Ok(false);
    let made = host.client.call(&verb, args, [18; 32], &mut confirm);
    let made = committed(made.await.unwrap());
    let instance = parse_lenient(made["instance"].as_str().unwrap(), None).unwrap();
    let Some(Entity::Row(instance)) = instance.entity().cloned() else {
        panic!("{instance:?}")
    };
    let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
    let view = lock.views.active["entry#Poll.[UI]"];
    let tab = socket::authenticate_url(format!("ws://{}/ws", host.authority), 1).await;
    socket::subscription(tab, space.to_vec(), instance.to_vec(), true, view).await;
    host.stop().await;
}
