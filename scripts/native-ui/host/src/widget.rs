//! Authorize the single, self-contained row that can outlive the session.
use commonfabric_core_client::{
    Address, Client, Delivery, Edit, Entity, Label, Read, Result, TypedEdit, TypedValue, at,
};

pub(super) struct Export {
    members: Address,
    row: Option<[u8; 32]>,
}

impl Export {
    pub fn new(address: &Address) -> Result<Self> {
        Ok(Self {
            members: at(address, Entity::SpaceInstance, vec!["members".into()])?,
            row: None,
        })
    }

    pub async fn check(&mut self, client: &Client, packet: &Delivery) -> Result<()> {
        let generation = packet.json["generation"]
            .as_u64()
            .ok_or("Missing generation")?;
        let position = packet.json["position"].as_u64().ok_or("Missing position")?;
        let members = client.read_typed(&self.members, Read::default()).await?;
        if members.generation != Some(generation)
            || members.position < position
            || !members.changes.values().flatten().any(everyone_reads)
        {
            return Err("Widget requires public space access".into());
        }
        if packet.json["status"] == "first" {
            self.row = None;
        }
        let mut existence = self.row.is_some();
        if packet.changes.len() != 1 {
            return Err("Expected one widget view".into());
        }
        for edit in packet.changes.values().flatten() {
            match edit {
                Edit::Existence(label) if public(label) => existence = true,
                Edit::Place { .. } => (),
                Edit::Update {
                    support: None,
                    id,
                    label,
                    fields,
                } if existence && fields.len() == 1 => {
                    let known = self.row.as_ref() == Some(id.as_bytes());
                    let field = fields
                        .values()
                        .next()
                        .and_then(Option::as_ref)
                        .ok_or("Missing widget field")?;
                    let value =
                        TypedValue::try_from(field.value.clone().ok_or("Missing widget value")?)?;
                    if !label.as_ref().map_or(known, public)
                        || !field.references.is_empty()
                        || !public_field(&value, &field.labels)
                    {
                        return Err("Widget requires public delivery".into());
                    }
                    self.row = Some(*id.as_bytes());
                }
                _ => return Err("Widget unavailable".into()),
            }
        }
        Ok(())
    }
}

fn everyone_reads(edit: &TypedEdit) -> bool {
    let TypedEdit::Update(row) = edit else {
        return false;
    };
    let field = |id| row.fields.iter().find(|f| f.field_id == id)?.value.as_ref();
    row.support.is_none()
        && matches!(field(1),Some(TypedValue::Bytes(id)) if id.is_empty())
        && matches!(field(2), Some(TypedValue::Enum(1..=3)))
}

fn public(label: &Label) -> bool {
    label.confidentiality.is_empty()
}

// The widget dialect contains records, arrays and scalar leaves only. Each
// node, including each container, needs its own label in projection order.
fn public_field(value: &TypedValue, labels: &[Label]) -> bool {
    fn walk(value: &TypedValue, labels: &mut std::slice::Iter<'_, Label>) -> bool {
        labels.next().is_some_and(public)
            && match value {
                TypedValue::Record(fields) => fields.values().all(|v| walk(v, labels)),
                TypedValue::Array(items) => items
                    .iter()
                    .all(|v| v.as_ref().is_some_and(|v| walk(v, labels))),
                TypedValue::Number(_) | TypedValue::Text(_) | TypedValue::Bool(_) => true,
                _ => false,
            }
    }
    let mut labels = labels.iter();
    walk(value, &mut labels) && labels.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_child_requires_public_evidence() {
        let value = TypedValue::Array(vec![Some(TypedValue::Text("item".into()))]);
        let mut labels = vec![Label::default(); 2];
        assert!(public_field(&value, &labels));
        assert!(!public_field(&value, &labels[..1]));
        labels[1].confidentiality.push(vec![]);
        assert!(!public_field(&value, &labels));
    }
}
