//! Exercises the invitation plane across transaction, restart and restore
//! boundaries with a real SQLite file and directory restore records.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{fs, path::Path};

use commonfabric_core_store::{
    binding::{Error, ParkedRead, Store},
    events::PrincipalId,
    history::{Input, recover},
    invitations::{
        Actor, ChangeCause, InvitationId, InvitationPreview, Issue, MembershipChange,
        RedeemFailure, Redeemed, Review, Settings, State, invitations, issue_invitation,
        membership_change, preview_invitation, redeem_invitation, redemptions, withdraw_invitation,
    },
    members::{Role, Subject},
    park::{ParkedSpace, SpaceLifecycle},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const A: PrincipalId = PrincipalId([2; 32]);
const B: PrincipalId = PrincipalId([3; 32]);
const C: PrincipalId = PrincipalId([4; 32]);
const SPACE: [u8; 32] = [5; 32];
const SECRET: &[u8] = b"link-only-secret-12345";
const ID: InvitationId = [7; 16];
const OPEN: InvitationId = [8; 16];
const ON: Settings = Settings {
    invitation_by_secret: true,
    max_lifetime_ms: 100,
};
const OFF: Settings = Settings {
    invitation_by_secret: false,
    ..ON
};
const REFUSED: Result<Redeemed, RedeemFailure> = Err(RedeemFailure::UniformNotFound);

fn setup(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("space")).unwrap();
    grant(&mut store, OWNER, Some(Role::Owner));
    store
}

fn grant(store: &mut Store, principal: PrincipalId, role: Option<Role>) {
    store
        .set_member(Subject::Principal(principal), role)
        .unwrap();
}

fn reviewed(mut issue: Issue) -> Issue {
    issue.reviewed = Some(Review {
        role: issue.role,
        addressee: issue.addressee,
        max_uses: issue.max_uses,
        expires_at_ms: issue.expires_at_ms,
        space_name: issue.space_name.clone(),
        inviter_name: issue.inviter_name.clone(),
        shows_member_access: true,
    });
    issue
}

fn addressed() -> Issue {
    reviewed(Issue {
        issuer: OWNER,
        acts_for: false,
        id: ID,
        role: Role::Writer,
        addressee: Some(A),
        max_uses: 1,
        expires_at_ms: 101,
        note: "Join us".into(),
        space_name: None,
        inviter_name: None,
        reviewed: None,
    })
}

fn open(uses: u32) -> Issue {
    reviewed(Issue {
        id: OPEN,
        addressee: None,
        role: Role::Reader,
        max_uses: uses,
        ..addressed()
    })
}

fn issue(store: &mut Store, request: Issue) {
    let secret = request.addressee.is_none().then_some(SECRET);
    issue_invitation(store, SPACE, (request, secret), ON, 1).unwrap();
}

fn redeem(
    store: &mut Store,
    principal: PrincipalId,
    id: InvitationId,
    now: i64,
) -> Result<Redeemed, RedeemFailure> {
    redeem_invitation(
        store,
        SPACE,
        principal,
        id,
        (id == OPEN).then_some(SECRET),
        now,
    )
}

fn actor(principal: PrincipalId) -> Actor {
    Actor {
        principal,
        acts_for: false,
    }
}

#[test]
fn preview_names_survive_reopen_and_authority_replay_with_unnamed_invitations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    drop(setup(dir.path()));
    let backup = fs::read(&path).unwrap();
    let mut store = Store::open(&path).unwrap();
    issue(&mut store, addressed());
    drop(store);
    // Reopen a projection with the original columns and an unnamed journal entry.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE invitations DROP COLUMN space_name;
         ALTER TABLE invitations DROP COLUMN inviter_name;",
        )
        .unwrap();
    let mut lifecycle = SpaceLifecycle::new(ParkedSpace::new(&path));
    lifecycle.open_space(0, |_| Ok(())).unwrap();
    drop(lifecycle);
    Connection::open(&path)
        .unwrap()
        .prepare("SELECT space_name, inviter_name FROM invitations")
        .unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        preview_invitation(&store, SPACE, actor(A), ID, None, None, 2)
            .unwrap()
            .space_name,
        None
    );
    let name = "🌻".repeat(200);
    issue(
        &mut store,
        reviewed(Issue {
            space_name: Some(name.clone()),
            inviter_name: Some("Zoë".into()),
            ..open(1)
        }),
    );
    let records = store.authority_records().unwrap();
    drop(store);
    for restore in [false, true] {
        if restore {
            fs::write(&path, &backup).unwrap();
        }
        let mut store = Store::open(&path).unwrap();
        if restore {
            store.restore_authority(&records).unwrap();
        }
        assert!(store.authority_records().unwrap() == records);
        let old = preview_invitation(&store, SPACE, actor(A), ID, None, None, 2).unwrap();
        assert_eq!((old.space_name, old.inviter_name), (None, None));
        let named =
            preview_invitation(&store, SPACE, actor(A), OPEN, Some(SECRET), None, 2).unwrap();
        assert_eq!(named.issuer, OWNER);
        assert_eq!(named.space_name.as_ref(), Some(&name));
        assert_eq!(named.inviter_name.as_deref(), Some("Zoë"));
    }
}

fn legacy_invitations(dir: &Path, extra: u32) {
    let path = dir.join("space");
    let mut store = setup(dir);
    issue(
        &mut store,
        reviewed(Issue {
            space_name: Some("Garden".into()),
            ..addressed()
        }),
    );
    drop(store);
    let db = Connection::open(&path).unwrap();
    let schema: String = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='invitations'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    // Leave an interrupted copy whose registered name has since changed.
    // Five hundred two-byte characters push each WITHOUT ROWID record
    // onto an overflow page, exceeding one WAL turn before the issuer index.
    db.execute_batch(&format!(
        "{};
         INSERT INTO wide_invitations SELECT * FROM invitations;
         UPDATE wide_invitations SET space_name='Stale';
         ALTER TABLE invitations RENAME TO original;
         {};
         INSERT INTO invitations SELECT * FROM original;
         DROP TABLE original;
         CREATE INDEX invitations_by_issuer ON invitations(issuer) WHERE withdrawn_at_position IS NULL;
         WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<{extra})
         INSERT INTO invitations
         SELECT cast(printf('%016x', n) AS BLOB),space,role,addressee,secret_digest,max_uses,uses_spent,
                expires_at_ms,replace(hex(zeroblob(250)), '0', 'é'),space_name,inviter_name,issuer,
                created_at_position,withdrawn_at_position
         FROM (SELECT * FROM invitations LIMIT 1), seq;",
        schema.replace("invitations", "wide_invitations"),
        schema.replace("(1,2,3)", "(1,2)")
    )).unwrap();
    drop(db);
}

#[test]
fn parked_reads_use_the_live_invitation_table_until_the_role_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    legacy_invitations(dir.path(), 1);
    let path = dir.path().join("space");
    let parked = ParkedRead::open(&path).unwrap();
    let me = parked.snapshot().me(OWNER).unwrap().unwrap();
    assert_eq!(me.role, Role::Owner);
    assert_eq!(parked.snapshot().me(A).unwrap(), None);

    let db = Connection::open(&path).unwrap();
    let schema = || {
        db.query_row(
            "SELECT sql FROM sqlite_schema WHERE name='invitations'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    assert!(schema().contains("role IN (1,2)"));
    drop(parked);

    let store = Store::open(&path).unwrap();
    assert!(schema().contains("role IN (1,2,3)"));
    let preview = preview_invitation(&store, SPACE, actor(A), ID, None, None, 2).unwrap();
    assert_eq!(preview.space_name.as_deref(), Some("Garden"));
    assert_eq!(preview.role, Role::Writer);
    drop(store);

    // Recreate the cut between the atomic rename and the final cleanup.
    db.execute_batch("CREATE TABLE narrow_invitations AS SELECT * FROM invitations")
        .unwrap();
    assert!(matches!(
        ParkedRead::open(&path),
        Err(Error::Format("Parked space requires migration"))
    ));
    drop(Store::open(&path).unwrap());
    ParkedRead::open(&path).unwrap();
}

#[test]
fn a_reader_keeps_its_snapshot_during_the_role_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    legacy_invitations(dir.path(), 512);
    let path = dir.path().join("space");
    let reader = Connection::open(&path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let schema = || {
        reader
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE name='invitations'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    let before = schema();
    assert!(before.contains("(1,2)"));
    let mut store = Store::open(&path).unwrap();
    issue(
        &mut store,
        reviewed(Issue {
            role: Role::Owner,
            ..open(1)
        }),
    );
    assert_eq!(schema(), before);
    reader.execute_batch("COMMIT").unwrap();
    assert!(schema().contains("(1,2,3)"));
}

#[test]
fn only_reviewed_owners_can_issue_owner_links_in_an_upgraded_space() {
    let dir = tempfile::tempdir().unwrap();
    legacy_invitations(dir.path(), 13_000);
    let path = dir.path().join("space");
    let mut lifecycle = SpaceLifecycle::new(ParkedSpace::new(&path));
    lifecycle.open_space(0, |_| Ok(())).unwrap();
    drop(lifecycle);
    let db = Connection::open(&path).unwrap();
    let sql: String = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='invitations'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(sql.contains("(1,2,3)"));
    let count: i64 = db
        .query_row("SELECT count(*) FROM invitations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 13_001);
    drop(db);
    let mut store = Store::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let indexes: i64 = db
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='index' AND tbl_name='invitations'
           AND name IN ('invitations_by_issuer', 'wide_invitations_by_issuer')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 1);
    drop(db);
    assert_eq!(
        preview_invitation(&store, SPACE, actor(A), ID, None, None, 2)
            .unwrap()
            .space_name
            .as_deref(),
        Some("Garden")
    );
    let link = |issuer| {
        reviewed(Issue {
            issuer,
            role: Role::Owner,
            ..open(2)
        })
    };
    for role in [Role::Reader, Role::Writer] {
        grant(&mut store, B, Some(role));
        assert!(issue_invitation(&mut store, SPACE, (link(B), Some(SECRET)), ON, 1).is_err());
    }
    issue(&mut store, link(OWNER));
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        preview_invitation(&store, SPACE, actor(B), OPEN, Some(SECRET), None, 2)
            .unwrap()
            .role,
        Role::Owner
    );
    assert_eq!(redeem(&mut store, B, OPEN, 2).unwrap().role, Role::Owner);
    withdraw_invitation(&mut store, B, OPEN).unwrap();
    assert_eq!(redeem(&mut store, C, OPEN, 3), REFUSED);
    issue(
        &mut store,
        Issue {
            id: [9; 16],
            ..link(B)
        },
    );
    grant(&mut store, B, None);
    assert_eq!(redeem(&mut store, B, OPEN, 4).unwrap().role, Role::Owner);
    assert!(store.members().get(Subject::Principal(B)).is_none());
}

#[test]
fn reviewed_owner_terms_and_deployment_bounds_control_issuance() {
    // T-SHARE-1
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    grant(&mut store, B, Some(Role::Writer));
    assert!(invitations(&store, OWNER, 1).unwrap().is_empty());
    assert!(redemptions(&store, OWNER).unwrap().is_empty());
    for bad in [
        Issue {
            role: Role::Owner,
            ..addressed()
        },
        reviewed(Issue {
            role: Role::Sender,
            ..addressed()
        }),
        reviewed(Issue {
            expires_at_ms: 102,
            ..addressed()
        }),
        reviewed(Issue {
            expires_at_ms: 1,
            ..addressed()
        }),
        reviewed(Issue {
            max_uses: 2,
            ..addressed()
        }),
        Issue {
            note: "🌻".repeat(501),
            ..addressed()
        },
        Issue {
            issuer: B,
            ..addressed()
        },
        Issue {
            reviewed: None,
            ..addressed()
        },
        Issue {
            role: Role::Reader,
            ..addressed()
        },
    ] {
        assert!(issue_invitation(&mut store, SPACE, (bad, None), ON, 1).is_err());
    }
    for (request, secret, settings) in [
        (open(1), None, ON),
        (open(1), Some(&SECRET[..15]), ON),
        (open(0), Some(SECRET), ON),
        (
            Issue {
                note: String::from_utf8(SECRET.to_vec()).unwrap(),
                ..open(1)
            },
            Some(SECRET),
            ON,
        ),
        (addressed(), Some(SECRET), ON),
    ] {
        assert!(issue_invitation(&mut store, SPACE, (request, secret), settings, 1).is_err());
    }
    assert!(issue_invitation(&mut store, SPACE, (addressed(), None), ON, i64::MIN).is_err());
    let valid = Issue {
        note: "🌻".repeat(500),
        ..addressed()
    };
    issue_invitation(&mut store, SPACE, (valid, None), OFF, 1).unwrap();
    issue(&mut store, open(2));
    assert!(issue_invitation(&mut store, SPACE, (addressed(), None), ON, 1).is_err());
    let list = invitations(&store, OWNER, 1).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (list[0].id, list[0].addressee, list[0].remaining_uses),
        (ID, Some(A), 1)
    );
    assert_eq!(list[0].note.chars().count(), 500);
    assert_eq!(
        (list[1].id, list[1].addressee, list[1].remaining_uses),
        (OPEN, None, 2)
    );
    assert_eq!(list[1].state, State::Active);
    assert!(!format!("{list:?}").contains("digest"));
    assert!(invitations(&store, B, 1).is_err());
    assert!(redemptions(&store, B).is_err());
    assert!(withdraw_invitation(&mut store, B, ID).is_err());
    assert!(store.members().get(Subject::Principal(A)).is_none());
}

fn assert_grant(store: &Store, before: Option<Role>, role: Role) {
    let list = redemptions(store, OWNER).unwrap();
    assert_eq!(list.len(), 1);
    let receipt = list[0];
    let entry = store.members().get(Subject::Principal(A)).unwrap();
    assert_eq!((entry.role, entry.changed_at), (role, receipt.position));
    assert_eq!(
        (
            receipt.invitation_id,
            receipt.principal,
            receipt.role_granted,
            receipt.redeemed_at_ms
        ),
        (ID, A, role, 2)
    );
    let summary = &invitations(store, OWNER, 2).unwrap()[0];
    assert_eq!(summary.created_at_position + 1, receipt.position);
    assert_eq!((summary.remaining_uses, summary.state), (0, State::Spent));
    assert_eq!(
        membership_change(store, OWNER, receipt.position).unwrap(),
        Some(MembershipChange {
            position: receipt.position,
            principal: A,
            before,
            after: role,
            cause: ChangeCause::Redemption(ID),
        })
    );
}

#[test]
fn one_commit_grants_the_greater_personal_role_and_records_the_change() {
    // T-SHARE-2
    for before in [
        None,
        Some(Role::Sender),
        Some(Role::Reader),
        Some(Role::Writer),
        Some(Role::Owner),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(dir.path());
        grant(&mut store, A, before);
        store
            .set_member(Subject::Everyone, Some(Role::Writer))
            .unwrap();
        issue(
            &mut store,
            reviewed(Issue {
                role: Role::Reader,
                ..addressed()
            }),
        );
        let role = before.unwrap_or(Role::Reader).max(Role::Reader);
        let view = store.members().clone();
        store.take_work();
        assert_eq!(
            redeem(&mut store, A, ID, 2),
            Ok(Redeemed { role, root: None })
        );
        assert_eq!(store.take_work().transactions, 1);
        assert_eq!(view.get(Subject::Principal(A)).unwrap().role, role);
        assert_grant(&store, before, role);
        drop(store);
        assert_grant(
            &Store::open(dir.path().join("space")).unwrap(),
            before,
            role,
        );
    }
}

#[test]
fn interrupted_redemption_rolls_back_every_write() {
    // T-SHARE-2. Abort at each boundary of the joint grant.
    for table in [
        "authority_log",
        "member_changes",
        "members",
        "invitation_log",
        "redemptions",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(dir.path());
        issue(&mut store, addressed());
        let db = Connection::open(dir.path().join("space")).unwrap();
        db.execute_batch(&format!(
            "CREATE TRIGGER stop BEFORE INSERT ON {table}
            BEGIN SELECT RAISE(ABORT,'interrupted'); END;"
        ))
        .unwrap();
        assert_eq!(redeem(&mut store, A, ID, 2), REFUSED);
        assert!(store.members().get(Subject::Principal(A)).is_none());
        db.execute_batch("DROP TRIGGER stop").unwrap();
        drop(db);
        drop(store);
        let mut store = Store::open(dir.path().join("space")).unwrap();
        assert!(redemptions(&store, OWNER).unwrap().is_empty());
        assert!(store.members().get(Subject::Principal(A)).is_none());
        assert_eq!(invitations(&store, OWNER, 2).unwrap()[0].remaining_uses, 1);
        redeem(&mut store, A, ID, 2).unwrap();
        assert_grant(&store, None, Role::Writer);
    }
}

#[test]
fn two_uses_admit_the_first_two_distinct_principals_in_every_order() {
    // T-SHARE-3
    for [first, second, third] in [
        [A, B, C],
        [A, C, B],
        [B, A, C],
        [B, C, A],
        [C, A, B],
        [C, B, A],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(dir.path());
        issue(&mut store, open(2));
        let result = redeem(&mut store, first, OPEN, 2).unwrap();
        assert_eq!(redeem(&mut store, first, OPEN, 3), Ok(result));
        assert_eq!(invitations(&store, OWNER, 3).unwrap()[0].remaining_uses, 1);
        redeem(&mut store, second, OPEN, 4).unwrap();
        assert_eq!(redeem(&mut store, third, OPEN, 4), REFUSED);
        assert_eq!(redeem(&mut store, first, OPEN, 4), Ok(result));
        grant(&mut store, first, None);
        assert_eq!(redeem(&mut store, first, OPEN, 5), Ok(result));
        assert_eq!(redeem(&mut store, first, OPEN, 101), Ok(result));
        withdraw_invitation(&mut store, OWNER, OPEN).unwrap();
        assert_eq!(redeem(&mut store, first, OPEN, 102), Ok(result));
        assert!(store.members().get(Subject::Principal(first)).is_none());
        assert_eq!(redemptions(&store, OWNER).unwrap().len(), 2);
    }
}

#[test]
fn one_use_link_admits_one_person_before_expiry_without_a_switch() {
    for now in [2, 101] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = setup(dir.path());
        issue_invitation(&mut store, SPACE, (open(1), Some(SECRET)), OFF, 1).unwrap();
        let first = redeem(&mut store, A, OPEN, now);
        if now == 2 {
            first.unwrap();
        } else {
            assert_eq!(first, REFUSED);
        }
        assert_eq!(redeem(&mut store, B, OPEN, now), REFUSED);
    }
}

#[test]
fn refusals_and_preview_disclose_only_redeemable_terms() {
    // T-SHARE-4
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    issue(&mut store, addressed());
    issue(&mut store, open(1));
    let lineage = Some([42; 32]);
    store.take_work();
    assert_eq!(
        preview_invitation(&store, SPACE, actor(A), ID, None, lineage, 2),
        Some(InvitationPreview {
            note: "Join us".into(),
            space_name: None,
            inviter_name: None,
            role: Role::Writer,
            expires_at_ms: 101,
            issuer: OWNER,
            root_lineage: lineage
        })
    );
    let work = store.take_work();
    assert_eq!((work.rows_written, work.transactions), (0, 0));
    let refuse = |store: &mut Store, space, id, secret: Option<&[u8]>, now| {
        assert_eq!(
            preview_invitation(store, space, actor(B), id, secret, lineage, now),
            None
        );
        assert_eq!(redeem_invitation(store, space, B, id, secret, now), REFUSED);
    };
    refuse(&mut store, SPACE, [99; 16], None, 2);
    refuse(&mut store, SPACE, ID, None, 2);
    refuse(&mut store, SPACE, OPEN, None, 2);
    refuse(&mut store, SPACE, OPEN, Some(&[9; 22]), 2);
    refuse(&mut store, [0; 32], OPEN, Some(SECRET), 2);
    refuse(&mut store, SPACE, OPEN, Some(SECRET), 101);
    assert_eq!(
        invitations(&store, OWNER, 101).unwrap()[1].state,
        State::Expired
    );
    assert_eq!(
        redeem_invitation(&mut store, [0; 32], A, ID, None, 2),
        REFUSED
    );
    assert!(redemptions(&store, OWNER).unwrap().is_empty());
    redeem(&mut store, C, OPEN, 2).unwrap();
    refuse(&mut store, SPACE, OPEN, Some(SECRET), 2);
    withdraw_invitation(&mut store, OWNER, ID).unwrap();
    assert_eq!(
        preview_invitation(&store, SPACE, actor(A), ID, None, None, 2),
        None
    );
    assert_eq!(redeem(&mut store, A, ID, 2), REFUSED);
}

fn stored_digest(path: &Path) -> [u8; 32] {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT secret_digest FROM invitations WHERE id=?",
            [OPEN],
            |r| r.get(0),
        )
        .unwrap()
}

fn no_secret(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let bytes = fs::read(&path).unwrap();
        assert!(
            !bytes.windows(SECRET.len()).any(|w| w == SECRET),
            "{path:?}"
        );
    }
}

#[test]
fn only_the_space_and_invitation_bound_digest_reaches_storage() {
    // T-SHARE-5
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = setup(dir.path());
    issue(&mut store, open(2));
    let digest = stored_digest(&path);
    let another = Issue { id: ID, ..open(2) };
    issue(&mut store, another);
    let other_digest: [u8; 32] = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT secret_digest FROM invitations WHERE id=?",
            [ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(digest, other_digest);
    let expected: [u8; 32] = Sha256::new()
        .chain_update(b"commonfabric/invitation/secret\0")
        .chain_update(SPACE)
        .chain_update(OPEN)
        .chain_update(SECRET)
        .finalize()
        .into();
    assert_eq!(digest, expected);
    no_secret(dir.path());
    let preview = preview_invitation(&store, SPACE, actor(A), OPEN, Some(SECRET), None, 2).unwrap();
    let result = redeem(&mut store, A, OPEN, 2).unwrap();
    let list = invitations(&store, OWNER, 2).unwrap();
    let receipts = redemptions(&store, OWNER).unwrap();
    let views = format!("{preview:?}{result:?}{list:?}{receipts:?}");
    assert!(!views.contains(std::str::from_utf8(SECRET).unwrap()));
    assert!(!views.contains(&format!("{SECRET:?}")));
    assert!(!views.contains(&format!("{digest:?}")));
    no_secret(dir.path());
    drop(store);
    no_secret(dir.path());
    let mut other = setup_other(dir.path());
    let space = [77; 32];
    issue_invitation(&mut other, space, (open(1), Some(SECRET)), ON, 1).unwrap();
    assert_ne!(stored_digest(other.path()), digest);
    assert_eq!(
        redeem_invitation(&mut other, space, A, OPEN, Some(&digest), 2),
        REFUSED
    );
    assert_eq!(
        redeem_invitation(&mut other, SPACE, A, OPEN, Some(SECRET), 2),
        REFUSED
    );
    redeem_invitation(&mut other, space, A, OPEN, Some(SECRET), 2).unwrap();
}

fn setup_other(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("other")).unwrap();
    grant(&mut store, OWNER, Some(Role::Owner));
    store
}

#[test]
fn owner_loss_withdraws_only_that_issuers_invitations_at_the_member_position() {
    // T-SHARE-6
    for lowered in [Some(Role::Writer), None] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let mut store = setup(dir.path());
        grant(&mut store, B, Some(Role::Owner));
        issue(&mut store, addressed());
        issue(&mut store, open(2));
        issue(
            &mut store,
            Issue {
                issuer: B,
                id: [9; 16],
                ..addressed()
            },
        );
        drop(store);
        let backup = fs::read(&path).unwrap();
        let mut store = Store::open(&path).unwrap();
        grant(&mut store, OWNER, lowered);
        let position = invitations(&store, B, 2).unwrap()[2].created_at_position + 1;
        if lowered.is_some() {
            assert_eq!(
                store
                    .members()
                    .get(Subject::Principal(OWNER))
                    .unwrap()
                    .changed_at,
                position
            );
        }
        grant(&mut store, OWNER, Some(Role::Owner));
        let records = store.authority_records().unwrap();
        drop(store);
        fs::write(&path, backup).unwrap();
        let mut store = Store::open(&path).unwrap();
        store.restore_authority(&records).unwrap();
        let list = invitations(&store, OWNER, 2).unwrap();
        for old in &list[..2] {
            assert_eq!(
                (old.state, old.withdrawn_at_position),
                (State::Withdrawn, Some(position))
            );
            assert_eq!(redeem(&mut store, A, old.id, 2), REFUSED);
        }
        assert_eq!(list[2].state, State::Active);
        redeem(&mut store, A, list[2].id, 2).unwrap();
    }
}

#[test]
fn delegated_sessions_cannot_issue_or_preview() {
    // T-SHARE-7
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    let request = Issue {
        acts_for: true,
        ..addressed()
    };
    assert!(issue_invitation(&mut store, SPACE, (request, None), ON, 1).is_err());
    issue(&mut store, addressed());
    let agent = Actor {
        principal: A,
        acts_for: true,
    };
    assert_eq!(
        preview_invitation(&store, SPACE, agent, ID, None, None, 2),
        None
    );
    let first = redeem(&mut store, A, ID, 2).unwrap();
    assert_eq!(redeem(&mut store, A, ID, 3).unwrap(), first);
}

#[test]
fn recovery_and_restore_preserve_receipts_uses_grants_and_withdrawals() {
    // T-SHARE-8
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = setup(dir.path());
    let input = |ingress| Input {
        actor: OWNER,
        ingress,
        now_ms: 10,
        plan_hash: [0; 32],
    };
    assert_eq!(recover(&mut store, 0, input(1)).unwrap().batch, 1);
    drop(store);
    let backup = fs::read(&path).unwrap();
    let mut store = Store::open(&path).unwrap();
    issue(&mut store, open(2));
    issue(&mut store, addressed());
    let outcome = redeem(&mut store, A, OPEN, 2).unwrap();
    let entry = store.members().get(Subject::Principal(A)).unwrap();
    withdraw_invitation(&mut store, OWNER, ID).unwrap();
    let receipts = redemptions(&store, OWNER).unwrap();
    assert_eq!(recover(&mut store, 0, input(2)).unwrap().batch, 2);
    let records = store.authority_records().unwrap();
    for pass in 0..3 {
        if pass > 0 {
            drop(store);
            if pass == 1 {
                fs::write(&path, &backup).unwrap();
            }
            store = Store::open(&path).unwrap();
            store.restore_authority(&records).unwrap();
        }
        assert_eq!(redeem(&mut store, A, OPEN, 12), Ok(outcome));
        assert_eq!(redemptions(&store, OWNER).unwrap(), receipts);
        assert_eq!(store.members().get(Subject::Principal(A)), Some(entry));
        let list = invitations(&store, OWNER, 12).unwrap();
        assert_eq!(list[0].remaining_uses, 1);
        assert_eq!(list[1].state, State::Withdrawn);
    }
    grant(&mut store, A, None);
    let records = store.authority_records().unwrap();
    drop(store);
    fs::write(&path, backup).unwrap();
    let mut store = Store::open(&path).unwrap();
    store.restore_authority(&records).unwrap();
    assert_eq!(redeem(&mut store, A, OPEN, 12), Ok(outcome));
    assert!(store.members().get(Subject::Principal(A)).is_none());
}

#[test]
fn retry_returns_the_original_root_after_revocation_and_redesignation() {
    // T-SHARE-3. A removed redeemer cannot spend the remaining use.
    use commonfabric_core_ir::{
        identity::Id,
        plan::{LineageId, PlanHash},
    };
    use commonfabric_core_store::instances::Instance;

    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    grant(&mut store, B, Some(Role::Owner));
    store.prepare_instances().unwrap();
    let root = Id::from_bytes([23; 32]);
    store
        .write(|writer| {
            writer.initialize_root(Some(OWNER))?;
            writer.install_root_candidate(Instance {
                id: root,
                plan: PlanHash([1; 32]),
                owner: None,
                lineage: LineageId([2; 32]),
            })?;
            writer.set_root(Some(root))
        })
        .unwrap();
    issue(&mut store, open(2));
    let expected = Ok(Redeemed {
        role: Role::Reader,
        root: Some(*root.as_bytes()),
    });
    assert_eq!(redeem(&mut store, A, OPEN, 2), expected);
    store.write(|writer| writer.set_root(None)).unwrap();
    grant(&mut store, A, None);
    assert_eq!(redeem(&mut store, A, OPEN, 3), expected);
    assert_eq!(
        redeem_invitation(&mut store, SPACE, A, OPEN, None, 3),
        REFUSED
    );
    assert_eq!(
        redeem_invitation(&mut store, [42; 32], A, OPEN, Some(SECRET), 3),
        REFUSED
    );
    withdraw_invitation(&mut store, B, OPEN).unwrap();
    drop(store);
    let mut store = Store::open(dir.path().join("space")).unwrap();
    assert_eq!(redeem(&mut store, A, OPEN, 4), expected);
    assert_eq!(redeem(&mut store, C, OPEN, 4), REFUSED);
    assert_eq!(invitations(&store, OWNER, 4).unwrap()[0].remaining_uses, 1);
    assert!(store.members().get(Subject::Principal(A)).is_none());
}

#[test]
fn a_parked_database_alone_carries_the_grant_and_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    issue(&mut store, addressed());
    redeem(&mut store, A, ID, 2).unwrap();
    store.park().unwrap();
    let copy = dir.path().join("backup");
    fs::copy(dir.path().join("space"), &copy).unwrap();
    let store = Store::open(copy).unwrap();
    assert_grant(&store, None, Role::Writer);
}

#[test]
fn foreign_or_incomplete_directory_records_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = setup(dir.path());
    issue(&mut store, addressed());
    let mut other = setup_other(dir.path());
    issue(&mut other, addressed());
    let records = store.authority_records().unwrap();
    assert!(other.restore_authority(&records).is_err());
    assert!(store.restore_authority(&records[..1]).is_err());
    assert!(redemptions(&store, OWNER).unwrap().is_empty());
}

#[test]
fn directory_replay_rolls_back_a_grant_when_its_redemption_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = setup(dir.path());
    issue(&mut store, addressed());
    store.park().unwrap();
    let backup = fs::read(&path).unwrap();
    let mut store = Store::open(&path).unwrap();
    redeem(&mut store, A, ID, 2).unwrap();
    let records = store.authority_records().unwrap();
    store.park().unwrap();
    fs::write(&path, backup).unwrap();
    let mut store = Store::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE INSERT ON redemptions
        BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )
    .unwrap();
    assert!(store.restore_authority(&records).is_err());
    assert!(store.members().get(Subject::Principal(A)).is_none());
    assert!(redemptions(&store, OWNER).unwrap().is_empty());
    db.execute_batch("DROP TRIGGER stop").unwrap();
    store.restore_authority(&records).unwrap();
    assert_grant(&store, None, Role::Writer);
}
