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

    /// Counts a verified public equality range in the transaction's durable base.
    /// None requests the ordinary row evaluation path.
    #[cfg(not(target_arch = "wasm32"))]
    fn count_equal(
        &self,
        _relation: &str,
        _field: &str,
        _value: &serde_json::Value,
    ) -> std::result::Result<Option<usize>, String> {
        Ok(None)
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn count_public_equality(
        &self,
        relation: &str,
        field: &str,
        value: &serde_json::Value,
    ) -> Result<Option<usize>> {
        let Some((source, touched)) = self.base else {
            return Ok(None);
        };
        let Some(base) = source
            .count_equal(relation, field, value)
            .map_err(|error| failure("store_read_failed", error))?
        else {
            return Ok(None);
        };
        let mut removed = 0;
        let mut added = 0;
        for (table, key) in touched.keys() {
            if table != relation {
                continue;
            }
            if let Some(old) = source
                .seek(relation, key)
                .map_err(|error| failure("store_read_failed", error))?
            {
                self.plan.check_stored_row(relation, key, &old)?;
                removed += usize::from(old.get(field) == Some(value));
            }
            if let Some(staged) = self.snapshot.get(relation).and_then(|rows| rows.get(key)) {
                added += usize::from(staged.get(field) == Some(value));
            }
        }
        let result = base
            .checked_sub(removed)
            .and_then(|count| count.checked_add(added))
            .ok_or_else(|| failure("store_read_failed", "Inconsistent indexed row count"))?;
        Ok(Some(result))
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

    #[cfg(not(target_arch = "wasm32"))]
    struct IndexedRows {
        source: Rows,
        counts: Cell<u32>,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl RowSource for IndexedRows {
        fn seek(&self, relation: &str, key: &str) -> std::result::Result<Option<Row>, String> {
            self.source.seek(relation, key)
        }

        fn scan(&self, relation: &str) -> std::result::Result<BTreeMap<String, Row>, String> {
            self.source.scan(relation)
        }

        fn count_equal(
            &self,
            relation: &str,
            field: &str,
            value: &serde_json::Value,
        ) -> std::result::Result<Option<usize>, String> {
            assert_eq!(relation, "items");
            assert_eq!(field, "count");
            self.counts.set(self.counts.get() + 1);
            Ok(Some(
                self.source
                    .1
                    .values()
                    .filter(|row| row.get(field) == Some(value))
                    .count(),
            ))
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn indexed_count_overlays_exact_staged_changes_and_private_counts_still_filter() {
        let check = |value: i32, count: i32| {
            json!({
                "op":"require","test":{"$":"eq","right":count,"left":{
                    "$":"count","rows":{"$":"rows","table":"items","where":{"count":value}}
                }}
            })
        };
        let mut plan = json!({
            "tables":{"items":{"fields":{"count":"integer"},"write":"writer"}},
            "events":{"edit":[
                check(1,1), check(9,0),
                {"op":"put","table":"items","key":"a","fields":{"count":9}},
                check(1,0), check(9,1),
                {"op":"put","table":"items","key":"b","fields":{"count":9}},
                check(9,2),
                {"op":"delete","table":"items","key":"a"},
                check(9,1),
                {"op":"put","table":"items","key":"a","fields":{"count":9}},
                check(9,2)
            ]},
            "view": {}
        });
        let source = IndexedRows {
            source: Rows(
                Cell::new(0),
                serde_json::from_value(json!({"a":{"count":1},"b":{"count":2}})).unwrap(),
            ),
            counts: Cell::new(0),
        };
        let compare = |plan: serde_json::Value| {
            let plan = CompiledPlan::compile(plan).unwrap();
            let pure = plan.evaluate(json!({"op":"event","event":"edit","id":"event","actor":{"id":"a","role":"writer"},"snapshot":{"items":source.source.1}}));
            let native = plan.event_on(
                &source,
                "a",
                "writer",
                "edit",
                &Row::new(),
                crate::EventStamp {
                    allocation: "event",
                    time: None,
                },
            );
            assert_eq!(native["ok"], true, "{native}");
            assert_eq!(native["patches"], pure["patches"]);
        };
        compare(plan.clone());
        assert_eq!(source.counts.get(), 7);
        assert_eq!(source.source.0.get(), 0);

        plan["tables"]["items"]["read"] = json!("self");
        plan["tables"]["items"]["write"] = json!("self");
        plan["events"]["edit"] = json!([check(1, 1), check(2, 0)]);
        compare(plan);
        assert_eq!(source.counts.get(), 7);
        assert_eq!(source.source.0.get(), 2);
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
