//! The public space identifier is distinct from SQLite's internal mint.

use serde::{Deserialize, Serialize};

use super::{Cause, Error, PrincipalId, Result, Role, SpaceId, Store, Subject};
use crate::binding::{Database, ReadOnlyDb};

/// Immutable facts supplied by the directory before publishing the space.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Genesis {
    pub space_id: SpaceId,
    pub first_owner: PrincipalId,
    pub root_lineage: Option<[u8; 32]>,
    pub created_at_ms: i64,
}

fn read(db: ReadOnlyDb<'_>) -> Result<Option<Genesis>> {
    db.query("SELECT v FROM meta WHERE k='space_genesis'", [], |r| {
        r.get::<_, Vec<u8>>(0)
    })?
    .pop()
    .map(|bytes| rmp_serde::from_slice(&bytes).map_err(|_| Error::Format("Invalid space genesis")))
    .transpose()
}

// Low-level stores can be provisioned without a public directory identity.
pub(crate) fn space(db: &Database) -> Result<Option<SpaceId>> {
    Ok(read(db.read_only())?.map(|genesis| genesis.space_id))
}

pub(crate) fn check_space(db: &Database, id: SpaceId) -> Result<()> {
    if space(db)?.is_some_and(|space| space != id) {
        return Err(Error::Format("Wrong space identifier"));
    }
    Ok(())
}

impl Store {
    /// Commits the directory identity and its first owner together. A retry
    /// after ownership has changed must never reinstate the founder.
    pub fn initialize_space(&mut self, genesis: Genesis) -> Result<()> {
        if let Some(existing) = self.space_genesis()? {
            return if existing == genesis {
                Ok(())
            } else {
                Err(Error::Format("Conflicting space genesis"))
            };
        }
        self.write(|writer| {
            writer.write_op(|db| {
                if crate::members::next_position(db)? != 1 {
                    return Err(Error::Format("Space already has authority records"));
                }
                let bytes = rmp_serde::to_vec(&genesis)
                    .map_err(|_| Error::Format("Cannot encode space genesis"))?;
                db.execute("INSERT INTO meta VALUES('space_genesis',?)", [bytes])?;
                Ok(())
            })?;
            writer.change_member(
                Some(genesis.first_owner),
                Subject::Principal(genesis.first_owner),
                Some(Role::Owner),
                Cause::Genesis,
                None,
                None,
                None,
            )
        })
    }

    /// Reads the founding record independently of the live ACL.
    pub fn space_genesis(&self) -> Result<Option<Genesis>> {
        read(self.db())
    }
}
