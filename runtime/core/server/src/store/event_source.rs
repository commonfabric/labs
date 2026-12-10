//! Restricts a handler's reads to its installed workload and partition.

use commonfabric_core_engine::RowSource;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) struct EventSource<'a> {
    pub tx: &'a Transaction<'a>,
    pub image: &'a std::cell::RefCell<super::image::PartitionImage>,
    pub workload: &'a str,
    pub scope: &'a str,
    pub layouts: &'a BTreeMap<String, super::collection_layout::Layout>,
}

impl RowSource for EventSource<'_> {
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
        if let Some(image) = self.image.borrow_mut().get(relation) {
            return Ok(image.slot(key).map(|slot| image.row(slot)));
        }
        let mut stmt = self
            .tx
            .prepare_cached(
                "SELECT body FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?",
            )
            .map_err(|e| e.to_string())?;
        let result: Option<String> = stmt
            .query_row(params![self.workload, self.scope, relation, key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?;
        result
            .map(|body| serde_json::from_str(&body).map_err(|e| e.to_string()))
            .transpose()
    }

    fn scan(&self, relation: &str) -> Result<BTreeMap<String, Map<String, Value>>, String> {
        if let Some(image) = self.image.borrow_mut().get(relation) {
            return Ok(image
                .keys()
                .map(|(key, slot)| (key.clone(), image.row(*slot)))
                .collect());
        }
        let mut stmt = self
            .tx
            .prepare_cached(
                "SELECT row_key,body FROM rows
             WHERE workload=? AND scope=? AND relation=? ORDER BY row_key",
            )
            .map_err(|e| e.to_string())?;
        let mut cursor = stmt
            .query(params![self.workload, self.scope, relation])
            .map_err(|e| e.to_string())?;
        let mut rows = BTreeMap::new();
        let mut image = commonfabric_core_store::image::Relation::default();
        while let Some(row) = cursor.next().map_err(|e| e.to_string())? {
            let key: String = row.get(0).map_err(|e| e.to_string())?;
            let body: String = row.get(1).map_err(|e| e.to_string())?;
            let value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            image.write(&key, Some(&value));
            rows.insert(key, value);
        }
        self.image.borrow_mut().load(relation, image);
        Ok(rows)
    }
}
