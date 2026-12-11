//! One explicitly bound, caller-confirmed local proposal per effect.

use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::TOOL_SINK;
use crate::{App, Event, Failure, Program, Result, cookie};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub(crate) handle: String,
    pub(crate) workload: String,
    digest: String,
    proposer: String,
    action: String,
}

impl Binding {
    pub(super) fn valid(&self) -> bool {
        self.proposer != self.action
            && [&self.handle, &self.workload, &self.proposer, &self.action]
                .into_iter()
                .all(|name| {
                    !name.is_empty()
                        && name.len() <= 64
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
            && self.digest.len() == 64
            && self.digest.bytes().all(|b| b.is_ascii_hexdigit())
    }

    pub(crate) fn matches(&self, program: &Program, event: &Event) -> bool {
        event.workload == self.workload
            && event.action == self.proposer
            && self.program_matches(program)
    }

    fn program_matches(&self, program: &Program) -> bool {
        program.digest == self.digest && program.supports_local_tool(&self.action)
    }

    fn event(&self, id: &str) -> Event {
        use sha2::{Digest, Sha256};
        let digest =
            Sha256::digest([b"loopback-tool/ordinal-0\0".as_slice(), id.as_bytes()].concat());
        Event {
            id: Uuid::from_bytes(digest[..16].try_into().expect("SHA-256 prefix")),
            workload: self.workload.clone(),
            action: self.action.clone(),
            args: json!({}),
            instance: None,
        }
    }

    fn contract(&self, program: &Program) -> Option<BTreeMap<String, Argument>> {
        let contract = BTreeMap::<String, Argument>::deserialize(
            &program.display["verbs"][&self.action]["args"],
        )
        .ok()?;
        (contract.len() <= 16).then_some(contract)
    }

    pub(crate) fn encoded(
        &self,
        tx: &Transaction<'_>,
        program: &Program,
    ) -> Result<Option<String>> {
        let Some(args) = self.contract(program) else {
            return Ok(None);
        };
        let generation = tx.query_row(
            "SELECT generation FROM writer_meta WHERE singleton=1",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        Ok(Some(serde_json::to_string(&(self, args, generation))?))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    handle: String,
    arguments: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    tool: Proposal,
}

pub(super) fn decode(bytes: &[u8]) -> Option<commonfabric_core_store::effects::Outcome> {
    let Envelope { tool } = serde_json::from_slice(bytes).ok()?;
    if tool.handle.len() > 64 || tool.arguments.len() > 16 {
        return None;
    }
    let Value::Object(record) = serde_json::to_value(tool).ok()? else {
        return None;
    };
    Some(commonfabric_core_store::effects::Outcome::Record(record))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Argument {
    #[serde(rename = "type")]
    kind: Kind,
    required: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    String,
    Boolean,
    Integer,
}

pub(crate) fn install(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_local_tool_bindings(
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id), binding TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_local_tool_receipts(
            id TEXT PRIMARY KEY REFERENCES crr_local_tool_bindings(id),
            response TEXT NOT NULL, status INTEGER NOT NULL,
            ingress BLOB NOT NULL CHECK(length(ingress)=8)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(crate) fn bound(
    tx: &Transaction<'_>,
    id: &str,
    binding: Option<&Binding>,
    program: Option<&Program>,
) -> Result<bool> {
    let Some((binding, program)) = binding
        .zip(program)
        .filter(|(binding, program)| binding.program_matches(program))
    else {
        return Ok(false);
    };
    let Some(encoded) = binding.encoded(tx, program)? else {
        return Ok(false);
    };
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_local_tool_bindings WHERE id=? AND binding=?)",
        params![id, encoded],
        |row| row.get(0),
    )?)
}

pub(crate) fn args(
    tx: &Transaction<'_>,
    program: &Program,
    actor: &str,
    id: &str,
    binding: &Binding,
) -> Result<Map<String, Value>> {
    let unavailable = || Failure::new(404, "Tool proposal unavailable");
    if !bound(tx, id, Some(binding), Some(program))? {
        return Err(unavailable());
    }
    let protected: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_declared_policy)
           OR EXISTS(SELECT 1 FROM crr_view_grant)
           OR EXISTS(SELECT 1 FROM crr_confidentiality)
           OR EXISTS(SELECT 1 FROM crr_integrity)
           OR EXISTS(SELECT 1 FROM crr_label_position)",
        [],
        |row| row.get(0),
    )?;
    if protected {
        return Err(unavailable());
    }
    let owner: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_outbox WHERE id=? AND actor=? AND sink=? AND cancelled=0)",
        params![id, actor, TOOL_SINK],
        |row| row.get(0),
    )?;
    if !owner {
        return Err(unavailable());
    }
    let status =
        commonfabric_core_store::effects::status(tx, id, actor, super::now().max(0) as u64)
            .map_err(|e| match e {
                commonfabric_core_store::effects::Error::Missing => unavailable(),
                commonfabric_core_store::effects::Error::Database(error) => error.into(),
                other => Failure::internal(other),
            })?;
    if status["kind"] != "record" {
        return Err(Failure::new(
            409,
            "Tool proposal is not available to confirm",
        ));
    }
    let refused = || Failure::new(422, "Tool handle or arguments do not match the binding");
    let proposal = Proposal::deserialize(&status["value"]).map_err(|_| refused())?;
    let contract = binding.contract(program).ok_or_else(refused)?;
    if proposal.handle != binding.handle
        || proposal
            .arguments
            .keys()
            .any(|key| !contract.contains_key(key))
        || !contract
            .iter()
            .all(|(key, arg)| match proposal.arguments.get(key) {
                None => !arg.required,
                Some(value) => match arg.kind {
                    Kind::String => value.as_str().is_some_and(|s| s.len() <= 8 * 1024),
                    Kind::Boolean => value.is_boolean(),
                    Kind::Integer => value
                        .as_i64()
                        .is_some_and(|n| n.unsigned_abs() < (1_u64 << 53)),
                },
            })
    {
        return Err(refused());
    }
    Ok(proposal.arguments)
}

pub(crate) async fn confirm(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let binding = app
        .effects
        .as_ref()
        .and_then(|fixture| fixture.tool.as_ref())
        .ok_or_else(|| Failure::new(404, "Tool proposal unavailable"))?;
    let _ = id
        .parse::<commonfabric_core_ir::identity::Id>()
        .map_err(|_| Failure::new(404, "Tool proposal unavailable"))?;
    let token = cookie(&headers, &app.cookie_name);
    let turn = app
        .sequencer
        .confirm_tool(token, binding.event(&id), id)
        .await?;
    let status = StatusCode::from_u16(turn.status).map_err(Failure::internal)?;
    Ok((status, Json(turn.reply)).into_response())
}

pub(crate) fn receipt(tx: &Transaction<'_>, id: &str) -> Result<Option<(u16, String)>> {
    Ok(tx
        .query_row(
            "SELECT status,response FROM crr_local_tool_receipts WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}
