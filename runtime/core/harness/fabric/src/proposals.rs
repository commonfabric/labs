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
                    Some("rejected" | "expired" | "canceled") => Ok(Some(Decision::Declined)),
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
