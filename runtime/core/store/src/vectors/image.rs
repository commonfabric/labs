//! Keeps each loaded part's components contiguous across projection changes.

use std::collections::BTreeMap;

use commonfabric_core_oplib::vector::Vector;

use crate::binding::{Error, Result};

use super::{Entry, Index, Query, RowKey, RowMode, SearchError, Source};

/// Loaded projections grouped by site, filter values, class and origin.
#[derive(Default)]
pub struct Image {
    sites: BTreeMap<u32, Site>,
}

struct Site {
    index: Index,
    groups: BTreeMap<Vec<u8>, Group>,
}

#[derive(Default)]
struct Group {
    presence: BTreeMap<(u32, u32), usize>,
    parts: BTreeMap<u32, Part>,
}

#[derive(Default)]
pub(super) struct Part {
    count: usize,
    origins: BTreeMap<String, BTreeMap<usize, Column>>,
}

#[derive(Default)]
pub(super) struct Column {
    pub rows: Vec<(u64, RowKey, u32)>,
    pub components: Vec<f32>,
    slots: BTreeMap<RowKey, usize>,
}

impl Image {
    /// Loads one site's complete projection, replacing its previous snapshot.
    pub fn load<'a>(
        &mut self,
        index: Index,
        entries: impl IntoIterator<Item = &'a Entry>,
    ) -> Result<()> {
        let mut site = Site {
            index,
            groups: BTreeMap::new(),
        };
        for entry in entries {
            site.insert(entry)?;
        }
        self.sites.insert(index.id, site);
        Ok(())
    }

    /// Applies a committed transition. A failed edit evicts the site so
    /// readers fall back to recomputation until a complete reload.
    pub fn change(&mut self, index: Index, old: Option<&Entry>, new: Option<&Entry>) -> Result<()> {
        let mut site = self
            .sites
            .remove(&index.id)
            .filter(|s| s.index == index)
            .ok_or(Error::Format("Vector site is not loaded"))?;
        if old.zip(new).is_some_and(|(a, b)| a.row != b.row) {
            return Err(Error::Format("Changed vector identity"));
        }
        if let Some(entry) = old {
            site.remove(entry)?;
        }
        if let Some(entry) = new {
            site.insert(entry)?;
        }
        self.sites.insert(index.id, site);
        Ok(())
    }

    pub(super) fn read(
        &self,
        source: &Source,
        q: &Query,
    ) -> std::result::Result<Option<&BTreeMap<u32, Part>>, SearchError> {
        let site = self
            .sites
            .get(&source.index.id)
            .filter(|s| s.index == source.index)
            .ok_or(SearchError::NeedsRebuild)?;
        let Some(group) = site.groups.get(&source.equality) else {
            return Ok(None);
        };
        if q.mode == RowMode::Strict {
            for &existence in &q.known_existence {
                for ((_, class), _) in group.presence.range((existence, 0)..=(existence, u32::MAX))
                {
                    if !q.readable.contains_key(class) {
                        return Err(SearchError::Withheld);
                    }
                }
            }
        }
        Ok(Some(&group.parts))
    }
}

impl Part {
    pub(super) fn column(&self, target: &Vector) -> Option<&Column> {
        self.origins
            .get(target.source())?
            .get(&target.components().len())
    }
}

impl Site {
    fn insert(&mut self, entry: &Entry) -> Result<()> {
        let group = self.groups.entry(entry.equality.clone()).or_default();
        let part = group.parts.entry(entry.contribution).or_default();
        if let Some(key) = entry.vector(self.index) {
            let column = part
                .origins
                .entry(key.source().into())
                .or_default()
                .entry(key.components().len())
                .or_default();
            if column
                .slots
                .insert(entry.row.clone(), column.rows.len())
                .is_some()
            {
                return Err(Error::Format("Duplicate loaded vector"));
            }
            column
                .rows
                .push((entry.position, entry.row.clone(), entry.key_label));
            column.components.extend_from_slice(key.components());
        }
        part.count += 1;
        *group
            .presence
            .entry((entry.existence, entry.contribution))
            .or_default() += 1;
        Ok(())
    }

    fn remove(&mut self, entry: &Entry) -> Result<()> {
        let missing = || Error::Format("Missing loaded vector membership");
        let group = self.groups.get_mut(&entry.equality).ok_or_else(missing)?;
        let pair = (entry.existence, entry.contribution);
        let count = group.presence.get_mut(&pair).ok_or_else(missing)?;
        let part = group
            .parts
            .get_mut(&entry.contribution)
            .ok_or_else(missing)?;
        if let Some(key) = entry.vector(self.index) {
            let dims = part.origins.get_mut(key.source()).ok_or_else(missing)?;
            let dimension = key.components().len();
            let column = dims.get_mut(&dimension).ok_or_else(missing)?;
            let i = column.slots.remove(&entry.row).ok_or_else(missing)?;
            // Physical slots can move because only the stored input position
            // and identity participate in the tie-break.
            column.rows.swap_remove(i);
            let last = column.rows.len() * dimension;
            if let Some((_, moved, _)) = column.rows.get(i) {
                column.components.copy_within(last.., i * dimension);
                *column.slots.get_mut(moved).ok_or_else(missing)? = i;
            }
            column.components.truncate(last);
            if column.rows.is_empty() {
                dims.remove(&dimension);
            }
            if dims.is_empty() {
                part.origins.remove(key.source());
            }
        }
        *count -= 1;
        if *count == 0 {
            group.presence.remove(&pair);
        }
        part.count -= 1;
        if part.count == 0 {
            group.parts.remove(&entry.contribution);
        }
        if group.parts.is_empty() {
            self.groups.remove(&entry.equality);
        }
        Ok(())
    }
}
