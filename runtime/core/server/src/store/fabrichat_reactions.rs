//! Reads FabriChat reactions and edit markers alongside its indexed message layout.

use rusqlite::{Connection, Transaction, params};
use serde_json::{Map, Value};

use super::{
    Program,
    upgrade::{FABRICHAT_V4, FABRICHAT_V5, FABRICHAT_V6},
};
use crate::Result;

pub(super) fn supported(workload: &str, program: &Program) -> bool {
    workload == "fabrichat"
        && matches!(
            program.digest.as_str(),
            FABRICHAT_V4 | FABRICHAT_V5 | FABRICHAT_V6
        )
}

pub(super) fn install(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS row_fabrichat_reaction_message
         ON rows(scope,json_extract(body,'$.messageId'))
         WHERE workload='fabrichat' AND relation='reactions';
         CREATE INDEX IF NOT EXISTS row_fabrichat_edit_message
         ON rows(scope,json_extract(body,'$.messageId'))
         WHERE workload='fabrichat' AND relation='messageEdits';",
    )?;
    Ok(())
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    scope: &str,
    program: &Program,
    snapshot: &mut Value,
    thread_only: bool,
) -> Result<()> {
    let messages = thread_only.then(|| {
        snapshot["messages"]
            .as_object()
            .into_iter()
            .flat_map(Map::keys)
            .collect::<Vec<_>>()
    });
    let mut reactions = Map::new();
    super::row_storage::visit_fabrichat_reactions(tx, scope, messages.as_deref(), |key, row| {
        reactions.insert(key.into(), Value::Object(row.decode()?));
        Ok(())
    })?;
    if matches!(program.digest.as_str(), FABRICHAT_V5 | FABRICHAT_V6) {
        let mut statement = tx.prepare_cached(if thread_only {
            "SELECT row_key,body FROM rows INDEXED BY row_fabrichat_edit_message
             WHERE workload='fabrichat' AND scope=?1 AND relation='messageEdits'
               AND json_extract(body,'$.messageId') IN (SELECT value FROM json_each(?2))"
        } else {
            "SELECT row_key,body FROM rows
             WHERE workload='fabrichat' AND scope=?1 AND relation='messageEdits'"
        })?;
        let mut rows = match messages {
            Some(messages) => statement.query(params![scope, serde_json::to_string(&messages)?])?,
            None => statement.query([scope])?,
        };
        let mut edits = Map::new();
        while let Some(row) = rows.next()? {
            let body: String = row.get(1)?;
            edits.insert(row.get(0)?, serde_json::from_str(&body)?);
        }
        snapshot["messageEdits"] = Value::Object(edits);
    }
    snapshot["reactions"] = Value::Object(reactions);
    Ok(())
}
