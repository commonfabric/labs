//! In-process access to exported values and ordinary verbs on the reader's
//! lease. Export feeds buffer ordered changes. Local feeds sample on demand.

use super::*;
use commonfabric_core_client::{OutputWindow, StoredLease};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

// A slow consumer can resume after several reconnects. Only a follow
// belongs to a lease. One-shot replies can outlive their producer.
type Packet = (Option<std::sync::Weak<()>>, J, Option<StoredLease>);

struct Publisher {
    channel: channel::Sender<Packet>,
    lease: Option<Arc<()>>,
    /// The server ended a follow, and has delivered nothing since.
    refused: Cell<bool>,
}

impl Publisher {
    fn try_send(&self, value: J) -> Result<()> {
        self.channel
            .try_send((self.lease.as_ref().map(Arc::downgrade), value, None))?;
        Ok(())
    }

    /// Whether to ask once more for an export that the server refused. It ends
    /// a follow in the same way for an update of the pattern and for lost
    /// access, and only the next answer tells which it was.
    fn asks_again(&self, error: &ClientError) -> bool {
        matches!(error, ClientError::NotFound(_)) && !self.refused.replace(true)
    }

    async fn reconnect(&mut self) -> Result<()> {
        let lease = Arc::new(());
        let next = Arc::downgrade(&lease);
        self.lease = Some(lease);
        // A full queue of retired observations will drain without displaying them.
        self.channel
            .send((Some(next), json!({"status":"reconnecting"}), None))
            .await?;
        Ok(())
    }
}

pub(super) struct Request {
    input: J,
    output: Publisher,
    settlement: Option<Session>,
    invalid: Arc<AtomicBool>,
    closed: oneshot::Receiver<()>,
}

/// A single consumer can block on the next change while another thread cancels.
pub struct Feed {
    _session: Session,
    source: Source,
    cancelled: AtomicBool,
}

enum Source {
    Export(ExportFeed),
    Queue {
        input: Mutex<QueueInput>,
        wake: mpsc::SyncSender<()>,
    },
}

struct QueueInput {
    watch: Option<Box<commonfabric_core_client::QueueWatch>>,
    closed: mpsc::Receiver<()>,
}

struct ExportFeed {
    input: Mutex<channel::Receiver<Packet>>,
    invalid: Arc<AtomicBool>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    wake: channel::WeakSender<Packet>,
}

impl Feed {
    pub fn receive(&self) -> Option<J> {
        let export = match &self.source {
            Source::Queue { input, .. } => return self.receive_queue(&mut *input.lock().ok()?),
            Source::Export(export) => export,
        };
        let mut input = export.input.lock().ok()?;
        if self.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let value = loop {
            let Some((lease, value, stored)) = input.blocking_recv() else {
                break None;
            };
            // A completed read has no lease to withdraw. Recheck the
            // login if its reply sat in the queue through a sign-out.
            if lease.is_none()
                && self
                    ._session
                    .replica
                    .as_ref()
                    .is_some_and(|r| !r.check_login())
            {
                input.close();
                while input.try_recv().is_ok() {}
                break None;
            }
            if self._session.ensure_open().is_err() {
                continue;
            }
            if lease.is_none_or(|lease| lease.upgrade().is_some()) {
                if let Some(held) = stored
                    && self
                        ._session
                        .replica
                        .as_ref()
                        .is_none_or(|r| !held.is_current(&r.store))
                {
                    continue;
                }
                break Some(value);
            }
        };
        if self.cancelled.load(Ordering::Acquire) {
            return None;
        }
        if export.invalid.swap(false, Ordering::AcqRel) {
            input.close();
            while input.try_recv().is_ok() {}
            return Some(json!({"status":"withdrawn"}));
        }
        value
    }

    // Run on the application's blocking receive thread. Read on demand
    // so a suspended consumer never replays a backlog of old summaries.
    fn receive_queue(&self, input: &mut QueueInput) -> Option<J> {
        while !self.cancelled.load(Ordering::Acquire) {
            let snapshot = input.watch.as_mut()?.poll();
            if self.cancelled.load(Ordering::Acquire) {
                return None;
            }
            if self._session.ensure_open().is_err()
                || self._session.data.is_closed()
                || snapshot.is_err()
            {
                input.watch.take();
                return Some(json!({"status":"withdrawn"}));
            }
            if let Ok(Some(calls)) = snapshot {
                return Some(json!({"status":"current","calls":calls}));
            }
            if !matches!(
                input
                    .closed
                    .recv_timeout(std::time::Duration::from_millis(250)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                return None;
            }
        }
        None
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        match &self.source {
            Source::Queue { wake, .. } => {
                let _ = wake.try_send(());
            }
            Source::Export(export) => {
                if let Some(queue) = export.wake.upgrade() {
                    let _ = queue.try_send((None, J::Null, None));
                }
                if let Ok(mut stop) = export.stop.lock() {
                    stop.take();
                }
            }
        }
    }
}

impl Session {
    /// Opens a read, follow, describe or ordinary call. The address names an
    /// exported value or verb. Only the trusted application has this API.
    pub fn request(&self, input: J) -> io::Result<Feed> {
        self.ensure_open()?;
        if input["op"] == "follow-queued" {
            let replica = self
                .replica
                .as_ref()
                .ok_or_else(|| io::Error::other("Replica not enabled"))?;
            let (wake, closed) = mpsc::sync_channel(1);
            let input = Mutex::new(QueueInput {
                watch: Some(Box::new(replica.store.watch_calls())),
                closed,
            });
            return Ok(Feed {
                _session: self.clone(),
                source: Source::Queue { input, wake },
                cancelled: AtomicBool::new(false),
            });
        }
        let (output, rx) = channel::channel(8);
        let (stop, closed) = oneshot::channel();
        let invalid = Arc::new(AtomicBool::new(false));
        let wake = output.downgrade();
        let output = Publisher {
            channel: output,
            lease: (input["op"] == "follow").then(|| Arc::new(())),
            refused: Cell::new(false),
        };
        self.data
            .try_send(Request {
                settlement: (input["op"] == "call").then(|| self.clone()),
                input,
                output,
                invalid: invalid.clone(),
                closed,
            })
            .map_err(|_| io::Error::other("Session unavailable"))?;
        Ok(Feed {
            _session: self.clone(),
            source: Source::Export(ExportFeed {
                input: Mutex::new(rx),
                wake,
                invalid,
                stop: Mutex::new(Some(stop)),
            }),
            cancelled: AtomicBool::new(false),
        })
    }
}

// A lease can retire the whole local task set before dispatch returns.
// Invalidate any queued follow images before its sender is dropped.
struct WithdrawOnDrop(Arc<AtomicBool>);

impl Drop for WithdrawOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Request {
    pub(super) async fn run(self, ready: Lease, replica: Option<Replica>) {
        let Self {
            input,
            mut output,
            invalid,
            settlement,
            closed,
        } = self;
        let call = settlement.is_some();
        let _withdraw = (input["op"] == "follow").then(|| WithdrawOnDrop(invalid.clone()));
        // Once dispatched a verb must settle in the journal even if the
        // view that submitted it disappears.
        let result = tokio::select! {
            biased;
            _ = closed, if !call => return,
            result = dispatch(ready,replica,&input,&mut output) => result,
        };
        drop(settlement);
        if result.is_err() {
            invalid.store(true, Ordering::Release);
        }
    }
}

// One sender per live lease. A single notification covers any number of
// new calls. A deferred head wakes on its own even after a restart.
pub(super) async fn resume(mut client: Client, mut wake: channel::Receiver<()>) {
    use std::time::Duration;
    while client.is_connected() {
        let delay = match client.send_queued_with_retry().await {
            Ok(Some(result))
                if matches!(
                    result.json["status"].as_str(),
                    Some("busy" | "admitted" | "not-recorded")
                ) =>
            {
                Some(Duration::from_millis(
                    result.json["retry_after_ms"]
                        .as_u64()
                        .unwrap_or(0)
                        .max(2000),
                ))
            }
            Ok(Some(_)) => continue,
            Err(error) => ClientError::classify(error)
                .is_timeout()
                .then_some(Duration::from_secs(2)),
            Ok(None) => None,
        };
        tokio::select! {
            signal = wake.recv() => if signal.is_none() { return; },
            _ = tokio::time::sleep(delay.unwrap_or_default()), if delay.is_some() => (),
        }
    }
}

async fn dispatch(
    mut source: Lease,
    replica: Option<Replica>,
    req: &J,
    out: &mut Publisher,
) -> Result<()> {
    if matches!(req["op"].as_str(), Some("queue" | "queued" | "dismiss")) {
        let storage = replica.ok_or("Replica not enabled")?;
        if req["op"] == "dismiss" {
            let id = hex::decode(req["event"].as_str().ok_or("Missing event")?)?
                .as_slice()
                .try_into()?;
            storage.dismiss_call(id)?;
            if let Some(live) = source.borrow().as_ref() {
                let _ = live.queue.try_send(());
            }
            out.try_send(json!({"status":"dismissed"}))?;
        } else if req["op"] == "queued" {
            out.try_send(json!({"status":"current","calls":storage.queued_calls()?}))?;
        } else {
            let address = parse_lenient(req["address"].as_str().ok_or("Missing export")?, None)?;
            let mut after = Vec::new();
            if let Some(ids) = req.get("after") {
                let ids = ids
                    .as_array()
                    .filter(|ids| ids.len() <= 32)
                    .ok_or("Expected a list of queued events")?;
                for id in ids {
                    after.push(
                        hex::decode(id.as_str().ok_or("Expected an event")?)?
                            .as_slice()
                            .try_into()?,
                    );
                }
            }
            let response =
                match storage.enqueue_call_after(&address, &req["args"], random()?, &after) {
                    Ok(reply) => reply,
                    Err(error) => {
                        let reason = match ClientError::classify(error) {
                            ClientError::Usage(reason) => reason,
                            ClientError::Io(error)
                                if error.kind() == io::ErrorKind::StorageFull =>
                            {
                                "Offline call queue is full".into()
                            }
                            error => return Err(error.into()),
                        };
                        return out.try_send(json!({"status":"refused","reason":reason}));
                    }
                };
            if let Some(live) = source.borrow().as_ref() {
                let _ = live.queue.try_send(());
            }
            out.try_send(response)?;
        }
        return Ok(());
    }
    loop {
        let result = serve(&mut source, replica.as_ref(), req, out).await;
        if req["op"] != "follow" {
            return result;
        }
        let Err(error) = result else { return Ok(()) };
        let error = ClientError::classify(error);
        let lost = matches!(error, ClientError::Unreachable(_) | ClientError::Timeout);
        if !lost && !out.asks_again(&error) {
            return Err(error.into());
        }
        // A retry never extends a live observation across leases.
        out.reconnect().await?;
        if lost {
            wait_for_rebind(&mut source).await?;
        }
    }
}

async fn serve(
    ready: &mut Lease,
    replica: Option<&Replica>,
    req: &J,
    out: &Publisher,
) -> Result<()> {
    let offline = ready.borrow().is_none();
    if matches!(req["op"].as_str(), Some("call" | "prepare"))
        && offline
        && tokio::time::timeout(std::time::Duration::from_secs(3), connected(ready))
            .await
            .is_err()
    {
        out.try_send(json!({"status":"offline"}))?;
        return Ok(());
    }
    let stored = if req["op"] == "follow" {
        if let Some(replica) = replica {
            let address = parse_lenient(req["address"].as_str().ok_or("Missing export")?, None)?;
            let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
            let options = options(req)?;
            let store = replica.clone();
            while_offline(ready, async move {
                tokio::task::spawn_blocking(move || store.load(&address, &args, &options)).await?
            })
            .await?
        } else {
            None
        }
    } else {
        None
    };
    if let Some(cache) = stored {
        let storage = replica.ok_or("Missing replica")?;
        let (mut snapshot, held) = cache.into_parts();
        snapshot["expiresMs"] = json!(held.expires_ms());
        out.channel.try_send((
            out.lease.as_ref().map(Arc::downgrade),
            snapshot,
            Some(held.clone()),
        ))?;
        // Expiry includes time spent waiting for a baseline after reconnect.
        let (live_tx, mut live_rx) = oneshot::channel();
        let run = async {
            let mut client = connected(ready).await?;
            execute(&mut client, req, out, Some(live_tx)).await
        };
        tokio::pin!(run);
        tokio::select! {
            biased;
            result = &mut run => return result,
            Ok(()) = &mut live_rx => (),
            _ = expired(storage, &held) => {
                out.try_send(json!({"status":"reconnecting"}))?;
            }
        }
        drop(held);
        return run.await;
    }
    let mut client = connected(ready).await?;
    execute(&mut client, req, out, None).await
}

pub(super) async fn expired(store: &Replica, lease: &StoredLease) {
    let deadline = async {
        loop {
            let remaining = lease.expires_ms().saturating_sub(now_ms());
            if remaining == 0 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(remaining.min(500))).await
        }
    };
    // Other hosts may replace or remove this hold before its deadline.
    // SQLite contention must not delay the clock or another mount's paints.
    let replaced = async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let (store, lease) = (store.clone(), lease.clone());
            if !tokio::task::spawn_blocking(move || lease.is_current(&store))
                .await
                .unwrap_or(false)
            {
                return;
            }
        }
    };
    tokio::select! {
        _ = store.invalidated() => (),
        _ = deadline => (),
        _ = replaced => (),
    }
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_millis() as u64)
}

async fn connected(source: &mut Lease) -> Result<Client> {
    Ok(ready(source).await?.client)
}

fn options(req: &J) -> Result<Read> {
    Ok(Read {
        count: req
            .get("count")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?,
        after: req
            .get("after")
            .map(|v| -> Result<[u8; 32]> {
                Ok(hex::decode(v.as_str().ok_or("Missing cursor")?)?
                    .try_into()
                    .map_err(|_| "Invalid cursor")?)
            })
            .transpose()?,
        projection: req
            .get("projection")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?,
        ..Read::default()
    })
}

async fn execute(
    client: &mut Client,
    req: &J,
    out: &Publisher,
    mut live: Option<oneshot::Sender<()>>,
) -> Result<()> {
    let address = parse_lenient(req["address"].as_str().ok_or("Missing export")?, None)?;
    let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
    match req["op"].as_str() {
        Some("prepare") => {
            client.prepare_offline_call(&address).await?;
            out.try_send(json!({"status":"prepared"}))?;
        }
        Some("describe") => out.try_send(client.describe(&address).await?)?,
        Some("call" | "outcome") => {
            let (id, outcome) = if req["op"] == "call" {
                let id = random()?;
                (
                    id,
                    client
                        .call_labeled(&address, args, id, &mut |_| Ok(false))
                        .await,
                )
            } else {
                let id = hex::decode(args["event"].as_str().ok_or("Missing event")?)?
                    .try_into()
                    .map_err(|_| "Invalid event")?;
                let result = match client.queued_outcome(id).await? {
                    Some(outcome) => Ok(outcome),
                    None => client.outcome_labeled(id).await,
                };
                (id, result)
            };
            let response = match outcome {
                Ok(reply) => {
                    let mut value = reply.json;
                    value["resultLabel"] = serde_json::to_value(reply.result_label)?;
                    value["detailLabel"] = serde_json::to_value(reply.detail_label)?;
                    value["references"] = json!(reply.result_references);
                    value
                }
                Err(error) => match error.downcast::<commonfabric_core_client::Failure>() {
                    Ok(failure) => failure.0,
                    Err(_) => json!({"status":"uncertain"}),
                },
            };
            let mut response = response;
            response["event"] = json!(hex::encode(id));
            out.try_send(response)?;
        }
        Some("follow" | "read") => {
            let options = options(req)?;
            let mut image = OutputWindow::default();
            let once = req["op"] == "read";
            let mut follow = client.read_export(&address, &args, options, once).await?;
            loop {
                out.try_send(image.next(&mut follow).await?)?;
                out.refused.set(false);
                if let Some(tx) = live.take() {
                    let _ = tx.send(());
                }
                if once {
                    break;
                }
            }
        }
        _ => return Err("Unknown native operation".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(op: &str) -> (Feed, Request) {
        let (data, mut requests) = channel::channel(1);
        let session = Session {
            base: PathBuf::new(),
            open: channel::channel(1).0,
            web: channel::channel(1).0,
            data,
            replica: None,
        };
        let feed = session.request(json!({"op":op})).unwrap();
        (feed, requests.try_recv().unwrap())
    }

    #[test]
    fn reconnect_discards_unread_images_from_the_previous_lease() {
        let (feed, mut request) = request("follow");
        request
            .output
            .try_send(json!({"status":"current","rows":[1]}))
            .unwrap();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(request.output.reconnect())
            .unwrap();
        let current = json!({"status":"current","rows":[2]});
        request.output.try_send(current.clone()).unwrap();
        assert_eq!(feed.receive(), Some(json!({"status":"reconnecting"})));
        assert_eq!(feed.receive(), Some(current));
    }

    #[test]
    fn only_a_second_refusal_in_a_row_ends_a_feed() {
        let (_feed, request) = request("follow");
        let refused = ClientError::NotFound("not-found".into());
        assert!(request.output.asks_again(&refused));
        assert!(!request.output.asks_again(&refused));
        request.output.refused.set(false);
        assert!(request.output.asks_again(&refused));
        let other = ClientError::Protocol("Unexpected export binding".into());
        request.output.refused.set(false);
        assert!(!request.output.asks_again(&other));
    }

    #[test]
    fn a_disconnect_can_retry_unless_setup_lost_authority() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
        };
        let disconnected =
            || -> Result<()> { Err(io::Error::from(io::ErrorKind::ConnectionAborted).into()) };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        runtime.block_on(async {
            for accepted in [false, true] {
                let retention = Retention {
                    store: Replica::open(dir.path(), &credentials, None, [3; 32], 65536)?,
                    end: tokio::sync::watch::Sender::new(None),
                };
                let error = open_reader(&retention, |_| async { Ok(true) }, disconnected)
                    .await
                    .unwrap_err();
                assert!(ClientError::classify(error).is_unreachable());
                let error = open_reader(
                    &retention,
                    |replica| async move {
                        if !accepted {
                            replica.withdraw()?;
                        }
                        Ok(accepted)
                    },
                    || {
                        if accepted {
                            retention.store.withdraw()?;
                        }
                        disconnected()
                    },
                )
                .await
                .unwrap_err();
                assert_eq!(ClientError::classify(error).is_unreachable(), !accepted);
                if !accepted {
                    let error = open_reader(
                        &retention,
                        |_| async { panic!("Retired store") },
                        disconnected,
                    )
                    .await
                    .unwrap_err();
                    assert!(ClientError::classify(error).is_unreachable());
                }
            }
            Ok(())
        })
    }

    #[test]
    fn connecting_preempts_a_pending_offline_read() -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        runtime.block_on(async {
            let (tx, mut lease) = tokio::sync::watch::channel(None);
            let blocked = async {
                tx.send(Some(()))?;
                std::future::pending::<Result<Option<()>>>().await
            };
            let limit = std::time::Duration::from_secs(2);
            assert!(
                tokio::time::timeout(limit, while_offline(&mut lease, blocked))
                    .await??
                    .is_none()
            );
            let skipped = while_offline::<(), _>(&mut lease, async {
                panic!("A live screen tried to open SQLite")
            })
            .await?;
            assert!(skipped.is_none());
            Ok(())
        })
    }

    #[test]
    fn a_removed_hold_cannot_reach_a_sleeping_data_or_frame_reader() -> Result<()> {
        use commonfabric_core_client::Label;
        use commonfabric_core_identity::sha256;
        use commonfabric_core_store::replica::{Database, Output};

        // Seed a public window through a second connection. Both consumers
        // have already buffered the image when that writer removes it.
        let dir = tempfile::tempdir()?;
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
        };
        let address = parse_lenient(
            &format!("cf://localhost/{}/~root/title", credentials.signer.did()),
            None,
        )?;
        let key = random::<32>()?;
        let store = Replica::open(dir.path(), &credentials, None, key, 65536)?;
        let reader = fs::read_dir(dir.path())?.next().unwrap()?;
        let owner = hex::decode(reader.file_name().to_str().unwrap())?
            .as_slice()
            .try_into()?;
        let mut writer = Database::open(&reader.path().join("outputs.sqlite3"), owner, key, 65536)?;
        let hold = sha256(&serde_json::to_vec(&json!([
            address.to_string(),
            {},
            null,
            null,
            null
        ]))?);
        let public = Label::default();
        let image = json!({"status":"stored","first":true,"position":1,"generation":1,
            "instanceExistence":public, "existence":public, "rows":[], "edits":[]});
        let time = now_ms();
        writer.write(Output {
            hold,
            space: [3; 32],
            generation: 1,
            position: 1,
            user_position: None,
            confirmed: time,
            expires: time + 60000,
            bytes: serde_json::to_vec(&image)?,
        })?;
        let held = store.load(&address, &json!({}), &Read::default())?.unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        for removed in [false, true] {
            let (mut feed, request) = request("follow");
            feed._session.replica = Some(Retention {
                store: store.clone(),
                end: tokio::sync::watch::Sender::new(None),
            });
            let input = json!({"op":"follow","address":address.to_string()});
            // End the connection attempt after the offline read. Wait for
            // serve to buffer its copy before withdrawing the window.
            let (tx, mut ready) = tokio::sync::watch::channel(None);
            drop(tx);
            runtime
                .block_on(serve(&mut ready, Some(&store), &input, &request.output))
                .unwrap_err();
            let Source::Export(export) = &feed.source else {
                panic!("Expected an export")
            };
            assert_eq!(export.input.lock().unwrap().len(), 1);
            let clear = json!({"status":"reconnecting"});
            request.output.try_send(clear.clone())?;
            let (tx, frames) = frames::channel();
            tx.stored(image.clone(), store.clone(), held.lease(), clear)?;
            if removed {
                writer.remove(hold, None)?;
            }
            let expected = if removed { "reconnecting" } else { "stored" };
            assert_eq!(feed.receive().unwrap()["status"], expected);
            assert_eq!(frames.try_recv()?["status"], expected);
        }
        Ok(())
    }

    #[test]
    fn local_queue_never_dispatches_and_cancel_wakes_the_reader() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
        };
        let (data, mut wire) = channel::channel(1);
        let mut session = Session {
            base: PathBuf::new(),
            open: channel::channel(1).0,
            web: channel::channel(1).0,
            data,
            replica: None,
        };
        let observe = json!({"op":"follow-queued"});
        assert!(session.request(observe.clone()).is_err());
        let open = || Replica::open(dir.path(), &credentials, None, [3; 32], 65536);
        session.replica = Some(Retention {
            store: open()?,
            end: tokio::sync::watch::Sender::new(None),
        });
        let feed = session.request(observe.clone())?;
        assert_eq!(feed.receive(), Some(json!({"status":"current","calls":[]})));
        let Source::Queue { input, .. } = &feed.source else {
            unreachable!()
        };
        let input = input.lock().unwrap();
        assert!(matches!(
            input.closed.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        feed.cancel();
        assert_eq!(input.closed.try_recv(), Ok(()));
        drop(input);
        assert!(feed.receive().is_none());
        let stale = session.request(observe)?;
        open()?.erase()?;
        let replacement = open()?;
        assert_eq!(stale.receive(), Some(json!({"status":"withdrawn"})));
        assert!(stale.receive().is_none());
        assert!(replacement.login_present()?);
        assert!(matches!(
            wire.try_recv(),
            Err(channel::error::TryRecvError::Empty)
        ));
        Ok(())
    }

    #[test]
    fn observer_failure_ends_the_session_without_erasing_the_login() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
        };
        let (mut feed, _request) = request("read");
        let reader = Retention {
            store: Replica::open(dir.path(), &credentials, None, [3; 32], 65536)?,
            end: tokio::sync::watch::Sender::new(None),
        };
        feed._session.replica = Some(reader.clone());
        reader.observe(Err("unavailable".into()));
        assert_eq!(*reader.end.borrow(), Some(End::ObserverFailed));
        assert!(feed._session.ensure_open().is_err());
        assert!(reader.store.login_present()?);
        Ok(())
    }

    #[test]
    fn sign_out_discards_a_completed_read_before_the_next_poll() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
        };
        let open = || Replica::open(dir.path(), &credentials, None, [3; 32], 65536);
        let (mut feed, request) = request("read");
        feed._session.replica = Some(Retention {
            store: open()?,
            end: tokio::sync::watch::Sender::new(None),
        });
        request
            .output
            .try_send(json!({"status":"current","rows":[1]}))?;
        drop(request);
        open()?.erase()?;
        let new_login = open()?;
        assert!(feed.receive().is_none());
        assert!(feed._session.ensure_open().is_err());
        assert!(new_login.login_present()?);
        Ok(())
    }

    #[test]
    fn one_shot_reply_survives_completion() {
        let (feed, request) = request("read");
        let current = json!({"status":"current","rows":[1]});
        request.output.try_send(current.clone()).unwrap();
        drop(request);
        assert_eq!(feed.receive(), Some(current));
        assert_eq!(feed.receive(), None);
    }

    #[test]
    fn aborted_follower_discards_a_buffered_observation() {
        let (feed, request) = request("follow");
        request
            .output
            .try_send(json!({"status":"current","rows":[1]}))
            .unwrap();
        let (_sender, lease) = tokio::sync::watch::channel(None);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = request.run(lease, None) => panic!("Subscription should await a lease"),
                _ = async {} => (),
            }
        });
        assert_eq!(feed.receive(), Some(json!({"status":"withdrawn"})));
        assert_eq!(feed.receive(), None);
    }
}
