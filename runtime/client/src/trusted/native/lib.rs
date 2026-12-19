//! Native host services for the portable review verifier.
#![forbid(unsafe_code)]

use commonfabric_core_identity::verify_signature;
use commonfabric_core_kernel::trusted::*;
use commonfabric_core_store::{
    binding::Store,
    labels::{ConsumedClaim, Error, LabelStore, LabelWriteTx},
};
use sha2::{Digest, Sha256};

struct Crypto;

impl SessionCrypto for Crypto {
    fn verify_principal(
        &self,
        key: &[u8; 32],
        public_key: &[u8],
        bytes: &[u8],
        signature: &[u8],
    ) -> bool {
        public_key.try_into().is_ok_and(|public_key| {
            verify_signature(public_key, bytes, signature).is_ok_and(|did| did.digest() == *key)
        })
    }
    fn decode(&self, payload: &str) -> Option<Evidence> {
        serde_json::from_str(payload).ok()
    }
    fn disclosure_digest(&self, values: &Values) -> String {
        let pairs = values.iter().collect::<Vec<_>>();
        format!("{:x}", Sha256::digest(serde_json::to_vec(&pairs).unwrap()))
    }
}

/// The host resolves the reviewed row and checks policy under the write lock.
/// Only the trusted issuer supplies the reviewed snapshot and its claim class.
pub trait Handler {
    fn current(&self, tx: &LabelWriteTx<'_, '_>, record: &NonceRecord) -> Option<ReviewState>;
    fn authorize(
        &self,
        tx: &LabelWriteTx<'_, '_>,
        action: &Action<'_>,
        state: &ReviewState,
    ) -> bool;
    fn apply(&mut self, tx: &mut LabelWriteTx<'_, '_>, action: &Action<'_>) -> Result<(), Refusal>;
}

struct Approval<'a, 'b, 'c, H> {
    tx: &'a mut LabelWriteTx<'b, 'c>,
    record: &'a NonceRecord,
    handler: &'a mut H,
}

impl<H: Handler> Transaction for Approval<'_, '_, '_, H> {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        (nonce == self.record.nonce).then(|| self.record.clone())
    }

    fn current(&self, record: &NonceRecord) -> Option<ReviewState> {
        self.handler.current(self.tx, record)
    }

    fn authorize(&self, action: &Action<'_>, state: &ReviewState) -> bool {
        self.handler.authorize(self.tx, action, state)
    }

    fn consume_and_apply(&mut self, action: &Action<'_>) -> Result<(), Refusal> {
        let claim = ConsumedClaim {
            class: self.record.claim_class,
            id: Sha256::digest(action.intent_id).into(),
        };
        self.tx
            .record_consumed_claim(claim)
            .map_err(|error| match error {
                Error::Write("claim already consumed in this class") => Refusal::Replay,
                _ => Refusal::Commit,
            })?;
        self.handler.apply(self.tx, action)
    }
}

/// A failed handler or failed store commit rolls back the nonce as well.
/// The caller publishes the handler's result only after this returns success.
pub fn commit_review(
    store: &mut Store,
    labels: &mut LabelStore,
    record: &NonceRecord,
    request: Request<'_>,
    handler: &mut impl Handler,
) -> Result<(), Refusal> {
    let mut refusal = Refusal::Commit;
    labels
        .write(store, |tx| {
            commit(
                &Crypto,
                &mut Approval {
                    tx,
                    record,
                    handler,
                },
                request,
            )
            .map_err(|reason| {
                refusal = reason;
                Error::Write("review refused")
            })
        })
        .map_err(|_| refusal)
}
