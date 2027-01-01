//! Handler equality seeks share observation and fuel accounting across stores.

use super::{Datum, Failure, Machine, Slot, Step, Value};
use crate::runtime::{KeyRange, Reference, keyed};
use commonfabric_core_ir::plan::*;

impl Machine<'_, '_, '_> {
    pub(super) fn seek_rows(
        &mut self,
        relation: RelationId,
        index: SearchIndexId,
        values: Vec<Datum>,
        first: bool,
    ) -> Step<Slot> {
        self.charge(1)?;
        let IndexDef::Ordered { keys } = &self.plan.relations[&relation].indexes[&index] else {
            return Err(Failure::invalid_plan());
        };
        let fields = keys
            .iter()
            .filter_map(|k| match k.column {
                OrderColumn::Field { field } => Some(field),
                _ => None,
            })
            .collect();
        let range = KeyRange {
            relation,
            index,
            fields,
            values,
        };
        let key = keyed::scalar(range.values.iter().map(|v| &v.value))
            .ok_or_else(Failure::invalid_value)?;
        let membership = self.relation_existence(relation)?;
        self.use_read_label(&membership)?;
        for v in &range.values {
            // A value beside `null` is a union, which holds the value with a
            // label of its own (LABEL-117).
            let label = v.joined_label(self.labels)?;
            self.use_read_label(&label)?;
        }
        let extra = self.overlay.seeks.advance(
            &range,
            &key,
            self.snapshot,
            &self.overlay.staged,
            &self.overlay.rows,
            &self.overlay.fetched,
        );
        let limit = extra.saturating_add(if first { 1 } else { super::MAX_ELEMENTS + 1 });
        let fetched = self
            .environment
            .seek
            .map(|seek| seek(&range, limit, self.labels))
            .transpose()
            .map_err(|_| Failure::read_refused())?
            .flatten();
        let (found, labels) = if let Some(result) = fetched {
            let mut found = vec![];
            for (k, row, position) in result.rows {
                if k.relation != relation
                    || (self.plan.relations[&relation].scope != Scope::PerSpace
                        && result.partitions.get(&k).map(Vec::as_slice)
                            != Some(self.environment.session.partition()))
                {
                    return Err(Failure::read_refused());
                }
                found.push((position.is_none(), position.unwrap_or(0), k.clone()));
                if let Some(p) = position {
                    self.overlay.fetched_order.insert(k.clone(), p);
                }
                self.overlay.fetched.insert(k, row);
            }
            (found, result.labels)
        } else {
            let partition = (self.plan.relations[&relation].scope != Scope::PerSpace)
                .then(|| self.environment.session.partition());
            #[cfg(not(target_arch = "wasm32"))]
            let mut shared = self.snapshot.rows.keyed.borrow_mut();
            let indexes = &mut self.overlay.local_indexes;
            #[cfg(not(target_arch = "wasm32"))]
            let indexes = if partition.is_some() {
                indexes
            } else {
                &mut *shared
            };
            indexes.lookup(self.snapshot, &range, &key, limit, partition)
        };
        let (mut rows, staged, has_staged_rows) =
            self.overlay
                .seeks
                .merge(&range, &key, self.snapshot, &self.overlay, found);
        if !labels.is_empty() || has_staged_rows {
            for field in &range.fields {
                let column = FieldUse {
                    relation,
                    field: *field,
                };
                if self.plan.interface.field_scopes.contains_key(&column)
                    && !self.snapshot.scoped_fields.contains(&column)
                {
                    return Err(Failure::policy_unavailable());
                }
                let label = self
                    .snapshot
                    .field_labels
                    .get(&(relation, *field))
                    .ok_or_else(Failure::policy_unavailable)?;
                self.use_read_label(label)?;
            }
        }
        let mut contributors = labels.iter().chain(&staged);
        if let Some(first) = contributors.next() {
            let joined = contributors.try_fold(first.clone(), |acc, label| {
                self.labels.join_ids(&acc, label)
            })?;
            self.use_read_label(&joined)?;
        }
        if range.values.iter().any(|v| v.value.is_nan()) {
            rows.clear();
        }
        if first {
            rows.truncate(1);
        }
        if rows.len() > super::MAX_ELEMENTS {
            return Err(Failure::elements());
        }
        self.charge(rows.len() as u64)?;
        self.allocate(rows.len() * 128)?;
        self.overlay.reads.ranges.push(range);
        let label = self.operation_label()?;
        let mut items = rows
            .into_iter()
            .map(|key| Value::Reference(Reference::Row(key)));
        if first {
            self.result(items.next().unwrap_or(Value::Undefined), false)
        } else {
            self.result(
                Value::Array(items.map(|v| Datum::new(v, label.clone())).collect()),
                true,
            )
        }
    }
}
