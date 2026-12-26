#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject, role};
use commonfabric_core_store::{binding::Store, events::PrincipalId};

#[test]
fn role_reads_both_entries_on_each_use_and_requires_a_live_entry() {
    let dir = std::env::temp_dir().join(format!("core-roles-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let founder = PrincipalId([1; 32]);
    let actor = PrincipalId([2; 32]);
    let other = PrincipalId([3; 32]);
    let space = SpaceRoles::new(store.members());
    assert_eq!(role(actor, &space), None);
    assert_eq!(role(other, &space), None);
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
    drop(store);
    assert_eq!(role(founder, &space), None);
    assert_eq!(role(actor, &space), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn member_projection_rechecks_row_and_field_labels_after_demotion_and_revocation() {
    use commonfabric_core_exec::runtime::MemberSnapshot;
    use commonfabric_core_identity::MlDsa65Did;
    use commonfabric_core_kernel::{
        Atom, Clearance, LabelDictionary, MemoPosition, make_principal,
    };

    let dir = std::env::temp_dir().join(format!("core-member-labels-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let did = |id: PrincipalId| MlDsa65Did::from_digest(id.0).to_string();
    let owner = PrincipalId([1; 32]);
    let member = PrincipalId([2; 32]);
    store
        .set_member(Subject::Principal(owner), Some(Role::Owner))
        .unwrap();
    let mut labels = LabelDictionary::new();
    let clearance = Clearance::new(
        &make_principal(0, &[Atom::User(did(member))]),
        &[],
        MemoPosition::default(),
    );
    for (role, readable) in [
        (Role::Owner, true),
        (Role::Reader, true),
        (Role::Sender, false),
        (Role::Writer, true),
    ] {
        store
            .set_member(Subject::Principal(member), Some(role))
            .unwrap();
        let projection = MemberSnapshot::project(&store, &did(owner), &mut labels).unwrap();
        assert_eq!(projection.rows.len(), 2);
        assert_eq!(
            MemberSnapshot::project(&store, &did(member), &mut labels).is_ok(),
            readable
        );
        for (_, row) in projection.rows.iter() {
            assert_eq!(
                labels.can_access_id(&clearance, &row.label).unwrap(),
                readable
            );
            let commonfabric_core_exec::Value::Record(fields) = &*row.value else {
                panic!()
            };
            for field in fields.values() {
                assert_eq!(
                    labels.can_access_id(&clearance, &field.label).unwrap(),
                    readable
                );
            }
        }
    }
    store.set_member(Subject::Principal(member), None).unwrap();
    assert!(MemberSnapshot::project(&store, &did(member), &mut labels).is_err());
    let projection = MemberSnapshot::project(&store, &did(owner), &mut labels).unwrap();
    assert_eq!(projection.rows.len(), 1);
    assert!(!labels.can_access_id(&clearance, &projection.label).unwrap());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A reader that asks for one page after the other must miss no member that
/// stays (READ-21), so a change of a role moves no row.
#[test]
fn members_keep_their_places_when_a_role_changes() {
    use commonfabric_core_exec::runtime::{MemberSnapshot, SpaceMember};
    use commonfabric_core_kernel::LabelDictionary;

    let member = |subject: Option<u8>, role| SpaceMember {
        id: commonfabric_core_ir::identity::Id::from_bytes([subject.unwrap_or(9); 32]),
        subject: subject.map(|n| [n; 32]),
        role,
    };
    let labels = LabelDictionary::new();
    let order = |entries: &[SpaceMember]| {
        let snapshot = MemberSnapshot::new(entries, labels.public());
        let rows = snapshot.rows.iter();
        rows.map(|(id, _)| id.as_bytes()[0]).collect::<Vec<_>>()
    };
    let everyone = member(None, Role::Reader);
    let before = [
        everyone.clone(),
        member(Some(3), Role::Owner),
        member(Some(1), Role::Reader),
        member(Some(2), Role::Writer),
    ];
    // The store lists the entry that changed last at the end.
    let after = [
        everyone,
        member(Some(3), Role::Owner),
        member(Some(2), Role::Writer),
        member(Some(1), Role::Writer),
    ];
    assert_eq!(order(&before), [1, 2, 3, 9]);
    assert_eq!(order(&after), order(&before));
}
