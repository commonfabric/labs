//! The space, member journal and invitation journal share one position
//! sequence. A joint event carries the complete member update so that a
//! crash before the last sync can be repaired from either the space or the
//! invitation journal.

use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};

use crate::{
    binding::Database,
    members::{Change, Subject},
    park::lock::sidecar,
};

use super::{
    Error, InvitationId, InvitationRole, PrincipalId, Result, Role, SpaceId, Store, records,
};

type MemberUpdate = (Subject, Option<Role>);

/// One position belongs to a membership action or an invitation event.
/// Joint events derive the membership update from the event itself.
pub(crate) enum Mutation {
    Member(Subject, Option<Role>),
    Invitation(Event),
}

impl Store {
    pub(super) fn commit_invitation<T>(
        &mut self,
        decide: impl FnOnce(&Database) -> Result<(T, Option<Event>)>,
    ) -> Result<T> {
        self.commit_membership(|db| {
            let (value, event) = decide(db)?;
            Ok((value, event.map(Mutation::Invitation)))
        })
    }
}

/// Only these fields are written to the restore journal.
#[derive(Serialize, Deserialize)]
pub(crate) enum Event {
    Issue {
        space: SpaceId,
        id: InvitationId,
        role: InvitationRole,
        addressee: Option<[u8; 32]>,
        secret_digest: Option<[u8; 32]>,
        max_uses: u32,
        expires_at_ms: i64,
        note: String,
        issuer: [u8; 32],
    },
    Withdraw {
        id: InvitationId,
    },
    OwnerLoss {
        issuer: [u8; 32],
        role: Option<u8>,
    },
    Redeem {
        id: InvitationId,
        principal: [u8; 32],
        before: Option<u8>,
        role: u8,
        root: Option<[u8; 32]>,
        now_ms: i64,
    },
}

impl Event {
    fn member(&self) -> Result<Option<MemberUpdate>> {
        let (id, role) = match self {
            Self::Redeem {
                principal, role, ..
            } => (*principal, Some(*role)),
            Self::OwnerLoss { issuer, role } => (*issuer, *role),
            _ => return Ok(None),
        };
        Ok(Some((
            Subject::Principal(PrincipalId(id)),
            role.map(Role::decode).transpose()?,
        )))
    }
}

impl Mutation {
    /// SHARE-7. An issuer's loss of ownership is itself the withdrawal event.
    pub(crate) fn membership(
        db: &Database,
        subject: Subject,
        role: Option<Role>,
        owner_loss: bool,
    ) -> Result<Self> {
        if owner_loss
            && let Subject::Principal(issuer) = subject
            && records::exists(&db.read_only(), "invitations")?
            && !db
                .query(
                    "SELECT 1 FROM invitations WHERE issuer=? AND withdrawn_at_position IS NULL
                 AND uses_spent<max_uses LIMIT 1",
                    [issuer.0],
                    |_| Ok(()),
                )?
                .is_empty()
        {
            return Ok(Self::Invitation(Event::OwnerLoss {
                issuer: issuer.0,
                role: role.map(|r| r as u8),
            }));
        }
        Ok(Self::Member(subject, role))
    }
}

fn head(store: &Store) -> Result<u64> {
    if !records::exists(&store.db(), "invitation_log")? {
        return Ok(0);
    }
    Ok(store.db().query(
        "SELECT coalesce(max(position),0) FROM invitation_log",
        [],
        |row| row.get(0),
    )?[0])
}

fn open(store: &Store, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let journal = Connection::open_with_flags(sidecar(store.path(), ".invitations"), flags)?;
    journal.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
    let id = store.db().identity()?.instance_id;
    if create {
        journal.execute_batch(
            "CREATE TABLE IF NOT EXISTS origin(singleton INTEGER PRIMARY KEY CHECK(singleton=1), id BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS changes(position INTEGER PRIMARY KEY, event BLOB NOT NULL);")?;
        journal.execute("INSERT OR IGNORE INTO origin VALUES (1,?)", [id])?;
    }
    let origin = journal.query_row("SELECT id FROM origin WHERE singleton=1", [], |r| {
        r.get::<_, [u8; 32]>(0)
    })?;
    if id != origin {
        return Err(Error::Format("Invitation journal belongs to another space"));
    }
    Ok(journal)
}

/// Creates the first sidecar before the first space sync. A missing
/// sidecar for a populated space must always keep the space closed.
pub(super) fn prepare_issue(store: &Store) -> Result<()> {
    if head(store)? == 0 {
        open(store, true)?;
    }
    Ok(())
}

fn append(journal: &Connection, position: u64, bytes: &[u8]) -> Result<()> {
    journal.execute("INSERT INTO changes VALUES (?,?)", params![position, bytes])?;
    Ok(())
}

/// A restored member grant must never look like an ordinary membership
/// action if the invitation sidecar lost its final receipt.
fn append_member(members: &Connection, change: &Change, joint: bool) -> Result<()> {
    if !joint {
        return change.append(members);
    }
    let tx = members.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS invitation_positions(position INTEGER PRIMARY KEY);",
    )?;
    tx.execute(
        "INSERT INTO invitation_positions VALUES (?)",
        [change.position],
    )?;
    change.append(&tx)?;
    tx.commit()?;
    Ok(())
}

fn apply(db: &Database, position: u64, bytes: &[u8], event: &Event) -> Result<()> {
    db.execute(
        "INSERT INTO invitation_log VALUES (?,?)",
        params![position, bytes],
    )?;
    event.apply(db, position)
}

/// Keeps a failed decision side-effect free. Once writes start, uncertainty
/// about any sync fences the live ACL until reopen (SERVER-48).
pub(crate) fn commit<T>(
    store: &mut Store,
    fenced: &mut bool,
    decide: impl FnOnce(&Database) -> Result<(T, Option<Mutation>)>,
) -> Result<(T, Option<Change>)> {
    let member_head = store.member_head()?;
    let members = store.member_journal(member_head == 0)?;
    let invitation_head = head(store)?;
    let position = member_head.max(invitation_head) + 1;
    let (value, change, bytes) = store.write(|writer| {
        writer.write_op(|db| {
            let (value, mutation) = decide(db)?;
            let (member, event) = match mutation {
                None => return Ok((value, None, None)),
                Some(Mutation::Member(subject, role)) => (Some((subject, role)), None),
                Some(Mutation::Invitation(event)) => (event.member()?, Some(event)),
            };
            let change = member.map(|(subject, role)| Change {
                position,
                subject,
                role,
            });
            *fenced = true;
            if let Some(change) = &change {
                change.apply(db)?;
            }
            let mut bytes = None;
            if let Some(event) = event {
                let payload = rmp_serde::to_vec(&event)
                    .map_err(|_| Error::Format("Invalid invitation event"))?;
                apply(db, position, &payload, &event)?;
                bytes = Some(payload);
            }
            Ok((value, change, bytes))
        })
    })?;
    if let Some(bytes) = &bytes {
        append(&open(store, false)?, position, bytes)?;
    }
    if let Some(change) = &change {
        append_member(&members, change, bytes.is_some())?;
    }
    *fenced = false;
    Ok((value, change))
}

fn read_invitation(rows: &mut Option<rusqlite::Rows<'_>>) -> Result<Option<(u64, Vec<u8>)>> {
    if let Some(rows) = rows
        && let Some(row) = rows.next()?
    {
        return Ok(Some((row.get(0)?, row.get(1)?)));
    }
    Ok(None)
}

const MISMATCH: Error = Error::Format("Inconsistent membership or invitation journal");

/// Checks the common prefix, repairs an interrupted final sync, then applies
/// a restored database's missing suffix in position order.
pub(crate) fn recover(store: &mut Store, members: &Connection, member_head: u64) -> Result<u64> {
    let invitation_head = head(store)?;
    let head = member_head.max(invitation_head);
    let invitations =
        if invitation_head != 0 || sidecar(store.path(), ".invitations").try_exists()? {
            Some(open(store, invitation_head == 0)?)
        } else {
            None
        };
    let mut statement =
        members.prepare("SELECT position,subject,role FROM changes ORDER BY position")?;
    let mut rows = statement.query([])?;
    let mut events = invitations
        .as_ref()
        .map(|db| db.prepare("SELECT position,event FROM changes ORDER BY position"))
        .transpose()?;
    let mut events = events.as_mut().map(|s| s.query([])).transpose()?;
    let mut next = 1;
    let mut pending_member = None;
    let mut pending_event = None;
    let sql = if invitation_head == 0 {
        "SELECT position,subject,role,NULL FROM member_changes ORDER BY position"
    } else {
        "SELECT position,subject,role,event FROM member_changes FULL JOIN invitation_log USING(position)
         ORDER BY position"
    };
    store.db().scan(sql, [], |row| {
        let position: u64 = row.get(0)?;
        if position != next {
            return Err(MISMATCH);
        }
        if !matches!(row.get_ref(1)?, rusqlite::types::ValueRef::Null) {
            let change = Change::read(row)?;
            match rows.next()? {
                Some(prior) if Change::read(prior)? == change => {}
                None if position == head => pending_member = Some(change),
                _ => return Err(MISMATCH),
            }
        }
        if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(3)? {
            match read_invitation(&mut events)? {
                Some((p, prior)) if p == position && prior == bytes => {}
                None if position == head => pending_event = Some(bytes),
                _ => return Err(MISMATCH),
            }
        }
        next += 1;
        Ok(true)
    })?;
    let mut member = rows.next()?.map(Change::read).transpose()?;
    let mut invitation = read_invitation(&mut events)?;
    if pending_event.is_some() || pending_member.is_some() {
        if invitation.is_some() || member.is_some() {
            return Err(MISMATCH);
        }
        if let Some(bytes) = pending_event {
            append(invitations.as_ref().ok_or(MISMATCH)?, head, &bytes)?;
        }
        if let Some(change) = pending_member {
            append_member(members, &change, invitation_head == head)?;
        }
    }

    let marked: bool = members.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='invitation_positions')",
        [], |row| row.get(0),
    )?;
    let mut installed = invitation_head != 0;
    while member.is_some() || invitation.is_some() {
        let mut change = None;
        if member.as_ref().is_some_and(|m| m.position == next) {
            let joint = marked
                && members.query_row(
                    "SELECT EXISTS(SELECT 1 FROM invitation_positions WHERE position=?)",
                    [next],
                    |row| row.get(0),
                )?;
            if joint != invitation.as_ref().is_some_and(|(p, _)| *p == next) {
                return Err(MISMATCH);
            }
            change = member.take();
            member = rows.next()?.map(Change::read).transpose()?;
        }
        let mut event = None;
        if invitation
            .as_ref()
            .is_some_and(|(position, _)| *position == next)
        {
            let (_, bytes) = invitation.take().ok_or(MISMATCH)?;
            invitation = read_invitation(&mut events)?;
            let decoded: Event = rmp_serde::from_slice(&bytes).map_err(|_| MISMATCH)?;
            let expected = decoded.member()?.map(|(subject, role)| Change {
                position: next,
                subject,
                role,
            });
            if let Some(ref update) = expected
                && change.is_none()
                && member.is_none()
                && invitation.is_none()
            {
                // The invitation journal synced before the member journal.
                append_member(members, update, true)?;
                change = expected;
            } else if change != expected {
                return Err(MISMATCH);
            }
            event = Some((decoded, bytes));
        } else if change.is_none() {
            return Err(MISMATCH);
        }
        store.write(|writer| {
            writer.write_op(|db| {
                if let Some(change) = change {
                    change.apply(db)?;
                }
                if let Some((event, bytes)) = event {
                    if !installed {
                        records::prepare(db)?;
                        installed = true;
                    }
                    apply(db, next, &bytes, &event)?;
                }
                Ok(())
            })
        })?;
        next += 1;
    }
    Ok(next)
}
