//! Reads a durable event base on demand, with this event's staged writes over it.

use std::{borrow::Cow, collections::BTreeMap};

use super::{CompiledPlan, Context, Result, Row, failure, refused, table};

pub(super) const ITERATION_ROWS: usize = 1_024;
pub(super) const ITERATION_BYTES: usize = 8 * 1024 * 1024;

/// Counts retained bytes in a scalar row using its logical fields, regardless of storage layout.
pub fn iteration_row_bytes(key: &str, row: &Row) -> usize {
    row.iter().fold(key.len(), |total, (field, value)| {
        total
            .saturating_add(field.len())
            .saturating_add(value.as_str().map_or(8, str::len))
    })
}

/// The host binds this reader to one transaction and one authorized instance.
/// The evaluator still checks the row schema and enforces each row policy.
pub trait RowSource {
    fn seek(&self, relation: &str, key: &str) -> std::result::Result<Option<Row>, String>;
    fn scan(&self, relation: &str) -> std::result::Result<BTreeMap<String, Row>, String>;

    /// Reads a complete public relation, or returns None as soon as it reaches either bound.
    fn scan_for_iteration(
        &self,
        _relation: &str,
        _max_rows: usize,
        _max_bytes: usize,
    ) -> std::result::Result<Option<BTreeMap<String, Row>>, String> {
        Err("Bounded relation iteration is unavailable".into())
    }

    /// Returns a trusted indexed maximum for a public collection, or requests a scan.
    /// An indexed empty collection returns zero, matching the scalar aggregate.
    fn max_integer(
        &self,
        _relation: &str,
        _field: &str,
    ) -> std::result::Result<Option<i64>, String> {
        Ok(None)
    }
}

impl Context<'_> {
    pub(super) fn row(&self, name: &str, key: &str) -> Result<Option<Cow<'_, Row>>> {
        let staged = self.snapshot.get(name).and_then(|rows| rows.get(key));
        let Some((source, touched)) = self.base else {
            return Ok(staged.map(Cow::Borrowed));
        };
        if staged.is_some() || touched.contains_key(&(name.into(), key.into())) {
            return Ok(staged.map(Cow::Borrowed));
        }
        let result = source
            .seek(name, key)
            .map_err(|e| failure("store_read_failed", e))?;
        if let Some(row) = &result {
            self.plan.check_stored_row(name, key, row)?;
        }
        Ok(result.map(Cow::Owned))
    }

    pub(super) fn iteration_rows(&self, name: &str) -> Result<BTreeMap<String, Row>> {
        let oversized = || refused("Relation exceeds the handler iteration budget");
        let rows = if let Some((source, _)) = self.base {
            let rows = source
                .scan_for_iteration(name, ITERATION_ROWS, ITERATION_BYTES)
                .map_err(|error| failure("store_read_failed", error))?
                .ok_or_else(oversized)?;
            for (key, row) in &rows {
                self.plan.check_stored_row(name, key, row)?;
            }
            Cow::Owned(rows)
        } else if let Some(rows) = self.snapshot.get(name) {
            Cow::Borrowed(rows)
        } else {
            return Ok(BTreeMap::new());
        };
        if rows.len() > ITERATION_ROWS
            || rows.iter().fold(0_usize, |bytes, (key, row)| {
                bytes.saturating_add(iteration_row_bytes(key, row))
            }) > ITERATION_BYTES
        {
            return Err(oversized());
        }
        Ok(rows.into_owned())
    }

    pub(super) fn relation(&self, name: &str) -> Result<Option<Cow<'_, BTreeMap<String, Row>>>> {
        let Some((source, touched)) = self.base else {
            return Ok(self.snapshot.get(name).map(Cow::Borrowed));
        };
        let mut rows = source
            .scan(name)
            .map_err(|e| failure("store_read_failed", e))?;
        for (key, row) in &rows {
            self.plan.check_stored_row(name, key, row)?;
        }
        for (relation, key) in touched.keys() {
            if relation == name {
                match self.snapshot.get(name).and_then(|staged| staged.get(key)) {
                    Some(row) => {
                        rows.insert(key.clone(), row.clone());
                    }
                    None => {
                        rows.remove(key);
                    }
                }
            }
        }
        Ok(Some(Cow::Owned(rows)))
    }
}

impl CompiledPlan {
    fn check_stored_row(&self, name: &str, key: &str, row: &Row) -> Result<()> {
        if !table(&self.tables, name)?.validate_row(key, row) {
            return Err(failure(
                "invalid_snapshot",
                format!("Row does not match schema for `{name}`"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    struct Rows(Cell<u32>, BTreeMap<String, Row>);

    impl RowSource for Rows {
        fn seek(&self, table: &str, key: &str) -> std::result::Result<Option<Row>, String> {
            assert_eq!(table, "items");
            Ok(self.1.get(key).cloned())
        }
        fn scan(&self, table: &str) -> std::result::Result<BTreeMap<String, Row>, String> {
            assert_eq!(table, "items");
            self.0.set(self.0.get() + 1);
            Ok(self.1.clone())
        }
    }

    #[test]
    fn scans_and_seeks_observe_staged_deletes_reinserts_and_net_changes() {
        let get = json!({"$":"get","table":"items","key":"b","field":"count"});
        let count = json!({"$":"count","rows":{"$":"rows","table":"items"}});
        let check = |left: serde_json::Value, right: serde_json::Value| json!({"op":"require","test":{"$":"eq","left":left,"right":right}});
        let steps = json!([
            {"op":"delete","table":"items","key":"a"},
            check(count.clone(),json!(1)),
            check(json!({"$":"exists","table":"items","key":"a"}),json!(false)),
            {"op":"put","table":"items","key":"b","fields":{"count":9}},
            check(get,json!(9)),
            {"op":"put","table":"items","key":"c","fields":{"count":5}},
            {"op":"put","table":"items","key":"a","fields":{"count":1}},
            check(count,json!(3))
        ]);
        let plan = CompiledPlan::compile(
            json!({"tables":{"items":{"fields":{"count":"integer"},"write":"writer"}},
            "events":{"edit":steps},"view":{"$":"rows","table":"items"}}),
        )
        .unwrap();
        let source = Rows(
            Cell::new(0),
            serde_json::from_value(json!({"a":{"count":1},"b":{"count":2}})).unwrap(),
        );
        let reference = plan.evaluate(json!({"op":"event","event":"edit","id":"event","actor":{"id":"one","role":"writer"},"snapshot":{"items":source.1}}));
        let actual = plan.event_on(
            &source,
            "one",
            "writer",
            "edit",
            &Row::new(),
            crate::EventStamp {
                allocation: "event",
                time: None,
            },
        );
        assert_eq!(actual["ok"], true, "{actual}");
        assert_eq!(actual["patches"], reference["patches"]);
        assert_eq!(actual["patches"].as_array().unwrap().len(), 2);
        assert_eq!(source.0.get(), 2);
    }
}
