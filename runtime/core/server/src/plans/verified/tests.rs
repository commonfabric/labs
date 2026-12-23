use super::*;
use commonfabric_core_ir::plan::{LineageId, encode_executable};

/// A plan of its own lineage, with its stored form.
fn stored(lineage: u8) -> (PlanHash, Vec<u8>) {
    let mut plan = crate::exec_core::fixture::fixture();
    plan.header.lineage = LineageId([lineage; 32]);
    let bytes = encode_executable(&plan).unwrap();
    (executable_hash(&plan).unwrap(), bytes)
}

/// A server that keeps `idle` plans of the fixture's size.
fn server(idle: usize) -> Arc<VerifiedPlans> {
    let size = estimate(stored(0).1.len());
    Arc::new(VerifiedPlans::with_limit(idle * size))
}

fn kept(server: &VerifiedPlans) -> usize {
    server.plans.lock().unwrap().len()
}

#[test]
fn the_plan_used_least_recently_is_removed_first() {
    let store = Store::open_in_memory().unwrap();
    let server = server(2);
    let space = SpacePlans::new(server.clone());
    let plans = [1, 2, 3, 4].map(stored);
    let load = |n: usize| space.plan(&store, plans[n].0, &plans[n].1).unwrap();
    let held = |n: usize| space.verified(plans[n].0, &plans[n].1).is_some();
    load(0);
    load(1);
    load(2);
    // The plan that was just loaded is in use while the server makes room.
    assert_eq!(kept(&server), 3);
    assert!(held(0));
    load(3);
    assert!(!held(1));
    assert!(held(0) && held(2) && held(3));

    // The next use of a removed plan decodes and verifies it again.
    let again = load(1);
    assert_eq!(again.verified().hash(), plans[1].0);
}

#[test]
fn a_plan_in_use_stays_and_does_not_count_against_the_limit() {
    let store = Store::open_in_memory().unwrap();
    let server = server(0);
    let space = SpacePlans::new(server.clone());
    let (hash, bytes) = stored(1);
    let session = space.plan(&store, hash, &bytes).unwrap();
    let (other, code) = stored(2);
    space.plan(&store, other, &code).unwrap();
    server.sweep();
    assert_eq!(kept(&server), 1);
    assert!(Arc::ptr_eq(
        &session,
        &space.plan(&store, hash, &bytes).unwrap()
    ));

    drop(session);
    server.sweep();
    assert_eq!(kept(&server), 0);
    assert!(space.verified(hash, &bytes).is_none());
}

#[test]
fn spaces_share_a_copy_that_each_has_verified() {
    let store = Store::open_in_memory().unwrap();
    let server = server(8);
    let [first, second] = [(); 2].map(|_| SpacePlans::new(server.clone()));
    let (hash, bytes) = stored(1);
    let plan = first.plan(&store, hash, &bytes).unwrap();
    assert!(second.verified(hash, &bytes).is_none());
    assert!(Arc::ptr_eq(
        &plan,
        &second.plan(&store, hash, &bytes).unwrap()
    ));
    assert!(second.verified(hash, &bytes).is_some());

    // Nothing remembers the plan once both spaces have closed.
    drop((plan, first, second));
    assert_eq!(kept(&server), 1);
    server.sweep();
    assert_eq!(kept(&server), 0);
}

#[test]
fn other_code_under_a_known_hash_is_refused() {
    let store = Store::open_in_memory().unwrap();
    let space = SpacePlans::default();
    let (hash, bytes) = stored(1);
    let plan = space.plan(&store, hash, &bytes).unwrap();
    let (_, other) = stored(2);
    assert!(space.verified(hash, &other).is_none());
    assert!(space.plan(&store, hash, &other).is_none());
    assert!(space.declared(&store, hash, &other).is_none());
    assert!(Arc::ptr_eq(
        &plan,
        &space.plan(&store, hash, &bytes).unwrap()
    ));
}

#[test]
fn a_plan_that_fails_the_checks_still_has_declarations() {
    let store = Store::open_in_memory().unwrap();
    let space = SpacePlans::default();
    let mut plan = crate::exec_core::fixture::fixture();
    plan.views.clear();
    let bytes = encode_executable(&plan).unwrap();
    let hash = executable_hash(&plan).unwrap();
    assert!(space.plan(&store, hash, &bytes).is_none());
    for _ in 0..2 {
        for declared in [
            space.declared(&store, hash, &bytes),
            space.declared_in_snapshot(hash, &bytes),
        ] {
            let declared = declared.unwrap();
            assert!(matches!(declared, Declared::Decoded(_)));
            assert_eq!(declared.header.lineage, plan.header.lineage);
        }
    }
}

#[test]
fn a_plan_read_inside_a_snapshot_is_kept() {
    let space = SpacePlans::default();
    let (hash, bytes) = stored(1);
    let declared = space.declared_in_snapshot(hash, &bytes).unwrap();
    let Declared::Verified(plan) = declared else {
        panic!("the plan was not verified")
    };
    assert!(Arc::ptr_eq(&plan, &space.verified(hash, &bytes).unwrap()));
}
