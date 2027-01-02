//! Signs the press of a reviewed control as the shell does: it asks the server
//! for a nonce, and signs the nonce with what the page disclosed.

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SignedGesture;
use commonfabric_core_protocol::{
    protocol::{EventMessage, Positions},
    space::{Nonce, Review, TemplateReview},
};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const REQUEST: u32 = 5;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn id(bytes: &[u8]) -> [u8; 32] {
    bytes.try_into().expect("an identifier")
}

/// A press that waits for its nonce.
pub struct ReviewedPress {
    /// The control as the renderer describes it.
    review: Value,
    /// Where the page stood at the press.
    positions: Positions,
    instance: [u8; 32],
    owning_row: [u8; 32],
    plan: [u8; 32],
}

impl ReviewedPress {
    pub fn new(event: &EventMessage, review: Value, positions: Positions) -> Self {
        let instance = id(&event.instance);
        Self {
            review,
            positions,
            instance,
            owning_row: event.owning_row.as_deref().map_or(instance, id),
            plan: event.plan.expect("the plan of the page"),
        }
    }

    fn node(&self) -> u64 {
        self.review["node"].as_u64().expect("a node")
    }

    fn template_hash(&self) -> &str {
        self.review["templateHash"].as_str().expect("a hash")
    }

    /// The message that asks for the nonce.
    pub fn request(&self, event: &EventMessage) -> Vec<u8> {
        let hash = self.template_hash().as_bytes().chunks(2);
        let hash = hash.map(|pair| std::str::from_utf8(pair).expect("ASCII"));
        let hash = hash.map(|pair| u8::from_str_radix(pair, 16).expect("a hash"));
        let request = Review {
            request_id: REQUEST,
            space_id: id(&event.space),
            verb_id: event.handler,
        };
        let action = TemplateReview {
            owning_row: self.owning_row,
            template_hash: id(&hash.collect::<Vec<_>>()),
            action_node: self.node().try_into().expect("a node"),
            positions: self.positions,
        };
        let request = request.encode_template(self.instance, action);
        request.expect("a review request")
    }

    /// The nonce in the server's answer to `request`.
    pub fn nonce(message: &[u8]) -> Option<[u8; 32]> {
        Nonce::decode(message).map(|it| it.nonce)
    }

    /// The evidence of the press. `inputs` has the values of the event that the
    /// person sees and signs, such as the place of a click.
    pub fn sign(&self, key: &SigningKey, nonce: [u8; 32], inputs: Value) -> Vec<u8> {
        let mut positions = json!({ "space": self.positions.space });
        if let Some(user) = self.positions.user {
            positions["user"] = json!(user);
        }
        let disclosed = self.review["disclosed"].as_object().expect("a record");
        let disclosed: Vec<_> = disclosed.iter().collect();
        let disclosed = serde_json::to_vec(&disclosed).expect("text");
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.expect("a clock after 1970").as_millis() as u64;
        let payload = json!({
            "plan_hash": hex(&self.plan),
            "template_hash": self.template_hash(),
            "action_node": self.node().to_string(),
            "instance": hex(&self.instance),
            "owning_row": hex(&self.owning_row),
            "positions": positions,
            "disclosed_digest": hex(&content_hash(&disclosed)),
            "user_inputs": inputs,
            "nonce": hex(&nonce),
            "gesture_time": now,
        })
        .to_string();
        let signature = key.try_sign(&SignedGesture::to_be_signed(&payload));
        let signed = SignedGesture {
            payload,
            key: key.public_key().to_vec(),
            signature: signature.expect("a signature").to_vec(),
        };
        signed.encode_evidence()
    }
}
