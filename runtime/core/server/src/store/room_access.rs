//! Local, addressed membership for named shared FabriChat instances.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Store};
use crate::{Failure, Result, session_role::Session};

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS shared_chat_rooms(
           id TEXT PRIMARY KEY, title TEXT NOT NULL, owner TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS shared_chat_members(
           room TEXT NOT NULL, actor TEXT NOT NULL, generation INTEGER NOT NULL,
           PRIMARY KEY(room,actor), FOREIGN KEY(room) REFERENCES shared_chat_rooms(id)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS shared_chat_actor ON shared_chat_members(actor,generation,room);
         CREATE INDEX IF NOT EXISTS shared_chat_owner ON shared_chat_rooms(owner,id);",
    )?;
    Ok(())
}

fn unknown() -> Failure {
    Failure::new(404, "Unknown instance")
}

fn store_scope(room: Uuid) -> String {
    format!("shared/{room}")
}

pub(super) fn admitted(
    tx: &Transaction<'_>,
    actor: &Session,
    room: Uuid,
) -> Result<(String, String)> {
    let title = tx
        .query_row(
            "SELECT title FROM shared_chat_rooms WHERE id=?1 AND
           (owner=?2 OR EXISTS(SELECT 1 FROM shared_chat_members AS m
            WHERE m.room=?1 AND m.actor=?2 AND
            m.generation=(SELECT generation FROM writer_meta WHERE singleton=1)))",
            params![room.to_string(), actor.id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .ok_or_else(unknown)?;
    Ok((store_scope(room), title))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Command {
    Create { room: Uuid, title: String },
    Grant { room: Uuid, member: Uuid },
    Revoke { room: Uuid, member: Uuid },
}

impl Store {
    pub(crate) fn chat_rooms(&self, actor: &Session) -> Result<Value> {
        let mut listing = self.db.prepare(
            "SELECT id,title,owner=?1 FROM shared_chat_rooms WHERE owner=?1
             UNION ALL
             SELECT r.id,r.title,0 FROM shared_chat_members AS m
             JOIN shared_chat_rooms AS r ON r.id=m.room
             WHERE m.actor=?1 AND m.generation=(SELECT generation FROM writer_meta WHERE singleton=1)
             ORDER BY title,id",
        )?;
        let rooms = listing
            .query_map([&actor.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut roster = self.db.prepare(
            "SELECT actor FROM shared_chat_members WHERE room=?1
             AND generation=(SELECT generation FROM writer_meta WHERE singleton=1) ORDER BY actor",
        )?;
        let mut result = Vec::with_capacity(rooms.len());
        for (id, title, owner) in rooms {
            let mut room = json!({"id":id,"title":title,"owner":owner});
            if owner {
                let members = roster
                    .query_map([id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                room["members"] = json!(members);
            }
            result.push(room);
        }
        Ok(
            json!({"ok":true,"actor":actor.id,"canWrite":actor.role.wire()=="writer","rooms":result}),
        )
    }

    pub(crate) fn change_chat_room(
        &mut self,
        actor: &Session,
        command: Command,
    ) -> Result<Option<Change>> {
        actor.require_writer()?;
        if !self.programs.contains_key("fabrichat") {
            return Err(unknown());
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let change = match command {
            Command::Create { room, title } => {
                let title = title.trim();
                if title.is_empty() || title.chars().count() > 120 {
                    return Err(Failure::new(422, "Use a room title of 1 to 120 characters"));
                }
                let id = room.to_string();
                if tx.execute(
                    "INSERT OR IGNORE INTO shared_chat_rooms VALUES(?1,?2,?3)",
                    params![id, title, actor.id],
                )? == 0
                {
                    let matches = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM shared_chat_rooms WHERE id=?1 AND title=?2 AND owner=?3)",
                        params![id,title,actor.id], |row| row.get::<_, bool>(0),
                    )?;
                    if !matches {
                        return Err(Failure::new(409, "Room ID is already in use"));
                    }
                }
                None
            }
            Command::Grant { room, member } => {
                let member = member.to_string();
                require_owner(&tx, actor, room, &member)?;
                if crate::session_role::lookup_actor(&tx, &member)?.is_none() {
                    return Err(Failure::new(422, "Unknown local member address"));
                }
                tx.execute(
                    "INSERT INTO shared_chat_members
                     SELECT ?1,?2,generation FROM writer_meta WHERE singleton=1
                     ON CONFLICT(room,actor) DO UPDATE SET generation=excluded.generation",
                    params![room.to_string(), member],
                )?;
                None
            }
            Command::Revoke { room, member } => {
                let member = member.to_string();
                require_owner(&tx, actor, room, &member)?;
                let removed = tx.execute(
                    "DELETE FROM shared_chat_members WHERE room=?1 AND actor=?2",
                    params![room.to_string(), member],
                )?;
                (removed > 0).then(|| Change {
                    workload: "fabrichat".into(),
                    scope: store_scope(room),
                })
            }
        };
        tx.commit()?;
        Ok(change)
    }
}

fn require_owner(tx: &Transaction<'_>, actor: &Session, room: Uuid, member: &str) -> Result<()> {
    let owns = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM shared_chat_rooms WHERE id=?1 AND owner=?2)",
        params![room.to_string(), actor.id],
        |row| row.get::<_, bool>(0),
    )?;
    if !owns {
        return Err(unknown());
    }
    if actor.id == member {
        return Err(Failure::new(422, "The room owner already has access"));
    }
    Ok(())
}
