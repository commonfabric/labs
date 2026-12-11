//! A page through declared child collections of one checked public item.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Failure, Result};

use super::{Program, topics_activity};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan {
    sources: Vec<Source>,
    page_size: i64,
}

#[derive(Deserialize)]
struct Source {
    projection: String,
    collection: String,
    key: String,
    fields: BTreeMap<String, (String, String)>,
}

#[derive(Clone, Copy)]
pub(super) struct Slice {
    pub(super) offset: i64,
    pub(super) limit: i64,
}

pub(super) struct ArchiveSlice {
    pub(super) collection: String,
    pub(super) selected: BTreeSet<String>,
    pub(super) range: Slice,
}

pub(super) struct Page {
    pub(super) archives: Vec<ArchiveSlice>,
    pub(super) discussion: Option<Slice>,
    pub(super) edited: Option<Slice>,
    pub(super) metadata: Value,
}

enum ChildSource {
    Archive,
    Edited,
    RetainedDiscussion,
}

impl Plan {
    pub(super) fn for_program(program: &Program) -> Result<Option<Self>> {
        crate::template::item_children_spec(&program.display["template"])
            .map(|spec| serde_json::from_value(spec.clone()).map_err(Failure::internal))
            .transpose()
    }

    pub(super) fn page(
        self,
        db: &Connection,
        workload: &str,
        key: &str,
        program: &Program,
        requested: u32,
    ) -> Result<Page> {
        let mut counts = Vec::with_capacity(self.sources.len());
        for source in &self.sources {
            let count = if let Some(archive) = &program.item_archive
                && archive.outputs(&source.projection)
            {
                (
                    archive.child_count(db, workload, key, &source.collection)?,
                    ChildSource::Archive,
                )
            } else if let Some(window) = &program.public_edited_window
                && window.supplies(&source.projection, &source.collection)
            {
                (window.count(db, workload, key)?, ChildSource::Edited)
            } else if program.topics_item_discussion
                && source.projection == "discussion"
                && source.collection == "comments"
            {
                (
                    topics_activity::comment_count(db, key)?,
                    ChildSource::RetainedDiscussion,
                )
            } else {
                return Err(Failure::new(404, "Unknown item collection"));
            };
            if count.0 < 0 {
                return Err(Failure::internal("Invalid item collection count"));
            }
            counts.push(count);
        }
        let total = counts.iter().try_fold(0_i64, |sum, (count, _)| {
            sum.checked_add(*count)
                .ok_or_else(|| Failure::internal("Item collection count overflow"))
        })?;
        let index = i64::from(requested).min(total.saturating_sub(1).max(0) / self.page_size);
        let mut page = Page {
            archives: Vec::new(),
            discussion: None,
            edited: None,
            metadata: json!({"index":index,"pageSize":self.page_size,"total":total}),
        };
        let mut skip = index * self.page_size;
        let mut remaining = self.page_size;
        for (source, (count, kind)) in self.sources.into_iter().zip(counts) {
            let offset = skip.min(count);
            let limit = remaining.min(count - offset);
            let slice = Slice { offset, limit };
            match kind {
                ChildSource::RetainedDiscussion => page.discussion = Some(slice),
                ChildSource::Edited => page.edited = Some(slice),
                ChildSource::Archive => {
                    let selected = source
                        .fields
                        .into_values()
                        .map(|(field, _)| field)
                        .chain(std::iter::once(source.key))
                        .collect();
                    page.archives.push(ArchiveSlice {
                        collection: source.collection,
                        selected,
                        range: slice,
                    });
                }
            }
            skip -= offset;
            remaining -= limit;
        }
        Ok(page)
    }
}
