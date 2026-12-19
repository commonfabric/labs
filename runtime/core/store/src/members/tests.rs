use super::*;

#[test]
fn invalid_changes_preserve_the_owner_and_position() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let founder = Subject::Principal(PrincipalId([0; 32]));
    store.set_member(founder, Some(Role::Owner)).unwrap();
    assert!(
        store
            .set_member(Subject::Everyone, Some(Role::Owner))
            .is_err()
    );
    assert!(store.set_member(founder, Some(Role::Writer)).is_err());
    assert!(store.set_member(founder, None).is_err());
    assert_eq!(store.members().get(Subject::Everyone), None);
    assert_eq!(store.members().get(founder).unwrap().role, Role::Owner);
    assert_eq!(store.member_changes().unwrap().len(), 1);
    let db = rusqlite::Connection::open(store.path()).unwrap();
    assert!(
        db.execute("INSERT INTO members VALUES(x'',3,2)", [])
            .is_err()
    );
}

#[test]
fn migration_assigns_one_id_per_continuous_grant() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let member = Subject::Principal(PrincipalId([1; 32]));
    store
        .set_member(Subject::Principal(PrincipalId([0; 32])), Some(Role::Owner))
        .unwrap();
    for role in [
        Some(Role::Sender),
        Some(Role::Reader),
        None,
        Some(Role::Writer),
    ] {
        store.set_member(member, role).unwrap();
    }
    let original = store.member_changes().unwrap();
    store.park().unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE authority_log")
        .unwrap();
    let store = Store::open(&path).unwrap();
    let changes = store.member_changes().unwrap();
    assert_eq!(changes.len(), 5);
    assert_eq!(changes.len(), original.len());
    for (reconstructed, prior) in changes.iter().zip(original) {
        assert_eq!(reconstructed.entry_id, prior.entry_id);
    }
    assert_eq!(changes[1].entry_id, changes[2].entry_id);
    assert_eq!(changes[2].entry_id, changes[3].entry_id);
    assert_ne!(changes[3].entry_id, changes[4].entry_id);
    assert_eq!(
        store.members().entry(member).unwrap().id,
        changes[4].entry_id
    );
    store.park().unwrap();
    assert_eq!(
        Store::open(&path).unwrap().member_changes().unwrap(),
        changes
    );
}
