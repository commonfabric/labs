//! Local addressed membership and workload-scoped use of shared rosters.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Program, Store};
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
         CREATE TABLE IF NOT EXISTS crr_room_directory(
           workload TEXT PRIMARY KEY, descriptor TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_personal_room_source(
           destination TEXT PRIMARY KEY, workload TEXT UNIQUE NOT NULL, descriptor TEXT NOT NULL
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
    super::room_directory::pin(tx, workload, program)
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

pub(super) fn admitted_title(
    connection: &Connection,
    actor: &Session,
    room: Uuid,
) -> Result<Option<String>> {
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

pub(super) fn bound(db: &Connection, room: Uuid, workload: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM shared_room_workloads WHERE room=?1 AND workload=?2)",
        params![room.to_string(), workload],
        |row| row.get(0),
    )?)
}

pub(super) fn listed_for(
    db: &Connection,
    actor: &Session,
    target: &str,
) -> Result<Vec<(String, String)>> {
    let mut query = db.prepare_cached(
        "SELECT r.id,r.title FROM shared_chat_rooms r JOIN shared_room_workloads w ON w.room=r.id
         WHERE w.workload=?1 AND r.owner=?2
         UNION ALL SELECT r.id,r.title FROM shared_chat_members m
         JOIN shared_chat_rooms r ON r.id=m.room JOIN shared_room_workloads w ON w.room=m.room
         WHERE w.workload=?1 AND m.actor=?2 AND m.generation=(SELECT generation FROM writer_meta WHERE singleton=1)
         ORDER BY title,id")?;
    Ok(query
        .query_map(params![target, actor.id], |r| {
            Ok((format!("shared:{}", r.get::<_, String>(0)?), r.get(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn supports_directory(db: &Connection, program: &Program) -> Result<bool> {
    Ok(program.room_admission.is_some()
        && (program.legacy_room_authority || !super::has_cfc_metadata(db)?))
}

pub(super) fn admitted(
    tx: &Transaction<'_>,
    workload: &str,
    program: &Program,
    actor: &Session,
    room: Uuid,
) -> Result<(String, String)> {
    if !supports_directory(tx, program)? || !bound(tx, room, workload)? {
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

fn listed(
    db: &Connection,
    actor: &Session,
    workload: Option<&str>,
) -> Result<Vec<(String, String, bool)>> {
    let mut listing = db.prepare(
        "WITH visible(id,title,owner) AS (
            SELECT id,title,1 FROM shared_chat_rooms WHERE owner=?1
            UNION ALL
            SELECT r.id,r.title,0 FROM shared_chat_members AS m
            JOIN shared_chat_rooms AS r ON r.id=m.room
            WHERE m.actor=?1 AND m.generation=(SELECT generation FROM writer_meta WHERE singleton=1)
         )
         SELECT id,title,owner FROM visible
         WHERE ?2 IS NULL OR EXISTS (
           SELECT 1 FROM shared_room_workloads WHERE room=visible.id AND workload=?2
         )
         ORDER BY title,id",
    )?;
    let rooms = listing
        .query_map(params![actor.id, workload], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rooms)
}

fn notify_directories(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    actor: &str,
    room: Uuid,
    clear: bool,
    target: Option<&str>,
    changes: &mut Vec<Change>,
) -> Result<()> {
    for (workload, program) in programs {
        if let Some(directory) = &program.room_directory
            && target.is_none_or(|target| directory.destination == target)
            && let Some(change) = directory.notify(tx, program, workload, actor, room, clear)?
        {
            changes.push(change);
        }
    }
    Ok(())
}

impl Store {
    pub(crate) fn supports_room_directory(&self, workload: &str) -> Result<bool> {
        match self.programs.get(workload) {
            Some(program) => supports_directory(&self.db, program),
            None => Ok(false),
        }
    }

    pub(crate) fn chat_rooms(&self, actor: &Session, workload: Option<&str>) -> Result<Value> {
        if let Some(workload) = workload
            && !self.supports_room_directory(workload)?
        {
            return Err(unknown());
        }
        let rooms = listed(&self.db, actor, workload)?;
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
        let can_write = actor.role.wire() == "writer";
        let mut response = json!({"ok":true,"actor":actor.id,"canWrite":can_write,"rooms":result});
        if let Some(workload) = workload {
            let mut bindable = Vec::new();
            if can_write {
                let mut statement = self.db.prepare_cached(
                    "SELECT id,title FROM shared_chat_rooms
                     WHERE owner=?1 AND NOT EXISTS (
                       SELECT 1 FROM shared_room_workloads WHERE room=shared_chat_rooms.id AND workload=?2
                     )
                     ORDER BY title,id",
                )?;
                bindable = statement
                    .query_map(params![actor.id, workload], |row| {
                        Ok(json!({"id":row.get::<_, String>(0)?,"title":row.get::<_, String>(1)?}))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
            }
            response["bindable"] = json!(bindable);
        }
        Ok(response)
    }

    pub(crate) fn change_chat_room(
        &mut self,
        actor: &Session,
        command: Command,
        workload: Option<&str>,
    ) -> Result<Vec<Change>> {
        actor.require_writer()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if let Some(workload) = workload {
            let program = self.programs.get(workload).ok_or_else(unknown)?;
            if !supports_directory(&tx, program)? {
                return Err(unknown());
            }
            match &command {
                Command::Grant { room, .. }
                | Command::Revoke { room, .. }
                | Command::Leave { room } => {
                    if !bound(&tx, *room, workload)? {
                        return Err(unknown());
                    }
                }
                Command::BindWorkload {
                    workload: target, ..
                } if target != workload => {
                    return Err(unknown());
                }
                _ => {}
            }
        }
        let mut changes = Vec::new();
        match command {
            Command::Create { room, title } => {
                let destination = workload
                    .or_else(|| legacy_workload(&self.programs))
                    .ok_or_else(unknown)?;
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
                    if !matches || workload.is_some() && !bound(&tx, room, destination)? {
                        return Err(Failure::new(409, "Room ID is already in use"));
                    }
                } else if bind_workload(&tx, room, destination)? {
                    notify_directories(
                        &tx,
                        &self.programs,
                        &actor.id,
                        room,
                        false,
                        Some(destination),
                        &mut changes,
                    )?;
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
                if granted != 0 {
                    // A new grant must discard preferences from any restored old grant.
                    notify_directories(
                        &tx,
                        &self.programs,
                        &member,
                        room,
                        true,
                        None,
                        &mut changes,
                    )?;
                }
            }
            Command::Revoke { room, member } => {
                let member = member.to_string();
                require_owner(&tx, actor, room, &member)?;
                remove_member(&tx, room, &member, &self.programs, &mut changes)?;
            }
            Command::Leave { room } => {
                admitted_title(&tx, actor, room)?.ok_or_else(unknown)?;
                if !remove_member(&tx, room, &actor.id, &self.programs, &mut changes)? {
                    return Err(unknown());
                }
            }
            Command::BindWorkload { room, workload } => {
                if !is_owner(&tx, actor, room)? {
                    return Err(unknown());
                }
                let program = self.programs.get(&workload).ok_or_else(unknown)?;
                if !supports_directory(&tx, program)? {
                    return Err(unknown());
                }
                if bind_workload(&tx, room, &workload)? {
                    notify_directories(
                        &tx,
                        &self.programs,
                        &actor.id,
                        room,
                        false,
                        Some(&workload),
                        &mut changes,
                    )?;
                    let mut members = tx.prepare_cached("SELECT actor FROM shared_chat_members
                        WHERE room=?1 AND generation=(SELECT generation FROM writer_meta WHERE singleton=1)")?;
                    for member in
                        members.query_map([room.to_string()], |row| row.get::<_, String>(0))?
                    {
                        notify_directories(
                            &tx,
                            &self.programs,
                            &member?,
                            room,
                            false,
                            Some(&workload),
                            &mut changes,
                        )?;
                    }
                }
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
    programs: &BTreeMap<String, Program>,
    changes: &mut Vec<Change>,
) -> Result<bool> {
    let removed = tx.execute(
        "DELETE FROM shared_chat_members WHERE room=?1 AND actor=?2",
        params![room.to_string(), member],
    )? != 0;
    if removed {
        notify_directories(tx, programs, member, room, true, None, changes)?;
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

fn bind_workload(tx: &Transaction<'_>, room: Uuid, workload: &str) -> Result<bool> {
    Ok(tx.execute(
        "INSERT OR IGNORE INTO shared_room_workloads VALUES(?1,?2)",
        params![room.to_string(), workload],
    )? != 0)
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
