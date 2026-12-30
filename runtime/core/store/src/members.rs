//! The space ACL and its monotone SQLite log (SPACE-9, LABEL-51).
//! Membership positions advance independently of reversible row history.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use commonfabric_core_ir::identity::{self, SiteId, SpaceIdentity};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    binding::{Database, Error, Result, Store, Writer},
    events::PrincipalId,
    invitations::journal::Event,
    space::Surface,
};

pub use crate::schema::admin::{Group, Role, Side, Subject};

impl Subject {
    fn decode(key: &[u8]) -> Result<Self> {
        let invalid = || Error::Format("Invalid member subject");
        match key {
            [] => Ok(Self::Everyone),
            [1, space @ .., role] if space.len() == 32 => Ok(Self::Group(Group::Members {
                space: space.try_into().unwrap(),
                at_least: Role::decode(*role)?,
            })),
            [2, body @ ..] if body.len() == 69 => Ok(Self::Group(Group::List {
                space: body[..32].try_into().unwrap(),
                instance: body[32..64].try_into().unwrap(),
                side: match body[64] {
                    0 => Side::Input,
                    1 => Side::State,
                    2 => Side::Output,
                    _ => return Err(invalid()),
                },
                list: u32::from_le_bytes(body[65..].try_into().unwrap()),
            })),
            _ => Ok(Self::Principal(PrincipalId(
                key.try_into().map_err(|_| invalid())?,
            ))),
        }
    }
}

impl Role {
    pub(crate) fn decode(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Sender),
            1 => Ok(Self::Reader),
            2 => Ok(Self::Writer),
            3 => Ok(Self::Owner),
            _ => Err(Error::Format("Invalid member role")),
        }
    }

    /// Admits subscriptions subject to the read labels.
    pub fn can_read(self) -> bool {
        self >= Self::Reader
    }

    /// Admits ordinary writes subject to their integrity checks.
    pub fn can_write(self) -> bool {
        self >= Self::Writer
    }

    /// Admits administration of the space.
    pub fn is_owner(self) -> bool {
        self == Self::Owner
    }
}

/// One subject's current entry and the position of its last change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Member {
    pub subject: Subject,
    pub role: Role,
    pub changed_at: u64,
}

/// All handles share the store's live relation. A lookup observes both entries
/// and the presence of an ACL under one lock.
#[derive(Clone, Default)]
pub struct Members(Arc<RwLock<Relation>>);

#[derive(Default)]
struct Relation {
    entries: HashMap<Subject, MemberEntry>,
    fenced: bool,
}

impl crate::binding::Snapshot<'_> {
    /// The roles at the same cut as a parked space's requests.
    pub fn request_members(&self) -> Result<Members> {
        let members = Members::default();
        load_members(&self.db().read_only(), &members)?;
        Ok(members)
    }
}

fn load_members(db: &crate::binding::ReadOnlyDb<'_>, members: &Members) -> Result<()> {
    let mut state = members.0.write().expect("member relation");
    db.scan(
        "SELECT subject,role,changed_at,entry_id FROM members
             LEFT JOIN authority_log ON changed_at=position",
        [],
        |r| {
            let subject = Subject::decode(&r.get::<_, Vec<u8>>(0)?)?;
            let member = Member {
                subject,
                role: Role::decode(r.get(1)?)?,
                changed_at: r.get(2)?,
            };
            state.entries.insert(
                subject,
                MemberEntry {
                    id: r.get(3)?,
                    member,
                },
            );
            Ok(true)
        },
    )?;
    if !state
        .entries
        .values()
        .any(|e| matches!(e.member.subject, Subject::Principal(_)) && e.member.role.is_owner())
        && (!state.entries.is_empty()
            || !db
                .query("SELECT 1 FROM member_changes LIMIT 1", [], |_| Ok(()))?
                .is_empty())
    {
        return Err(Error::Format("Missing space owner"));
    }
    Ok(())
}

impl Members {
    /// Reads one entry without applying any authorization policy.
    pub fn get(&self, subject: Subject) -> Option<Member> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return None;
        }
        state.entries.get(&subject).map(|entry| entry.member)
    }

    /// Returns the two applicable entries, or `None` for an unpopulated space.
    pub fn entries(&self, principal: PrincipalId) -> Result<Option<(Option<Role>, Option<Role>)>> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return Err(Error::Format("Member relation unavailable"));
        }
        let entries = &state.entries;
        let lookup = |key| entries.get(&key).map(|m| m.member.role);
        Ok((!entries.is_empty()).then(|| {
            (
                lookup(Subject::Principal(principal)),
                lookup(Subject::Everyone),
            )
        }))
    }

    /// The entries as they are now. Later changes do not reach the result.
    pub(crate) fn frozen(&self) -> Result<Self> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return Err(Error::Format("Member relation unavailable"));
        }
        Ok(Self(Arc::new(RwLock::new(Relation {
            entries: state.entries.clone(),
            fenced: false,
        }))))
    }

    pub(crate) fn close(&self) {
        self.0.write().expect("member relation").fenced = true;
    }
}

/// A member's identity survives changes of role within one continuous grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemberEntry {
    pub id: [u8; 16],
    pub member: Member,
}

/// The caller's effective role and personal entry, including for a sender.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Me {
    pub role: Role,
    pub personal: Option<MemberEntry>,
    pub from_own_entry: bool,
}

impl Members {
    /// Reconstructs the display entries immediately before an authority change.
    pub(crate) fn before(db: &Database, position: u64) -> Result<Self> {
        let changes = db
            .query(
                "SELECT detail FROM authority_log WHERE position IN
                 (SELECT max(position) FROM member_changes WHERE position < ? GROUP BY subject)",
                [position],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .iter()
            .map(|bytes| decode(bytes))
            .collect::<Result<_>>()?;
        let members = Self::default();
        members.stage(changes)?.finish(&Ok(()));
        Ok(members)
    }

    /// Reads live entries and their stable identifiers under a single lock.
    pub fn snapshot(&self) -> Option<Vec<MemberEntry>> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return None;
        }
        let mut entries: Vec<_> = state.entries.values().copied().collect();
        entries.sort_unstable_by_key(|entry| entry.member.changed_at);
        Some(entries)
    }

    /// Reads an entry including its stable identifier.
    pub fn entry(&self, subject: Subject) -> Option<MemberEntry> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return None;
        }
        state.entries.get(&subject).copied()
    }

    /// Resolves both grants under the same read lock.
    pub fn me(&self, actor: PrincipalId) -> Option<Me> {
        let state = self.0.read().expect("member relation");
        if state.fenced {
            return None;
        }
        let personal = state.entries.get(&Subject::Principal(actor)).copied();
        let role = personal
            .map(|e| e.member.role)
            .max(state.entries.get(&Subject::Everyone).map(|e| e.member.role))?;
        Some(Me {
            role,
            personal,
            from_own_entry: personal.is_some_and(|entry| entry.member.role == role),
        })
    }

    pub(crate) fn stage(&self, changes: Vec<Change>) -> Result<Publication<'_>> {
        let state = self.0.write().expect("member relation");
        if state.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        Ok(Publication { state, changes })
    }
}

/// Blocks live authorization across the SQLite commit boundary.
pub(crate) struct Publication<'a> {
    state: std::sync::RwLockWriteGuard<'a, Relation>,
    changes: Vec<Change>,
}

impl Publication<'_> {
    pub(crate) fn finish<T>(mut self, result: &Result<T>) {
        match result {
            Ok(_) => {
                for change in self.changes {
                    if let Some(role) = change.after {
                        let member = Member {
                            subject: change.subject,
                            role,
                            changed_at: change.position,
                        };
                        self.state.entries.insert(
                            change.subject,
                            MemberEntry {
                                id: change.entry_id,
                                member,
                            },
                        );
                    } else {
                        self.state.entries.remove(&change.subject);
                    }
                }
            }
            Err(Error::CommitOutcomeIndeterminate) => self.state.fenced = true,
            Err(_) => {}
        }
    }
}

/// Origin of a membership transition. A projection has no authenticated actor.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Cause {
    Projection,
    Grant,
    Revoke,
    Leave,
    Redemption([u8; 16]),
    Genesis,
}

/// Evidence retained for a reviewed action after signature verification.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub digest: [u8; 32],
    pub surface: Surface,
}

/// One immutable SPACE-20 transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub position: u64,
    pub entry_id: [u8; 16],
    pub actor: Option<PrincipalId>,
    pub subject: Subject,
    pub before: Option<Role>,
    pub after: Option<Role>,
    pub cause: Cause,
    pub evidence: Option<Evidence>,
    /// The installed plan that made the change, if it came from a handler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<[u8; 32]>,
}

/// Complete entry for the directory's restore journal (SERVER-48).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AuthorityRecord {
    origin: [u8; 32],
    pub position: u64,
    change: Option<Change>,
    invitation: Option<Vec<u8>>,
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid membership record"))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Cannot encode membership record"))
}

pub(crate) fn next_position(db: &Database) -> Result<u64> {
    Ok(db.query(
        "SELECT coalesce(max(position),0)+1 FROM authority_log",
        [],
        |r| r.get(0),
    )?[0])
}

fn current(db: &Database, subject: Subject) -> Result<Option<(Role, [u8; 16])>> {
    db.query(
        "SELECT role,entry_id FROM members
         JOIN authority_log ON changed_at=position WHERE subject=?",
        [subject.key().as_ref()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?
    .pop()
    .map(|(role, id)| Ok((Role::decode(role)?, id)))
    .transpose()
}

const MEMBERS: &str = "CREATE TABLE IF NOT EXISTS members (
    subject BLOB PRIMARY KEY CHECK(length(subject) IN (0,32,34,70)),
    role INTEGER NOT NULL CHECK(role BETWEEN 0 AND 3 AND (length(subject)>0 OR role<3)),
    changed_at INTEGER NOT NULL CHECK(changed_at>0)) WITHOUT ROWID;";

/// A rolling deployment can keep a narrow table indefinitely. Widen it in
/// the same transaction as the first group replay, never on ordinary open.
fn prepare_group_replay(db: &Database) -> Result<()> {
    let narrow = db.query(
        "SELECT 1 FROM sqlite_schema WHERE name='members' AND sql LIKE '%length(subject) IN (0,32)%'",
        [], |_| Ok(()),
    )?;
    if !narrow.is_empty() {
        db.batch("ALTER TABLE members RENAME TO narrow_members")?;
        db.batch(MEMBERS)?;
        db.batch("INSERT INTO members SELECT * FROM narrow_members; DROP TABLE narrow_members;")?;
    }
    Ok(())
}

pub(crate) fn prepare(db: &Database) -> Result<()> {
    db.batch(MEMBERS)?;
    crate::invitations::records::prepare(db)?;
    if !db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE name='authority_log'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Ok(());
    }
    db.batch(
        "CREATE TABLE authority_log(position INTEGER PRIMARY KEY,
        entry_id BLOB CHECK(length(entry_id)=16), detail BLOB, added INTEGER NOT NULL);
        CREATE UNIQUE INDEX member_birth ON authority_log(entry_id) WHERE added=1;",
    )?;
    // Reconstruct continuous grants in position order for databases with
    // three-column membership history. The migration commits with the schema.
    let mut entries = HashMap::new();
    db.scan(
        "SELECT position,subject,member_changes.role,invitation_id FROM member_changes
             FULL JOIN invitation_log USING(position) LEFT JOIN redemptions USING(position)
             ORDER BY position",
        [],
        |r| {
            let position = r.get(0)?;
            let change = if let Some(key) = r.get::<_, Option<Vec<u8>>>(1)? {
                let subject = Subject::decode(&key)?;
                let after = r.get::<_, Option<u8>>(2)?.map(Role::decode).transpose()?;
                let prior: Option<(Role, [u8; 16])> = entries.remove(&subject);
                let entry_id = match prior {
                    Some((_, id)) => id,
                    None => mint(db, position)?,
                };
                if let Some(role) = after {
                    entries.insert(subject, (role, entry_id));
                }
                let invitation = r.get::<_, Option<[u8; 16]>>(3)?;
                Some(Change {
                    position,
                    entry_id,
                    subject,
                    before: prior.map(|p| p.0),
                    after,
                    actor: if invitation.is_some() {
                        Some(PrincipalId(r.get(1)?))
                    } else {
                        None
                    },
                    cause: invitation.map_or(Cause::Projection, Cause::Redemption),
                    evidence: None,
                    pattern: None,
                })
            } else {
                None
            };
            log(db, position, change)?;
            Ok(true)
        },
    )
}

/// The first position of a continuous grant identifies it even when a
/// subject leaves and rejoins. The store key scopes that position to one space.
fn mint(db: &Database, position: u64) -> Result<[u8; 16]> {
    let id = identity::mint(
        &SpaceIdentity::new(&db.identity()?.instance_id),
        &identity::Cause::Created {
            ingress: position,
            site: SiteId(*b"cf-row/member                   "),
            ordinal: 0,
        },
    );
    Ok(id.as_bytes()[..16].try_into().unwrap())
}

fn log(db: &Database, position: u64, change: Option<Change>) -> Result<()> {
    db.execute(
        "INSERT INTO authority_log VALUES(?,?,?,?)",
        params![
            position,
            change.map(|c| c.entry_id),
            change.as_ref().map(encode).transpose()?,
            change.is_some_and(|c| c.before.is_none())
        ],
    )?;
    Ok(())
}

impl Writer<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn change_member(
        &self,
        actor: Option<PrincipalId>,
        subject: Subject,
        after: Option<Role>,
        cause: Cause,
        evidence: Option<Evidence>,
        event: Option<Event>,
        pattern: Option<[u8; 32]>,
    ) -> Result<()> {
        if matches!(subject, Subject::Group(_)) {
            return Err(Error::Format("Unsupported member subject"));
        }
        self.write_op(|db| {
            let prior = current(db, subject)?;
            let before = prior.map(|p| p.0);
            if before == after && event.is_none() {
                return Ok(());
            }
            if after != Some(Role::Owner)
                && db
                    .query(
                        "SELECT 1 FROM members WHERE subject<>? AND length(subject)=32 AND role=3 LIMIT 1",
                        [subject.key().as_ref()],
                        |_| Ok(()),
                    )?
                    .is_empty()
            {
                return Err(Error::Format("A space must retain an owner"));
            }
            let position = next_position(db)?;
            let event = if before == Some(Role::Owner) && after != before {
                Event::owner_loss(db, subject, after)?
            } else {
                event
            };
            let entry_id = match prior {
                Some((_, id)) => id,
                None => mint(db, position)?,
            };
            let change = Change {
                position,
                entry_id,
                actor,
                subject,
                before,
                after,
                cause,
                evidence,
                pattern,
            };
            self.apply_authority(db, position, Some(change), event)
        })
    }

    pub(crate) fn apply_authority(
        &self,
        db: &Database,
        position: u64,
        change: Option<Change>,
        event: Option<Event>,
    ) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Authority(position, change, event.clone().map(Box::new))
        });
        log(db, position, change)?;
        if let Some(c) = change {
            if matches!(c.subject, Subject::Group(_)) {
                prepare_group_replay(db)?;
            }
            let bytes = c.subject.key();
            let key = bytes.as_ref();
            db.execute(
                "INSERT INTO member_changes VALUES (?,?,?)",
                params![position, key, c.after.map(|r| r as u8)],
            )?;
            if let Some(role) = c.after {
                db.execute(
                    "INSERT INTO members VALUES (?,?,?) ON CONFLICT(subject)
                    DO UPDATE SET role=excluded.role,changed_at=excluded.changed_at",
                    params![key, role as u8, position],
                )?;
            } else {
                db.execute("DELETE FROM members WHERE subject=?", [key])?;
            }
            self.membership.borrow_mut().push(c);
        }
        if let Some(event) = event {
            db.execute(
                "INSERT INTO invitation_log VALUES (?,?)",
                params![position, encode(&event)?],
            )?;
            event.apply(db, position)?;
        }
        Ok(())
    }
}

impl Store {
    /// Returns a shared view of this space's current member relation.
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// Projects a trusted grant or genesis entry without a client event.
    pub fn set_member(&mut self, subject: Subject, role: Option<Role>) -> Result<()> {
        self.write(|w| w.change_member(None, subject, role, Cause::Projection, None, None, None))
    }

    /// The last membership transition, skipping invitation-only positions.
    pub fn last_member_change(&self) -> Result<Option<Change>> {
        let sql = "SELECT detail FROM authority_log
                   WHERE detail IS NOT NULL ORDER BY position DESC LIMIT 1";
        self.db()
            .query(sql, [], |r| r.get::<_, Vec<u8>>(0))?
            .pop()
            .as_deref()
            .map(decode)
            .transpose()
    }

    /// Reads the ordered owner view, before host authorization.
    pub fn member_changes(&self) -> Result<Vec<Change>> {
        self.member_changes_after(0)
    }

    /// Reads just the changes made since the start of a writer turn.
    pub fn member_changes_after(&self, previous: u64) -> Result<Vec<Change>> {
        self.db()
            .query(
                "SELECT detail FROM authority_log WHERE detail IS NOT NULL AND position>? ORDER BY position",
                [previous],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .iter()
            .map(|bytes| decode(bytes))
            .collect()
    }

    /// Exports membership and invitation changes for the directory after sync.
    pub fn authority_records(&self) -> Result<Vec<AuthorityRecord>> {
        self.authority_records_after(0)
    }

    /// Reads only the suffix not yet mirrored by the directory.
    pub fn authority_records_after(&self, position: u64) -> Result<Vec<AuthorityRecord>> {
        let origin = self.db().identity()?.instance_id;
        let mut records = Vec::new();
        self.db().scan(
            "SELECT position,detail,event FROM authority_log
             LEFT JOIN invitation_log USING(position) WHERE position > ? ORDER BY position",
            [position],
            |r| {
                records.push(AuthorityRecord {
                    origin,
                    position: r.get(0)?,
                    change: r
                        .get::<_, Option<Vec<u8>>>(1)?
                        .as_deref()
                        .map(decode)
                        .transpose()?,
                    invitation: r.get(2)?,
                });
                Ok(true)
            },
        )?;
        Ok(records)
    }

    /// Applies a trusted directory log to a restored file of this space.
    pub fn restore_authority(&mut self, records: &[AuthorityRecord]) -> Result<()> {
        let current = self.authority_records()?;
        if !records.starts_with(&current) {
            return Err(Error::Format("Conflicting authority history"));
        }
        let origin = self.db().identity()?.instance_id;
        // Restoring a narrow backup may copy its roster along with the log.
        self.write_batch(|w| {
            w.write_op(|db| {
                for record in &records[current.len()..] {
                    let position = next_position(db)?;
                    let event: Option<Event> =
                        record.invitation.as_deref().map(decode).transpose()?;
                    if record.origin != origin
                        || record.position != position
                        || record.change.is_some_and(|c| c.position != position)
                        || event.as_ref().map(Event::member).transpose()?.flatten()
                            != record
                                .change
                                .filter(|_| event.is_some())
                                .map(|c| (c.subject, c.after))
                        || (event.is_none()
                            && record
                                .change
                                .is_none_or(|c| matches!(c.cause, Cause::Redemption(_))))
                    {
                        return Err(Error::Format("Invalid authority history"));
                    }
                    w.apply_authority(db, position, record.change, event)?;
                }
                Ok(())
            })
        })
    }

    pub(crate) fn open_members(&mut self) -> Result<()> {
        load_members(&self.db(), &self.members)
    }
}

#[cfg(test)]
mod tests;
