//! Reviewed handlers use the same labeled snapshot, path and signed
//! invocation as the browser. The page supplies none of the evidence.
use crate::{Client, EngineDelivery, EngineMount, LabeledOutcome, Result, random};
use commonfabric_core_abi::{MountedEvent, ReviewTerms};
use commonfabric_core_identity::sha256;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_kernel::trusted::interaction::{
    Binding, Review, discloses_digest, snapshot_digest,
};
use commonfabric_core_protocol::{
    interaction::{Authority, disclosure_digest},
    payload::evidence,
    protocol::ServerMessage,
    wire::Writer,
};
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct RenderReceipts(BTreeMap<u32, (u64, u64, Option<u64>)>);

impl RenderReceipts {
    /// The server's history is indexed by the signed delivery sequence,
    /// independent of the ordinal the rendering core consumes.
    pub fn delivered(&mut self, delivery: &EngineDelivery) -> Result<()> {
        match ServerMessage::decode(&delivery.bytes)? {
            ServerMessage::First(m) => {
                self.0.insert(
                    m.sub_id,
                    (delivery.wire_seq, m.positions.space, m.positions.user),
                );
            }
            ServerMessage::Frame(m) => {
                for d in m.deltas {
                    self.0.insert(
                        d.sub_id,
                        (delivery.wire_seq, d.positions.space, d.positions.user),
                    );
                }
            }
            ServerMessage::Refusal(m) => self.retire(m.sub_id),
            ServerMessage::Stream(_) => (),
        }
        Ok(())
    }

    /// An asset result belongs to the delivered image that requested it.
    pub fn sequence(&self, id: u32) -> Option<u64> {
        self.0.get(&id).map(|entry| entry.0)
    }

    pub fn retire(&mut self, id: u32) {
        self.0.remove(&id);
    }

    pub fn receipt(&self, event: &MountedEvent) -> Option<u64> {
        let terms = event.review()?;
        let &(seq, space, user) = self.0.get(&event.subscription())?;
        (space == terms.space_position && user == terms.user_position).then_some(seq)
    }
}

pub(crate) fn evidence_for(
    (instance, plan): ([u8; 32], PlanHash),
    subscription: u32,
    terms: &ReviewTerms,
    render_seq: u64,
    time: u64,
) -> Result<Review> {
    let mut values = BTreeMap::new();
    let mut records = Vec::new();
    for (name, (value, column, labels)) in &terms.disclosed {
        let mut record = Writer::payload();
        for label in labels {
            evidence::encode(&mut record, label).map_err(|_| "Invalid review label")?;
        }
        let mut provenance = terms.view.to_le_bytes().to_vec();
        provenance.extend(terms.row);
        provenance.extend(column.to_le_bytes());
        records.push((name, value, record.finish(), provenance));
        values.insert(name.clone(), value.clone());
    }
    let holes = records
        .iter()
        .map(|(k, v, label, provenance)| Binding {
            name: k.as_bytes(),
            value: v.as_bytes(),
            label,
            provenance,
            threshold: &plan.0,
        })
        .collect::<Vec<_>>();
    let inputs = terms
        .inputs
        .iter()
        .map(|(k, v)| Binding {
            name: k.as_bytes(),
            value: v.as_bytes(),
            label: &[],
            provenance: &[],
            threshold: &[],
        })
        .collect::<Vec<_>>();
    let mut positions = json!({"space":terms.space_position});
    let mut rendered_positions = terms.space_position.to_le_bytes().to_vec();
    if let Some(user) = terms.user_position {
        rendered_positions.extend(user.to_le_bytes());
        positions["user"] = json!(user);
    }
    let json = json!({
        "plan_hash":hex::encode(plan.0),
        "template_hash":hex::encode(terms.template),
        "action_node":terms.node.to_string(),
        "instance":hex::encode(instance),
        "owning_row":hex::encode(terms.owner),
        "positions":positions,
        "disclosed_digest":hex::encode(disclosure_digest(&values)),
        "user_inputs":terms.inputs,
        "nonce":hex::encode(random::<32>()?),
        "gesture_time":time
    });
    let mut path = subscription.to_le_bytes().to_vec();
    path.extend(terms.root_view.to_le_bytes());
    path.extend(serde_json::to_vec(&json)?);
    Ok(Review {
        template_hash: terms.template,
        action_node: terms.node,
        path,
        instance_handle: instance.to_vec(),
        row_handle: terms.owner.to_vec(),
        rendered_positions,
        render_seq,
        snapshot_digest: snapshot_digest(&holes, sha256).ok_or("Invalid review snapshot")?,
        discloses_digest: discloses_digest(&holes, sha256).ok_or("Invalid review disclosures")?,
        inputs_digest: discloses_digest(&inputs, sha256).ok_or("Invalid review inputs")?,
    })
}

impl Client {
    /// The native application invokes this only after it showed the
    /// preview and received confirmation through its own control.
    pub async fn submit_confirmed(
        &mut self,
        mount: &EngineMount,
        preview: &MountedEvent,
        proof: &MountedEvent,
        seq: u64,
    ) -> Result<LabeledOutcome> {
        if !preview.is_preview()
            || proof.is_preview()
            || seq == 0
            || self.branch.is_some()
            || preview.review() != proof.review()
        {
            return Err("Review changed".into());
        }
        let _turn = mount.submission.lock().await;
        let mut original = self.check_mounted_event(mount, preview)?;
        let mut event = self.check_mounted_event(mount, proof)?;
        original.created_at_ms = event.created_at_ms;
        if original != event {
            return Err("Review invocation changed".into());
        }
        let terms = proof.review().ok_or("Missing review")?;
        let (instance, plan) = proof.root();
        if instance != event.instance.as_slice()
            || event.plan != Some(plan.0)
            || terms.owner != event.owning_row.as_deref().unwrap_or(&event.instance)
            || terms.handler != event.handler
        {
            return Err("Review target changed".into());
        }
        let review = evidence_for(
            proof.root(),
            proof.subscription(),
            terms,
            seq,
            event.created_at_ms as u64,
        )?;
        event.evidence =
            Some(self.sign_invocation(&event, None, Authority::Reviewed(Box::new(review)))?);
        self.submit_bound(mount, event).await
    }
}
