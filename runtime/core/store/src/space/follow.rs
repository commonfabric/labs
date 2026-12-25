//! Monotone-plane relations for a single SQLite space. The host authorizes
//! views and supplies the readable publications for reference installations.

mod history;
mod publication;
pub mod succession;

pub(crate) use history::Change;
pub use history::{FollowHistory, ReleaseAdmission};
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

/// Written only alongside the corresponding authenticated upgrade.
pub struct ReleaseInstall<'a> {
    pub number: u64,
    pub prior: Hash,
    pub digest: Hash,
    pub restored_position: Option<u64>,
    pub migration: Option<&'a crate::binding::ReleaseMigration>,
    pub evidence: Option<commonfabric_core_kernel::succession::Evidence>,
}

pub(crate) const SCHEMA: &str = include_str!("follow/schema.sql");

pub use crate::schema::admin::{Mode, Settings};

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
                SignedStatement::decode_stored(&b)
                    .map_err(|_| Error::Format("Invalid upgrade record"))
            })
            .collect()
    }
}

impl SpaceTransaction<'_, '_> {
    /// Publishes the exact plan admitted by FOLLOW-22. A restore can be
    /// several releases behind the monotone plane, so match the numbered
    /// record and its predecessor, even when a newer record exists.
    pub fn install_release(
        &self,
        plan: &commonfabric_core_ir::plan::ExecutablePlan,
        install: ReleaseInstall<'_>,
    ) -> Result<()> {
        let ReleaseInstall {
            number,
            prior,
            digest,
            restored_position,
            migration,
            evidence,
        } = install;
        let invalid = Error::Format("Missing release admission");
        let hash = commonfabric_core_ir::plan::executable_hash(plan)?;
        self.writer.write_op(|db| {
            let bytes = db
                .query(
                    "SELECT u.statement FROM follows f JOIN upgrade_records u USING(follow_id)
                 WHERE f.active=1 AND f.lineage=? AND u.number=?",
                    params![plan.header.lineage.0, number.to_be_bytes()],
                    |r| r.get::<_, Vec<u8>>(0),
                )?
                .pop()
                .ok_or(Error::Format("Missing active release"))?;
            let signed = SignedStatement::decode_stored(&bytes)
                .map_err(|_| Error::Format("Invalid upgrade record"))?;
            let Statement::Upgrade(u) = &signed.statement else {
                return Err(invalid);
            };
            if self.event.review.is_some()
                || u.new_plan != hash.0
                || u.prior_plan != prior
                || u.position != restored_position.unwrap_or(self.positions.space_position)
                || signed.digest().ok() != Some(digest)
            {
                return Err(invalid);
            }
            if restored_position.is_some() {
                if db.execute(
                    "DELETE FROM pending_release_restore WHERE digest=?",
                    [digest],
                )? != 1
                {
                    return Err(invalid);
                }
            } else if self.writer.release.take() != Some(digest) {
                return Err(invalid);
            }
            if let Some(edge) = evidence {
                succession::record(self.writer, digest, u, edge)?;
            }
            let bytes = commonfabric_core_ir::plan::encode_executable(plan)?;
            let image = migration.map(|m| m.image(self.writer.db())).transpose()?;
            self.writer.record_space_change(|| {
                super::replay::Mutation::Release(bytes, restored_position.map(|_| digest), image)
            });
            self.writer.install_release_schema(plan, migration)
        })
    }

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
    pub(super) fn append_follow(&self, db: &Database, change: Change) -> Result<()> {
        self.record_space_change(|| super::replay::Mutation::Follow(Box::new(change.clone())));
        history::append(db, change)
    }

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
            self.append_follow(
                db,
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
        self.write_op(|db| self.append_follow(db, Change::Withdraw(lineage)))
    }

    pub fn record_standing_follow(
        &self,
        origin: Origin,
        scope: StandingScope,
        settings: Settings,
        existing: &[Target],
    ) -> Result<()> {
        self.write_op(|db| {
            self.append_follow(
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
        self.write_op(|db| self.append_follow(db, Change::WithdrawStanding))
    }

    /// Marks a replacement only in the transaction that installs its successor.
    pub fn mark_replacement_applied(&self, id: Hash) -> Result<()> {
        self.write_op(|db| self.append_follow(db, Change::Replacement(id)))
    }

    /// Advances only alongside a signed audit record. The observed digest
    /// comes from the source at the current installed number, before staging.
    pub fn advance_follow_installed(
        &self,
        server: &MlDsa65Did,
        record: &SignedStatement,
        observed: Observation,
    ) -> Result<()> {
        self.advance_with_admission(server, record, observed, None)
    }

    /// Installs the local writer record and the server proof at one log position.
    pub fn advance_with_admission(
        &self,
        server: &MlDsa65Did,
        record: &SignedStatement,
        observed: Observation,
        admission: Option<ReleaseAdmission>,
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
            self.append_follow(
                db,
                match admission {
                    Some(admission) => Change::AdmittedUpgrade(bytes, Box::new(admission)),
                    None => Change::Upgrade(bytes),
                },
            )?;
            self.release.set(Some(
                record
                    .digest()
                    .map_err(|_| Error::Format("Invalid record digest"))?,
            ));
            Ok(())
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

/// Resolves the issuer's publication at the authenticated reference home.
pub type ReferencePublisher =
    dyn Fn(SpaceId, LineageId, PrincipalId) -> Option<(PrincipalId, i64)> + Send + Sync;

impl Store {
    pub fn set_reference_publisher(&mut self, resolver: std::sync::Arc<ReferencePublisher>) {
        self.reference_publisher = Some(resolver);
    }

    /// A save alone never creates a home for a standing follow.
    pub fn reference_homes(&self) -> Result<Vec<(SpaceId, LineageId)>> {
        let db = self.db();
        if db
            .query(
                "SELECT 1 FROM sqlite_schema WHERE name='reference_homes'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
        {
            return Ok(vec![]);
        }
        db.query(
            "SELECT home,lineage FROM reference_homes ORDER BY lineage",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }
}

impl Writer<'_> {
    /// A reference registers its first home once. Reusing the reference
    /// after an individual unfollow cannot recreate that follow.
    pub(crate) fn register_reference_home(&self, home: SpaceId, lineage: LineageId) -> Result<()> {
        self.write_op(|db| {
            db.batch(
                "CREATE TABLE IF NOT EXISTS reference_homes(
                lineage BLOB PRIMARY KEY, home BLOB NOT NULL) WITHOUT ROWID",
            )?;
            if db.execute(
                "INSERT OR IGNORE INTO reference_homes VALUES(?,?)",
                params![lineage, home],
            )? == 1
                && let Some(resolve) = self.reference_publisher
                && let Some(s) = standing(&db.read_only(), true)?.pop()
                && s.scope.source_space.is_none_or(|v| v == home)
                && !self.is_lineage_followed(lineage)?
                && let Some((publisher, time)) = resolve(home, lineage, s.origin.owner)
            {
                let position = crate::log::meta(db, "space_position")?
                    .checked_add(1)
                    .ok_or(Error::Format("Space position exhausted"))?;
                self.follow_reference(
                    Target {
                        source_space: home,
                        lineage,
                        publisher,
                    },
                    position,
                    time,
                )?;
            }
            Ok(())
        })
    }
}

/// A refused automatic submission survives parking. Its digest selects
/// only the exact signed release, never another publisher's observation.
pub struct Refusal {
    pub reason: String,
    pub changes: Option<Vec<u8>>,
    pub difference: Option<Vec<u8>>,
}

// Servers without a version of the comparison wrote `release_refusals`. No
// release there is known to be refused by a later one, so nothing reads it.
impl Store {
    /// The refusal of `release`, unless a comparison earlier than `comparison`
    /// gave it (FOLLOW-24).
    pub fn release_refusal(
        &self,
        id: Hash,
        release: Hash,
        comparison: u32,
    ) -> Result<Option<Refusal>> {
        let db = self.db();
        if db
            .query(
                "SELECT 1 FROM sqlite_schema WHERE name='refused_releases'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
        {
            return Ok(None);
        }
        let sql = "SELECT reason,changes,difference FROM refused_releases
            WHERE follow_id=? AND release=? AND comparison>=?";
        Ok(db
            .query(sql, params![id, release, comparison], |row| {
                Ok(Refusal {
                    reason: row.get(0)?,
                    changes: row.get(1)?,
                    difference: row.get(2)?,
                })
            })?
            .pop())
    }

    pub fn refuse_release(
        &mut self,
        id: Hash,
        release: Hash,
        comparison: u32,
        refusal: Refusal,
    ) -> Result<()> {
        self.write(|w| {
            w.write_op(|db| {
                db.batch(
                    "CREATE TABLE IF NOT EXISTS refused_releases(
                    follow_id BLOB PRIMARY KEY, release BLOB, comparison INTEGER,
                    reason TEXT, changes BLOB, difference BLOB) WITHOUT ROWID",
                )?;
                db.execute(
                    "INSERT OR REPLACE INTO refused_releases VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        release,
                        comparison,
                        refusal.reason,
                        refusal.changes,
                        refusal.difference
                    ],
                )?;
                Ok(())
            })
        })
    }
}
