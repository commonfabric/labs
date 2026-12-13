//! Monotone-plane relations for a single SQLite space. The host authorizes
//! views and supplies the readable publications for reference installations.

mod history;
mod publication;

use history::Change;
pub use history::FollowHistory;
pub use publication::{Audience, Material, Publication, RecordedStatement};

use super::{SpaceTransaction, genesis};
use crate::{
    binding::{Database, Error, ReadOnlyDb, Result, Store, Writer},
    events::PrincipalId,
    invitations::records::own_role,
    members::Role,
    two_commit::SpaceId,
};
use commonfabric_core_identity::{
    LineageId, MlDsa65Did,
    releases::{Hash, SignedStatement, Statement, verify_statement},
};
use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity, mint};
use rusqlite::params;
use serde::{Deserialize, Serialize};

pub(crate) const SCHEMA: &str = include_str!("follow/schema.sql");

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Auto,
    Review,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub mode: Mode,
    pub hold_ms: u64,
    pub keeps_source: bool,
}

/// Attribution is fixed at creation even if this owner later leaves.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub owner: PrincipalId,
    pub delegate: Option<PrincipalId>,
    pub position: u64,
    pub recorded_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub lineage: LineageId,
    pub source_space: SpaceId,
    pub publisher: PrincipalId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Status {
    Active,
    Unfollowed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Follow {
    pub follow_id: Hash,
    pub target: Target,
    pub origin: Origin,
    pub settings: Settings,
    pub installed_number: u64,
    pub installed_digest: Option<Hash>,
    pub status: Status,
    pub replacement_applied: bool,
}

/// Latest source identity and statement at the installed number. A missing
/// digest for an installed release conflicts even after a source restore.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub target: Target,
    pub installed_digest: Option<Hash>,
}

impl Follow {
    /// The host supplies the current publisher from the publication view.
    pub fn holds(&self, publisher: PrincipalId) -> bool {
        self.status == Status::Active && self.target.publisher == publisher
    }

    /// Checks the source's statement at the installed number (FOLLOW-20).
    pub fn conflicts(&self, observed: Option<Hash>) -> bool {
        self.installed_number != 0 && self.installed_digest != observed
    }
}

/// Absent selectors cover every readable home and publisher.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct StandingScope {
    pub publisher: Option<PrincipalId>,
    pub source_space: Option<SpaceId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StandingFollow {
    pub scope: StandingScope,
    pub origin: Origin,
    pub settings: Settings,
    pub status: Status,
}

fn status(active: bool) -> Status {
    if active {
        Status::Active
    } else {
        Status::Unfollowed
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Cannot encode follow"))
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid follow"))
}

fn follows(db: &ReadOnlyDb<'_>) -> Result<Vec<Follow>> {
    let mut rows = vec![];
    db.scan(
        "SELECT follow_id,lineage,source_space,publisher,owner,recorded_at_ms,terms,
            installed_number,installed_digest,active,replacement_applied FROM follows
            ORDER BY sequence",
        [],
        |r| {
            let (delegate, position, settings) = decode(&r.get::<_, Vec<u8>>(6)?)?;
            rows.push(Follow {
                follow_id: r.get(0)?,
                target: Target {
                    lineage: r.get(1)?,
                    source_space: r.get(2)?,
                    publisher: PrincipalId(r.get(3)?),
                },
                origin: Origin {
                    owner: PrincipalId(r.get(4)?),
                    recorded_at_ms: r.get(5)?,
                    delegate,
                    position,
                },
                settings,
                installed_number: u64::from_be_bytes(r.get(7)?),
                installed_digest: r.get(8)?,
                status: status(r.get(9)?),
                replacement_applied: r.get(10)?,
            });
            Ok(true)
        },
    )?;
    Ok(rows)
}

fn standing(db: &ReadOnlyDb<'_>, active_only: bool) -> Result<Vec<StandingFollow>> {
    let mut rows = vec![];
    db.scan(
        "SELECT publisher,source_space,owner,recorded_at_ms,terms,active FROM standing_follows
             WHERE active=1 OR NOT ? ORDER BY sequence",
        [active_only],
        |r| {
            let (delegate, position, settings) = decode(&r.get::<_, Vec<u8>>(4)?)?;
            rows.push(StandingFollow {
                scope: StandingScope {
                    publisher: r.get::<_, Option<Hash>>(0)?.map(PrincipalId),
                    source_space: r.get(1)?,
                },
                origin: Origin {
                    owner: PrincipalId(r.get(2)?),
                    recorded_at_ms: r.get(3)?,
                    delegate,
                    position,
                },
                settings,
                status: status(r.get(5)?),
            });
            Ok(true)
        },
    )?;
    Ok(rows)
}

fn followed(db: &ReadOnlyDb<'_>, lineage: LineageId) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM follows WHERE lineage=? AND active=1",
            [lineage],
            |_| Ok(()),
        )?
        .is_empty())
}

impl Store {
    /// Includes withdrawn rows so an inspector can resolve old records.
    pub fn list_follows(&self) -> Result<Vec<Follow>> {
        follows(&self.db())
    }
    pub fn list_standing_follows(&self) -> Result<Vec<StandingFollow>> {
        standing(&self.db(), false)
    }
    pub fn is_lineage_followed(&self, lineage: LineageId) -> Result<bool> {
        followed(&self.db(), lineage)
    }
    pub fn list_upgrade_records(&self, id: Hash) -> Result<Vec<SignedStatement>> {
        self.db()
            .query(
                "SELECT statement FROM upgrade_records WHERE follow_id=? ORDER BY sequence",
                [id],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .into_iter()
            .map(|b| {
                SignedStatement::decode(&b).map_err(|_| Error::Format("Invalid upgrade record"))
            })
            .collect()
    }
}

impl SpaceTransaction<'_, '_> {
    fn owner(&self) -> Result<Origin> {
        let owner = self.actor();
        if own_role(self.writer.db(), owner)? != Some(Role::Owner) {
            return Err(Error::Format("Owner required"));
        }
        Ok(Origin {
            owner,
            delegate: self.event.provenance.map(|p| p.delegate),
            position: self.positions.space_position,
            recorded_at_ms: self.batch_time_ms,
        })
    }

    pub fn record_follow(&self, target: Target, settings: Settings) -> Result<Hash> {
        self.writer.record_follow(self.owner()?, target, settings)
    }

    pub fn unfollow_lineage(&self, lineage: LineageId) -> Result<()> {
        self.owner()?;
        self.writer.unfollow_lineage(lineage)
    }

    /// Backfills references whose publications the issuer can read.
    pub fn record_standing_follow(
        &self,
        scope: StandingScope,
        settings: Settings,
        existing: &[Target],
    ) -> Result<()> {
        self.writer
            .record_standing_follow(self.owner()?, scope, settings, existing)
    }

    pub fn unfollow_standing(&self) -> Result<()> {
        self.owner()?;
        self.writer.unfollow_standing()
    }
}

impl Writer<'_> {
    pub fn is_lineage_followed(&self, lineage: LineageId) -> Result<bool> {
        followed(&self.db().read_only(), lineage)
    }

    /// Records an admitted follow. Replacement retires the old identifier.
    pub fn record_follow(
        &self,
        origin: Origin,
        target: Target,
        settings: Settings,
    ) -> Result<Hash> {
        self.write_op(|db| {
            let sequence = history::next(db)?;
            let space = SpaceIdentity::new(&db.identity()?.instance_id);
            let id = *mint(
                &space,
                &Cause::Created {
                    ingress: sequence,
                    site: SiteId(*b"cf-row/follow                   "),
                    ordinal: 0,
                },
            )
            .as_bytes();
            history::apply(
                db,
                sequence,
                Change::Follow {
                    id,
                    origin,
                    target,
                    settings,
                },
            )?;
            Ok(id)
        })
    }

    pub fn unfollow_lineage(&self, lineage: LineageId) -> Result<()> {
        self.write_op(|db| history::append(db, Change::Withdraw(lineage)))
    }

    pub fn record_standing_follow(
        &self,
        origin: Origin,
        scope: StandingScope,
        settings: Settings,
        existing: &[Target],
    ) -> Result<()> {
        self.write_op(|db| {
            history::append(
                db,
                Change::Standing {
                    origin,
                    scope,
                    settings,
                },
            )?;
            for target in existing {
                self.follow_reference(*target, origin.position, origin.recorded_at_ms)?;
            }
            Ok(())
        })
    }

    /// Called in the reference installation batch for a readable publication.
    /// The reference's home and publisher come from the host's verified view.
    pub fn follow_reference(
        &self,
        target: Target,
        position: u64,
        recorded_at_ms: i64,
    ) -> Result<Option<Hash>> {
        self.write_op(|db| {
            let Some(s) = standing(&db.read_only(), true)?.pop() else {
                return Ok(None);
            };
            if s.scope.publisher.is_some_and(|p| p != target.publisher)
                || s.scope
                    .source_space
                    .is_some_and(|space| space != target.source_space)
                || self.is_lineage_followed(target.lineage)?
            {
                return Ok(None);
            }
            self.record_follow(
                Origin {
                    position,
                    recorded_at_ms,
                    ..s.origin
                },
                target,
                s.settings,
            )
            .map(Some)
        })
    }

    pub fn unfollow_standing(&self) -> Result<()> {
        self.write_op(|db| history::append(db, Change::WithdrawStanding))
    }

    /// Marks a replacement only in the transaction that installs its successor.
    pub fn mark_replacement_applied(&self, id: Hash) -> Result<()> {
        self.write_op(|db| history::append(db, Change::Replacement(id)))
    }

    /// Advances only alongside a signed audit record. The observed digest
    /// comes from the source at the current installed number, before staging.
    pub fn advance_follow_installed(
        &self,
        server: &MlDsa65Did,
        record: &SignedStatement,
        observed: Observation,
    ) -> Result<()> {
        self.write_op(|db| {
            verify_statement(record, None, server, 0)
                .map_err(|_| Error::Format("Invalid server signature"))?;
            let Statement::Upgrade(u) = &record.statement else {
                return Err(Error::Format("Expected upgrade record"));
            };
            let (source, publisher, installed) = db
                .query(
                    "SELECT source_space,publisher,installed_digest FROM follows
                 WHERE follow_id=? AND lineage=? AND active=1",
                    params![u.follow_id, u.lineage],
                    |r| {
                        Ok((
                            r.get::<_, SpaceId>(0)?,
                            PrincipalId(r.get(1)?),
                            r.get::<_, Option<Hash>>(2)?,
                        ))
                    },
                )?
                .pop()
                .ok_or(Error::Format("Missing active follow"))?;
            if observed.target
                != (Target {
                    source_space: source,
                    publisher,
                    lineage: u.lineage,
                })
            {
                return Err(Error::Format("Suspended follow"));
            }
            if installed.is_some() && installed != observed.installed_digest {
                return Err(Error::Format("Conflicting installed release"));
            }
            let bytes = record
                .encode()
                .map_err(|_| Error::Format("Invalid upgrade encoding"))?;
            history::append(db, Change::Upgrade(bytes))
        })
    }

    /// Records the server proof and raises the high-water mark together.
    pub fn record_upgrade_record(
        &self,
        server: &MlDsa65Did,
        record: &SignedStatement,
        observed: Observation,
    ) -> Result<()> {
        self.advance_follow_installed(server, record, observed)
    }
}
