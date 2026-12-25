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

fn plan(space: &SpacePlans, store: &Store, hash: PlanHash, bytes: &[u8]) -> Option<Arc<PlanAsset>> {
    space.plan(store, hash, bytes).unwrap()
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
    let load = |n: usize| plan(&space, &store, plans[n].0, &plans[n].1).unwrap();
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
    let session = plan(&space, &store, hash, &bytes).unwrap();
    let (other, code) = stored(2);
    plan(&space, &store, other, &code).unwrap();
    server.sweep();
    assert_eq!(kept(&server), 1);
    assert!(Arc::ptr_eq(
        &session,
        &plan(&space, &store, hash, &bytes).unwrap()
    ));

    drop(session);
    server.sweep();
    assert_eq!(kept(&server), 0);
    assert!(space.verified(hash, &bytes).is_none());
}

#[test]
fn each_space_keeps_its_own_copy() {
    let store = Store::open_in_memory().unwrap();
    let server = server(0);
    let [first, second] = [(); 2].map(|_| SpacePlans::new(server.clone()));
    let (hash, bytes) = stored(1);
    let session = plan(&first, &store, hash, &bytes).unwrap();
    assert!(second.verified(hash, &bytes).is_none());
    let other = plan(&second, &store, hash, &bytes).unwrap();
    assert!(!Arc::ptr_eq(&session, &other));
    assert_eq!(kept(&server), 2);

    // The session of the first space does not hold the copy of the second.
    drop(other);
    server.sweep();
    assert!(second.verified(hash, &bytes).is_none());
    assert!(first.verified(hash, &bytes).is_some());
}

#[test]
fn the_plans_of_a_closed_space_are_removed() {
    let store = Store::open_in_memory().unwrap();
    let server = server(8);
    let space = SpacePlans::new(server.clone());
    let (hash, bytes) = stored(1);
    plan(&space, &store, hash, &bytes).unwrap();
    server.sweep();
    assert_eq!(kept(&server), 1);
    drop(space);
    server.sweep();
    assert_eq!(kept(&server), 0);
}

#[test]
fn other_code_under_a_known_hash_is_refused() {
    let store = Store::open_in_memory().unwrap();
    let space = SpacePlans::default();
    let (hash, bytes) = stored(1);
    let first = plan(&space, &store, hash, &bytes).unwrap();
    let (_, other) = stored(2);
    assert!(space.verified(hash, &other).is_none());
    assert!(plan(&space, &store, hash, &other).is_none());
    assert!(space.declared(&store, hash, &other).is_none());
    assert!(Arc::ptr_eq(
        &first,
        &plan(&space, &store, hash, &bytes).unwrap()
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
    for _ in 0..2 {
        assert!(space.plan(&store, hash, &bytes).unwrap().is_none());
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
fn only_an_intact_plan_that_does_not_decode_is_refused() {
    let store = Store::open_in_memory().unwrap();
    let space = SpacePlans::default();
    // A build without the form of this plan stops at its first bytes.
    let mut bytes = stored(1).1;
    bytes[0] ^= 1;
    let hash = PlanHash(commonfabric_core_ir::bundle::content_hash(&bytes));
    let damaged = PlanHash([7; 32]);
    for key in [hash, damaged] {
        assert!(space.plan(&store, key, &bytes).unwrap().is_none());
        assert!(space.declared(&store, key, &bytes).is_none());
    }
    assert!(space.refusal(hash).is_some());
    assert!(space.refusal(damaged).is_none());
}

#[test]
fn a_plan_reaches_the_plans_that_it_links() {
    use commonfabric_core_ir::plan::{
        SiteId, SubPlanMode, SubPlanUse, SubPlanUseId, TemplateId, TemplateNode,
    };
    let space = SpacePlans::default();
    let (part, bytes) = stored(1);
    let library = InstalledPlan::install_with_imports(&bytes, part, &[]).unwrap();
    let mut plan = crate::exec_core::fixture::fixture();
    let site = SubPlanUseId(4);
    plan.sub_plans.insert(
        site,
        SubPlanUse {
            site: SiteId([13; 32]),
            target: SubPlanTarget::Plan { hash: part },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    let application = TemplateNode::Application {
        sub_plan: site,
        bindings: Default::default(),
    };
    template.root = TemplateNode::Fragment {
        children: vec![template.root.clone(), application],
    };
    let bytes = encode_executable(&plan).unwrap();
    let root = executable_hash(&plan).unwrap();
    let installed = InstalledPlan::install_with_imports(&bytes, root, &[&library]).unwrap();
    space.keep(
        root,
        PlanAsset::new(bytes.into(), installed, Parts::default()),
    );
    assert!(space.reaches(root, &[part].into()));
    assert!(space.reaches(part, &[part].into()));
    assert!(!space.reaches(root, &[stored(2).0].into()));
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
