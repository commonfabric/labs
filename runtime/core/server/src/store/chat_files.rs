//! Room-scoped local FabriChat attachments, committed together with their metadata.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Program, Store, instance_scope, open_space, upgrade::FABRICHAT_V5};
use crate::{Failure, InstanceId, Result, session_role::Session};

pub(crate) const MAX_BYTES: usize = 2 * 1024 * 1024;
const ROOM_BYTES: i64 = 32 * 1024 * 1024;
const ROOM_FILES: i64 = 256;

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_chat_files(
           scope TEXT NOT NULL, id TEXT NOT NULL, message_id TEXT NOT NULL,
           workload TEXT AS ('fabrichat') STORED,
           relation TEXT AS ('messages') STORED,
           name TEXT NOT NULL, media_type TEXT NOT NULL, body BLOB NOT NULL,
           size INTEGER NOT NULL CHECK(size=length(body) AND size>0 AND size<=2097152),
           PRIMARY KEY(scope,id),
           FOREIGN KEY(workload,scope,relation,message_id)
             REFERENCES rows(workload,scope,relation,row_key) ON DELETE CASCADE
         ) STRICT;",
    )?;
    Ok(())
}

pub(super) fn supported(name: &str, program: &Program) -> bool {
    name == "fabrichat" && program.digest == FABRICHAT_V5
}

pub(super) fn project(tx: &Transaction<'_>, scope: &str, view: &mut Value) -> Result<()> {
    let mut files = Vec::new();
    let mut stmt = tx.prepare_cached(
        "SELECT id,message_id,name,media_type,size FROM row_chat_files
         WHERE scope=? ORDER BY rowid",
    )?;
    let messages: std::collections::BTreeSet<_> = view["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["$key"].as_str())
        .collect();
    let mut rows = stmt.query([scope])?;
    while let Some(row) = rows.next()? {
        let message: String = row.get(1)?;
        if messages.contains(message.as_str()) {
            files.push(json!({
                "id":row.get::<_,String>(0)?, "messageId":message,
                "name":row.get::<_,String>(2)?, "mediaType":row.get::<_,String>(3)?,
                "size":row.get::<_,i64>(4)?
            }));
        }
    }
    view["files"] = json!(files);
    Ok(())
}

pub(crate) struct Upload {
    pub(crate) id: Uuid,
    pub(crate) message: String,
    pub(crate) name: String,
    pub(crate) body: axum::body::Bytes,
}

pub(crate) struct File {
    pub(crate) name: String,
    pub(crate) media_type: String,
    pub(crate) body: Vec<u8>,
}

// Other content is always downloaded as application/octet-stream.
fn media_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else {
        "application/octet-stream"
    }
}

impl Store {
    pub(crate) fn add_chat_file(
        &mut self,
        actor: &Session,
        instance: Option<InstanceId>,
        upload: Upload,
    ) -> Result<Option<Change>> {
        if !self
            .programs
            .get("fabrichat")
            .is_some_and(|p| supported("fabrichat", p))
        {
            return Err(Failure::new(404, "Attachments are unavailable"));
        }
        if actor.role != crate::session_role::Role::Writer {
            return Err(Failure::new(403, "Only writers can attach files"));
        }
        let Upload {
            id,
            message,
            name,
            body,
        } = upload;
        if name.trim().is_empty()
            || name.len() > 240
            || name
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
            || message.is_empty()
            || message.len() > 256
            || body.is_empty()
            || body.len() > MAX_BYTES
        {
            return Err(Failure::new(
                400,
                "Invalid attachment name, message, or size",
            ));
        }
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let room = instance_scope(&tx, &self.programs, "fabrichat", actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let id = id.to_string();
        open_space(&tx, "fabrichat", scope, &self.programs["fabrichat"])?;
        let owner: Option<String> = tx
            .query_row(
                "SELECT json_extract(body,'$.issuer') FROM rows
             WHERE workload='fabrichat' AND scope=? AND relation='messages' AND row_key=?",
                params![scope, message],
                |row| row.get(0),
            )
            .optional()?;
        if owner.as_deref() != Some(actor.id.as_str()) {
            return Err(Failure::new(404, "Your message was not found in this room"));
        }
        let duplicate: Option<bool> = tx.query_row(
            "SELECT message_id=? AND name=? AND body=? FROM row_chat_files WHERE scope=? AND id=?",
            params![message,name,body.as_ref(),scope,id], |row| row.get(0)
        ).optional()?;
        if let Some(duplicate) = duplicate {
            return if duplicate {
                Ok(None)
            } else {
                Err(Failure::new(409, "Attachment ID is already used"))
            };
        }
        let (count, bytes): (i64, i64) = tx.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM row_chat_files WHERE scope=?",
            [scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count >= ROOM_FILES || bytes + body.len() as i64 > ROOM_BYTES {
            return Err(Failure::new(
                413,
                "This room has reached its attachment limit",
            ));
        }
        tx.execute(
            "INSERT INTO row_chat_files(scope,id,message_id,name,media_type,body,size)
             VALUES (?,?,?,?,?,?,?)",
            params![
                scope,
                id,
                message,
                name,
                media_type(&body),
                body.as_ref(),
                body.len() as i64
            ],
        )?;
        tx.execute(
            "UPDATE spaces SET revision=revision+1 WHERE workload='fabrichat' AND scope=?",
            [scope],
        )?;
        tx.commit()?;
        Ok(Some(Change {
            workload: "fabrichat".into(),
            scope: scope.into(),
        }))
    }

    pub(crate) fn read_chat_file(
        &mut self,
        actor: &Session,
        instance: Option<InstanceId>,
        id: Uuid,
    ) -> Result<File> {
        if !self
            .programs
            .get("fabrichat")
            .is_some_and(|p| supported("fabrichat", p))
        {
            return Err(Failure::new(404, "Attachments are unavailable"));
        }
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let room = instance_scope(&tx, &self.programs, "fabrichat", actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let file = tx
            .query_row(
                "SELECT f.name,f.media_type,f.body FROM row_chat_files f
             JOIN rows r ON r.workload='fabrichat' AND r.scope=f.scope
               AND r.relation='messages' AND r.row_key=f.message_id
             WHERE f.scope=? AND f.id=?",
                params![scope, id.to_string()],
                |row| {
                    Ok(File {
                        name: row.get(0)?,
                        media_type: row.get(1)?,
                        body: row.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Failure::new(404, "Attachment not found"))?;
        tx.commit()?;
        Ok(file)
    }
}
