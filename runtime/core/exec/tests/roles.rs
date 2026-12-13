#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject, role};
use commonfabric_core_store::{binding::Store, events::PrincipalId};

#[test]
fn role_reads_both_entries_on_each_use_and_only_falls_back_before_genesis() {
    let dir = std::env::temp_dir().join(format!("core-roles-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let founder = PrincipalId([1; 32]);
    let actor = PrincipalId([2; 32]);
    let other = PrincipalId([3; 32]);
    let space = SpaceRoles::provisioned([other])
        .with_owner(actor)
        .with_members(store.members());
    assert_eq!(role(actor, &space), Some(Role::Owner));
    assert_eq!(role(other, &space), Some(Role::Writer));
    store
        .set_member(Subject::Principal(founder), Some(Role::Owner))
        .unwrap();
    assert_eq!(role(actor, &space), None);
    assert_eq!(role(other, &space), None);
    let roles = [
        None,
        Some(Role::Sender),
        Some(Role::Reader),
        Some(Role::Writer),
        Some(Role::Owner),
    ];
    for own in roles {
        store.set_member(Subject::Principal(actor), own).unwrap();
        for &everyone in &roles[..4] {
            store.set_member(Subject::Everyone, everyone).unwrap();
            assert_eq!(role(actor, &space), own.max(everyone));
            assert_eq!(role(other, &space), everyone);
            assert_eq!(role(founder, &space), Some(Role::Owner));
        }
    }
    store.set_member(Subject::Principal(actor), None).unwrap();
    assert_eq!(role(actor, &space), Some(Role::Writer));
    store.set_member(Subject::Everyone, None).unwrap();
    assert_eq!(role(actor, &space), None);
    let personal = SpaceRoles::home(founder).with_members(store.members());
    store
        .set_member(Subject::Principal(actor), Some(Role::Owner))
        .unwrap();
    assert_eq!(role(founder, &personal), Some(Role::Owner));
    assert_eq!(role(actor, &personal), None);
    drop(store);
    assert_eq!(role(founder, &space), None);
    assert_eq!(role(actor, &space), None);
    std::fs::remove_dir_all(dir).unwrap();
}
