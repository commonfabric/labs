//! SQL transaction boundaries for the installed loopback effect fixture.

use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::effects as db_effects;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use super::Store;
use crate::{Failure, Result, authenticated, effects::Fixture};

impl Store {
    pub(crate) fn queue_effect(
        &mut self,
        token: Option<&str>,
        fixture: &Fixture,
        retry: &str,
        text: &str,
        protected: bool,
        expires: i64,
    ) -> Result<String> {
        let session = authenticated(self, token)?;
        session.require_writer()?;
        self.writer.prepare(&mut self.db, 1)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let ingress = self.writer.take();
        let secret = tx
            .query_row(
                "SELECT key FROM crr_effect_mint WHERE singleton=1",
                [],
                |row| row.get::<_, [u8; 32]>(0),
            )
            .optional()?;
        let secret = match secret {
            Some(secret) => secret,
            None => {
                let mut secret = [0; 32];
                getrandom::fill(&mut secret).map_err(Failure::internal)?;
                tx.execute("INSERT INTO crr_effect_mint VALUES(1,?)", [secret])?;
                secret
            }
        };
        let id = SpaceIdentity::new(&secret).mint(&Cause::Created {
            ingress,
            site: SiteId(Sha256::digest(b"cf-loopback-text-effect/v1").into()),
            ordinal: 0,
        });
        let public = Label::default();
        let payload_label = if protected {
            &fixture.protected
        } else {
            &public
        };
        let id = db_effects::enqueue(
            &tx,
            &db_effects::Enqueue {
                id,
                actor: &session.id,
                retry,
                payload: text,
                payload_label,
                branch_label: &public,
                expires_at: expires,
            },
            &fixture.sink(),
            true,
        )
        .map_err(failure)?;
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn reserve_effect(
        &mut self,
        token: Option<&str>,
        fixture: &Fixture,
        id: &str,
        now: i64,
    ) -> Result<(String, db_effects::Dispatch)> {
        let session = authenticated(self, token)?;
        let writer = session.require_writer().is_ok();
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let outcome = db_effects::reserve(&tx, id, &session.id, now, &fixture.sink(), writer)
            .map_err(failure)?;
        tx.commit()?;
        self.writer.sync_effects(&self.db, Some(id))?;
        Ok((session.id, outcome))
    }

    pub(crate) fn record_effect(
        &mut self,
        fixture: &Fixture,
        id: &str,
        outcome: db_effects::Outcome,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        db_effects::record(&tx, id, outcome, &fixture.sink()).map_err(failure)?;
        tx.commit()?;
        self.writer.sync_effects(&self.db, Some(id))?;
        Ok(())
    }

    pub(crate) fn finish_effect(&mut self, id: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        db_effects::finish(&tx, id).map_err(failure)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn effect_cancelled(&mut self, id: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        db_effects::cancellation_requested(&tx, id).map_err(failure)
    }

    pub(crate) fn cancel_effect(
        &mut self,
        token: Option<&str>,
        id: &str,
    ) -> Result<(String, bool)> {
        let session = authenticated(self, token)?;
        session.require_writer()?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let cancelled = db_effects::cancel(&tx, id, &session.id).map_err(failure)?;
        tx.commit()?;
        self.writer.sync_effects(&self.db, Some(id))?;
        Ok((session.id, cancelled))
    }

    pub(crate) fn effect_status(
        &mut self,
        token: Option<&str>,
        id: &str,
        now: u64,
    ) -> Result<serde_json::Value> {
        let session = authenticated(self, token)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        db_effects::status(&tx, id, &session.id, now).map_err(failure)
    }
}

fn failure(error: db_effects::Error) -> Failure {
    match error {
        db_effects::Error::Missing => Failure::new(404, "Effect unavailable"),
        db_effects::Error::Refused => Failure::new(422, "Effect refused"),
        db_effects::Error::Conflict => Failure::new(409, "Effect request conflicts"),
        error => Failure::internal(error),
    }
}
