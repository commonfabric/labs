//! Explicit public rule admission over the established authenticated peer channel.

use std::{collections::BTreeMap, io, sync::OnceLock};

use commonfabric_core_store::public_feed::{Change, MAX_HOPS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{DEADLINE, Peers, Response, Setup, exchange};
use crate::{App, Event, Failure, Result, sequencer::Sequencer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inbox {
    source_did: String,
    source_store: String,
    source_generation: u64,
    operation: String,
    target: String,
    workload: String,
    action: String,
    target_actor: String,
}

fn hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) struct Inboxes {
    routes: BTreeMap<(String, String), Inbox>,
    targets: OnceLock<BTreeMap<String, Sequencer>>,
}

impl Inboxes {
    pub(super) fn new(inboxes: Vec<Inbox>) -> Setup<Self> {
        if inboxes.len() > 256 {
            return Err("Too many peer rule inbox grants".into());
        }
        let mut routes = BTreeMap::new();
        let mut owners = BTreeMap::new();
        for inbox in inboxes {
            let local_name = |part: &str| {
                !part.is_empty()
                    && part.len() <= 64
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            };
            if !inbox.source_did.starts_with("did:key:z")
                || inbox.source_did.len() > 96
                || uuid::Uuid::parse_str(&inbox.source_store).is_err()
                || uuid::Uuid::parse_str(&inbox.target_actor).is_err()
                || inbox.source_generation == 0
                || !hex_digest(&inbox.operation)
                || !crate::directory::valid_name(&inbox.target)
                || !local_name(&inbox.workload)
                || !local_name(&inbox.action)
                || owners
                    .insert(
                        inbox.source_store.clone(),
                        (inbox.source_did.clone(), inbox.source_generation),
                    )
                    .is_some_and(|owner| {
                        owner != (inbox.source_did.clone(), inbox.source_generation)
                    })
                || routes
                    .insert((inbox.source_did.clone(), inbox.operation.clone()), inbox)
                    .is_some()
            {
                return Err("Invalid peer public-rule inbox grant".into());
            }
        }
        Ok(Self {
            routes,
            targets: OnceLock::new(),
        })
    }

    pub(super) async fn receive(&self, peer: &str, offer: Offer) -> Response {
        let fail = |status, kind| Response {
            version: 1,
            status,
            result: json!({"kind":kind}),
        };
        let Some(route) = self.routes.get(&(peer.to_owned(), offer.operation.clone())) else {
            return fail(403, "refused");
        };
        if offer.version != 1
            || offer.kind != "public-rule"
            || offer.source != route.source_store
            || offer.generation != route.source_generation
            || offer.target != route.target
            || offer.actor != route.target_actor
            || offer.workload != route.workload
            || offer.action != route.action
            || offer.position <= 0
            || !(1..=MAX_HOPS).contains(&offer.hops)
            || offer.payload.len() > 32 * 1024
        {
            return fail(403, "refused");
        }
        let Ok(Value::Object(args)) = serde_json::from_slice::<Value>(&offer.payload) else {
            return fail(400, "invalid");
        };
        if args.len() > 16
            || args
                .values()
                .any(|value| !(value.is_string() || value.is_boolean() || value.is_i64()))
        {
            return fail(400, "invalid");
        }
        let Some(sequencer) = self
            .targets
            .get()
            .and_then(|targets| targets.get(&route.target))
        else {
            return fail(503, "unavailable");
        };
        let Ok(fingerprint) = offer.fingerprint() else {
            return fail(400, "invalid");
        };
        let event = Event {
            id: uuid::Uuid::new_v4(),
            workload: route.workload.clone(),
            action: route.action.clone(),
            args: Value::Object(args),
            instance: None,
        };
        let Ok(turn) = sequencer
            .submit_public_rule(event, offer.into_inbox(peer))
            .await
        else {
            return fail(503, "unavailable");
        };
        // Receipt status is enough to stop a retry. The target's viewer
        // projection and failure details never travel to the source.
        Response {
            version: 1,
            status: 200,
            result: json!({"kind":"public-rule-receipt","fingerprint":fingerprint,"status":turn.status}),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Offer {
    version: u8,
    kind: String,
    generation: u64,
    source: String,
    position: i64,
    ordinal: u32,
    target: String,
    operation: String,
    actor: String,
    workload: String,
    action: String,
    hops: u32,
    payload: Vec<u8>,
}

impl Offer {
    fn fingerprint(&self) -> std::result::Result<String, serde_json::Error> {
        Ok(crate::store::hash(&serde_json::to_vec(self)?))
    }

    fn into_inbox(self, peer: &str) -> Change {
        // Keep the durable deduplication key unchanged. Include the transport
        // authority and generation in the content bound to that key.
        let operation = crate::store::hash(
            format!(
                "cf-public-rule-peer-v1/{peer}/{}/{}",
                self.generation, self.operation
            )
            .as_bytes(),
        );
        Change {
            source: self.source,
            position: self.position,
            ordinal: self.ordinal,
            target: self.target,
            operation,
            actor: self.actor,
            hops: self.hops,
            payload: self.payload,
        }
    }
}

impl Peers {
    pub(crate) fn attach_rule_targets(&self, apps: &BTreeMap<String, App>) -> Setup<()> {
        let mut targets = BTreeMap::new();
        for route in self.public_rules.routes.values() {
            let app = apps
                .get(&route.target)
                .ok_or("Public rule inbox requires a local space")?;
            targets.insert(route.target.clone(), app.sequencer.clone());
        }
        self.public_rules
            .targets
            .set(targets)
            .map_err(|_| "Public rule inbox already attached".into())
    }

    pub(crate) fn rule_peer(&self, space: &str, link: &str) -> Option<&str> {
        self.imports
            .get(&(space.to_owned(), link.to_owned()))
            .map(|link| link.config.source_did.as_str())
    }

    pub(crate) async fn deliver_public_rule(
        &self,
        space: &str,
        link: &str,
        generation: u64,
        change: &Change,
        rule: &crate::rules::Rule,
    ) -> Result<Value> {
        let link = self
            .imports
            .get(&(space.to_owned(), link.to_owned()))
            .ok_or_else(|| Failure::new(503, "Remote public rule unavailable"))?;
        let offer = Offer {
            version: 1,
            kind: "public-rule".into(),
            generation,
            source: change.source.clone(),
            position: change.position,
            ordinal: change.ordinal,
            target: change.target.clone(),
            operation: change.operation.clone(),
            actor: change.actor.clone(),
            workload: rule.target_workload.clone(),
            action: rule.target_action.clone(),
            hops: change.hops,
            payload: change.payload.clone(),
        };
        let fingerprint = offer.fingerprint()?;
        let mut cached = link.socket.lock().await;
        let previous = cached.take();
        let offered = timeout(DEADLINE, async {
            let mut socket = match previous {
                Some(socket) => socket,
                None => self.connect(link).await?,
            };
            let response = exchange(&mut socket, &offer).await?;
            Ok::<_, io::Error>((response, socket))
        })
        .await;
        let Ok(Ok((reply, socket))) = offered else {
            return Err(Failure::new(503, "Remote public rule receipt unavailable"));
        };
        *cached = Some(socket);
        if reply.version != 1
            || reply.status != 200
            || reply.result["kind"] != "public-rule-receipt"
            || reply.result["fingerprint"] != fingerprint
        {
            return Err(Failure::new(503, "Remote public rule outcome unconfirmed"));
        }
        let status = reply.result["status"]
            .as_u64()
            .filter(|status| (200..300).contains(status) || (400..500).contains(status))
            .ok_or_else(|| Failure::new(503, "Invalid remote public rule receipt"))?;
        Ok(if status < 300 {
            json!({"status":status,"reply":{"ok":true}})
        } else {
            json!({"status":status,"reply":{"ok":false,"error":{"code":status}}})
        })
    }
}
