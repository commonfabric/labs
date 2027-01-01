//! The signed deployment names the Home inbox. Only the person can settle
//! its rows. Approval is followed by a receipt lookup, never by sending
//! the requested action under the agent's authority.

use commonfabric_core_client::{Read, TypedDelivery, TypedEdit, TypedValue};
use commonfabric_core_protocol::{describe::Type, protocol::EventMessage};

use super::*;

enum Decision {
    Approved(Id),
    Declined,
}

/// The number of each field of a proposal, by name. A release that adds a
/// field gives other numbers to the rest.
fn fields(proposals: Option<&Export>) -> Result<BTreeMap<&str, u32>> {
    if let Some(Type::Record(columns)) = proposals.and_then(|e| e.rows.as_ref())
        && let [column] = &columns[..]
        && let Type::Array(row) = &column.ty
        && let Type::Record(fields) = &**row
    {
        return Ok(fields.iter().map(|f| (f.name.as_str(), f.id)).collect());
    }
    Err("Unknown proposals view".into())
}

fn decision(
    delivery: &TypedDelivery,
    names: &BTreeMap<&str, u32>,
    offer: &Value,
) -> Result<Option<Decision>> {
    for edit in delivery.changes.values().flatten() {
        let TypedEdit::Update(row) = edit else {
            continue;
        };
        for field in &row.fields {
            let Some(TypedValue::Array(rows)) = &field.value else {
                continue;
            };
            for item in rows {
                let Some(TypedValue::Record(fields)) = item else {
                    continue;
                };
                let text = |name| match names.get(name).and_then(|id| fields.get(id)) {
                    Some(TypedValue::Text(s)) => Some(s.as_str()),
                    _ => None,
                };
                if text("proposalId") != offer["proposalId"].as_str() {
                    continue;
                }
                for name in ["args", "delegate", "summary", "target", "verb"] {
                    if text(name) != offer[name].as_str() {
                        return Err("Inconsistent proposal".into());
                    }
                }
                return match text("status") {
                    Some("approved") => Ok(Some(Decision::Approved(client::fixed(
                        text("settlement").ok_or("Missing settlement")?,
                    )?))),
                    Some("rejected" | "expired") => Ok(Some(Decision::Declined)),
                    Some("pending") => Ok(None),
                    _ => Err("Unknown proposal status".into()),
                };
            }
        }
    }
    Ok(None)
}

impl Engine {
    pub async fn inbox(&mut self) -> Result<(Address, Id)> {
        let home = Address::new(
            self.target.authority().clone(),
            Some(self.issuer.to_string()),
            None,
            vec![],
        )?;
        let lineage = self
            .client
            .system_lineage("proposals")
            .ok_or("Deployment has no proposal pattern")?;
        let (address, d) = self
            .client
            .supplied_instance(&home, lineage)
            .await?
            .ok_or("No Home inbox")?;
        Ok((address, d.plan_hash.0))
    }

    pub async fn decision(&mut self, offer: &Value, wait: bool) -> Result<ToolOutcome> {
        let (inbox, _) = self.inbox().await?;
        let mut follow = self
            .client
            .follow_handle(&export(&inbox, "proposals")?, Read::default())
            .await?;
        let settlement = loop {
            let delivery = follow.next().await?;
            match decision(&delivery, &fields(follow.export())?, offer)? {
                Some(Decision::Declined) => {
                    return Ok(events::plain(
                        Disposition::Refused {
                            class: Class::declined(),
                        },
                        &self.ceiling,
                    ));
                }
                Some(Decision::Approved(id)) => break id,
                None if !wait => return Ok(events::pending(PendingOn::Person, &self.ceiling)),
                None => continue,
            }
        };
        let base = parse_lenient(offer["target"].as_str().ok_or("Missing target")?, None)?;
        let resolved = self.client.resolve(&base).await?;
        let instance = client::fixed(resolved["entity"].as_str().ok_or("Missing target ID")?)?;
        let d = self.client.describe_labeled(&base).await?;
        let e = d
            .exports
            .iter()
            .find(|e| e.kind == ExportKind::Verb && e.name == offer["verb"])
            .ok_or("Missing proposal verb")?;
        let owner = d.origin(&e.name).map_or(instance, |o| o.instance);
        let target = EventMessage::target_for(owner, e.id, None);
        // Approval may arrive while the person's event is still admitted.
        // A missing record cannot authorize a new event by the agent.
        let reply = loop {
            let reply = self.client.query_labeled(&base, target, settlement).await?;
            match reply.json["status"].as_str() {
                Some("not-recorded") => {
                    return Ok(events::failed(
                        Class::unknown_effect(),
                        false,
                        &self.ceiling,
                    ));
                }
                Some("admitted") if !wait => {
                    return Ok(events::pending(PendingOn::Provider, &self.ceiling));
                }
                Some("admitted") => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                _ => break reply,
            }
        };
        let mut out = events::outcome(reply, &self.ceiling, false, e.result.as_ref())?;
        out.label = Some(views::join(
            out.label.as_ref().unwrap_or(&self.ceiling),
            &self.ceiling,
        ));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use commonfabric_core_client::{TypedField, TypedRow};

    use super::*;
    use crate::tests::{field, sample, text};

    const NAMES: [&str; 8] = [
        "summary",
        "proposalId",
        "args",
        "delegate",
        "target",
        "verb",
        "status",
        "settlement",
    ];

    fn view() -> Export {
        let fields = (1..).zip(NAMES).map(|(id, name)| text(id, name)).collect();
        let rows = Type::Array(Box::new(Type::Record(fields)));
        Export {
            rows: Some(Type::Record(vec![field(1, "proposals", rows)])),
            ..sample("proposals", ExportKind::Query)
        }
    }

    fn offer() -> Value {
        json!({"proposalId":"07","args":"{}","delegate":"did:agent","summary":"Reset the stock",
            "target":"cf://example.com/did:space/did:row","verb":"reset"})
    }

    /// The decision on `offer()`, of an inbox that holds it with `changes`.
    fn decided(changes: &[(&str, &str)]) -> Result<Option<Decision>> {
        let view = view();
        let names = fields(Some(&view))?;
        let mut row = offer();
        for (name, value) in changes {
            row[*name] = json!(value);
        }
        let record = names
            .iter()
            .filter_map(|(name, id)| Some((*id, TypedValue::Text(row[*name].as_str()?.into()))));
        let column = |value| TypedField {
            field_id: 1,
            field_name: Some("proposals".into()),
            value,
            labels: vec![],
            wrapped: false,
            reason: None,
            references: BTreeMap::new(),
        };
        let rows = vec![None, Some(TypedValue::Record(record.collect()))];
        let update = TypedRow {
            id: [1; 32],
            row_label: None,
            support: None,
            fields: vec![column(None), column(Some(TypedValue::Array(rows)))],
            removed: vec![],
        };
        let delivery = TypedDelivery {
            delta: false,
            position: 1,
            user_position: None,
            generation: None,
            changes: BTreeMap::from([(
                (1, 0),
                vec![TypedEdit::Remove([2; 32]), TypedEdit::Update(update)],
            )]),
        };
        decision(&delivery, &names, &offer())
    }

    #[test]
    fn a_proposal_is_settled_only_by_the_status_of_its_own_row() {
        let settlement = hex::encode([9; 32]);
        let approved = decided(&[("status", "approved"), ("settlement", &settlement)]);
        assert!(matches!(approved, Ok(Some(Decision::Approved(id))) if id == [9; 32]));
        for status in ["rejected", "expired"] {
            let declined = decided(&[("status", status)]);
            assert!(matches!(declined, Ok(Some(Decision::Declined))), "{status}");
        }
        assert!(matches!(decided(&[("status", "pending")]), Ok(None)));
        let other = decided(&[("status", "approved"), ("proposalId", "08")]);
        assert!(matches!(other, Ok(None)));
    }

    #[test]
    fn a_row_that_differs_from_the_offer_approves_nothing() {
        let settlement = hex::encode([9; 32]);
        for name in ["args", "delegate", "summary", "target", "verb"] {
            let changes = [
                ("status", "approved"),
                ("settlement", settlement.as_str()),
                (name, "other"),
            ];
            assert!(decided(&changes).is_err(), "{name}");
        }
        assert!(decided(&[("status", "approved")]).is_err());
        assert!(decided(&[("status", "unheard")]).is_err());
        assert!(decided(&[]).is_err());
    }

    #[test]
    fn a_view_of_another_shape_is_no_inbox() {
        assert!(fields(None).is_err());
        assert!(fields(Some(&sample("proposals", ExportKind::Query))).is_err());
        assert_eq!(fields(Some(&view())).unwrap().len(), NAMES.len());
    }
}
