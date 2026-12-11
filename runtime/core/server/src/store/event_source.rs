//! Restricts a handler's reads to its installed workload and partition.

use commonfabric_core_engine::{RowSource, iteration_row_bytes};
use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity};
use rusqlite::Transaction;
use serde_json::{Map, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

pub(super) struct EventSource<'a> {
    pub tx: &'a Transaction<'a>,
    pub mint: &'a SpaceIdentity,
    pub ingress: u64,
    pub program: &'a super::Program,
    pub image: &'a std::cell::RefCell<super::image::PartitionImage>,
    pub workload: &'a str,
    pub scope: &'a str,
    pub write_trace: Option<(&'a str, &'a RefCell<BTreeSet<String>>)>,
    pub admitted_room: Option<(&'a str, &'a str, &'a str)>,
    pub layouts: &'a BTreeMap<String, super::collection_layout::Layout>,
}

impl EventSource<'_> {
    fn natural_key_range(
        &self,
        relation: &str,
        field: &str,
    ) -> Result<Option<super::windows::RangeRead>, String> {
        if self
            .admitted_room
            .is_some_and(|(bound, _, _)| bound == relation)
        {
            return Ok(None);
        }
        super::query_binding::natural_key_range(
            self.tx,
            self.workload,
            self.program,
            relation,
            field,
        )
        .map_err(|error| error.message.to_owned())
    }
}

impl RowSource for EventSource<'_> {
    fn trace_write(&self, relation: &str, key: &str) {
        if let Some((watched, trace)) = self.write_trace
            && relation == watched
        {
            trace.borrow_mut().insert(key.to_owned());
        }
    }

    fn mint_created(&self, site: &str, ordinal: u64) -> Result<Option<String>, String> {
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let start = index * 2;
            *byte = site
                .get(start..start + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or("Invalid allocation site")?;
        }
        Ok(Some(
            self.mint
                .mint(&Cause::Created {
                    ingress: self.ingress,
                    site: SiteId(bytes),
                    ordinal,
                })
                .to_string(),
        ))
    }

    fn latest_append_positions(
        &self,
        relation: &str,
        limit: usize,
    ) -> Result<Option<Vec<(String, i64)>>, String> {
        super::append_order::latest(self.tx, self.workload, self.scope, relation, limit)
            .map_err(|error| error.message.to_owned())
    }

    fn count_equal(
        &self,
        relation: &str,
        field: &str,
        value: &Value,
    ) -> Result<Option<usize>, String> {
        let Some(range) = self.natural_key_range(relation, field)? else {
            return Ok(None);
        };
        range
            .count_public(self.tx, self.scope, value)
            .map_err(|error| error.message.to_owned())
    }

    fn first_equal_rows(
        &self,
        relation: &str,
        field: &str,
        value: &Value,
        limit: usize,
    ) -> Result<Option<BTreeMap<String, Map<String, Value>>>, String> {
        let Some(range) = self.natural_key_range(relation, field)? else {
            return Ok(None);
        };
        range
            .first_public(self.tx, self.scope, value, limit)
            .map_err(|error| error.message.to_owned())
    }

    fn max_integer(&self, relation: &str, field: &str) -> Result<Option<i64>, String> {
        super::collection_layout::max_integer(
            self.tx,
            self.workload,
            self.scope,
            relation,
            field,
            self.layouts,
        )
        .map_err(|error| error.to_string())
    }

    fn seek(&self, relation: &str, key: &str) -> Result<Option<Map<String, Value>>, String> {
        if let Some((bound, target, title)) = self.admitted_room
            && relation == bound
            && key == target
        {
            return Ok(Some(Map::from_iter([(
                "title".into(),
                Value::String(title.to_owned()),
            )])));
        }
        if let Some(image) = self.image.borrow_mut().get(relation) {
            return Ok(image.slot(key).map(|slot| image.row(slot)));
        }
        super::row_storage::seek(self.tx, self.workload, self.scope, relation, key)
            .map_err(|error| error.message.to_owned())
    }

    fn scan_for_iteration(
        &self,
        relation: &str,
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<Option<BTreeMap<String, Map<String, Value>>>, String> {
        let mut rows = BTreeMap::new();
        let mut bytes = 0_usize;
        let mut keep = |key: &str, row| {
            bytes = bytes.saturating_add(iteration_row_bytes(key, &row));
            if bytes > max_bytes {
                return false;
            }
            rows.insert(key.to_owned(), row);
            true
        };
        if let Some(image) = self.image.borrow_mut().get(relation) {
            for (index, (key, slot)) in image.keys().enumerate() {
                if index == max_rows || !keep(key, image.row(*slot)) {
                    return Ok(None);
                }
            }
        } else {
            let mut visited = 0;
            let complete = super::row_storage::visit(
                self.tx,
                self.workload,
                self.scope,
                Some(relation),
                |_, key, stored| {
                    if visited == max_rows {
                        return Ok(false);
                    }
                    visited += 1;
                    Ok(keep(key, stored.decode()?))
                },
            )
            .map_err(|error| error.message.to_owned())?;
            if !complete {
                return Ok(None);
            }
        }
        Ok(Some(rows))
    }

    fn scan(&self, relation: &str) -> Result<BTreeMap<String, Map<String, Value>>, String> {
        if let Some(image) = self.image.borrow_mut().get(relation) {
            return Ok(image
                .keys()
                .map(|(key, slot)| (key.clone(), image.row(*slot)))
                .collect());
        }
        let mut rows = BTreeMap::new();
        let mut image = commonfabric_core_store::image::Relation::default();
        super::row_storage::visit(
            self.tx,
            self.workload,
            self.scope,
            Some(relation),
            |_, key, stored| {
                let value = stored.decode()?;
                image.write(key, Some(&value));
                rows.insert(key.into(), value);
                Ok(true)
            },
        )
        .map_err(|error| error.message.to_owned())?;
        self.image.borrow_mut().load(relation, image);
        Ok(rows)
    }
}
