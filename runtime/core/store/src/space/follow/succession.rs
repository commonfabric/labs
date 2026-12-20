//! RULING-PENDING(LABEL-97). A committed publication is evidence for
//! checking a statement. It never changes the statement or its issuer.

use super::*;
use commonfabric_core_kernel::succession::{
    Evidence, FollowInstallation, SuccessionLink, plan_matches_evidence,
};
pub use commonfabric_core_kernel::{
    succession::{OwnerStatement, PlanStatement, SuccessionSettings},
    trusted::Endorsement,
};

pub(super) fn record(
    writer: &Writer<'_>,
    digest: Hash,
    u: &commonfabric_core_identity::releases::UpgradeRecord,
    evidence: Evidence,
) -> Result<()> {
    let invalid = Error::Format("Invalid publication evidence");
    let (link, home, f, target) = match evidence {
        Evidence::Release {
            link,
            source_space,
            installed: Some(f),
        } if link.issuer == u.publisher.digest() => (link, source_space, f, link.lineage),
        Evidence::Replacement {
            link,
            source_space,
            installed: Some(f),
            replacement_lineage,
        } if replacement_lineage != link.lineage => (link, source_space, f, replacement_lineage),
        _ => return Err(invalid),
    };
    if f.space != u.space.digest()
        || f.source_space != home
        || f.lineage != link.lineage
        || f.publisher != link.issuer
        || target != u.lineage
        || link.to_plan != u.new_plan
    {
        return Err(invalid);
    }
    let row = [
        digest,
        f.space,
        home,
        link.issuer,
        link.lineage,
        link.from_plan,
        target,
        link.to_plan,
    ];
    writer.record_space_change(|| crate::space::replay::Mutation::Succession(Box::new(row)));
    insert(writer.db(), row)
}

pub(crate) fn insert(db: &Database, row: [Hash; 8]) -> Result<()> {
    db.batch(
        "CREATE TABLE IF NOT EXISTS release_succession(
       record BLOB PRIMARY KEY, space BLOB, home BLOB, issuer BLOB,
       lineage BLOB, predecessor BLOB, target BLOB, successor BLOB) WITHOUT ROWID",
    )?;
    db.execute(
        "INSERT INTO release_succession VALUES(?,?,?,?,?,?,?,?)",
        row,
    )?;
    Ok(())
}

impl Store {
    /// RULING-PENDING(LABEL-97). The host verifies the statement, revocation
    /// and historical ownership. The candidate is the installed head.
    pub fn matches_release_statement(
        &self,
        statement: &PlanStatement<'_>,
        owner: Option<OwnerStatement>,
        lineage: LineageId,
        settings: SuccessionSettings,
    ) -> Result<bool> {
        let Some(plan) = self.active_plan(commonfabric_core_ir::plan::LineageId(lineage))? else {
            return Ok(false);
        };
        let db = self.db();
        // RULING-PENDING(LABEL-97). Strict deployments only compare the root.
        let links = if settings.successor_trust
            && !db
                .query(
                    "SELECT 1 FROM sqlite_schema WHERE name='release_succession'",
                    [],
                    |_| Ok(()),
                )?
                .is_empty()
        {
            let sql = "SELECT space,home,issuer,lineage,predecessor,target,successor
                FROM release_succession";
            db.query(sql, [], |row| {
                let source_space = row.get(1)?;
                let link = SuccessionLink {
                    issuer: row.get(2)?,
                    lineage: row.get(3)?,
                    from_plan: row.get(4)?,
                    to_plan: row.get(6)?,
                };
                let installed = Some(FollowInstallation {
                    space: row.get(0)?,
                    source_space,
                    lineage: link.lineage,
                    publisher: link.issuer,
                });
                let replacement_lineage = row.get(5)?;
                Ok(if replacement_lineage == link.lineage {
                    Evidence::Release {
                        link,
                        source_space,
                        installed,
                    }
                } else {
                    Evidence::Replacement {
                        link,
                        source_space,
                        installed,
                        replacement_lineage,
                    }
                })
            })?
        } else {
            vec![]
        };
        Ok(plan_matches_evidence(
            statement, owner, lineage, plan.0, links, settings,
        ))
    }
}
