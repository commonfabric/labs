//! Explicit space-local name bindings, kept in the same database as their targets.

use commonfabric_core_ir::identity::Id;
use rusqlite::params;

use crate::{
    binding::{Result, Snapshot, Writer},
    events::PrincipalId,
    members::Role,
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS names(
    name TEXT PRIMARY KEY CHECK(length(name) BETWEEN 1 AND 80
        AND name NOT GLOB '*[^a-z0-9-]*' AND name NOT LIKE '-%'
        AND name NOT LIKE '%-' AND name NOT LIKE '%--%' AND instr(name,char(0))=0),
    entity BLOB NOT NULL CHECK(length(entity)=32),
    bound_by BLOB NOT NULL CHECK(length(bound_by)=32)
) WITHOUT ROWID;";

/// The normalized result of a name or unname invocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Applied,
    Guard,
    NotFound,
    Denied,
}

impl Writer<'_> {
    /// The caller supplies the result of the target's existence check at this
    /// writer turn. A hidden target and a missing target both supply None.
    pub fn bind_name(
        &self,
        actor: PrincipalId,
        role: Role,
        name: &str,
        readable: Option<Id>,
    ) -> Result<Change> {
        if !role.can_write() {
            return Ok(Change::Denied);
        }
        let Some(id) = readable else {
            return Ok(Change::NotFound);
        };
        self.write_op(|db| {
            db.batch(SCHEMA)?;
            let inserted = db.execute(
                "INSERT OR IGNORE INTO names(name,entity,bound_by) VALUES(?,?,?)",
                params![name, id.as_bytes(), actor.0],
            )?;
            Ok(if inserted == 1 {
                Change::Applied
            } else {
                Change::Guard
            })
        })
    }

    /// Tests ownership and removes the binding in one statement.
    pub fn release_name(&self, actor: PrincipalId, role: Role, name: &str) -> Result<Change> {
        if !role.can_read() {
            return Ok(Change::Denied);
        }
        self.write_op(|db| {
            db.batch(SCHEMA)?;
            let deleted = db.execute(
                "DELETE FROM names WHERE name=? AND (bound_by=? OR ?)",
                params![name, actor.0, role.is_owner()],
            )?;
            Ok(if deleted == 1 {
                Change::Applied
            } else {
                Change::Denied
            })
        })
    }
}

impl Snapshot<'_> {
    fn has_names(&self) -> Result<bool> {
        Ok(!self
            .db()
            .query(
                "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='names'",
                [],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// RULING-PENDING(ADDR-17) Readers see the binding independently of
    /// clearance to resolve the entity itself.
    pub fn resolve_name(&self, role: Role, name: &str) -> Result<Option<Id>> {
        if !role.can_read() || !self.has_names()? {
            return Ok(None);
        }
        Ok(self
            .db()
            .query("SELECT entity FROM names WHERE name=?", [name], |r| {
                Ok(Id::from_bytes(r.get(0)?))
            })?
            .pop())
    }

    /// The space instance's names view exposes only the two public columns.
    pub fn names(&self, role: Role) -> Result<Vec<(String, Id)>> {
        if !role.can_read() || !self.has_names()? {
            return Ok(vec![]);
        }
        self.db()
            .query("SELECT name,entity FROM names ORDER BY name", [], |r| {
                Ok((r.get(0)?, Id::from_bytes(r.get(1)?)))
            })
    }
}

impl Snapshot<'_> {
    /// All instances of a lineage run the same installed plan (LIFE-15).
    pub fn instance_plan(
        &self,
        lineage: commonfabric_core_ir::plan::LineageId,
    ) -> Result<Option<commonfabric_core_ir::plan::PlanHash>> {
        Ok(self
            .db()
            .query(
                "SELECT plan FROM instances WHERE lineage=? LIMIT 1",
                [lineage.0],
                |r| Ok(commonfabric_core_ir::plan::PlanHash(r.get(0)?)),
            )?
            .pop())
    }
}
