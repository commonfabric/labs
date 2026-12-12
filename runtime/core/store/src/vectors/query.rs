//! Selects authorized parts before visiting keys. Both representations feed
//! the same exact distance operation and bounded heap.

use std::collections::BinaryHeap;

use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    vector::{Prepared, Vector},
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::binding::{self, Snapshot};

use super::{Cursor, Hit, Image, Query, Results, RowKey, RowMode, SearchError, Source, Work};

type Result<T> = std::result::Result<T, SearchError>;

/// The relation snapshot from which to fill or refill the window.
#[derive(Clone, Copy)]
pub enum Data<'a> {
    Stored(&'a Snapshot<'a>),
    Loaded(&'a Image),
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Candidate(Cursor, u32);

struct Scan<'a> {
    query: &'a Query,
    prepared: Prepared<'a>,
    fuel: Fuel,
    work: Work,
    heap: BinaryHeap<Candidate>,
}

impl Query {
    pub(super) fn active(&self) -> Result<Option<&Vector>> {
        let Some(first) = self.sources.first() else {
            return Ok(None);
        };
        let metric = first.index.metric;
        if self.sources.iter().any(|s| s.index.metric != metric) {
            return Err(binding::Error::Format("Mixed nearest metrics").into());
        }
        Ok(self.target.as_ref().filter(|v| v.searchable(metric)))
    }

    pub(super) fn hit(
        &self,
        cursor: Cursor,
        key: u32,
        labels: &mut LabelDictionary,
    ) -> Result<Hit> {
        let label = self.key_labels.get(&key).ok_or(SearchError::Withheld)?;
        Ok(Hit {
            cursor,
            distance_label: labels.join_ids(label, &self.target_label)?,
        })
    }

    /// Searches only readable parts. The shared heap merges union branches
    /// in input order and retains at most offset plus limit entries.
    pub fn search(&self, data: Data<'_>, labels: &mut LabelDictionary) -> Result<Results> {
        let mut results = Results {
            hits: vec![],
            label: self.target_label.clone(),
            audit_required: self.mode == RowMode::Skip,
            work: Work::default(),
        };
        let Some(target) = self.active()? else {
            return Ok(results);
        };
        let mut fuel = Fuel::new(u64::MAX);
        let prepared = Prepared::new(target, self.sources[0].index.metric, &mut fuel)?;
        let mut scan = Scan {
            query: self,
            prepared,
            fuel,
            work: Work::default(),
            heap: BinaryHeap::new(),
        };
        results.label = self.visit(data, labels, Some(&mut scan))?;
        results.work = scan.work;
        results.hits = scan
            .heap
            .into_sorted_vec()
            .into_iter()
            .skip(self.offset)
            .map(|Candidate(cursor, key)| self.hit(cursor, key, labels))
            .collect::<Result<_>>()?;
        Ok(results)
    }

    /// Rechecks policy and the window label without reading any keys.
    pub(super) fn membership(
        &self,
        data: Data<'_>,
        labels: &mut LabelDictionary,
    ) -> Result<TimedLabel> {
        self.visit(data, labels, None)
    }

    fn visit(
        &self,
        data: Data<'_>,
        labels: &mut LabelDictionary,
        mut scan: Option<&mut Scan<'_>>,
    ) -> Result<TimedLabel> {
        let mut label = labels.join_ids(&self.target_label, &self.predicate_label)?;
        for (branch, source) in self.sources.iter().enumerate() {
            let mut part = |class: u32| -> Result<()> {
                label = labels.join_ids(&label, &self.readable[&class])?;
                Ok(())
            };
            match data {
                Data::Stored(snapshot) => snapshot.db().run(|db| {
                    Ok(self.stored(db, source, branch, &mut part, scan.as_deref_mut()))
                })??,
                Data::Loaded(image) => {
                    let Some(parts) = image.read(source, self)? else {
                        continue;
                    };
                    let target = self.target.as_ref().unwrap();
                    let dimension = target.components().len();
                    for &class in self.readable.keys() {
                        let Some(origins) = parts.get(&class) else {
                            continue;
                        };
                        part(class)?;
                        let Some(scan) = scan.as_deref_mut() else {
                            continue;
                        };
                        let Some(column) = origins.column(target) else {
                            continue;
                        };
                        for (i, (position, row, key)) in column.rows.iter().enumerate() {
                            let values = &column.components[i * dimension..(i + 1) * dimension];
                            scan.score(branch, *position, *key, values.iter().copied(), || {
                                Ok(row.clone())
                            })?;
                        }
                    }
                }
            }
        }
        Ok(label)
    }

    fn stored(
        &self,
        db: &Connection,
        source: &Source,
        branch: usize,
        part_label: &mut impl FnMut(u32) -> Result<()>,
        mut scan: Option<&mut Scan<'_>>,
    ) -> Result<()> {
        let index = source.index;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='vector_sites')",
            [],
            |r| r.get::<_, bool>(0),
        )? || index.ready(db)? != Some(true)
        {
            return Err(SearchError::NeedsRebuild);
        }
        if self.mode == RowMode::Strict {
            let mut presence = db.prepare_cached(
                "SELECT conf FROM search_presence WHERE idx=? AND vals=? AND existence=?",
            )?;
            for existence in &self.known_existence {
                let mut rows = presence.query(params![index.site(), source.equality, existence])?;
                while let Some(row) = rows.next()? {
                    if !self.readable.contains_key(&row.get(0)?) {
                        return Err(SearchError::Withheld);
                    }
                }
            }
        }
        let target = self.target.as_ref().unwrap();
        let mut vectors = if scan.is_some()
            && let Some(origin) = index.origin(db, target)?
        {
            let table = index.table(origin);
            Some(db.prepare_cached(&format!(
                "SELECT v.ord,v.key_label,v.vec,r.relation,r.id
                FROM {table} AS v CROSS JOIN search_rows AS r ON r.n=v.row_n WHERE v.part=?"
            ))?)
        } else {
            None
        };
        let mut parts =
            db.prepare_cached("SELECT part FROM search_parts WHERE idx=? AND conf=? AND vals=?")?;
        for &class in self.readable.keys() {
            let Some(part) = parts
                .query_row(params![index.site(), class, source.equality], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            else {
                continue;
            };
            part_label(class)?;
            let (Some(scan), Some(vectors)) = (scan.as_deref_mut(), vectors.as_mut()) else {
                continue;
            };
            let mut rows = vectors.query([part])?;
            while let Some(row) = rows.next()? {
                let blob = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
                if blob.len() != target.components().len() * 4 {
                    return Err(binding::Error::Format("Wrong stored vector dimension").into());
                }
                let components = blob
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|v| f32::from_le_bytes(*v));
                scan.score(
                    branch,
                    u64::from_be_bytes(row.get(0)?),
                    row.get(1)?,
                    components,
                    || {
                        Ok(RowKey {
                            relation: row.get(3)?,
                            id: row.get(4)?,
                        })
                    },
                )?;
            }
        }
        Ok(())
    }
}

impl Scan<'_> {
    fn score(
        &mut self,
        source: usize,
        position: u64,
        key: u32,
        values: impl ExactSizeIterator<Item = f32>,
        row: impl FnOnce() -> Result<RowKey>,
    ) -> Result<()> {
        self.work.rows_read += 1;
        self.work.vectors_read += 1;
        let Some(distance) = self.prepared.distance(
            self.query.target.as_ref().unwrap().source(),
            values,
            &mut self.fuel,
        )?
        else {
            return Ok(());
        };
        let keep = self.query.offset.saturating_add(self.query.limit);
        if self.query.limit == 0
            || (self.heap.len() == keep && distance > self.heap.peek().unwrap().0.distance)
        {
            return Ok(());
        }
        let cursor = Cursor {
            distance,
            source,
            position,
            row: row()?,
        };
        if self
            .query
            .after
            .as_ref()
            .is_some_and(|anchor| &cursor <= anchor)
        {
            return Ok(());
        }
        if self.heap.len() < keep {
            self.heap.push(Candidate(cursor, key));
        } else if let Some(mut worst) = self.heap.peek_mut()
            && cursor < worst.0
        {
            *worst = Candidate(cursor, key);
        }
        Ok(())
    }
}
