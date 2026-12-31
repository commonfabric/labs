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

#[test]
fn group_entries_survive_backup_and_authority_replay_without_admitting_a_reader() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let backup = dir.path().join("backup");
    let owner = Subject::Principal(PrincipalId([1; 32]));
    let reader = PrincipalId([2; 32]);
    let mut store = Store::open(&path).unwrap();
    store.set_member(owner, Some(Role::Owner)).unwrap();
    let original = store.members().entry(owner);
    store.park().unwrap();

    // The narrow table is present in a space from a deployment that accepts
    // only principal keys and the empty key.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE members RENAME TO saved;
         CREATE TABLE members (
            subject BLOB PRIMARY KEY CHECK(length(subject) IN (0,32)),
            role INTEGER NOT NULL CHECK(role BETWEEN 0 AND 3 AND (length(subject)=32 OR role<3)),
            changed_at INTEGER NOT NULL CHECK(changed_at>0)) WITHOUT ROWID;
         INSERT INTO members SELECT * FROM saved;
         DROP TABLE saved;",
        )
        .unwrap();
    let mut store = Store::open_locked(&path, None, true).unwrap();
    let mut records = store.authority_records().unwrap();
    let groups = [
        Group::Members {
            space: reader.0,
            at_least: Role::Reader,
        },
        Group::List {
            space: reader.0,
            instance: [4; 32],
            side: Side::Output,
            list: 17,
        },
    ];
    for (i, group) in groups.into_iter().enumerate() {
        let subject = Subject::Group(group);
        assert!(store.set_member(subject, Some(Role::Writer)).is_err());
        let position = 2 + i as u64;
        records.push(AuthorityRecord {
            origin: records[0].origin,
            position,
            change: Some(Change {
                position,
                entry_id: [position as u8; 16],
                actor: Some(PrincipalId([1; 32])),
                subject,
                before: None,
                after: Some(Role::Writer),
                cause: Cause::Grant,
                evidence: None,
                pattern: None,
            }),
            invitation: None,
        });
    }
    let journal = encode(&records).unwrap();
    let records: Vec<AuthorityRecord> = decode(&journal).unwrap();
    store.restore_authority(&records[..2]).unwrap();
    store.park().unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let mut restored = Store::open(&backup).unwrap();
    assert_eq!(restored.authority_records().unwrap(), &records[..2]);
    restored.restore_authority(&records).unwrap();
    restored.park().unwrap();
    let restored = Store::open(&backup).unwrap();
    assert_eq!(restored.members().entry(owner), original);
    assert_eq!(restored.authority_records().unwrap(), records);
    assert_eq!(restored.members().snapshot().unwrap().len(), 3);
    for (group, change) in groups
        .into_iter()
        .zip(&restored.member_changes().unwrap()[1..])
    {
        let entry = restored.members().entry(Subject::Group(group)).unwrap();
        assert_eq!(change.entry_id, entry.id);
        assert_eq!(entry.member.role, Role::Writer);
    }
    assert_eq!(restored.members().me(reader), None);
    assert_eq!(
        restored.members().entries(reader).unwrap(),
        Some((None, None))
    );
}

#[test]
fn group_keys_require_the_tag_width_and_role_or_list_side() {
    for key in [vec![0; 34], vec![1; 33], vec![2; 69], vec![3; 70]] {
        assert!(Subject::decode(&key).is_err());
    }
    let mut space = [1; 34];
    space[33] = 4;
    assert!(Subject::decode(&space).is_err());
    let mut list = [2; 70];
    list[65] = 3;
    assert!(Subject::decode(&list).is_err());
}

#[test]
fn a_parked_request_uses_the_roles_at_its_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let owner = Subject::Principal(PrincipalId([1; 32]));
    let requester = Subject::Principal(PrincipalId([2; 32]));
    store.set_member(owner, Some(Role::Owner)).unwrap();
    store.set_member(requester, Some(Role::Writer)).unwrap();
    let pinned = crate::binding::ParkedRead::open(&path).unwrap();
    let grant = store.last_member_change().unwrap().unwrap();
    store.set_member(requester, None).unwrap();
    let revoke = store.last_member_change().unwrap().unwrap();
    assert_eq!(grant.entry_id, revoke.entry_id);
    let before = pinned.snapshot().request_members().unwrap();
    assert_eq!(before.get(requester).unwrap().role, Role::Writer);
    assert_eq!(before.entry(requester).unwrap().id, grant.entry_id);
    let after = crate::binding::ParkedRead::open(&path).unwrap();
    let members = after.snapshot().request_members().unwrap();
    assert_eq!(members.get(requester), None);
    assert_eq!(members.get(owner).unwrap().role, Role::Owner);
}
