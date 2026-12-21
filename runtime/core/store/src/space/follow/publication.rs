//! FOLLOW-1 through FOLLOW-8 keep the publisher, release material and
//! statement history together in the source's batch transaction.

use super::*;
use crate::binding::{decode_retained_plan, fetch_blob, retain_blob};
use commonfabric_core_identity::releases::{Action, PublicationStatement};
use commonfabric_core_ir::{
    bundle::{SourceManifest, content_hash},
    plan::{EffectId, ExecutablePlan, PlanHash, VerbId},
};

pub use crate::schema::admin::Audience;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Publication {
    pub lineage: LineageId,
    pub publisher: PrincipalId,
    pub audience: Audience,
    pub deprecated: bool,
    pub number: u64,
    pub plan: PlanHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedStatement {
    pub recorded_at_ms: i64,
    pub bytes: Vec<u8>,
}

/// The host supplies the running root followed by the compile's subplans,
/// or the verified plan of the replacement release named by the map.
pub enum Material<'a> {
    Release {
        running: &'a [PlanHash],
        lock: &'a [u8],
    },
    Replacement(&'a ExecutablePlan),
    None,
}

fn publication(row: &rusqlite::Row<'_>) -> rusqlite::Result<Publication> {
    Ok(Publication {
        lineage: row.get(0)?,
        publisher: PrincipalId(row.get(1)?),
        audience: if row.get(2)? {
            Audience::Members
        } else {
            Audience::Everyone
        },
        deprecated: row.get(3)?,
        number: u64::from_be_bytes(row.get(4)?),
        plan: PlanHash(row.get(5)?),
    })
}
fn has(db: &ReadOnlyDb<'_>, lineage: LineageId) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM publications WHERE lineage=?",
            [lineage],
            |_| Ok(()),
        )?
        .is_empty())
}

impl Store {
    pub fn has_publication(&self, lineage: LineageId) -> Result<bool> {
        has(&self.db(), lineage)
    }
    pub fn list_publications(&self) -> Result<Vec<Publication>> {
        self.db().query(
            "SELECT lineage,publisher,members_only,deprecated,number,plan
             FROM publications ORDER BY lineage",
            [],
            publication,
        )
    }

    /// Returns source records in commit order for an authorized reader.
    pub fn list_release_statements(&self, lineage: LineageId) -> Result<Vec<RecordedStatement>> {
        self.db().query(
            "SELECT recorded_at_ms,statement FROM release_statements
             WHERE lineage=? ORDER BY sequence",
            [lineage],
            |r| {
                Ok(RecordedStatement {
                    recorded_at_ms: r.get(0)?,
                    bytes: r.get(1)?,
                })
            },
        )
    }
}

impl Writer<'_> {
    /// Used by the forget guard in the same transaction (FOLLOW-5).
    pub fn has_publication(&self, lineage: LineageId) -> Result<bool> {
        has(&self.db().read_only(), lineage)
    }
}

impl SpaceTransaction<'_, '_> {
    /// Opens a publication with its first signed release.
    pub fn publish_lineage(
        &self,
        audience: Audience,
        signed: &SignedStatement,
        material: Material<'_>,
    ) -> Result<()> {
        self.publish(Some(audience), signed, material)
    }

    /// Appends a later release or control to an existing publication.
    pub fn record_release_statement(
        &self,
        signed: &SignedStatement,
        material: Material<'_>,
    ) -> Result<()> {
        self.publish(None, signed, material)
    }

    fn publish(
        &self,
        audience: Option<Audience>,
        signed: &SignedStatement,
        material: Material<'_>,
    ) -> Result<()> {
        self.writer
            .write_op(|db| self.append_publication(db, audience, signed, material))
    }

    fn append_publication(
        &self,
        db: &Database,
        audience: Option<Audience>,
        signed: &SignedStatement,
        material: Material<'_>,
    ) -> Result<()> {
        self.direct()?;
        let actor = self.owner()?;
        let Statement::Publication(p) = &signed.statement else {
            return Err(Error::Format("Expected publication statement"));
        };
        if p.publisher.digest() != actor.owner.0 || p.source_space.digest() != self.event.space {
            return Err(Error::Format("Wrong publisher or source"));
        }
        let current = db
            .query(
                "SELECT lineage,publisher,members_only,deprecated,number,plan
             FROM publications WHERE lineage=?",
                [p.lineage],
                publication,
            )?
            .pop();
        let previous = db
            .query(
                "SELECT statement FROM release_statements WHERE lineage=?
              ORDER BY sequence DESC LIMIT 1",
                [p.lineage],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|b| {
                SignedStatement::decode_stored(&b)
                    .map_err(|_| Error::Format("Invalid publication head"))
            })
            .transpose()?;
        if current.is_some() == audience.is_some()
            || current.is_some() != previous.is_some()
            || current.is_some_and(|c| c.publisher != actor.owner)
        {
            return Err(Error::Format("Invalid publication transition"));
        }
        let time = actor
            .recorded_at_ms
            .try_into()
            .map_err(|_| Error::Format("Invalid batch time"))?;
        verify_statement(signed, previous.as_ref(), &p.publisher, time)
            .map_err(|_| Error::Format("Invalid release statement"))?;
        let bytes = signed
            .encode()
            .map_err(|_| Error::Format("Invalid release encoding"))?;
        let lock = match (&p.action, material) {
            (Action::Release { plan, subplans, .. }, Material::Release { running, lock })
                if running
                    .iter()
                    .map(|h| &h.0)
                    .eq(std::iter::once(plan).chain(subplans)) =>
            {
                Some(lock)
            }
            (Action::Retract { .. } | Action::HandOver { .. }, Material::None) => None,
            (Action::Deprecate { replacement, .. }, material) => {
                if let Some(r) = replacement
                    && let Some(map) = &r.map
                {
                    let Material::Replacement(next) = material else {
                        return Err(Error::Format("Missing replacement plan"));
                    };
                    let head = current.ok_or(Error::Format("Missing publication"))?;
                    let (prior, _) = installed(db, head.plan)?;
                    if next.header.lineage.0 != r.lineage
                        || map.sinks.iter().any(|&(a, b)| {
                            !prior.effects.contains_key(&EffectId(a))
                                || !next.effects.contains_key(&EffectId(b))
                        })
                        || map.verbs.iter().any(|&(a, b)| {
                            !prior.interface.verbs.contains_key(&VerbId(a))
                                || !next.interface.verbs.contains_key(&VerbId(b))
                        })
                    {
                        return Err(Error::Format("Undeclared replacement pair"));
                    }
                } else if !matches!(material, Material::None) {
                    return Err(Error::Format("Unexpected replacement material"));
                }
                None
            }
            _ => return Err(Error::Format("Incorrect publication material")),
        };
        self.writer.record_space_change(|| {
            crate::space::replay::Mutation::Publication(
                audience,
                bytes.clone(),
                lock.map(<[u8]>::to_vec),
                actor.recorded_at_ms,
            )
        });
        persist(db, p, audience, &bytes, lock, actor.recorded_at_ms)
    }
}

impl Writer<'_> {
    pub(crate) fn replay_publication(
        &self,
        audience: Option<Audience>,
        bytes: &[u8],
        lock: Option<&[u8]>,
        time: i64,
    ) -> Result<()> {
        let Statement::Publication(p) = SignedStatement::decode_stored(bytes)
            .map_err(|_| Error::Format("Invalid publication record"))?
            .statement
        else {
            return Err(Error::Format("Expected publication statement"));
        };
        persist(self.db(), &p, audience, bytes, lock, time)
    }
}

fn persist(
    db: &Database,
    p: &PublicationStatement,
    audience: Option<Audience>,
    bytes: &[u8],
    lock: Option<&[u8]>,
    time: i64,
) -> Result<()> {
    let number = p.number.to_be_bytes();
    let mut release = None;
    let mut retraction = None;
    match &p.action {
        Action::Release { plan, .. } => {
            retain(db, p, lock.ok_or(Error::Format("Missing release lock"))?)?;
            release = Some(number);
            if let Some(audience) = audience {
                db.execute(
                    "INSERT INTO publications VALUES (?,?,?,0,?,?)",
                    params![
                        p.lineage,
                        p.publisher.digest(),
                        audience == Audience::Members,
                        number,
                        plan
                    ],
                )?;
            } else {
                db.execute(
                    "UPDATE publications SET number=?,plan=? WHERE lineage=?",
                    params![number, plan, p.lineage],
                )?;
            }
        }
        Action::Retract { target, .. } => retraction = Some(target.to_be_bytes()),
        Action::HandOver { successor } => {
            db.execute(
                "UPDATE publications SET publisher=? WHERE lineage=?",
                params![successor.digest(), p.lineage],
            )?;
        }
        Action::Deprecate { .. } => {
            db.execute(
                "UPDATE publications SET deprecated=1 WHERE lineage=?",
                [p.lineage],
            )?;
        }
    }
    db.execute(
        "INSERT INTO release_statements
             (lineage,recorded_at_ms,release_number,retraction,statement) VALUES (?,?,?,?,?)",
        params![p.lineage, time, release, retraction, bytes],
    )?;
    Ok(())
}

fn installed(db: &Database, hash: PlanHash) -> Result<(ExecutablePlan, Option<Hash>)> {
    let (bytes, bundle) = db
        .query(
            "SELECT executable,bundle_hash FROM plans WHERE hash=?",
            [hash.0],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?)),
        )?
        .pop()
        .ok_or(Error::Format("Missing published plan"))?;
    Ok((decode_retained_plan(hash, &bytes)?, bundle))
}

/// Executables stay in the plan catalog. Pin the lock and source blobs so
/// a later source-only save can release its own references independently.
fn retain(db: &Database, p: &PublicationStatement, lock_bytes: &[u8]) -> Result<()> {
    let Action::Release {
        plan,
        subplans,
        lock,
        bundle,
        ..
    } = &p.action
    else {
        unreachable!()
    };
    if content_hash(lock_bytes) != *lock {
        return Err(Error::Format("Release differs from running compile"));
    }
    let (root, held) = installed(db, PlanHash(*plan))?;
    if root.header.lineage.0 != p.lineage || bundle.is_some() && held != *bundle {
        return Err(Error::Format("Release differs from installed source"));
    }
    for hash in subplans {
        installed(db, PlanHash(*hash))?;
    }
    retain_blob(db, lock, lock_bytes)?;
    if let Some(hash) = bundle {
        let bytes = pin(db, hash)?;
        if let Ok(manifest) = SourceManifest::decode(&bytes) {
            if manifest.lock_hash != Some(*lock) {
                return Err(Error::Format("Release lock mismatch"));
            }
            for module in manifest.modules.values() {
                pin(db, module)?;
            }
        }
    }
    Ok(())
}

fn pin(db: &Database, hash: &Hash) -> Result<Vec<u8>> {
    let bytes = fetch_blob(db, hash)?.ok_or(Error::Format("Missing release blob"))?;
    retain_blob(db, hash, &bytes)?;
    Ok(bytes)
}
