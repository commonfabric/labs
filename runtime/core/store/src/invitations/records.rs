//! SQLite projections of the invitation journal. A receipt also records the
//! membership transition at the same position in `member_changes`.

use rusqlite::params;

use crate::binding::{Database, ReadOnlyDb};

use super::{
    ChangeCause, Error, Event, InvitationId, InvitationRole, InvitationSummary, MembershipChange,
    PrincipalId, Redeemed, Redemption, Result, Role, SpaceId, State, Store, matches_digest,
};

const INVITATIONS: &str = "CREATE TABLE IF NOT EXISTS invitations(
            id BLOB PRIMARY KEY CHECK(length(id)=16),
            space BLOB NOT NULL CHECK(length(space)=32),
            role INTEGER NOT NULL CHECK(role IN (1,2,3)),
            addressee BLOB, secret_digest BLOB,
            max_uses INTEGER NOT NULL CHECK(max_uses BETWEEN 1 AND 4294967295),
            uses_spent INTEGER NOT NULL DEFAULT 0 CHECK(uses_spent BETWEEN 0 AND max_uses),
            expires_at_ms INTEGER NOT NULL, note TEXT NOT NULL,
            space_name TEXT, inviter_name TEXT,
            issuer BLOB NOT NULL CHECK(length(issuer)=32),
            created_at_position INTEGER NOT NULL, withdrawn_at_position INTEGER,
            CHECK((addressee IS NOT NULL AND length(addressee)=32 AND max_uses=1 AND secret_digest IS NULL)
               OR (addressee IS NULL AND secret_digest IS NOT NULL AND length(secret_digest)=32))
         ) WITHOUT ROWID;";

/// Installs the invitation and redemption tables in the space schema.
pub(crate) fn prepare(db: &Database) -> Result<()> {
    db.batch(INVITATIONS)?;
    // The replacement keeps its issuer index across the atomic rename.
    if db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='index' AND tbl_name='invitations'
           AND name='wide_invitations_by_issuer'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        db.batch(
            "CREATE INDEX IF NOT EXISTS invitations_by_issuer ON invitations(issuer)
            WHERE withdrawn_at_position IS NULL;",
        )?;
    }
    db.batch(
        "CREATE TABLE IF NOT EXISTS invitation_log(
            position INTEGER PRIMARY KEY, event BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS redemptions(
            invitation_id BLOB NOT NULL, principal BLOB NOT NULL,
            position INTEGER NOT NULL UNIQUE, redeemed_at_ms INTEGER NOT NULL,
            role_before INTEGER, role_granted INTEGER NOT NULL, root BLOB,
            PRIMARY KEY(invitation_id,principal)
         ) WITHOUT ROWID;",
    )?;
    if db
        .query(
            "SELECT 1 FROM pragma_table_info('invitations') WHERE name='space_name'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        db.batch(
            "ALTER TABLE invitations ADD COLUMN space_name TEXT;
                  ALTER TABLE invitations ADD COLUMN inviter_name TEXT;",
        )?;
    }
    Ok(())
}

/// Keeps the old table live until the complete replacement is durable.
/// Another writer could have spent or withdrawn a link since a crash, so
/// rebuild the copy from the live table on each attempt.
pub(crate) fn widen_roles(store: &mut Store) -> Result<()> {
    if !store
        .db()
        .query(
            "SELECT 1 FROM sqlite_schema WHERE name='invitations' AND sql LIKE '%role IN (1,2)%'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        if exists(&store.db(), "wide_invitations")? {
            while store.migration_batch(
                "DELETE FROM wide_invitations WHERE id IN
                      (SELECT id FROM wide_invitations LIMIT 512)",
            )? != 0
            {}
        }
        store.migration_batch(&INVITATIONS.replace("invitations", "wide_invitations"))?;
        store.migration_batch(
            "CREATE INDEX IF NOT EXISTS wide_invitations_by_issuer
               ON wide_invitations(issuer) WHERE withdrawn_at_position IS NULL",
        )?;
        // Older spaces added the names after the position columns.
        while store.migration_batch(
            "INSERT INTO wide_invitations
             SELECT id,space,role,addressee,secret_digest,max_uses,uses_spent,
                    expires_at_ms,note,space_name,inviter_name,issuer,
                    created_at_position,withdrawn_at_position
             FROM invitations WHERE id > coalesce((SELECT max(id) FROM wide_invitations), X'')
             ORDER BY id LIMIT 512",
        )? != 0
        {}
        store.migration_batch(
            "ALTER TABLE invitations RENAME TO narrow_invitations;
               ALTER TABLE wide_invitations RENAME TO invitations;",
        )?;
    }
    // Secure deletion writes every old page, too.
    if exists(&store.db(), "narrow_invitations")? {
        while store.migration_batch(
            "DELETE FROM narrow_invitations WHERE id IN
                   (SELECT id FROM narrow_invitations LIMIT 512)",
        )? != 0
        {}
        store.migration_batch("DROP TABLE narrow_invitations")?;
    }
    Ok(())
}

pub(super) fn exists(db: &ReadOnlyDb<'_>, table: &str) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?",
            [table],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Reads the root while the redeeming transaction holds the writer.
pub(super) fn root(db: &Database) -> Result<Option<[u8; 32]>> {
    if !exists(&db.read_only(), "space_root")? {
        return Ok(None);
    }
    Ok(db
        .query(
            "SELECT instance FROM space_root WHERE singleton=1",
            [],
            |row| row.get(0),
        )?
        .pop()
        .flatten())
}

pub(crate) fn own_role(db: &Database, principal: PrincipalId) -> Result<Option<Role>> {
    db.query(
        "SELECT role FROM members WHERE subject=?",
        [principal.0],
        |row| row.get(0),
    )?
    .pop()
    .map(Role::decode)
    .transpose()
}

/// The withdrawal position is the single source of the withdrawal flag.
pub(super) struct Invitation {
    id: InvitationId,
    space: SpaceId,
    pub role: Role,
    addressee: Option<PrincipalId>,
    secret_digest: Option<[u8; 32]>,
    max_uses: u32,
    uses_spent: u32,
    pub expires_at_ms: i64,
    pub note: String,
    pub space_name: Option<String>,
    pub inviter_name: Option<String>,
    pub issuer: PrincipalId,
    created_at_position: u64,
    withdrawn_at_position: Option<u64>,
}

const SELECT: &str = "SELECT id,space,role,addressee,secret_digest,max_uses,uses_spent,
    expires_at_ms,note,issuer,created_at_position,withdrawn_at_position,
    space_name,inviter_name FROM invitations";

impl Invitation {
    fn read(row: &rusqlite::Row<'_>) -> Result<Self> {
        let role = InvitationRole::try_from(Role::decode(row.get(2)?)?)?.into();
        Ok(Self {
            id: row.get(0)?,
            space: row.get(1)?,
            role,
            addressee: row.get::<_, Option<_>>(3)?.map(PrincipalId),
            secret_digest: row.get(4)?,
            max_uses: row.get(5)?,
            uses_spent: row.get(6)?,
            expires_at_ms: row.get(7)?,
            note: row.get(8)?,
            issuer: PrincipalId(row.get(9)?),
            created_at_position: row.get(10)?,
            withdrawn_at_position: row.get(11)?,
            space_name: row.get(12)?,
            inviter_name: row.get(13)?,
        })
    }

    pub(super) fn load(db: &ReadOnlyDb<'_>, id: InvitationId) -> Result<Self> {
        let mut found = None;
        db.scan(&format!("{SELECT} WHERE id=?"), [id], |row| {
            found = Some(Self::read(row)?);
            Ok(false)
        })?;
        found.ok_or(Error::Format("Invitation refused"))
    }

    pub(super) fn withdrawn(&self) -> bool {
        self.withdrawn_at_position.is_some()
    }

    pub(super) fn state(&self, now_ms: i64) -> State {
        if self.withdrawn() {
            State::Withdrawn
        } else if self.uses_spent >= self.max_uses {
            State::Spent
        } else if now_ms >= self.expires_at_ms {
            State::Expired
        } else {
            State::Active
        }
    }

    pub(super) fn admits(
        &self,
        space: SpaceId,
        actor: PrincipalId,
        secret: Option<[u8; 32]>,
    ) -> bool {
        self.space == space
            && match (self.addressee, self.secret_digest, secret) {
                (Some(principal), None, _) => principal == actor,
                (None, Some(expected), Some(presented)) => matches_digest(&expected, presented),
                _ => false,
            }
    }
}

pub(super) fn summaries(store: &Store, now_ms: i64) -> Result<Vec<InvitationSummary>> {
    let mut list = Vec::new();
    if exists(&store.db(), "invitations")? {
        store.db().scan(
            &format!("{SELECT} ORDER BY created_at_position"),
            [],
            |row| {
                let i = Invitation::read(row)?;
                list.push(InvitationSummary {
                    id: i.id,
                    state: i.state(now_ms),
                    remaining_uses: i.max_uses - i.uses_spent,
                    role: i.role,
                    addressee: i.addressee,
                    note: i.note,
                    space_name: i.space_name,
                    inviter_name: i.inviter_name,
                    expires_at_ms: i.expires_at_ms,
                    issuer: i.issuer,
                    created_at_position: i.created_at_position,
                    withdrawn_at_position: i.withdrawn_at_position,
                });
                Ok(true)
            },
        )?;
    }
    Ok(list)
}

pub(super) fn outcome(
    db: &Database,
    id: InvitationId,
    actor: PrincipalId,
) -> Result<Option<Redeemed>> {
    db.query(
        "SELECT role_granted,root FROM redemptions WHERE invitation_id=? AND principal=?",
        params![id, actor.0],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?
    .pop()
    .map(|(code, root)| {
        Ok(Redeemed {
            role: Role::decode(code)?,
            root,
        })
    })
    .transpose()
}

pub(super) fn receipts(store: &Store) -> Result<Vec<Redemption>> {
    let mut list = Vec::new();
    if exists(&store.db(), "redemptions")? {
        store.db().scan(
            "SELECT invitation_id,principal,role_granted,position,redeemed_at_ms
            FROM redemptions ORDER BY position",
            [],
            |row| {
                list.push(Redemption {
                    invitation_id: row.get(0)?,
                    principal: PrincipalId(row.get(1)?),
                    role_granted: Role::decode(row.get(2)?)?,
                    position: row.get(3)?,
                    redeemed_at_ms: row.get(4)?,
                });
                Ok(true)
            },
        )?;
    }
    Ok(list)
}

pub(super) fn change(store: &Store, position: u64) -> Result<Option<MembershipChange>> {
    let mut change = None;
    if exists(&store.db(), "redemptions")? {
        store.db().scan(
            "SELECT r.principal,r.role_before,m.role,r.invitation_id
            FROM redemptions r JOIN member_changes m USING(position)
            WHERE position=? AND m.subject=r.principal AND m.role=r.role_granted",
            [position],
            |row| {
                change = Some(MembershipChange {
                    principal: PrincipalId(row.get(0)?),
                    position,
                    before: row.get::<_, Option<u8>>(1)?.map(Role::decode).transpose()?,
                    after: Role::decode(row.get(2)?)?,
                    cause: ChangeCause::Redemption(row.get(3)?),
                });
                Ok(false)
            },
        )?;
    }
    Ok(change)
}

impl Event {
    /// Applies the same projection at commit and during restore.
    pub(crate) fn apply(&self, db: &Database, position: u64) -> Result<()> {
        let changed = match self {
            Self::Issue {
                space,
                id,
                role,
                addressee,
                secret_digest,
                max_uses,
                expires_at_ms,
                note,
                names,
                issuer,
            } => db.execute(
                "INSERT INTO invitations
                 (id,space,role,addressee,secret_digest,max_uses,expires_at_ms,
                  note,issuer,created_at_position,space_name,inviter_name) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    id,
                    space,
                    Role::from(*role) as u8,
                    addressee,
                    secret_digest,
                    max_uses,
                    expires_at_ms,
                    note,
                    issuer,
                    position,
                    names.0,
                    names.1,
                ],
            )?,
            Self::Withdraw { id } => db.execute(
                "UPDATE invitations SET withdrawn_at_position=?
                 WHERE id=? AND withdrawn_at_position IS NULL",
                params![position, id],
            )?,
            Self::OwnerLoss { issuer, .. } => db.execute(
                "UPDATE invitations SET withdrawn_at_position=? WHERE issuer=?
                 AND withdrawn_at_position IS NULL AND uses_spent<max_uses",
                params![position, issuer],
            )?,
            Self::Redeem {
                id,
                principal,
                before,
                role,
                root,
                now_ms,
            } => {
                db.execute(
                    "INSERT INTO redemptions VALUES(?,?,?,?,?,?,?)",
                    params![id, principal, position, now_ms, before, role, root],
                )?;
                db.execute(
                    "UPDATE invitations SET uses_spent=uses_spent+1 WHERE id=?
                     AND withdrawn_at_position IS NULL AND uses_spent<max_uses AND expires_at_ms>?
                     AND (addressee IS NULL OR addressee=?) AND max(role,coalesce(?,0))=?",
                    params![id, now_ms, principal, before, role],
                )?
            }
        };
        if changed == 0 {
            return Err(Error::Format("Inconsistent invitation change"));
        }
        Ok(())
    }
}

#[test]
fn a_parked_snapshot_decodes_both_roles_in_a_two_role_table() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    Store::open(&path)?.park()?;
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch("DROP TABLE invitations")?;
    db.execute_batch(&INVITATIONS.replace("(1,2,3)", "(1,2)"))?;
    for role in [Role::Reader, Role::Writer] {
        db.execute(
            "INSERT INTO invitations
             (id,space,role,addressee,max_uses,expires_at_ms,note,space_name,issuer,created_at_position)
             VALUES(?,zeroblob(32),?,zeroblob(32),1,101,'Join us','Garden',zeroblob(32),1)",
            params![[role as u8; 16], role as u8],
        )?;
    }
    drop(db);

    let parked = crate::binding::ParkedRead::open(&path)?;
    let snapshot = parked.snapshot();
    for role in [Role::Reader, Role::Writer] {
        let invitation = Invitation::load(&snapshot.db().read_only(), [role as u8; 16])?;
        assert_eq!(invitation.role, role);
        assert_eq!(invitation.space_name.as_deref(), Some("Garden"));
    }
    Ok(())
}
