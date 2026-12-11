//! Restricts a handler's reads to its installed workload and partition.

use commonfabric_core_engine::RowSource;
use rusqlite::Transaction;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) struct EventSource<'a> {
    pub tx: &'a Transaction<'a>,
    pub image: &'a std::cell::RefCell<super::image::PartitionImage>,
    pub workload: &'a str,
    pub scope: &'a str,
    pub admitted_room: Option<(&'a str, &'a str, &'a str)>,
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
