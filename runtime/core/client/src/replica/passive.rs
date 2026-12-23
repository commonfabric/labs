//! Store one complete, labeled UI output alongside its verified plain-text
//! layout. This hold has no event bindings, receipt or session identifiers.

use super::*;
use crate::{Entity, at, json};
use commonfabric_core_abi::{PassiveView, TextPart};

fn export(address: &Address) -> Option<Address> {
    let Entity::Row(id) = address.entity()? else {
        return None;
    };
    let ui = at(address, Entity::Row(*id), vec!["[UI]".into()]).ok()?;
    (address.tokens().is_empty() || &ui == address).then_some(ui)
}

fn key(ui: &Address) -> Id {
    sha256(format!("passive-ui-v1/{ui}").as_bytes())
}

fn public(value: &Json) -> bool {
    serde_json::from_value::<Label>(value.clone())
        .is_ok_and(|label| label.confidentiality.is_empty())
}

// Each part is either static template text or an index into the one
// confirmed row. No text from the live DOM or predicted state enters it.
fn text(page: &Json) -> Option<String> {
    let [row] = page["rows"].as_array()?.as_slice() else {
        return None;
    };
    if page["slot"] != 0
        || page["hasMore"] != false
        || !page["generation"].is_u64()
        || !public(&page["instanceExistence"])
        || !public(&page["existence"])
        || !public(&row["existence"])
    {
        return None;
    }
    let fields = row["fields"].as_object()?;
    for (id, value) in fields {
        let [label] = row["labels"][id].as_array()?.as_slice() else {
            return None;
        };
        if !public(label)
            || !value.is_string()
            || !row["references"][id].as_object()?.is_empty()
            || row["metadata"][id]["wrapped"] != false
            || row["metadata"][id]["present"] != true
        {
            return None;
        }
    }
    let mut used = std::collections::BTreeSet::new();
    let mut output = String::new();
    for part in page["layout"].as_array()? {
        let value = if let Some(literal) = part.as_str() {
            literal
        } else {
            let id = part.as_u64()?.to_string();
            let field = fields.get(&id)?.as_str()?;
            used.insert(id);
            field
        };
        if output.len().saturating_add(value.len()) > 65536 {
            return None;
        }
        output.push_str(value);
    }
    (used.len() == fields.len() && !output.trim().is_empty()).then_some(output)
}

pub(super) struct Layout {
    ui: String,
    plan: String,
    view: u32,
    parts: Json,
}

impl Layout {
    pub(super) fn matches(&self, target: &crate::read::Target) -> bool {
        target.address.to_string() == self.ui
            && target.export.id == self.view
            && hex::encode(target.description.plan_hash.0) == self.plan
    }

    pub(super) fn accept(&self, snapshot: &mut Json) -> bool {
        if snapshot["plan"] != self.plan
            || snapshot["view"] != self.view
            || snapshot["address"] != self.ui
        {
            return false;
        }
        snapshot["layout"] = self.parts.clone();
        text(snapshot).is_some()
    }
}

impl Hold {
    pub(super) fn passive_error(&self, error: &(dyn std::error::Error + 'static)) {
        if !Replica::transient_read(error) {
            self.remove();
        }
    }

    #[cfg(test)]
    pub(super) fn record_passive(&self, ui: &Address, snapshot: Json) {
        let mut hold = self.clone();
        hold.id = key(ui);
        let layout = Layout {
            ui: ui.to_string(),
            plan: "verified".into(),
            view: 3,
            parts: snapshot["layout"].clone(),
        };
        let mut snapshot = snapshot;
        if layout.accept(&mut snapshot) {
            hold.record_owned(snapshot);
        } else {
            // A denied frame can also be the first observation of a newer
            // generation. Retire prior writers even though we save no row.
            let version = withdrawal(hold.space, &snapshot);
            hold.replica.queue(Work::Remove(hold.id, version));
        }
    }
}

impl Replica {
    /// Returns only inert text and its absolute lifetime to a native host.
    pub fn passive_text(&self, address: &Address) -> Result<Option<(String, StoredLease)>> {
        let Some(ui) = export(address) else {
            return Ok(None);
        };
        let Some(page) = self.load_id(key(&ui), None)? else {
            return Ok(None);
        };
        if page.snapshot["address"] != ui.to_string() {
            return Ok(None);
        }
        Ok(text(&page.snapshot).map(|v| (v, page.lease())))
    }

    pub fn remove_passive(&self, address: &Address) {
        if let Some(ui) = export(address) {
            self.queue(Work::Remove(key(&ui), None));
        }
    }
}

impl Client {
    /// Open a rows-format subscription on the same lease. A browser paint
    /// alone cannot attest to instance existence, generation or field labels.
    pub async fn retain_passive(&self, address: &Address, layout: PassiveView) -> Result<()> {
        let Some((replica, _)) = self.output_replica() else {
            return Ok(());
        };
        let ui = export(address).ok_or("Expected an instance UI")?;
        let Entity::Row(instance) = ui.entity().ok_or("Missing instance")? else {
            return Err("Expected a UI instance".into());
        };
        if !layout.matches(&space(&ui)?, instance) {
            return Err("Mismatched layout".into());
        }
        let ui = &ui;
        let read = Read {
            count: Some(1),
            ..Read::default()
        };
        let mut hold = Hold::new(self, ui, &Json::Null, &read)
            .await
            .and_then(|hold| hold.ok_or_else(|| "Retention unavailable".into()))
            .inspect_err(|error| {
                if !Replica::transient_read(error.as_ref()) {
                    replica.remove_passive(ui);
                }
            })?;
        hold.id = key(ui);
        hold.named = false;
        let plan = hex::encode(layout.plan());
        let parts: Vec<Json> = layout
            .parts()
            .iter()
            .map(|part| match part {
                TextPart::Literal(value) => json!(value),
                TextPart::Column(id) => json!(id),
            })
            .collect();
        hold.layout = Some(Arc::new(Layout {
            ui: ui.to_string(),
            plan,
            view: layout.view(),
            parts: json!(parts),
        }));
        let mut follow = self
            .follow_tracked(ui, read, Some(hold.clone()))
            .await
            .inspect_err(|error| hold.passive_error(error))?;
        // Keep the route open and honor busy retries. The writer validates
        // the full layout and labels independently of this task.
        loop {
            follow
                .labeled()
                .await
                .map_err(crate::ClientError::classify)
                .inspect_err(|error| {
                    if let Some(current) = follow.output_hold() {
                        current.passive_error(error);
                    }
                })?;
        }
    }
}
