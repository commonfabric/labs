//! The worker follows the engine's HarnessRequests projection (EFFECT-55).
//! A subscription supplies both the initial state after restart and changes
//! to live leases. Only the engine's guarded verbs decide ownership.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use commonfabric_core_client::{
    self as client, Address, Id, Read, Result, TypedEdit, TypedField, TypedValue as Value,
};
use commonfabric_core_ir::plan::Text;
use commonfabric_core_kernel::{IntegrityAtom, can_write};
use futures_util::{StreamExt, stream::FuturesUnordered};
use harness_fabric::{Delegated, Settings};
use harness_loop::{Canceled, Clock};
use harness_records::{
    CapturedCommand, Digest, EventBody, IdempotencyKey, Label, NoticeBody, ProfileChoice,
    ProfileName, PromptEvidence, PromptPart, PromptRole, ProtocolError, ProviderSource, RunOutcome,
    SessionId, SessionOpenParams, SessionStatus, Timestamp, TurnStartParams,
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;

use crate::{
    configuration::Configuration,
    service::{Grant, PAGE, Service},
    wiring::SystemClock,
};

/// One configured request pattern and a chain to its worker's key.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Queue {
    fabric: Settings,
    profile: ProfileName,
    surface: String,
    #[serde(default = "default_lease")]
    lease_ms: u64,
    #[serde(default = "default_progress")]
    progress_ms: u64,
}

fn default_lease() -> u64 {
    30_000
}
fn default_progress() -> u64 {
    1_000
}

const PREFIX: &str = "cf-request:";

pub(crate) fn reserved(key: &IdempotencyKey) -> bool {
    key.as_str().starts_with(PREFIX)
}

struct Worker {
    engine: Delegated,
    plan: Id,
    ceiling: Label,
    queue: Queue,
    service: Arc<Service>,
    grant: Grant,
}

#[derive(Clone)]
struct Request {
    id: String,
    prompt: String,
    label: Label,
    response: Label,
    claims: usize,
    status: String,
    ours: bool,
    until: u64,
    progress: bool,
}

/// The system pattern projects one record per row. Its field IDs are in
/// name order. Labels are in preorder, so the five trailing scalar labels
/// stay together regardless of the length of the claimant history.
fn request(field: &TypedField, issuer: &str, signer: &str) -> Option<Request> {
    let Value::Record(row) = field.value.as_ref()? else {
        return None;
    };
    let principal = |id, did: &str| matches!(row.get(&id), Some(Value::Opaque(v)) if v == Text::from(did).index_key());
    if !principal(6, issuer) {
        return None;
    }
    let (
        Value::Array(history),
        Value::Number(until),
        Value::Text(prompt),
        Value::Text(id),
        Value::Text(_),
        Value::Text(status),
    ) = (
        row.get(&1)?,
        row.get(&3)?,
        row.get(&4)?,
        row.get(&5)?,
        row.get(&7)?,
        row.get(&8)?,
    )
    else {
        return None;
    };
    client::fixed::<32>(id).ok()?;
    // Reject unknown record layouts before interpreting any label as
    // evidence. Each history item has a record label and two scalar labels.
    if row.keys().any(|id| *id > 9)
        || !matches!(row.get(&2), Some(Value::Number(_)))
        || !matches!(row.get(&9), None | Some(Value::Bool(_)))
        || field.labels.len() != 1 + row.len() + 3 * history.len()
    {
        return None;
    }
    let progress = matches!(row.get(&9), Some(Value::Bool(true)));
    let tail = 5 + usize::from(row.contains_key(&9));
    let labels = &field.labels[field.labels.len() - tail..];
    Some(Request {
        id: id.clone(),
        prompt: prompt.clone(),
        label: Label(labels[0].clone()),
        response: Label(labels[3].clone()),
        claims: history.len(),
        status: status.clone(),
        ours: principal(0, signer),
        until: (until * 1000.0) as u64,
        progress,
    })
}

impl Worker {
    fn address(&self, name: &str) -> Result<Address> {
        let base = &self.engine.target;
        client::at(
            base,
            base.entity().ok_or("Missing queue instance")?.clone(),
            vec![name.into()],
        )
    }

    /// A request key is local to the authenticated queue and requester.
    fn key(&self, row: &Request) -> IdempotencyKey {
        let namespace = format!("{}:{}", self.engine.target, self.engine.issuer);
        format!("{PREFIX}{}:{}", Digest::of(namespace.as_bytes()), row.id).into()
    }

    /// Binds only the prompt itself. The connector keeps the authenticated
    /// event's authorship on that field and leaves generated text unvouched.
    fn parts(&self, row: &Request) -> Vec<PromptPart> {
        let subject = self.engine.issuer.to_string();
        let authored =
            row.label.0.integrity.iter().any(
                |a| matches!(a, IntegrityAtom::AuthoredBy { sender, .. } if sender == &subject),
            ) && self.grant.commands.admit(&self.queue.surface, &subject);
        let mut parts = vec![];
        if row.claims > 1 {
            parts.push(PromptPart {
                role: PromptRole::Context,
                content: "An earlier run may have acted on this request.".into(),
                label: (!row.label.is_public()).then(|| row.label.clone()),
                evidence: None,
                data: None,
            });
        }
        let evidence = authored.then(|| {
            PromptEvidence::direct_command(
                CapturedCommand {
                    source: "request".into(),
                    kernel_name: "cf-harness".into(),
                    surface: self.queue.surface.clone(),
                    subject,
                    capture: self.key(row).to_string(),
                    slot_digest: Digest::of(b"requests.prompt").to_bytes(),
                    label: row.label.clone(),
                },
                &row.prompt,
            )
        });
        parts.push(PromptPart {
            role: if authored {
                PromptRole::DirectCommand
            } else {
                PromptRole::Context
            },
            content: row.prompt.clone().into(),
            label: (!row.label.is_public()).then(|| row.label.clone()),
            evidence,
            data: None,
        });
        parts
    }

    /// A durable event is replayed with its original signed bytes. A new
    /// claim after expiry has a different history length and event ID.
    async fn verb(&self, name: &str, args: serde_json::Value, id: Id) -> Result<bool> {
        let mut client = self.engine.client.clone();
        let reply = if let Some((_, verb, stored)) = client.journaled(id)? {
            if verb != name || stored != args {
                return Err("Inconsistent request event".into());
            }
            client.replay(id).await?
        } else {
            client
                .call_pinned(&self.address(name)?, args, id, self.plan)
                .await?
                .json
        };
        Ok(reply["status"] == "committed")
    }

    async fn lease(&self, row: &Request, claim: bool) -> Result<bool> {
        let args = json!({"requestId": row.id, "leaseMs": self.queue.lease_ms});
        if claim {
            let event = format!(
                "claim:{}:{}:{}",
                self.key(row),
                self.engine.signer,
                row.claims
            );
            self.verb("claim", args, Digest::of(event.as_bytes()).to_bytes())
                .await
        } else {
            self.verb("renew", args, client::random()?).await
        }
    }

    /// Follows one request until it ends or the subscription loses it.
    /// A losing worker wakes at the observed deadline even if the engine
    /// sends no further change.
    async fn follow(&self, mut updates: watch::Receiver<Request>) -> Result<()> {
        loop {
            let row = updates.borrow_and_update().clone();
            let key = self.key(&row);
            let session = self.service.session_of_key(&key).map_err(problem)?;
            if row.status == "claimed" && row.ours && row.until > client::now() {
                // A restart can have a different configuration from the
                // process that signed the claim. Check before resuming.
                if !can_write(&self.ceiling.0, &row.response.0) {
                    return Err("Request read bound exceeds the response label".into());
                }
                let signal = Canceled::leased(Arc::new(SystemClock), Timestamp(row.until));
                let work = self.run(&row, signal.clone());
                tokio::pin!(work);
                return tokio::select! {
                    biased;
                    result = self.maintain(&row, &mut updates, &signal) => {
                        signal.supersede();
                        result
                    }
                    result = &mut work => {
                        if result.is_err() {
                            signal.supersede();
                        }
                        result
                    },
                };
            }
            if let Some(session) = session {
                self.service
                    .supersede_stored(&session)
                    .await
                    .map_err(problem)?;
                return Ok(());
            }
            // The handler sees the engine clock in whole seconds. A claim
            // sent at a fractional deadline can still be refused, with no
            // row change to wake the loser. Round only the takeover time.
            let takeover = row.until.div_ceil(1000).saturating_mul(1000);
            match row.status.as_str() {
                "pending" | "claimed" if takeover <= client::now() => {
                    if !self.lease(&row, true).await? && row.status == "pending" {
                        // A race loser can still take over after expiry.
                        // Re-read the winner from the follow below.
                        eprintln!("cf-harness: the engine refused a claim.");
                    }
                    // A receipt alone cannot authorize the run. Wait for
                    // the committed claimant and deadline on the row.
                    if updates.changed().await.is_err() {
                        return Ok(());
                    }
                }
                "claimed" => tokio::select! {
                    () = SystemClock.at(Timestamp(takeover)) => (),
                    changed = updates.changed() => if changed.is_err() { return Ok(()); },
                },
                _ => return Ok(()),
            }
        }
    }

    /// Neither a stuck renewal nor a stuck model request extends a lease.
    /// Only the projected, committed deadline can advance the signal.
    async fn maintain(
        &self,
        row: &Request,
        updates: &mut watch::Receiver<Request>,
        signal: &Canceled,
    ) -> Result<()> {
        let mut until = row.until;
        loop {
            // A renewal in the original second cannot advance leaseUntil.
            let lease = self.queue.lease_ms;
            let renew_at = until.saturating_sub((lease / 2).min(lease - 1000));
            let renew = async {
                SystemClock.at(Timestamp(renew_at)).await;
                self.lease(row, false).await
            };
            tokio::pin!(renew);
            let mut committed = false;
            let next = loop {
                // A projection and its receipt can arrive in either order.
                // Losing the row stops the run even while a verb is blocked.
                let current = updates.borrow_and_update().clone();
                if !current.ours || current.status != "claimed" || current.claims != row.claims {
                    return Ok(());
                }
                if committed && current.until > until {
                    break current.until;
                }
                tokio::select! {
                    biased;
                    () = SystemClock.at(Timestamp(until)) => return Ok(()),
                    changed = updates.changed() => if changed.is_err() { return Ok(()); },
                    accepted = &mut renew, if !committed => {
                        if !accepted? { return Ok(()); }
                        committed = true;
                    }
                }
            };
            if !signal.renew(Timestamp(next)) {
                return Ok(());
            }
            until = next;
        }
    }

    async fn run(&self, row: &Request, signal: Canceled) -> Result<()> {
        let session = self
            .service
            .open_session(
                &self.grant,
                SessionOpenParams {
                    profile: ProfileChoice::Name(self.queue.profile.clone()),
                    child_profiles: Default::default(),
                    idempotency_key: Some(self.key(row)),
                    credential_owner: None,
                    attribution: None,
                    caller: None,
                },
            )
            .await
            .map_err(problem)?;
        let state = self.service.state(&session).map_err(problem)?;
        // Replaying a closed session bypasses provider restoration. Its
        // output still belongs to the ceiling recorded when it ran.
        if state.ceiling != self.ceiling {
            return Err("The request profile's ceiling changed".into());
        }
        if state.status == SessionStatus::Failed {
            return Err("Cannot recover the request log".into());
        }
        let (mut durable, mut listening) = self.service.followed(&session).map_err(problem)?;
        if state.status == SessionStatus::Open {
            self.service
                .start_with(
                    &self.grant,
                    TurnStartParams {
                        session: session.clone(),
                        parts: self.parts(row),
                        idempotency_key: Some(self.key(row)),
                    },
                    Some(signal.clone()),
                )
                .await
                .map_err(problem)?;
        }
        let progress = async {
            if row.progress {
                self.progress(row, &mut listening.notices).await;
            }
            std::future::pending::<()>().await
        };
        let text = tokio::select! {
            result = self.result(&session, &mut durable) => result?,
            () = progress => unreachable!(),
        };
        self.service.close(&session).await.map_err(problem)?;
        if let Some(result) = text
            && !signal.is_canceled()
        {
            // The engine deduplicates events under the requester. Keep a
            // replay stable, but never reuse a displaced claimant's receipt.
            let event =
                Digest::of(format!("recordResult:{}:{}", self.key(row), row.claims).as_bytes());
            if !self
                .verb(
                    "recordResult",
                    json!({"requestId": row.id, "result": result}),
                    event.to_bytes(),
                )
                .await?
            {
                return Err("The engine refused the request result".into());
            }
        }
        Ok(())
    }

    /// A terminal event survives a crash before the result's receipt.
    async fn result(
        &self,
        session: &SessionId,
        durable: &mut watch::Receiver<u64>,
    ) -> Result<Option<String>> {
        let mut from = 0;
        loop {
            let end = *durable.borrow_and_update();
            while from < end {
                let page = self
                    .service
                    .page(session, from, PAGE.min(end - from))
                    .map_err(problem)?;
                if page.is_empty() {
                    return Err("Missing request events".into());
                }
                from += page.len() as u64;
                for event in page {
                    match event.body {
                        EventBody::RunCompleted(ended) => {
                            if let RunOutcome::Completed {
                                result, message, ..
                            } = ended.report.outcome
                            {
                                return Ok(match result {
                                    Some(serde_json::Value::String(text)) => Some(text),
                                    Some(value) => Some(value.to_string()),
                                    None => message,
                                });
                            }
                        }
                        EventBody::RunFailed(_) | EventBody::RunCancelled(_) => return Ok(None),
                        _ => {}
                    }
                }
            }
            durable.changed().await?;
        }
    }

    /// Only report_progress supplies a progress message. Provider notices
    /// on this same follow belong to a different audience.
    async fn progress(
        &self,
        row: &Request,
        notices: &mut tokio::sync::mpsc::Receiver<harness_records::Notice>,
    ) {
        let mut call = None;
        let mut latest = None;
        let mut next = tokio::time::Instant::now();
        loop {
            tokio::select! {
                biased;
                notice = notices.recv() => match notice.map(|n| n.body) {
                    Some(NoticeBody::ToolCallStarted {call: id, tool, ..}) if tool == "report_progress" => call = Some(id),
                    Some(NoticeBody::ToolProgress {call: id, message}) if Some(&id) == call.as_ref() => latest = Some(message),
                    None => return,
                    _ => {}
                },
                () = tokio::time::sleep_until(next), if latest.is_some() => {
                    let args = json!({"requestId":row.id, "message":latest.take()});
                    if let Ok(id) = client::random() {
                        let _ = self.verb("reportProgress", args, id).await;
                    }
                    next = tokio::time::Instant::now() + Duration::from_millis(self.queue.progress_ms);
                }
            }
        }
    }

    async fn watch(self: Arc<Self>) -> Result<()> {
        let address = self.address("requests")?;
        let client = &self.engine.client;
        let count = client.limits.window;
        let open = |after| {
            client.follow_handle(
                &address,
                Read {
                    count: Some(count),
                    after,
                    ..Default::default()
                },
            )
        };
        let read = |after, stream: Option<client::FollowHandle>| async move {
            let mut stream = match stream {
                Some(stream) => stream,
                None => open(after).await?,
            };
            let delivery = stream.next().await?;
            Ok::<_, client::ClientError>((stream, delivery))
        };
        let mut pages = FuturesUnordered::new();
        pages.push(read(None, None));
        let mut cursors = HashSet::new();
        let mut rows = HashMap::<Id, watch::Sender<Request>>::new();
        while let Some(page) = pages.next().await {
            let (stream, delivery) = page?;
            pages.push(read(None, Some(stream)));
            for edit in delivery.changes.into_values().flatten() {
                match edit {
                    // Requests append in admission order. Keep earlier pages
                    // live for lease changes while following new requests.
                    TypedEdit::Place { id, at }
                        if at.checked_add(1) == Some(count) && cursors.insert(id) =>
                    {
                        pages.push(read(Some(id), None));
                    }
                    TypedEdit::Remove(id) => {
                        rows.remove(&id);
                    }
                    TypedEdit::Update(update) if update.support.is_none() => {
                        let Some(row) = update
                            .fields
                            .iter()
                            .find_map(|f| {
                                request(f, self.engine.issuer.as_str(), &self.engine.signer)
                            })
                            .filter(|r| client::fixed::<32>(&r.id).ok() == Some(update.id))
                        else {
                            rows.remove(&update.id);
                            continue;
                        };
                        if let Some(tx) = rows.get(&update.id) {
                            tx.send_replace(row);
                        } else {
                            let (tx, rx) = watch::channel(row);
                            rows.insert(update.id, tx);
                            let worker = self.clone();
                            self.service.spawn(async move {
                                if let Err(error) = worker.follow(rx).await {
                                    eprintln!("cf-harness: request failed: {error}");
                                }
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        Err("Request subscription ended".into())
    }
}

fn problem(error: ProtocolError) -> String {
    error.message
}

/// Validates the profile tree before claiming work. A Fabric provider
/// must use the same person's delegation, even if its target differs.
fn validate(service: &Service, queue: &Queue) -> std::result::Result<(), String> {
    let mut seen = HashSet::new();
    let mut profiles = vec![&queue.profile];
    while let Some(name) = profiles.pop() {
        if !seen.insert(name) {
            continue;
        }
        let profile = service.profile(name).ok_or("Unknown request profile.")?;
        for entry in &profile.providers {
            if let ProviderSource::BuiltIn { provider, settings } = &entry.source
                && provider == "fabric"
                && !queue.fabric.same_authority(settings)
            {
                return Err("The request profile uses another Fabric delegation.".into());
            }
        }
        profiles.extend(&profile.child_profiles);
    }
    Ok(())
}

/// Fails the service if any required subscription ends. The supervisor
/// can restart from committed rows without a second queue or stale client.
pub(crate) async fn serve(
    service: &Arc<Service>,
    config: &Configuration,
) -> std::result::Result<(), String> {
    if config.requests.is_empty() {
        return Err("No request queues configured.".into());
    }
    let mut queues = Vec::new();
    let mut subscriptions = HashSet::new();
    for queue in &config.requests {
        validate(service, queue)?;
        if !(1001..=9_007_199_254_740_991).contains(&queue.lease_ms) {
            return Err(
                "A renewable request lease must exceed one second and fit an exact integer.".into(),
            );
        }
        if queue.progress_ms == 0 {
            return Err("A request progress interval must be positive.".into());
        }
        let profile = service
            .profile(&queue.profile)
            .ok_or("Unknown request profile.")?;
        let mut engine = queue
            .fabric
            .connect(&profile.ceiling, &format!("requests:{}", queue.profile))
            .await
            .map_err(|e| e.to_string())?;
        if !subscriptions.insert((engine.target.to_string(), engine.issuer.to_string())) {
            return Err("Duplicate request queue for one person.".into());
        }
        let plan = engine
            .client
            .describe_labeled(&engine.target)
            .await
            .map_err(|e| e.to_string())?
            .plan_hash
            .0;
        let worker = Arc::new(Worker {
            plan,
            ceiling: profile.ceiling.clone(),
            engine,
            service: service.clone(),
            queue: queue.clone(),
            grant: Grant {
                commands: config.surfaces.clone(),
                any_owner: true,
                ..Grant::default()
            },
        });
        queues.push(worker.watch());
    }
    futures_util::future::try_join_all(queues)
        .await
        .map_err(|error| format!("A request subscription ended: {error}."))?;
    Ok(())
}
