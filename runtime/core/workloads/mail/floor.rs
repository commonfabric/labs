//! The mail store written by hand in SQLite, as the floor for each figure.
//!
//! The schema is the one a connector keeps: a header table with an index by
//! conversation and one by time, a body table, and an FTS5 index over the
//! subject, the body, and the sender.

use std::{path::Path, time::Instant};

use rusqlite::{Connection, params};

use super::generate::Message;

const SCHEMA: &str = "
CREATE TABLE messages (
    id INTEGER PRIMARY KEY,
    conversation_id INTEGER NOT NULL,
    source_message_id TEXT NOT NULL UNIQUE,
    sent_at INTEGER NOT NULL,
    sender TEXT NOT NULL,
    is_from_me INTEGER NOT NULL,
    subject TEXT NOT NULL,
    snippet TEXT NOT NULL
);
CREATE INDEX idx_messages_conversation ON messages(conversation_id, sent_at DESC);
CREATE INDEX idx_messages_sent ON messages(sent_at DESC);
CREATE TABLE message_bodies (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id),
    body_text TEXT NOT NULL
);
CREATE VIRTUAL TABLE messages_fts USING fts5(
    message_id UNINDEXED, subject, body, from_addr,
    tokenize='unicode61 remove_diacritics 1'
);
";

const RECENT: &str = "SELECT source_message_id, conversation_id, sender, subject, snippet, sent_at \
     FROM messages ORDER BY sent_at DESC LIMIT 50";
const THREADS: &str = "SELECT m.source_message_id, m.conversation_id, m.sender, m.subject, m.snippet, m.sent_at \
     FROM messages m WHERE NOT EXISTS (SELECT 1 FROM messages n \
     WHERE n.conversation_id = m.conversation_id AND n.sent_at > m.sent_at) \
     ORDER BY m.sent_at DESC LIMIT 50";
const THREAD: &str = "SELECT m.source_message_id, m.conversation_id, m.sender, m.subject, m.snippet, m.sent_at, b.body_text \
     FROM messages m JOIN message_bodies b ON b.message_id = m.id \
     WHERE m.conversation_id = ? ORDER BY m.sent_at";
const BY_KEY: &str = "SELECT id, conversation_id, sender, subject, snippet, sent_at \
     FROM messages WHERE source_message_id = ?";
const SEARCH: &str = "SELECT m.source_message_id, m.conversation_id, m.sender, m.subject, m.snippet, m.sent_at \
     FROM messages_fts f JOIN messages m ON m.id = f.message_id \
     WHERE messages_fts MATCH ? ORDER BY rank LIMIT 50";

/// A hand-written store on one connection.
pub struct Floor {
    db: Connection,
}

impl Floor {
    /// Creates an empty store whose commits reach stable media.
    pub fn create(path: &Path) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; \
             PRAGMA checkpoint_fullfsync=ON;",
        )?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    /// Writes the messages in one transaction with one sync.
    pub fn write(&mut self, messages: &[Message]) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        {
            let mut header = tx.prepare_cached("INSERT INTO messages VALUES (?,?,?,?,?,?,?,?)")?;
            let mut body = tx.prepare_cached("INSERT INTO message_bodies VALUES (?,?)")?;
            let mut text = tx.prepare_cached(
                "INSERT INTO messages_fts (message_id, subject, body, from_addr) VALUES (?,?,?,?)",
            )?;
            for m in messages {
                header.execute(params![
                    m.ordinal,
                    m.conversation,
                    m.key,
                    m.sent_at,
                    m.sender,
                    m.from_me,
                    m.subject,
                    m.snippet
                ])?;
                body.execute(params![m.ordinal, m.body])?;
                text.execute(params![m.ordinal, m.subject, m.body, m.sender])?;
            }
        }
        tx.commit()
    }

    /// Replaces a stored message's subject in one transaction with one sync.
    pub fn update(&mut self, key: &str, subject: &str) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        tx.prepare_cached("UPDATE messages SET subject = ? WHERE source_message_id = ?")?
            .execute(params![subject, key])?;
        tx.commit()
    }

    fn timed<P: rusqlite::Params>(
        &self,
        sql: &str,
        parameters: P,
    ) -> rusqlite::Result<(f64, usize)> {
        let start = Instant::now();
        let mut statement = self.db.prepare_cached(sql)?;
        let mut rows = statement.query(parameters)?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            // Reading the columns is part of the query's work.
            for column in 0..row.as_ref().column_count() {
                std::hint::black_box(row.get_ref(column)?);
            }
            count += 1;
        }
        Ok((start.elapsed().as_secs_f64() * 1000.0, count))
    }

    /// Times the 50 newest messages, in milliseconds, with the rows returned.
    pub fn recent(&self) -> rusqlite::Result<(f64, usize)> {
        self.timed(RECENT, [])
    }

    /// Times the newest message of each of the 50 newest conversations.
    pub fn threads(&self) -> rusqlite::Result<(f64, usize)> {
        self.timed(THREADS, [])
    }

    /// Times one conversation with its bodies.
    pub fn thread(&self, conversation: u64) -> rusqlite::Result<(f64, usize)> {
        self.timed(THREAD, [conversation])
    }

    /// Times the lookup of one message by its key.
    pub fn by_key(&self, key: &str) -> rusqlite::Result<(f64, usize)> {
        self.timed(BY_KEY, [key])
    }

    /// Times the 50 best matches of a text query.
    pub fn search(&self, query: &str) -> rusqlite::Result<(f64, usize)> {
        self.timed(SEARCH, [query])
    }

    /// Moves the write-ahead log into the file, so its size is the store's.
    pub fn checkpoint(&self) -> rusqlite::Result<()> {
        self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
    }
}
