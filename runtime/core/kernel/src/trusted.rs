//! Review checks for CLIENT-65 through CLIENT-73 and CLIENT-80.
//!
//! CFC correspondence: the host retains the review snapshot (§6.3, §18.4)
//! and supplies the current authorization and write context (§8.10). The
//! guest adapter uses the pinned join_labels (§3.1.7) and can_write (§8.12.4)
//! decisions. Session cryptography and transactional storage are host services.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[cfg(any(feature = "serde", test))]
use serde::{Deserialize, Serialize};

use crate::{Label, can_write, join_labels};

use commonfabric_core_cose as cose;

pub mod interaction;

// RULING-PENDING(LABEL-97).
mod succession;
pub use succession::{Endorsement, PlanTrust, SuccessionEvidence, VerifiedSigner};

pub type Values = BTreeMap<String, String>;
pub type Positions = BTreeMap<String, u64>;

/// The only client-controlled data the decoder accepts.
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(any(feature = "serde", test), serde(deny_unknown_fields))]
pub struct SignedGesture {
    pub payload: String,
    /// The signer's ML-DSA-65 public key. The signature does not cover it.
    pub key: Vec<u8>,
    /// The ML-DSA-65 signature alone.
    pub signature: Vec<u8>,
}

impl SignedGesture {
    /// The purpose that opens the signed statement, ahead of the payload.
    const PURPOSE: &[u8] = b"cf-gesture\n";
    // Bound allocation by the row protocol's frame limit.
    const MAX_BYTES: usize = 16 * 1024 * 1024 + 64;

    /// Returns the statement of a gesture with `payload`: the purpose, and
    /// then the payload.
    fn statement(payload: &str) -> Vec<u8> {
        [Self::PURPOSE, payload.as_bytes()].concat()
    }

    /// Returns what the signature of a gesture with `payload` covers: the
    /// `Sig_structure` of the `COSE_Sign1` whose payload is the purpose and
    /// then `payload`.
    pub fn to_be_signed(payload: &str) -> Vec<u8> {
        cose::to_be_signed(&Self::statement(payload))
    }

    /// Encodes the `COSE_Sign1` that carries the purpose and the exact
    /// payload, and then the key. Invalid or oversized inputs yield no frame.
    pub fn encode_evidence(&self) -> Vec<u8> {
        if self.payload.is_empty()
            || self.payload.len() > Self::MAX_BYTES
            || cose::SignedRecord::encoded_len(Self::PURPOSE.len() + self.payload.len())
                > Self::MAX_BYTES
        {
            return Vec::new();
        }
        let statement = Self::statement(&self.payload);
        cose::SignedRecord::new(&statement, &self.signature, &self.key)
            .map(|record| record.encode())
            .unwrap_or_default()
    }

    /// Returns the payload, the signature and the key.
    fn binary_parts(bytes: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
        if bytes.len() > Self::MAX_BYTES {
            return None;
        }
        let record = cose::SignedRecord::read(bytes)?;
        let payload = record.statement.strip_prefix(Self::PURPOSE)?;
        (!payload.is_empty()).then_some((payload, &record.signature[..], &record.key[..]))
    }

    /// Borrows the binary payload for challenge lookup. A caller must verify
    /// the complete gesture before using any of its claims.
    pub fn evidence_payload(bytes: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
        if bytes.first() == Some(&b'{') {
            return Some(Self::decode_evidence(bytes)?.payload.into_bytes().into());
        }
        Some(Self::binary_parts(bytes)?.0.into())
    }

    /// Decodes the gesture envelope, including JSON records on serde hosts.
    /// Signature verification belongs to `commit()`.
    pub fn decode_evidence(bytes: &[u8]) -> Option<Self> {
        #[cfg(any(feature = "serde", test))]
        if bytes.first() == Some(&b'{') && bytes.len() <= Self::MAX_BYTES {
            let signed: Self = serde_json::from_slice(bytes).ok()?;
            return (!signed.payload.is_empty()
                && signed.signature.len() == cose::SIGNATURE_BYTES
                && signed.key.len() == cose::KEY_BYTES)
                .then_some(signed);
        }
        let (payload, signature, key) = Self::binary_parts(bytes)?;
        Some(Self {
            payload: std::str::from_utf8(payload).ok()?.to_owned(),
            key: key.to_vec(),
            signature: signature.to_vec(),
        })
    }
}

/// Decoded only from the signed UTF-8 payload.
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(any(feature = "serde", test), serde(deny_unknown_fields))]
pub struct Evidence {
    pub plan_hash: String,
    pub template_hash: String,
    pub action_node: String,
    pub instance: String,
    pub owning_row: String,
    pub positions: Positions,
    pub disclosed_digest: String,
    pub user_inputs: Values,
    pub nonce: String,
    pub gesture_time: u64,
}

/// Server-owned snapshot, scoped to the session that requested the review.
#[derive(Clone)]
#[cfg_attr(any(feature = "serde", test), derive(Deserialize, Serialize))]
#[cfg_attr(any(feature = "serde", test), serde(deny_unknown_fields))]
pub struct NonceRecord {
    pub session: String,
    /// Digest of the signing key authenticated for this review session.
    pub principal_key: [u8; 32],
    pub claim_class: u32,
    pub nonce: String,
    pub issued_at: u64,
    pub expires_at: u64,
    pub instance: String,
    pub owning_row: String,
    pub plan_hash: String,
    pub template_hash: String,
    pub action_node: String,
    pub positions: Positions,
    pub disclosed_bindings: Values,
}

/// Current declarations and state loaded for the stored instance and row.
pub struct ReviewState {
    pub plan_hash: String,
    pub template_hash: String,
    pub action_node: String,
    pub positions: Positions,
    pub disclosed_bindings: Values,
    pub inputs: BTreeSet<String>,
    pub arguments: BTreeMap<String, Binding>,
    pub endorsements: BTreeSet<String>,
    pub requires_presence: bool,
    pub purpose: String,
    pub write_position: u64,
}

/// The template decides which arguments a person can supply.
pub enum Binding {
    Disclosed(String),
    Input(String),
}

/// The boundary validates this exact intent, entity, content and write.
#[cfg_attr(any(feature = "serde", test), derive(Serialize))]
pub struct Action<'a> {
    pub purpose: &'a str,
    pub intent_id: &'a str,
    pub instance: &'a str,
    pub entity: &'a str,
    pub position: u64,
    pub digest: &'a str,
    pub arguments: Values,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(any(feature = "serde", test), derive(Serialize))]
pub enum Refusal {
    Missing,
    Signature,
    Session,
    Target,
    Position,
    Time,
    Digest,
    Endorsement,
    Presence,
    Authorization,
    Stale(Values),
    Binding,
    Replay,
    Commit,
}

/// The native host implements this with ML-DSA-65 principal verification and SHA-256.
/// The signed bytes are the sole input to the evidence decoder.
pub trait SessionCrypto {
    /// Verifies `signature` over `bytes` with `public_key`, which has to be
    /// the key that `key` is the digest of. The evidence or the statement
    /// carries the public key beside its signature.
    fn verify_principal(
        &self,
        key: &[u8; 32],
        public_key: &[u8],
        bytes: &[u8],
        signature: &[u8],
    ) -> bool;
    fn decode(&self, payload: &str) -> Option<Evidence>;
    fn disclosure_digest(&self, values: &Values) -> String;
}

/// All reads and the claim plus handler write share the same transaction.
/// The host looks up the review by nonce under the authenticated session.
pub trait Transaction {
    fn review(&self, nonce: &str) -> Option<NonceRecord>;
    fn current(&self, record: &NonceRecord) -> Option<ReviewState>;

    /// RULING-PENDING(LABEL-97). Loads the policy, live statements and
    /// succession evidence under the same write lock as `current`.
    fn plan_trust(&self, _record: &NonceRecord) -> PlanTrust<'_> {
        PlanTrust::default()
    }

    fn authorize(&self, action: &Action<'_>, state: &ReviewState) -> bool;
    fn consume_and_apply(&mut self, action: &Action<'_>) -> Result<(), Refusal>;
}

/// The authenticated identity and the event's claimed routing handles.
pub struct Request<'a> {
    pub session: &'a str,
    /// Session signing key digest, independent of the acting principal.
    pub key: &'a [u8; 32],
    pub instance: &'a str,
    pub owning_row: &'a str,
    pub action_node: &'a str,
    pub now: u64,
    pub gesture: Option<&'a SignedGesture>,
    pub presence: Option<&'a dyn Fn(&Evidence) -> bool>,
}

/// Commits the server-constructed action once or returns a refusal. Only an
/// authorized reader can receive a replacement disclosure.
pub fn commit(
    crypto: &impl SessionCrypto,
    tx: &mut impl Transaction,
    request: Request<'_>,
) -> Result<(), Refusal> {
    let signed = request.gesture.ok_or(Refusal::Missing)?;
    if !crypto.verify_principal(
        request.key,
        &signed.key,
        &SignedGesture::to_be_signed(&signed.payload),
        &signed.signature,
    ) {
        return Err(Refusal::Signature);
    }
    let e = crypto.decode(&signed.payload).ok_or(Refusal::Missing)?;
    let r = tx.review(&e.nonce).ok_or(Refusal::Session)?;
    if r.nonce.is_empty()
        || e.nonce != r.nonce
        || r.session != request.session
        || &r.principal_key != request.key
    {
        return Err(Refusal::Session);
    }
    // Both times of the record are the server's, and so is `now`. The signed
    // `gesture_time` is the device's and decides nothing here (CLIENT-68).
    if !(r.issued_at..=r.expires_at).contains(&request.now) {
        return Err(Refusal::Time);
    }
    if e.instance != r.instance
        || request.instance != r.instance
        || e.owning_row != r.owning_row
        || request.owning_row != r.owning_row
        || e.action_node != r.action_node
        || request.action_node != r.action_node
        || e.plan_hash != r.plan_hash
        || e.template_hash != r.template_hash
    {
        return Err(Refusal::Target);
    }
    let state = tx.current(&r).ok_or(Refusal::Authorization)?;
    if state.plan_hash != r.plan_hash
        || state.template_hash != r.template_hash
        || state.action_node != r.action_node
    {
        return Err(Refusal::Target);
    }
    if r.positions.is_empty()
        || e.positions != r.positions
        || r.positions
            .iter()
            .any(|(key, pos)| state.positions.get(key).is_none_or(|now| pos > now))
    {
        return Err(Refusal::Position);
    }
    // RULING-PENDING(LABEL-97). Only endorsement can follow succession.
    // The gesture, nonce and current target still name the same exact plan.
    if !state.endorsements.contains(&r.plan_hash)
        && !succession::review_hash(&r.plan_hash)
            .is_some_and(|hash| tx.plan_trust(&r).endorses(crypto, hash))
    {
        return Err(Refusal::Endorsement);
    }
    if state.requires_presence && !request.presence.is_some_and(|verify| verify(&e)) {
        return Err(Refusal::Presence);
    }
    if crypto.disclosure_digest(&r.disclosed_bindings) != e.disclosed_digest {
        return Err(Refusal::Digest);
    }
    if !e.user_inputs.keys().eq(state.inputs.iter()) {
        return Err(Refusal::Binding);
    }
    let mut arguments = Values::new();
    for (name, source) in &state.arguments {
        let value = match source {
            Binding::Disclosed(field) => state.disclosed_bindings.get(field),
            Binding::Input(field) => e.user_inputs.get(field),
        }
        .ok_or(Refusal::Binding)?;
        arguments.insert(name.clone(), value.clone());
    }
    let action = Action {
        purpose: &state.purpose,
        intent_id: &r.nonce,
        instance: &r.instance,
        entity: &r.owning_row,
        position: state.write_position,
        digest: &e.disclosed_digest,
        arguments,
    };
    if !tx.authorize(&action, &state) {
        return Err(Refusal::Authorization);
    }
    if state.disclosed_bindings != r.disclosed_bindings {
        return Err(Refusal::Stale(state.disclosed_bindings));
    }
    tx.consume_and_apply(&action)
}

/// Rate and output label for one opaque guest. Guest input carries no
/// integrity witnesses from the embedding pattern.
pub struct Guest {
    label: Label,
    cap: usize,
    events: VecDeque<u64>,
}

impl Guest {
    pub fn new(cap: usize) -> Self {
        Self {
            label: Label::default(),
            cap,
            events: VecDeque::new(),
        }
    }

    pub fn deliver(&mut self, label: &Label) {
        self.label = join_labels(&self.label, label);
        self.label.confidentiality.sort();
        self.label.confidentiality.dedup();
    }

    /// Opaque guests cannot supply witnesses required by a destination.
    pub fn can_write(observed: &Label, destination: &Label, requires_integrity: bool) -> bool {
        !requires_integrity && destination.integrity.is_empty() && can_write(observed, destination)
    }

    /// Returns the output label for a permitted event at the host's clock.
    pub fn send(&mut self, now_ms: u64, destination: &Label) -> Option<&Label> {
        while self
            .events
            .front()
            .is_some_and(|start| now_ms.saturating_sub(*start) >= 1000)
        {
            self.events.pop_front();
        }
        if self.events.len() >= self.cap {
            return None;
        }
        self.events.push_back(now_ms);
        Self::can_write(&self.label, destination, false).then_some(&self.label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Atom;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn signed_gesture_preserves_the_payload_and_principal_proof_in_both_formats() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../identity/tests/vectors/hybrid-identity.json"
        ))
        .unwrap();
        let proof = hex::decode(vectors["signatures"][0]["signature"].as_str().unwrap()).unwrap();
        assert_eq!(proof.len(), 5261);
        // The vector holds a key and then a signature. Their bytes serve
        // here as the two fields, whatever they verify.
        let gesture = SignedGesture {
            payload: r#"{"é":1}"#.into(),
            key: proof[..1952].to_vec(),
            signature: proof[1952..].to_vec(),
        };
        let binary = gesture.encode_evidence();
        let json = serde_json::to_vec(&serde_json::json!({
            "payload": gesture.payload, "key": gesture.key, "signature": gesture.signature,
        }))
        .unwrap();
        assert!(json.len() > 18_000);
        assert!(binary.len() < 6_000);
        // A `COSE_Sign1` that carries the purpose and the payload, and then
        // the key.
        assert_eq!(
            binary[..9],
            [0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0x53]
        );
        assert_eq!(&binary[9..28], b"cf-gesture\n{\"\xc3\xa9\":1}");
        assert_eq!(binary[28..31], [0x59, 0x0c, 0xed]);
        assert_eq!(binary[31..31 + 3309], gesture.signature);
        assert_eq!(binary[31 + 3309..][..3], [0x59, 0x07, 0xa0]);
        assert_eq!(binary[34 + 3309..], gesture.key);
        assert!(matches!(
            SignedGesture::evidence_payload(&binary),
            Some(std::borrow::Cow::Borrowed(_))
        ));
        for bytes in [binary, json] {
            assert_eq!(
                SignedGesture::evidence_payload(&bytes).unwrap(),
                gesture.payload.as_bytes()
            );
            let decoded = SignedGesture::decode_evidence(&bytes).unwrap();
            assert_eq!(decoded.payload, gesture.payload);
            assert_eq!(decoded.signature, gesture.signature);
            assert_eq!(decoded.key, gesture.key);
        }
    }

    #[test]
    fn rejects_malformed_gesture_evidence() {
        let mut bytes = SignedGesture {
            payload: "{}".into(),
            key: vec![0; 1952],
            signature: vec![0; 3309],
        }
        .encode_evidence();
        for end in 0..bytes.len() {
            assert!(SignedGesture::decode_evidence(&bytes[..end]).is_none());
        }
        // The tag, the unprotected header, the head of the payload, and the
        // purpose.
        for (index, value) in [(0, 0xd1), (7, 0xa1), (8, 0x42), (9, b'x')] {
            let mut wrong = bytes.clone();
            wrong[index] = value;
            assert!(SignedGesture::decode_evidence(&wrong).is_none());
        }
        bytes.push(0);
        assert!(SignedGesture::decode_evidence(&bytes).is_none());
        bytes.pop();
        bytes[8] = 0x5a;
        assert!(SignedGesture::decode_evidence(&bytes).is_none());
        assert!(
            SignedGesture::decode_evidence(br#"{"payload":"{}","key":[],"signature":[]}"#)
                .is_none()
        );
    }

    #[test]
    fn rejects_oversized_gestures_even_when_the_declared_length_matches() {
        let payload = vec![b' '; SignedGesture::MAX_BYTES];
        let bytes = cose::SignedRecord {
            statement: &[SignedGesture::PURPOSE, &payload].concat(),
            signature: &[0; 3309],
            key: &[0; 1952],
        }
        .encode();
        assert!(bytes.len() > SignedGesture::MAX_BYTES);
        assert!(SignedGesture::decode_evidence(&bytes).is_none());
        assert!(SignedGesture::evidence_payload(&bytes).is_none());
    }

    #[test]
    fn guest_retains_every_delivery_and_charges_refused_events() {
        let mut guest = Guest::new(2);
        let secret = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        };
        guest.deliver(&secret);
        guest.deliver(&Label::default());
        assert_eq!(guest.send(1, &Label::default()), None);
        assert_eq!(guest.send(2, &secret), Some(&secret));
        assert_eq!(guest.send(1000, &secret), None);
        assert_eq!(guest.send(1001, &secret), Some(&secret));
    }
}
