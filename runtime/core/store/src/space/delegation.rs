//! Home-space records retain canonical signed statements. A revocation
//! can precede publication of the delegation it ends.

use commonfabric_core_identity::{Delegation, Revocation, Target};
use rusqlite::params;

use super::{DelegationId, Error, PrincipalId, Result, SpaceTransaction, Store};

impl SpaceTransaction<'_, '_> {
    fn issuer(&self, issuer: [u8; 32]) -> Result<u64> {
        self.direct()?;
        if issuer != self.event.space || issuer != self.actor().0 {
            return Err(Error::Format("Issuer's home space required"));
        }
        self.event
            .now_ms
            .try_into()
            .map_err(|_| Error::Format("Invalid delegation time"))
    }

    /// Records the issuer's signed delegation without granting authority by publication.
    pub fn record_delegation(&self, link: &Delegation) -> Result<()> {
        let issuer = link.issuer.digest();
        let now = self.issuer(issuer)?;
        link.verify(now)
            .map_err(|_| Error::Format("Invalid delegation"))?;
        let bytes = link
            .encode()
            .map_err(|_| Error::Format("Invalid delegation encoding"))?;
        self.writer.store_delegation(issuer, link.id, bytes)
    }

    /// Permanently revokes an identifier or delegate key, even for unlisted links.
    pub fn revoke_delegation(&self, statement: &Revocation, chain: &[Delegation]) -> Result<()> {
        let issuer = statement.issuer.digest();
        let now = self.issuer(issuer)?;
        let db = self.writer.db().read_only();
        if chain.len() > super::MAX_DELEGATION_CHAIN_LEN {
            return Err(Error::Format("Invalid revocation chain length"));
        }
        for link in chain {
            if revoked(&db, link)? {
                return Err(Error::Format("Revoked signer"));
            }
        }
        statement
            .verify(chain, now, |_| false)
            .map_err(|_| Error::Format("Invalid revocation"))?;
        let bytes = statement
            .encode()
            .map_err(|_| Error::Format("Invalid revocation encoding"))?;
        let target = match &statement.target {
            Target::Id(id) => id.to_vec(),
            Target::Delegate(key) => key.digest().to_vec(),
        };
        self.writer.store_revocation(issuer, target, bytes)
    }
}

impl super::Writer<'_> {
    pub(super) fn store_delegation(
        &self,
        issuer: [u8; 32],
        id: super::DelegationId,
        bytes: Vec<u8>,
    ) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT INTO delegations VALUES (?,?,?)",
                params![issuer, id, bytes],
            )?;
            self.record_space_change(|| super::replay::Mutation::Delegation(id, bytes));
            Ok(())
        })
    }

    pub(super) fn store_revocation(
        &self,
        issuer: [u8; 32],
        target: Vec<u8>,
        bytes: Vec<u8>,
    ) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT INTO revocations VALUES (?,?,?) ON CONFLICT DO NOTHING",
                params![issuer, target, bytes],
            )?;
            self.record_space_change(|| super::replay::Mutation::Revocation(target, bytes));
            Ok(())
        })
    }
}

fn revoked(db: &crate::binding::ReadOnlyDb<'_>, link: &Delegation) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM revocations WHERE issuer=? AND target IN (?,?) LIMIT 1",
            params![link.issuer.digest(), link.id, link.delegate.digest()],
            |_| Ok(()),
        )?
        .is_empty())
}

impl Store {
    /// Reads the issuer's device and agent statements in identifier order.
    pub fn delegations(&self, issuer: PrincipalId) -> Result<Vec<Delegation>> {
        self.db()
            .query(
                "SELECT statement FROM delegations WHERE issuer=? ORDER BY id",
                [issuer.0],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .iter()
            .map(|b| {
                Delegation::decode_stored(b).map_err(|_| Error::Format("Invalid stored delegation"))
            })
            .collect()
    }

    /// Whether the issuer's home records a delegation with this identifier.
    pub fn delegation_recorded(&self, issuer: PrincipalId, id: DelegationId) -> Result<bool> {
        Ok(!self
            .db()
            .query(
                "SELECT 1 FROM delegations WHERE issuer=? AND id=?",
                params![issuer.0, id],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// Returns permanent revocations including those for unlisted keys.
    pub fn revocations(&self, issuer: PrincipalId) -> Result<Vec<Revocation>> {
        self.db()
            .query(
                "SELECT statement FROM revocations WHERE issuer=? ORDER BY target",
                [issuer.0],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .iter()
            .map(|b| {
                Revocation::decode_stored(b).map_err(|_| Error::Format("Invalid stored revocation"))
            })
            .collect()
    }

    /// Checks both revocation scopes independent of delegation publication.
    pub fn delegation_revoked(&self, link: &Delegation) -> Result<bool> {
        revoked(&self.db(), link)
    }
}
