//! SQL transaction boundaries for the installed loopback effect fixture.

use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::effects as db_effects;
use rusqlite::{OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};

use super::{Store, embedding};
use crate::{
    Failure, Result, authenticated,
    effects::{Fixture, RECORD_SINK, TEXT_SINK, TOOL_SINK, TYPED_RECORD_SINK},
};
use commonfabric_core_engine::ScheduledSink;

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
        let sink = held_sink(&tx, id, fixture)?;
        let authorized = writer && dispatch_authorized(&tx, id, fixture, &self.programs, &sink)?;
        let outcome =
            db_effects::reserve(&tx, id, &session.id, now, &sink, authorized).map_err(failure)?;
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
        let sink = held_sink(&tx, id, fixture)?;
        db_effects::record(&tx, id, outcome, &sink).map_err(failure)?;
        tx.commit()?;
        #[cfg(test)]
        super::crash_tests::point("effect-egress");
        self.writer.sync_effects(&self.db, Some(id))?;
        #[cfg(test)]
        super::crash_tests::point("effect-egress-journal");
        Ok(())
    }

    pub(crate) fn finish_effect(&mut self, id: &str) -> Result<Option<super::Change>> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        db_effects::finish(&tx, id).map_err(failure)?;
        let profile = self
            .effect_fixture
            .as_ref()
            .and_then(|fixture| fixture.embedding.as_ref());
        let change = embedding::finish(&tx, id, profile, &self.programs)?
            .or(super::dialog::finished(&tx, id)?);
        mark_finished(&tx, id)?;
        #[cfg(test)]
        super::crash_tests::point("effect-before-finish");
        tx.commit()?;
        #[cfg(test)]
        super::crash_tests::point("effect-finished");
        Ok(change)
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
        dialog: Option<(&str, &str)>,
    ) -> Result<(String, bool, Option<super::Change>)> {
        let session = authenticated(self, token)?;
        session.require_writer()?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let change = if let Some((workload, verb)) = dialog {
            let binding = self
                .programs
                .get(workload)
                .and_then(|program| program.dialogs.get(verb))
                .filter(|entry| entry.stop)
                .ok_or_else(|| Failure::new(404, "Dialog turn unavailable"))?;
            super::dialog::authorize_stop(&tx, binding, workload, &session.id, id)?;
            db_effects::status(&tx, id, &session.id, crate::effects::now() as u64)
                .map_err(failure)?;
            Some(super::dialog::scope(workload, &session.id, &binding.site))
        } else {
            None
        };
        let cancelled = db_effects::cancel(&tx, id, &session.id).map_err(failure)?;
        tx.commit()?;
        self.writer.sync_effects(&self.db, Some(id))?;
        Ok((session.id, cancelled, change.filter(|_| cancelled)))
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
        db_effects::Error::Database(error) => error.into(),
        db_effects::Error::Missing => Failure::new(404, "Effect unavailable"),
        db_effects::Error::Refused => Failure::new(422, "Effect refused"),
        db_effects::Error::Conflict => Failure::new(409, "Effect request conflicts"),
        error => Failure::internal(error),
    }
}

pub(super) fn install_scheduled(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_scheduled_effect (
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id), workload TEXT NOT NULL,
            plan TEXT NOT NULL, endpoint TEXT NOT NULL, idempotent INTEGER NOT NULL,
            ingress BLOB NOT NULL CHECK(length(ingress)=8), done INTEGER NOT NULL DEFAULT 0
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS crr_scheduled_pending ON crr_scheduled_effect(ingress) WHERE done=0;",
    )?;
    Ok(())
}

pub(super) struct ScheduledContext<'a> {
    pub(super) program: &'a super::Program,
    pub(super) event: &'a crate::Event,
    pub(super) actor: &'a crate::session_role::Session,
    pub(super) ingress: u64,
}

pub(super) fn stage_scheduled(
    tx: &rusqlite::Transaction<'_>,
    fixture: &Fixture,
    context: ScheduledContext<'_>,
    intent: commonfabric_core_engine::ScheduledEffect,
) -> Result<String> {
    use commonfabric_core_ir::identity::Id;

    let ScheduledContext {
        program,
        event,
        actor,
        ingress,
    } = context;
    let site = format!("cfrow1:{}", intent.site)
        .parse::<Id>()
        .map_err(Failure::internal)?;
    let id = super::space_identity(tx, &event.workload, "")?.mint(&Cause::Created {
        ingress,
        site: SiteId(*site.as_bytes()),
        ordinal: 0,
    });
    let retry = serde_json::to_string(&(
        "scheduled-handler/v1",
        &event.workload,
        &event.action,
        event.id,
        &intent.site,
    ))?;
    let tool_binding = if matches!(intent.sink, ScheduledSink::LoopbackTool) {
        let binding = fixture
            .tool
            .as_ref()
            .filter(|binding| binding.matches(program, event))
            .ok_or_else(|| Failure::new(422, "Tool proposal binding unavailable"))?;
        Some(
            binding
                .encoded(tx, program)?
                .ok_or_else(|| Failure::new(422, "Unsupported tool input contract"))?,
        )
    } else {
        None
    };
    let embedding = if matches!(intent.sink, ScheduledSink::LoopbackEmbedding) {
        let bound = program
            .embedding
            .as_ref()
            .zip(fixture.embedding.as_ref())
            .ok_or_else(|| Failure::new(422, "Embedding binding unavailable"))?;
        Some(bound.0.request(event, intent.payload.clone(), bound.1)?)
    } else {
        None
    };
    let payload = if let Some((_, request)) = &embedding {
        std::borrow::Cow::Owned(serde_json::to_string(request)?)
    } else if let Some(response) = &intent.response {
        std::borrow::Cow::Owned(serde_json::to_string(
            &serde_json::json!({"text": intent.payload, "fields": response}),
        )?)
    } else {
        std::borrow::Cow::Borrowed(intent.payload.as_str())
    };
    let sink = fixture.scheduled_sink(intent.sink);
    let public = Label::default();
    let held = db_effects::enqueue(
        tx,
        &db_effects::Enqueue {
            id,
            actor: &actor.id,
            retry: &retry,
            payload: &payload,
            payload_label: &public,
            branch_label: &public,
            expires_at: crate::effects::now().saturating_add(300),
        },
        &sink,
        true,
    )
    .map_err(failure)?;
    if let Some((key, request)) = embedding {
        embedding::stage(tx, &held, &event.workload, &key, &request)?;
    }
    if let Some(binding) = tool_binding {
        tx.execute(
            "INSERT INTO crr_local_tool_bindings(id,binding) VALUES(?,?) ON CONFLICT(id) DO NOTHING",
            params![held, binding],
        )?;
    }
    tx.execute(
        "INSERT INTO crr_scheduled_effect(id,workload,plan,endpoint,idempotent,ingress)
         VALUES(?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
        params![
            held,
            event.workload,
            program.digest,
            sink.endpoint,
            sink.idempotent,
            ingress.to_be_bytes()
        ],
    )?;
    Ok(held)
}

pub(crate) struct ScheduledDispatch {
    pub(crate) id: String,
    pub(crate) actor: String,
    pub(crate) outcome: db_effects::Dispatch,
}

impl Store {
    pub(crate) fn reserve_scheduled(
        &mut self,
        fixture: &Fixture,
        now: i64,
    ) -> Result<Option<ScheduledDispatch>> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let pending = tx
            .query_row(
                "SELECT s.id,o.actor,
                    EXISTS(SELECT 1 FROM sessions WHERE actor=o.actor)
                      AND NOT EXISTS(SELECT 1 FROM session_observers WHERE actor=o.actor)
             FROM crr_scheduled_effect s JOIN crr_outbox o USING(id)
             WHERE s.done=0 ORDER BY s.ingress LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, actor, writer)) = pending else {
            return Ok(None);
        };
        let sink = held_sink(&tx, &id, fixture)?;
        let authorized = writer && dispatch_authorized(&tx, &id, fixture, &self.programs, &sink)?;
        let outcome =
            db_effects::reserve(&tx, &id, &actor, now, &sink, authorized).map_err(failure)?;
        if matches!(outcome, db_effects::Dispatch::Refused) {
            let recorded: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?1)
                 OR EXISTS(SELECT 1 FROM crr_effect_egress WHERE id=?1)",
                [&id],
                |row| row.get(0),
            )?;
            if !recorded {
                return Err(Failure::new(
                    500,
                    "A refused scheduled effect has no outcome",
                ));
            }
            mark_finished(&tx, &id)?;
        }
        tx.commit()?;
        #[cfg(test)]
        super::crash_tests::point("effect-reserved");
        self.writer.sync_effects(&self.db, Some(&id))?;
        #[cfg(test)]
        super::crash_tests::point("effect-reservation-journal");
        Ok(Some(ScheduledDispatch { id, actor, outcome }))
    }
}

fn held_sink<'a>(
    tx: &Transaction<'_>,
    id: &str,
    fixture: &'a Fixture,
) -> Result<db_effects::Sink<'a>> {
    let name = tx
        .query_row("SELECT sink FROM crr_outbox WHERE id=?", [id], |row| {
            row.get::<_, String>(0)
        })
        .optional()?;
    let sink = match name.as_deref() {
        Some(TEXT_SINK) => ScheduledSink::Loopback,
        Some(RECORD_SINK) => ScheduledSink::LoopbackRecord,
        Some(TYPED_RECORD_SINK) => ScheduledSink::LoopbackTypedRecord,
        Some(TOOL_SINK) => ScheduledSink::LoopbackTool,
        Some(crate::effects::embedding::SINK) => ScheduledSink::LoopbackEmbedding,
        _ => return Err(Failure::new(404, "Effect unavailable")),
    };
    Ok(fixture.scheduled_sink(sink))
}

fn bound_tool(
    tx: &Transaction<'_>,
    id: &str,
    fixture: &Fixture,
    programs: &std::collections::BTreeMap<String, super::Program>,
) -> Result<bool> {
    let program = fixture
        .tool
        .as_ref()
        .and_then(|binding| programs.get(&binding.workload));
    crate::effects::tools::bound(tx, id, fixture.tool.as_ref(), program)
}

fn dispatch_authorized(
    tx: &Transaction<'_>,
    id: &str,
    fixture: &Fixture,
    programs: &std::collections::BTreeMap<String, super::Program>,
    sink: &db_effects::Sink<'_>,
) -> Result<bool> {
    Ok(scheduled_authorized(tx, id, fixture, programs)?
        && (sink.name != TOOL_SINK || bound_tool(tx, id, fixture, programs)?)
        && (sink.name != crate::effects::embedding::SINK
            || embedding::dispatchable(tx, id, fixture.embedding.as_ref())?))
}

fn scheduled_authorized(
    tx: &Transaction<'_>,
    id: &str,
    fixture: &Fixture,
    programs: &std::collections::BTreeMap<String, super::Program>,
) -> Result<bool> {
    let spec = tx
        .query_row(
            "SELECT workload,plan,endpoint,idempotent FROM crr_scheduled_effect WHERE id=?",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(spec.is_none_or(|(workload, plan, endpoint, idempotent)| {
        let sink = fixture.sink();
        endpoint == sink.endpoint
            && idempotent == sink.idempotent
            && programs.get(&workload).is_some_and(|program| {
                program.digest == plan && program.compiled.has_scheduled_effects()
            })
    }))
}

fn mark_finished(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.execute(
        "UPDATE crr_scheduled_effect SET done=1 WHERE id=?1 AND done=0
         AND EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?1)",
        [id],
    )?;
    Ok(())
}
