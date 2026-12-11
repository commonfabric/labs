//! Local addressed membership and workload-scoped use of shared rosters.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Program, Store, row_storage};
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
         CREATE TABLE IF NOT EXISTS shared_room_workloads(
           room TEXT NOT NULL, workload TEXT NOT NULL,
           PRIMARY KEY(room,workload), FOREIGN KEY(room) REFERENCES shared_chat_rooms(id)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS shared_room_admission(
           workload TEXT PRIMARY KEY, mode TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS shared_room_adoption(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1)
         ) STRICT;
         CREATE INDEX IF NOT EXISTS shared_chat_actor ON shared_chat_members(actor,generation,room);
         CREATE INDEX IF NOT EXISTS shared_chat_owner ON shared_chat_rooms(owner,id);",
    )?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Admission {
    OwnerSelectedRoster,
}

impl Admission {
    pub(super) fn verify(self, program: &Program) -> Result<()> {
        if program.private_space
            || program.observation.is_some()
            || program.embedding.is_some()
            || program.compiled.has_scheduled_effects()
            || program.compiled.kept_flat_map().is_some()
            || super::child_viewers::enabled(program)
        {
            return Err(Failure::new(
                409,
                "A shared roster requires a local public room workload",
            ));
        }
        Ok(())
    }
}

fn legacy_workload(programs: &BTreeMap<String, Program>) -> Option<&str> {
    programs
        .iter()
        .find(|(_, program)| program.legacy_room_authority)
        .map(|(name, _)| name.as_str())
}

pub(super) fn pin(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let held: Option<String> = tx
        .query_row(
            "SELECT mode FROM shared_room_admission WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    let next = program
        .room_admission
        .map(|rule| serde_json::to_string(&rule))
        .transpose()?;
    if held
        .as_ref()
        .is_some_and(|mode| Some(mode) != next.as_ref())
    {
        return Err(Failure::new(
            409,
            "The stored workload has a different room admission rule",
        ));
    }
    if let Some(next) = next.filter(|_| held.is_none()) {
        tx.execute(
            "INSERT INTO shared_room_admission VALUES(?1,?2)",
            params![workload, next],
        )?;
    }
    Ok(())
}

pub(super) fn adopt_legacy(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
) -> Result<()> {
    if let Some(workload) = legacy_workload(programs)
        && tx.execute("INSERT OR IGNORE INTO shared_room_adoption VALUES(1)", [])? != 0
    {
        tx.execute(
            "INSERT OR IGNORE INTO shared_room_workloads SELECT id,?1 FROM shared_chat_rooms",
            [workload],
        )?;
    }
    Ok(())
}

fn unknown() -> Failure {
    Failure::new(404, "Unknown instance")
}

fn store_scope(room: Uuid) -> String {
    format!("shared/{room}")
}

fn home_at_revision(program: &Program, minimum: u64) -> bool {
    program.digest == super::upgrade::HOME_V5
        && program
            .field_lock
            .as_ref()
            .and_then(|lock| lock["revision"].as_u64())
            .is_some_and(|revision| revision >= minimum)
}

pub(super) fn home_directory(program: &Program) -> bool {
    home_at_revision(program, 8)
}

pub(super) fn home_shared_favorites(program: &Program) -> bool {
    home_at_revision(program, 9)
}

fn admitted_title(connection: &Connection, actor: &Session, room: Uuid) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT title FROM shared_chat_rooms WHERE id=?1 AND
         (owner=?2 OR EXISTS(SELECT 1 FROM shared_chat_members AS m
          WHERE m.room=?1 AND m.actor=?2 AND
          m.generation=(SELECT generation FROM writer_meta WHERE singleton=1)))",
            params![room.to_string(), actor.id],
            |row| row.get::<_, String>(0),
        )
        .optional()?)
}

pub(super) fn admitted_home_room(
    tx: &Transaction<'_>,
    actor: &Session,
    key: &str,
) -> Result<Option<String>> {
    let Some(room) = key
        .strip_prefix("shared:")
        .and_then(|value| value.parse::<Uuid>().ok())
    else {
        return Ok(None);
    };
    if key != format!("shared:{room}") {
        return Ok(None);
    }
    admitted_title(tx, actor, room)
}

pub(super) fn admitted(
    tx: &Transaction<'_>,
    workload: &str,
    program: &Program,
    actor: &Session,
    room: Uuid,
) -> Result<(String, String)> {
    if program.room_admission.is_none()
        || !program.legacy_room_authority && super::has_cfc_metadata(tx)?
        || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM shared_room_workloads WHERE room=?1 AND workload=?2)",
            params![room.to_string(), workload],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(unknown());
    }
    let title = admitted_title(tx, actor, room)?.ok_or_else(unknown)?;
    Ok((store_scope(room), title))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Command {
    Create { room: Uuid, title: String },
    Grant { room: Uuid, member: Uuid },
    Revoke { room: Uuid, member: Uuid },
    Leave { room: Uuid },
    BindWorkload { room: Uuid, workload: String },
}

fn listed(db: &Connection, actor: &Session) -> Result<Vec<(String, String, bool)>> {
    let mut listing = db.prepare(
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
    Ok(rooms)
}

pub(super) fn extend_home(tx: &Transaction<'_>, actor: &Session, view: &mut Value) -> Result<()> {
    let shared: Vec<_> = listed(tx, actor)?
        .into_iter()
        .map(|(id, title, _)| (format!("shared:{id}"), title))
        .collect();
    let titles: BTreeMap<_, _> = shared
        .iter()
        .map(|(key, title)| (key.as_str(), title))
        .collect();
    if view["activeRoom"]
        .as_str()
        .is_some_and(|key| key.starts_with("shared:") && !titles.contains_key(key))
    {
        view["activeRoom"] = Value::Null;
    }
    let favorites = view["favorites"]
        .as_array_mut()
        .ok_or_else(|| Failure::internal("Missing Home favorites"))?;
    favorites.retain_mut(|favorite| {
        let Some(key) = favorite["$key"]
            .as_str()
            .filter(|key| key.starts_with("shared:"))
        else {
            return true;
        };
        let Some(title) = titles.get(key) else {
            return false;
        };
        favorite["title"] = json!(title);
        favorite["sharedRoom"] = json!(true);
        true
    });
    let rooms = view["rooms"]
        .as_array_mut()
        .ok_or_else(|| Failure::internal("Missing Home room rows"))?;
    rooms.extend(
        shared
            .into_iter()
            .map(|(key, title)| json!({"$key":key,"title":title,"sharedRoom":true})),
    );
    Ok(())
}

fn clear_room_preferences(tx: &Transaction<'_>, actor: &str, room: Uuid) -> Result<()> {
    let key = format!("shared:{room}");
    if row_storage::seek(tx, "home", actor, "activations", actor)?
        .is_some_and(|row| row.get("roomId").and_then(Value::as_str) == Some(&key))
    {
        row_storage::write(tx, "home", actor, "activations", actor, None)?;
    }
    let favorite = json!([actor, key]).to_string();
    row_storage::write(tx, "home", actor, "favorites", &favorite, None)?;
    Ok(())
}

fn update_home(tx: &Transaction<'_>, actor: &str) -> Result<Option<Change>> {
    let modified = tx.execute(
        "UPDATE spaces SET revision=revision+1 WHERE workload='home' AND scope=?1",
        [actor],
    )?;
    Ok((modified != 0).then(|| Change {
        workload: "home".into(),
        scope: actor.into(),
    }))
}

impl Store {
    pub(crate) fn chat_rooms(&self, actor: &Session) -> Result<Value> {
        let rooms = listed(&self.db, actor)?;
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
    ) -> Result<Vec<Change>> {
        actor.require_writer()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let directory = self.programs.get("home").is_some_and(home_directory);
        let mut changes = Vec::new();
        match command {
            Command::Create { room, title } => {
                let workload = legacy_workload(&self.programs).ok_or_else(unknown)?;
                let title = title.trim();
                if title.is_empty() || title.chars().count() > 120 {
                    return Err(Failure::new(422, "Use a room title of 1 to 120 characters"));
                }
                let id = room.to_string();
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO shared_chat_rooms VALUES(?1,?2,?3)",
                    params![id, title, actor.id],
                )?;
                if inserted == 0 {
                    let matches = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM shared_chat_rooms WHERE id=?1 AND title=?2 AND owner=?3)",
                        params![id,title,actor.id], |row| row.get::<_, bool>(0),
                    )?;
                    if !matches {
                        return Err(Failure::new(409, "Room ID is already in use"));
                    }
                } else {
                    bind_workload(&tx, room, workload)?;
                    if directory {
                        changes.extend(update_home(&tx, &actor.id)?);
                    }
                }
            }
            Command::Grant { room, member } => {
                let member = member.to_string();
                require_owner(&tx, actor, room, &member)?;
                if crate::session_role::lookup_actor(&tx, &member)?.is_none() {
                    return Err(Failure::new(422, "Unknown local member address"));
                }
                let granted = tx.execute(
                    "INSERT INTO shared_chat_members
                     SELECT ?1,?2,generation FROM writer_meta WHERE singleton=1
                     ON CONFLICT(room,actor) DO UPDATE SET generation=excluded.generation
                     WHERE shared_chat_members.generation<>excluded.generation",
                    params![room.to_string(), member],
                )?;
                if granted != 0 && directory {
                    // A new grant must discard preferences from any restored old grant.
                    clear_room_preferences(&tx, &member, room)?;
                    changes.extend(update_home(&tx, &member)?);
                }
            }
            Command::Revoke { room, member } => {
                let member = member.to_string();
                require_owner(&tx, actor, room, &member)?;
                remove_member(&tx, room, &member, directory, &mut changes)?;
            }
            Command::Leave { room } => {
                admitted_title(&tx, actor, room)?.ok_or_else(unknown)?;
                if !remove_member(&tx, room, &actor.id, directory, &mut changes)? {
                    return Err(unknown());
                }
            }
            Command::BindWorkload { room, workload } => {
                if !is_owner(&tx, actor, room)? {
                    return Err(unknown());
                }
                let program = self.programs.get(&workload).ok_or_else(unknown)?;
                if program.room_admission.is_none()
                    || !program.legacy_room_authority && super::has_cfc_metadata(&tx)?
                {
                    return Err(unknown());
                }
                bind_workload(&tx, room, &workload)?;
            }
        }
        tx.commit()?;
        Ok(changes)
    }
}

fn remove_member(
    tx: &Transaction<'_>,
    room: Uuid,
    member: &str,
    directory: bool,
    changes: &mut Vec<Change>,
) -> Result<bool> {
    let removed = tx.execute(
        "DELETE FROM shared_chat_members WHERE room=?1 AND actor=?2",
        params![room.to_string(), member],
    )? != 0;
    if removed {
        if directory {
            clear_room_preferences(tx, member, room)?;
            changes.extend(update_home(tx, member)?);
        }
        let scope = store_scope(room);
        let mut query = tx.prepare_cached(
            "SELECT workload FROM shared_room_workloads WHERE room=?1 ORDER BY workload",
        )?;
        for workload in query.query_map([room.to_string()], |row| row.get::<_, String>(0))? {
            changes.push(Change {
                workload: workload?,
                scope: scope.clone(),
            });
        }
    }
    Ok(removed)
}

fn bind_workload(tx: &Transaction<'_>, room: Uuid, workload: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO shared_room_workloads VALUES(?1,?2)",
        params![room.to_string(), workload],
    )?;
    Ok(())
}

fn is_owner(tx: &Transaction<'_>, actor: &Session, room: Uuid) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM shared_chat_rooms WHERE id=?1 AND owner=?2)",
        params![room.to_string(), actor.id],
        |row| row.get::<_, bool>(0),
    )?)
}

fn require_owner(tx: &Transaction<'_>, actor: &Session, room: Uuid, member: &str) -> Result<()> {
    if !is_owner(tx, actor, room)? {
        return Err(unknown());
    }
    if actor.id == member {
        return Err(Failure::new(422, "The room owner already has access"));
    }
    Ok(())
}
