//! The signed deployment names the Home inbox. Only the person can settle
//! its rows. Approval is followed by a receipt lookup, never by sending
//! the requested action under the agent's authority.

use commonfabric_core_client::{Read, TypedDelivery, TypedEdit, TypedValue};
use commonfabric_core_protocol::protocol::EventMessage;

use super::*;

enum Decision {
    Approved(Id),
    Declined,
}

/// Field IDs are the contract of the system Proposals pattern.
fn decision(delivery: &TypedDelivery, offer: &Value) -> Result<Option<Decision>> {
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
                let text = |id| match fields.get(&id) {
                    Some(TypedValue::Text(s)) => Some(s.as_str()),
                    _ => None,
                };
                if text(2) != offer["proposalId"].as_str() {
                    continue;
                }
                for (id, name) in [
                    (0, "args"),
                    (1, "delegate"),
                    (5, "summary"),
                    (6, "target"),
                    (7, "verb"),
                ] {
                    if text(id) != offer[name].as_str() {
                        return Err("Inconsistent proposal".into());
                    }
                }
                return match text(4) {
                    Some("approved") => Ok(Some(Decision::Approved(client::fixed(
                        text(3).ok_or("Missing settlement")?,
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
        let row = self
            .client
            .catalog_row(&home, "instances", lineage)
            .await?
            .ok_or("No Home inbox")?;
        let address = client::at(
            &home,
            Entity::Row(client::fixed(row["1"].as_str().ok_or("Missing inbox")?)?),
            vec![],
        )?;
        let d = self.client.describe_labeled(&address).await?;
        if d.lineage.0 != lineage {
            return Err("Invalid inbox lineage".into());
        }
        Ok((address, d.plan_hash.0))
    }

    pub async fn decision(&mut self, offer: &Value, wait: bool) -> Result<ToolOutcome> {
        let (inbox, _) = self.inbox().await?;
        let mut follow = self
            .client
            .follow_handle(&export(&inbox, "proposals")?, Read::default())
            .await?;
        let settlement = loop {
            match decision(&follow.next().await?, offer)? {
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
