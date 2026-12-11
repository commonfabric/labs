//! Exact nearest windows over authorized classes in a class-keyed SQLite table.

use commonfabric_core_oplib::{
    Fuel,
    vector::{Metric, Prepared, Vector},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

type Revisions = BTreeMap<u32, i64>;

pub struct Entry<'a> {
    pub index: &'a str,
    pub key: &'a str,
    pub class: u32,
    pub position: i64,
    pub vector: &'a Vector,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Neighbor {
    pub key: String,
    pub position: i64,
    pub distance: f64,
}
impl Eq for Neighbor {}
impl PartialOrd for Neighbor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Neighbor {
    fn cmp(&self, other: &Self) -> Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then(self.position.cmp(&other.position))
            .then(self.key.cmp(&other.key))
    }
}

pub fn install(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_search_vectors(
           index_id TEXT NOT NULL, class INTEGER NOT NULL, key TEXT NOT NULL,
           position INTEGER NOT NULL, source TEXT NOT NULL, components BLOB NOT NULL,
           PRIMARY KEY(index_id,class,key), UNIQUE(index_id,key)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_search_vector_revisions(
           index_id TEXT NOT NULL, class INTEGER NOT NULL, revision INTEGER NOT NULL,
           PRIMARY KEY(index_id,class)
         ) WITHOUT ROWID;",
    )
}

fn changed(tx: &Transaction<'_>, index: &str, class: u32) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO row_search_vector_revisions VALUES (?1,?2,1)
         ON CONFLICT(index_id,class) DO UPDATE SET revision=revision+1",
        params![index, class],
    )?;
    Ok(())
}

pub fn put(tx: &Transaction<'_>, entry: Entry<'_>) -> rusqlite::Result<()> {
    let key = params![entry.index, entry.key];
    let encoded = entry
        .vector
        .components()
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let previous: Option<(u32,i64,String,Vec<u8>)> = tx.query_row(
        "SELECT class,position,source,components FROM row_search_vectors WHERE index_id=?1 AND key=?2",
        key, |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
    ).optional()?;
    if let Some((class, position, source, components)) = previous {
        if (class, position, source.as_str(), components.as_slice())
            == (
                entry.class,
                entry.position,
                entry.vector.source(),
                encoded.as_slice(),
            )
        {
            return Ok(());
        }
        if class != entry.class {
            changed(tx, entry.index, class)?;
        }
    }
    tx.execute(
        "INSERT INTO row_search_vectors(index_id,class,key,position,source,components)
          VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(index_id,key) DO UPDATE SET class=excluded.class,
          position=excluded.position, source=excluded.source, components=excluded.components",
        params![
            entry.index,
            entry.class,
            entry.key,
            entry.position,
            entry.vector.source(),
            encoded
        ],
    )?;
    changed(tx, entry.index, entry.class)
}

pub fn remove(tx: &Transaction<'_>, index: &str, key: &str) -> rusqlite::Result<()> {
    let changed_class: Option<u32> = tx
        .query_row(
            "UPDATE row_search_vectors SET components=zeroblob(length(components))
         WHERE index_id=?1 AND key=?2 RETURNING class",
            params![index, key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(class) = changed_class {
        tx.execute(
            "DELETE FROM row_search_vectors WHERE index_id=?1 AND key=?2",
            params![index, key],
        )?;
        changed(tx, index, class)?;
    }
    Ok(())
}

fn revisions(db: &Connection, index: &str, allowed: &BTreeSet<u32>) -> rusqlite::Result<Revisions> {
    let mut statement = db.prepare_cached(
        "SELECT revision FROM row_search_vector_revisions WHERE index_id=?1 AND class=?2",
    )?;
    let mut revisions = Revisions::new();
    for class in allowed {
        let revision = statement
            .query_row(params![index, class], |row| row.get(0))
            .optional()?
            .unwrap_or(0);
        revisions.insert(*class, revision);
    }
    Ok(revisions)
}

/// Rank only permitted classes over the same SQLite snapshot.
pub fn nearest(
    tx: &Transaction<'_>,
    index: &str,
    allowed: &BTreeSet<u32>,
    target: &Vector,
    metric: Metric,
    limit: usize,
    fuel: &mut Fuel,
) -> rusqlite::Result<Vec<Neighbor>> {
    if limit == 0 || allowed.is_empty() {
        return Ok(Vec::new());
    }
    if limit > 200 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let target = Prepared::new(target, metric, fuel).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let mut select = tx.prepare_cached(
        "SELECT key,position,source,components FROM row_search_vectors WHERE index_id=?1 AND class=?2",
    )?;
    let mut window = BinaryHeap::with_capacity(limit);
    for class in allowed {
        let mut rows = select.query(params![index, class])?;
        while let Some(row) = rows.next()? {
            let source = row.get_ref(2)?.as_str()?;
            let bytes = row.get_ref(3)?.as_blob()?;
            let components = bytes.chunks_exact(4);
            if !components.remainder().is_empty() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let components =
                components.map(|component| f32::from_le_bytes(component.try_into().unwrap()));
            let distance = target
                .distance(source, components, fuel)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            if let Some(distance) = distance {
                let candidate = Neighbor {
                    key: row.get(0)?,
                    position: row.get(1)?,
                    distance,
                };
                if window.len() < limit {
                    window.push(candidate);
                } else if let Some(mut worst) = window.peek_mut()
                    && candidate < *worst
                {
                    *worst = candidate;
                }
            }
        }
    }
    Ok(window.into_sorted_vec())
}

/// A maintained nearest window with a fixed authorization scope and query.
pub struct Window {
    index: String,
    allowed: BTreeSet<u32>,
    target: Vector,
    metric: Metric,
    limit: usize,
    revision: Option<Revisions>,
    rows: Vec<Neighbor>,
    discarded_output: bool,
}

impl Window {
    pub fn new(
        index: String,
        allowed: BTreeSet<u32>,
        target: Vector,
        metric: Metric,
        limit: usize,
    ) -> Self {
        Self {
            index,
            allowed,
            target,
            metric,
            limit,
            revision: None,
            rows: Vec::new(),
            discarded_output: false,
        }
    }

    /// Drop the window before applying a changed authorization scope.
    pub fn authorize(&mut self, allowed: BTreeSet<u32>) {
        if allowed != self.allowed {
            self.allowed = allowed;
            self.revision = None;
            self.discarded_output |= !self.rows.is_empty();
            self.rows.clear();
        }
    }

    /// Rebuild from committed rows when a permitted class changed.
    pub fn update(&mut self, db: &mut Connection, fuel: &mut Fuel) -> rusqlite::Result<bool> {
        let tx = db.transaction()?;
        let changed = self.update_in(&tx, fuel)?;
        tx.commit()?;
        Ok(changed)
    }

    /// Observe the exact snapshot already held by the caller.
    pub fn update_in(&mut self, tx: &Transaction<'_>, fuel: &mut Fuel) -> rusqlite::Result<bool> {
        let revisions = revisions(tx, &self.index, &self.allowed)?;
        if self.revision.as_ref() == Some(&revisions) {
            return Ok(false);
        }
        let rows = nearest(
            tx,
            &self.index,
            &self.allowed,
            &self.target,
            self.metric,
            self.limit,
            fuel,
        )?;
        let changed = std::mem::take(&mut self.discarded_output) || rows != self.rows;
        self.rows = rows;
        self.revision = Some(revisions);
        Ok(changed)
    }

    pub fn index_id(&self) -> &str {
        &self.index
    }

    /// Accounts for the variable-sized vector and neighbor storage.
    pub fn retained_bytes(&self) -> usize {
        self.index.capacity()
            + self.target.source().len()
            + size_of_val(self.target.components())
            + self.rows.capacity() * size_of::<Neighbor>()
            + self
                .rows
                .iter()
                .map(|row| row.key.capacity())
                .sum::<usize>()
    }

    pub fn into_rows(self) -> Vec<Neighbor> {
        self.rows
    }

    pub fn rows(&self) -> &[Neighbor] {
        &self.rows
    }
}

#[cfg(test)]
mod tests;
