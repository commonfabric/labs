//! The signed deployment names the Home inbox. Only the person can settle
//! its rows. Approval is followed by a receipt lookup, never by sending
//! the requested action under the agent's authority.

use commonfabric_core_client::{Read, TypedDelivery, TypedEdit, TypedValue};
use commonfabric_core_protocol::{describe::Type, protocol::EventMessage};

use super::*;

enum Decision {
    Approved(Id),
    /// The approval ended. The action can have run before that.
    Canceled(Id),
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

/// The target or its verb is gone, or the session can no longer see it.
fn gone(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<client::Failure>()
        .is_some_and(|f| match f.0["status"].as_str() {
            Some("not-found") => true,
            Some("refused") => f.0["reason"].is_null(),
            _ => false,
        })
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
                let settlement = || client::fixed(text("settlement").ok_or("Missing settlement")?);
                return match text("status") {
                    Some("approved") => Ok(Some(Decision::Approved(settlement()?))),
                    Some("canceled") => Ok(Some(Decision::Canceled(settlement()?))),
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

    /// Finds the event target and the result type of the proposed verb.
    async fn proposed(&mut self, base: &Address, offer: &Value) -> Result<(Id, Option<Type>)> {
        let resolved = self.client.resolve(base).await?;
        let instance = client::fixed(resolved["entity"].as_str().ok_or("Missing target ID")?)?;
        let d = self.client.describe_labeled(base).await?;
        let e = d
            .exports
            .iter()
            .find(|e| e.kind == ExportKind::Verb && e.name == offer["verb"])
            .ok_or_else(|| client::Failure(json!({"status":"not-found"})))?;
        let owner = d.origin(&e.name).map_or(instance, |o| o.instance);
        Ok((
            EventMessage::target_for(owner, e.id, None),
            e.result.clone(),
        ))
    }

    /// Follows the proposal that the call journaled at `created` filed.
    pub async fn decision(
        &mut self,
        offer: &Value,
        created: u64,
        wait: bool,
    ) -> Result<ToolOutcome> {
        let (inbox, _) = self.inbox().await?;
        let mut follow = self
            .client
            .follow_handle(&export(&inbox, "proposals")?, Read::default())
            .await?;
        let declined = |bound| {
            let class = Class::declined();
            events::plain(Disposition::Refused { class }, bound)
        };
        let (settlement, canceled) = loop {
            let delivery = follow.next().await?;
            match decision(&delivery, &fields(follow.export())?, offer)? {
                Some(Decision::Declined) => return Ok(declined(&self.ceiling)),
                Some(Decision::Approved(id)) => break (id, false),
                Some(Decision::Canceled(id)) => break (id, true),
                None if !wait => return Ok(events::pending(PendingOn::Person, &self.ceiling)),
                None => continue,
            }
        };
        let base = parse_lenient(offer["target"].as_str().ok_or("Missing target")?, None)?;
        let unknown = |bound| events::failed(Class::unknown_effect(), false, bound);
        let (target, result) = match self.proposed(&base, offer).await {
            // The approved action can have run before that.
            Err(e) if gone(&*e) => return Ok(unknown(&self.ceiling)),
            found => found?,
        };
        // Approval may arrive while the person's event is still admitted.
        // A missing record cannot authorize a new event by the agent.
        let reply = loop {
            let reply = self.client.query_labeled(&base, target, settlement).await?;
            match reply.json["status"].as_str() {
                // The server still has every outcome since the call, so the
                // action did not run.
                Some("not-recorded")
                    if canceled
                        && reply.json["journal_gap_gen"].is_null()
                        && reply.json["trimmed_before_ms"]
                            .as_i64()
                            .is_some_and(|t| i128::from(t) <= i128::from(created)) =>
                {
                    return Ok(declined(&self.ceiling));
                }
                Some("not-recorded") => return Ok(unknown(&self.ceiling)),
                Some("admitted") if !wait => {
                    return Ok(events::pending(PendingOn::Provider, &self.ceiling));
                }
                Some("admitted") => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                _ => break reply,
            }
        };
        let mut out = events::outcome(reply, &self.ceiling, false, result.as_ref())?;
        out.label = Some(views::join(
            out.label.as_ref().unwrap_or(&self.ceiling),
            &self.ceiling,
        ));
        Ok(out)
    }
}
