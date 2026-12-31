//! A press on a reviewed control that a person signs, as the shell does
//! (CLIENT-65). The page is the root of its instance.

use super::socket::{self, Socket, key};
use commonfabric_core_abi::space::arguments;
use commonfabric_core_identity::sha256;
use commonfabric_core_ir::plan::{EventBindingTarget, ExecutablePlan, HoleId, TemplateDef};
use commonfabric_core_kernel::trusted::interaction::{
    Binding, Review, discloses_digest, snapshot_digest,
};
use commonfabric_core_protocol::{
    interaction as wire,
    payload::{Edit, decode_projection, evidence},
    protocol::{FirstMessage, FrameMessage, Outcome},
    wire::Writer,
};
use commonfabric_core_store::schema::Value;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;

/// A page that a person has open, with what its session signs.
pub struct SignedPage {
    pub socket: Socket,
    pub session: wire::Session,
    pub first: FirstMessage,
    /// The seed of the person's key.
    pub signer: u8,
    /// The seed of the key of the space.
    pub space: u8,
    /// How far the clock of the person's device is off.
    pub clock_ms: i64,
}

/// One press on the control with the number `node` of its template.
pub struct Press<'a> {
    pub plan: &'a ExecutablePlan,
    pub hash: [u8; 32],
    pub template: &'a TemplateDef,
    pub node: u32,
    /// The texts that the control discloses, in the order of their holes.
    pub shown: &'a [&'a str],
    /// The text that the person typed, as `detail.value`.
    pub typed: Option<&'a str>,
    /// The text that the event sends as `detail.value`.
    pub sends: Option<&'a str>,
    /// The number of this event in its session.
    pub sequence: u64,
}

impl SignedPage {
    /// Signs and sends a press, and returns what became of it.
    pub async fn press(&mut self, press: Press<'_>) -> Outcome {
        let signed = self.sign(press);
        let bytes = signed.encode().unwrap();
        self.socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
        loop {
            let reply = self.socket.next().await.unwrap().unwrap().into_data();
            let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
            if let Some(outcome) = frame.outcomes.into_iter().next() {
                return outcome.kind;
            }
        }
    }

    pub fn sign(&self, press: Press<'_>) -> wire::Signed {
        self.sign_acts(press, vec![])
    }

    /// Signs the ordered acts that the control showed with its disclosures.
    pub fn sign_acts(
        &self,
        press: Press<'_>,
        acts: Vec<commonfabric_core_kernel::trusted::interaction::Act>,
    ) -> wire::Signed {
        let Press {
            plan,
            hash,
            template,
            node,
            shown,
            typed,
            sends,
            sequence,
        } = press;
        let first = &self.first;
        let instance = self.socket.instance;
        let sites = template.reviewed_sites();
        let EventBindingTarget::Reviewed {
            handler, discloses, ..
        } = &sites[&node].event.target
        else {
            panic!("The control is not reviewed")
        };
        assert_eq!(discloses.len(), shown.len());
        let shown: Vec<(HoleId, &str)> = discloses
            .iter()
            .copied()
            .zip(shown.iter().copied())
            .collect();
        let mut positions = json!({"space": first.positions.space});
        let mut rendered_positions = first.positions.space.to_le_bytes().to_vec();
        if let Some(user) = first.positions.user {
            positions["user"] = json!(user);
            rendered_positions.extend(user.to_le_bytes());
        }
        let created = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let created = created.saturating_add_signed(self.clock_ms);
        let template_hash = commonfabric_core_ir::plan::template_hash(template).unwrap();
        let mut pairs: Vec<_> = shown
            .iter()
            .map(|(hole, text)| (hole.0.to_string(), *text))
            .collect();
        // The gesture orders names as UTF-8 strings, including "10" before "9".
        pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let pairs = serde_json::to_vec(&pairs).unwrap();
        let mut user_inputs = json!({});
        if let Some(text) = typed {
            user_inputs["detail"] = json!(text);
        }
        let mut nonce = self.session.session_anchor.to_vec();
        nonce.extend([self.signer, self.space, sequence as u8]);
        let nonce = sha256(&nonce);
        let payload = json!({
            "plan_hash": hex::encode(hash), "template_hash": hex::encode(template_hash),
            "action_node": node.to_string(), "instance": hex::encode(instance),
            "owning_row": hex::encode(instance), "positions": positions,
            "disclosed_digest": hex::encode(commonfabric_core_ir::bundle::content_hash(&pairs)),
            "user_inputs": user_inputs, "nonce": hex::encode(nonce), "gesture_time": created,
        })
        .to_string();
        let mut path = first.sub_id.to_le_bytes().to_vec();
        path.extend(template.view.0.to_le_bytes());
        path.extend(payload.as_bytes());

        let projection = decode_projection(&first.rows, false).unwrap();
        let edits = &projection[&(template.view, 0)];
        let bindings: Vec<_> = shown
            .iter()
            .map(|(hole, text)| {
                let column = template.holes[hole].field.0;
                let mut labels = Writer::payload();
                let mut provenance = template.view.0.to_le_bytes().to_vec();
                for edit in edits {
                    match edit {
                        Edit::Existence(label) => evidence::encode(&mut labels, label).unwrap(),
                        Edit::Update {
                            id,
                            label: Some(label),
                            fields,
                            support: None,
                        } => {
                            evidence::encode(&mut labels, label).unwrap();
                            for label in &fields[&column].as_ref().unwrap().labels {
                                evidence::encode(&mut labels, label).unwrap();
                            }
                            provenance.extend(id.as_bytes());
                            provenance.extend(column.to_le_bytes());
                        }
                        _ => {}
                    }
                }
                (hole.0.to_string(), *text, labels.finish(), provenance)
            })
            .collect();
        let shown: Vec<_> = bindings
            .iter()
            .map(|(name, text, label, provenance)| Binding {
                name: name.as_bytes(),
                value: text.as_bytes(),
                label,
                provenance,
                threshold: &hash,
            })
            .collect();
        let inputs: Vec<_> = typed
            .iter()
            .map(|text| Binding {
                name: b"detail",
                value: text.as_bytes(),
                label: &[],
                provenance: &[],
                threshold: &[],
            })
            .collect();
        let review = Review {
            template_hash,
            action_node: node,
            path,
            instance_handle: instance.to_vec(),
            row_handle: instance.to_vec(),
            rendered_positions,
            render_seq: first.seq,
            snapshot_digest: snapshot_digest(&shown, sha256).unwrap(),
            discloses_digest: discloses_digest(&shown, sha256).unwrap(),
            inputs_digest: discloses_digest(&inputs, sha256).unwrap(),
            acts,
        };
        let supplied = sends
            .map(|text| (0, Value::Record([(0, Value::text(&text.into()))].into())))
            .into_iter()
            .collect();
        debug_assert!(plan.handlers.contains_key(handler));
        let mut signed = wire::Signed {
            request_id: 43 + sequence as u32,
            session_slot: 0,
            space: key(self.space).public_key().to_vec(),
            signature: vec![],
            body: wire::Body::Invoke(wire::Invocation {
                client_event_id: nonce.to_vec(),
                event_seq: sequence,
                created_at_ms: created,
                branch: None,
                action: wire::Action::Event(Box::new(wire::Event {
                    target: wire::Target {
                        instance,
                        handler: handler.0,
                        owning_row: None,
                    },
                    plan_hash: hash,
                    arguments: arguments(&supplied).unwrap(),
                    authority: wire::Authority::Reviewed(Box::new(review)),
                    dependencies: vec![],
                    session_scope_values: vec![0; 4],
                    sealed_burst: None,
                    after_burst_id: None,
                    statement: vec![],
                })),
            }),
        };
        let payload = signed
            .payload(self.session.session_anchor, None, sha256)
            .unwrap();
        signed.signature = key(self.signer).try_sign_cose(&payload).unwrap().to_vec();
        signed
    }

    /// Opens the root of a plan in a space on a server at `addr`.
    #[allow(dead_code)]
    pub async fn open(
        addr: std::net::SocketAddr,
        space: u8,
        hash: [u8; 32],
        view: u32,
        signer: u8,
    ) -> Self {
        let hash = commonfabric_core_ir::plan::PlanHash(hash);
        let (socket, session, first) = socket::signed_page(addr, space, hash, signer, view).await;
        Self {
            socket,
            session,
            first,
            signer,
            space,
            clock_ms: 0,
        }
    }
}
