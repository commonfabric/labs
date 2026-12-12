//! Maintains just the returned rows and the query that selected them.

use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_oplib::{Fuel, vector::distance};

use super::{Cursor, Data, Entry, Index, Query, Results, SearchError, Work};

/// State for one demand. Discard on park and start from the wake snapshot.
pub struct Maintained {
    query: Query,
    results: Results,
}

impl Maintained {
    /// Fills the window from a consistent relation snapshot.
    pub fn open(
        query: Query,
        data: Data<'_>,
        labels: &mut LabelDictionary,
    ) -> Result<Self, SearchError> {
        let results = query.search(data, labels)?;
        Ok(Self { query, results })
    }

    /// Returns the current window and the work of the last transition.
    pub fn results(&self) -> &Results {
        &self.results
    }

    /// Replaces the target, parameters or authorization against the current snapshot.
    pub fn reset(
        &mut self,
        query: Query,
        data: Data<'_>,
        labels: &mut LabelDictionary,
    ) -> Result<(), SearchError> {
        *self = Self::open(query, data, labels)?;
        Ok(())
    }

    /// Applies one committed projection change against its post-event snapshot.
    /// The caller must discard the window on refusal or a missed transition.
    pub fn change(
        &mut self,
        index: Index,
        old: Option<&Entry>,
        new: Option<&Entry>,
        data: Data<'_>,
        labels: &mut LabelDictionary,
    ) -> Result<(), SearchError> {
        let query = &self.query;
        let mut work = Work::default();
        self.results.work = work;
        let Some(target) = query.active()? else {
            return Ok(());
        };
        let Some(entry) = old.or(new) else {
            return Ok(());
        };
        if new.is_some_and(|e| e.row != entry.row) {
            return Err(crate::binding::Error::Format("Changed vector identity").into());
        }
        let mut hits = self.results.hits.clone();
        let mut affected = false;
        for (branch, source) in query.sources.iter().enumerate() {
            if source.index != index
                || !old.into_iter().chain(new).any(|e| {
                    e.equality == source.equality
                        && (query.readable.contains_key(&e.contribution)
                            || query.known_existence.contains(&e.existence))
                })
            {
                continue;
            }
            // An offset hides predecessors whose changes can move the first hit.
            if query.offset != 0 {
                self.results = query.search(data, labels)?;
                return Ok(());
            }
            affected = true;
            let prior = hits
                .iter()
                .position(|h| h.cursor.source == branch && h.cursor.row == entry.row);
            let mut next = None;
            if let Some(e) = new
                && e.equality == source.equality
                && query.readable.contains_key(&e.contribution)
                && let Some(key) = e.vector(index)
                && key.source() == target.source()
                && key.components().len() == target.components().len()
            {
                work.rows_read += 1;
                work.vectors_read += 1;
                if let Some(distance) =
                    distance(key, target, index.metric, &mut Fuel::new(u64::MAX))?
                {
                    let cursor = Cursor {
                        distance,
                        source: branch,
                        position: e.position,
                        row: e.row.clone(),
                    };
                    if query.after.as_ref().is_none_or(|anchor| &cursor > anchor) {
                        next = Some(query.hit(cursor, e.key_label, labels)?);
                    }
                }
            }
            if let Some(i) = prior {
                if next.as_ref().is_none_or(|h| h.cursor > hits[i].cursor) {
                    self.results = query.search(data, labels)?;
                    self.results.work.rows_read += work.rows_read;
                    self.results.work.vectors_read += work.vectors_read;
                    return Ok(());
                }
                hits.remove(i);
            }
            if let Some(hit) = next {
                let i = hits.partition_point(|h| h.cursor < hit.cursor);
                if i < query.limit {
                    hits.insert(i, hit);
                    hits.truncate(query.limit);
                }
            }
        }
        if affected {
            self.results.label = query.membership(data, labels)?;
            self.results.hits = hits;
            self.results.work = work;
        }
        Ok(())
    }
}
