//! Ordered window images for typed native consumers.

use crate::{Delivery, Edit, Json as J, Result, json, parse_lenient};
use std::collections::BTreeMap;

pub(crate) fn row_cursor(address: Option<&str>) -> Result<J> {
    let Some(address) = address else {
        return Ok(J::Null);
    };
    let row = parse_lenient(address, None)?;
    let Some(crate::Entity::Row(id)) = row.entity() else {
        return Err("Invalid row address".into());
    };
    Ok(J::String(hex::encode(id)))
}

/// One exported window. Delta edits are applied before publishing the
/// corresponding rows. A label omitted by a delta retains its previous value.
#[derive(Default)]
pub struct OutputWindow {
    order: Vec<String>,
    rows: BTreeMap<String, J>,
    existence: Option<J>,
    generation: Option<u64>,
    slot: Option<u32>,
    baseline: bool,
    stream: Option<std::sync::Arc<()>>,
}

// The retained bytes must contain only rows and labels checked by the
// final image's retention policy. A delta or an overwritten edit cannot
// stand in for that image, even when the resulting rows are all public.
#[cfg(feature = "replica")]
pub(crate) fn complete_projection(packet: &Delivery) -> bool {
    use std::collections::BTreeSet;
    let mut placed = BTreeSet::new();
    let mut updated = BTreeSet::new();
    let mut existence = false;
    packet.json["status"] == "first"
        && packet.changes.values().flatten().all(|edit| match edit {
            Edit::Existence(_) => !std::mem::replace(&mut existence, true),
            Edit::Place { id, .. } => placed.insert(id),
            Edit::Update {
                id,
                label: Some(_),
                support: None,
                fields,
                ..
            } => fields.values().all(Option::is_some) && updated.insert(id),
            _ => false,
        })
        && existence
        && placed == updated
}

impl OutputWindow {
    /// Consumes one verified delivery and returns the complete labeled image
    /// with that delivery's ordered edits. Only exported holds are retained.
    pub async fn next(&mut self, follow: &mut crate::FollowHandle) -> Result<J> {
        Ok(self.consume(follow, |_| ()).await?.0)
    }

    /// Returns the complete window and its original live delivery. The latter
    /// carries the render receipt and never enters the retained image.
    pub async fn next_labeled(&mut self, follow: &mut crate::FollowHandle) -> Result<(J, J)> {
        self.consume(follow, J::clone).await
    }

    async fn consume<T>(
        &mut self,
        follow: &mut crate::FollowHandle,
        receipt: impl FnOnce(&J) -> T,
    ) -> Result<(J, T)> {
        #[cfg(feature = "replica")]
        let mut projection = None;
        let result = follow.labeled().await.and_then(|packet| {
            #[cfg(feature = "replica")]
            if follow.hold.as_ref().is_some_and(|hold| hold.named) && complete_projection(&packet) {
                projection = Some(packet.json["projection"].clone());
            }
            if packet.json["status"] != "first"
                && self
                    .stream
                    .as_ref()
                    .is_none_or(|id| !std::sync::Arc::ptr_eq(id, &follow.stream))
            {
                return Err("Window belongs to another subscription".into());
            }
            let live = receipt(&packet.json);
            let mut snapshot = self.apply(packet)?;
            self.stream = Some(follow.stream.clone());
            snapshot["instanceExistence"] = json!(&follow.instance_existence);
            Ok((snapshot, live))
        });
        #[cfg(feature = "replica")]
        if let Some(hold) = &follow.hold {
            match &result {
                Ok((snapshot, _)) => {
                    if let Some(bytes) = projection {
                        let mut retained = snapshot.clone();
                        retained["projection"] = bytes;
                        hold.record_owned(retained);
                    } else {
                        hold.record(snapshot);
                    }
                }
                Err(error) if crate::Replica::transient_read(error.as_ref()) => {}
                Err(_) => hold.remove(),
            }
        }
        result
    }

    pub(crate) fn apply(&mut self, packet: Delivery) -> Result<J> {
        let mut value = packet.json;
        let generation = value["generation"].as_u64();
        let first = value["status"] == "first";
        if first {
            *self = Self {
                generation,
                baseline: true,
                ..Self::default()
            };
        } else if !self.baseline || value["status"] != "delta" || generation != self.generation {
            return Err("Window requires a baseline".into());
        }
        if packet.changes.len() > 1 {
            return Err("Expected one exported window".into());
        }
        if let Some((_, slot)) = packet.changes.keys().next() {
            if self.slot.is_some_and(|old| old != *slot) {
                return Err("Window changed slot".into());
            }
            self.slot = Some(*slot);
        }
        let mut edits = value["edits"]
            .as_array_mut()
            .ok_or("Missing edits")?
            .iter_mut();
        for change in packet.changes.values().flatten() {
            if let Edit::Existence(label) = change {
                self.existence = Some(serde_json::to_value(label)?);
                continue;
            }
            let edit = edits.next().ok_or("Missing edit")?;
            let id = edit["address"].as_str().ok_or("Missing row")?.to_owned();
            match change {
                Edit::Existence(_) => unreachable!(),
                Edit::Remove(_) => {
                    self.rows.remove(&id);
                    self.order.retain(|old| old != &id);
                }
                Edit::Place { at, .. } => {
                    self.order.retain(|old| old != &id);
                    if *at as usize > self.order.len() {
                        return Err("Bad placement".into());
                    }
                    self.order.insert(*at as usize, id);
                }
                Edit::Update {
                    support,
                    label,
                    fields,
                    ..
                } => {
                    if support.is_some() {
                        return Err("Unexpected support row".into());
                    }
                    let row = self.rows.entry(id.clone()).or_insert_with(|| {
                        json!({
                            "address":id, "fields":{}, "labels":{}, "references":{}, "metadata":{}
                        })
                    });
                    if let Some(label) = label {
                        row["existence"] = serde_json::to_value(label)?;
                        edit["existence"] = row["existence"].clone();
                    }
                    for (key, field) in fields {
                        let k = key.to_string();
                        if let Some(field) = field {
                            row["fields"][&k] = edit["fields"][&k].clone();
                            let meta =
                                json!({"wrapped":field.wrapped, "present":field.value.is_some()});
                            row["metadata"][&k] = meta.clone();
                            edit["metadata"][&k] = meta;
                            let labels = serde_json::to_value(&field.labels)?;
                            row["labels"][&k] = labels.clone();
                            edit["labels"][&k] = labels;
                            let refs: BTreeMap<_, _> = field
                                .references
                                .iter()
                                .map(|(r, rel)| (hex::encode(r), rel.0))
                                .collect();
                            row["references"][&k] = json!(refs);
                            edit["references"][&k] = json!(refs);
                        } else {
                            for group in ["fields", "labels", "references", "metadata"] {
                                row[group].as_object_mut().ok_or("Invalid row")?.remove(&k);
                            }
                        }
                    }
                }
            }
        }
        if edits.next().is_some() {
            return Err("Unexpected edit".into());
        }
        let cursor = row_cursor(self.order.last().map(String::as_str))?;
        let rows = self
            .order
            .iter()
            .map(|id| self.rows.get(id).ok_or("Missing row"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(
            json!({"status":"current", "first":first, "position":value["position"],
            "address":value["address"],"view":value["view"],"slot":self.slot,"plan":value["plan"],
            "after":cursor, "hasMore":value["has_more"],
            "userPosition":value["user_position"],"generation":generation,
            "existence":self.existence, "rows":rows, "edits":value["edits"]}),
        )
    }
}
