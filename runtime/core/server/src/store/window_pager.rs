//! Durable viewer preferences for an admission-checked indexed window.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::{Value, json};

use crate::{Failure, Result};

pub(super) struct IndexedWindow<'a> {
    pub(super) name: &'a str,
    pub(super) page_size: i64,
    /// Returns the authorized ordered rows. Binds scope, limit, and offset
    /// in that order. Read and advance use the same row membership.
    pub(super) select: &'a str,
    pub(super) by_workload: bool,
}

/// The host constructs this after it has admitted the viewer to the scope.
pub(super) struct WindowViewer<'a> {
    pub(super) workload: &'a str,
    pub(super) scope: &'a str,
    pub(super) actor: &'a str,
}

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_window_page(
           workload TEXT NOT NULL, scope TEXT NOT NULL, window TEXT NOT NULL,
           actor TEXT NOT NULL, shown INTEGER NOT NULL CHECK(shown > 0),
           PRIMARY KEY(workload,scope,window,actor)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

impl IndexedWindow<'_> {
    fn partition<'a>(&self, viewer: &WindowViewer<'a>) -> &'a str {
        if self.by_workload {
            viewer.workload
        } else {
            viewer.scope
        }
    }

    fn limit(&self, db: &Connection, viewer: &WindowViewer<'_>) -> Result<i64> {
        Ok(db
            .prepare_cached(
                "SELECT shown FROM row_window_page
                 WHERE workload=?1 AND scope=?2 AND window=?3 AND actor=?4",
            )?
            .query_row(
                params![viewer.workload, viewer.scope, self.name, viewer.actor],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(self.page_size))
    }

    pub(super) fn set_limit(
        &self,
        tx: &Transaction<'_>,
        viewer: &WindowViewer<'_>,
        shown: i64,
    ) -> Result<bool> {
        let current = self.limit(tx, viewer)?;
        if shown == current {
            return Ok(false);
        }
        if shown == self.page_size {
            tx.execute(
                "DELETE FROM row_window_page WHERE workload=?1 AND scope=?2 AND window=?3 AND actor=?4",
                params![viewer.workload, viewer.scope, self.name, viewer.actor],
            )?;
        } else {
            if current.checked_add(self.page_size) != Some(shown)
                || !tx.prepare_cached(self.select)?.exists(params![
                    self.partition(viewer),
                    1,
                    current
                ])?
            {
                return Err(Failure::new(
                    422,
                    "Choose the next page or reset to one page",
                ));
            }
            tx.execute(
                "INSERT INTO row_window_page(workload,scope,window,actor,shown) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(workload,scope,window,actor) DO UPDATE SET shown=excluded.shown",
                params![viewer.workload, viewer.scope, self.name, viewer.actor, shown],
            )?;
        }
        Ok(true)
    }

    pub(super) fn read<T>(
        &self,
        db: &Connection,
        viewer: &WindowViewer<'_>,
        mut decode: impl FnMut(&Row<'_>) -> Result<T>,
    ) -> Result<(Vec<T>, Value)> {
        let shown = self.limit(db, viewer)?;
        let mut select = db.prepare_cached(self.select)?;
        let mut rows = select.query(params![self.partition(viewer), shown.saturating_add(1), 0])?;
        let mut values = Vec::new();
        let mut more = false;
        while let Some(row) = rows.next()? {
            if values.len() as i64 == shown {
                more = true;
                break;
            }
            values.push(decode(row)?);
        }
        Ok((
            values,
            json!({
                "shown": shown, "pageSize": self.page_size, "more": more, "fewer": shown > self.page_size
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_an_indexed_reading_list_by_scope_and_viewer() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        install(&tx)?;
        tx.execute_batch(
            "CREATE TABLE books(scope TEXT, position INTEGER, title TEXT,
               PRIMARY KEY(scope,position)) WITHOUT ROWID;
             INSERT INTO books VALUES
               ('a',1,'one'),('a',2,'two'),('a',3,'three'),('b',4,'other scope');",
        )?;
        let window = IndexedWindow {
            name: "reading-list",
            page_size: 2,
            by_workload: false,
            select: "SELECT title FROM books WHERE scope=?1 ORDER BY position DESC LIMIT ?2 OFFSET ?3",
        };
        let alice = WindowViewer {
            workload: "library",
            scope: "a",
            actor: "alice",
        };
        let bob = WindowViewer {
            actor: "bob",
            ..alice
        };
        let other_scope = WindowViewer {
            scope: "b",
            ..alice
        };
        let other_workload = WindowViewer {
            workload: "archive",
            ..alice
        };
        let read =
            |db: &Connection, viewer| window.read(db, viewer, |row| Ok(row.get::<_, String>(0)?));
        let (titles, info) = read(&tx, &alice)?;
        assert_eq!(titles, ["three", "two"]);
        assert_eq!(
            info,
            json!({"shown":2, "pageSize":2, "more":true, "fewer":false})
        );
        assert!(window.set_limit(&tx, &other_scope, 4).is_err());
        assert!(window.set_limit(&tx, &alice, 6).is_err());
        assert!(window.set_limit(&tx, &alice, 4)?);
        assert!(!window.set_limit(&tx, &alice, 4)?);
        assert!(window.set_limit(&tx, &alice, 6).is_err());
        assert_eq!(read(&tx, &bob)?.0, ["three", "two"]);
        assert_eq!(read(&tx, &other_workload)?.0, ["three", "two"]);
        assert_eq!(read(&tx, &other_scope)?.0, ["other scope"]);
        tx.commit()?;

        let (titles, info) = read(&db, &alice)?;
        assert_eq!(titles, ["three", "two", "one"]);
        assert_eq!(
            info,
            json!({"shown":4, "pageSize":2, "more":false, "fewer":true})
        );
        let tx = db.transaction()?;
        assert!(window.set_limit(&tx, &alice, 2)?);
        assert_eq!(read(&tx, &alice)?.0, ["three", "two"]);
        Ok(())
    }
}
