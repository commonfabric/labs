//! Persisted local fixture roles. Existing sessions implicitly have writer access.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Failure, Result, store::hash};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Role {
    #[default]
    Writer,
    Reader,
}

impl Role {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Writer => "writer",
            Self::Reader => "reader",
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Session {
    pub(crate) id: String,
    pub(crate) role: Role,
}

impl Session {
    pub(crate) fn require_writer(&self) -> Result<()> {
        if self.role == Role::Writer {
            Ok(())
        } else {
            Err(Failure::new(403, "This local session is read-only"))
        }
    }
}

pub(crate) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS sessions_actor ON sessions(actor);
         CREATE TABLE IF NOT EXISTS session_observers(
          actor TEXT PRIMARY KEY, FOREIGN KEY(actor) REFERENCES sessions(actor) ON DELETE CASCADE
         );",
    )?;
    Ok(())
}

pub(crate) fn lookup(db: &Connection, cookie: Option<&str>) -> Result<Option<Session>> {
    let Some(cookie) = cookie.filter(|value| value.len() == 64) else {
        return Ok(None);
    };
    Ok(db
        .query_row(
            "SELECT actor, EXISTS(SELECT 1 FROM session_observers WHERE actor=sessions.actor)
         FROM sessions WHERE token_hash=?1",
            [hash(cookie.as_bytes())],
            |row| {
                let is_reader: bool = row.get(1)?;
                Ok(Session {
                    id: row.get(0)?,
                    role: if is_reader {
                        Role::Reader
                    } else {
                        Role::Writer
                    },
                })
            },
        )
        .optional()?)
}

pub(crate) fn lookup_actor(db: &Connection, actor: &str) -> Result<Option<Session>> {
    let role: Option<bool> = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM session_observers WHERE actor=sessions.actor)
         FROM sessions WHERE actor=?1",
            [actor],
            |row| row.get(0),
        )
        .optional()?;
    Ok(role.map(|reader| Session {
        id: actor.to_owned(),
        role: if reader { Role::Reader } else { Role::Writer },
    }))
}

pub(crate) fn register(db: &Connection, role: Role) -> Result<(Session, String)> {
    let id = Uuid::new_v4().to_string();
    let cookie = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO sessions(token_hash,actor) VALUES (?1,?2)",
        params![hash(cookie.as_bytes()), id],
    )?;
    if role == Role::Reader {
        tx.execute("INSERT INTO session_observers(actor) VALUES (?1)", [&id])?;
    }
    tx.commit()?;
    Ok((Session { id, role }, cookie))
}
