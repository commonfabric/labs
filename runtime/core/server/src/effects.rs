//! An explicitly enabled local effect capability and its loopback connector.

use std::{
    convert::Infallible,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response, Sse, sse::Event as Frame},
};
use commonfabric_core_kernel::{Atom, IntegrityAtom, Label};
use commonfabric_core_store::effects as db_effects;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::{Notify, mpsc, watch},
};
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

use crate::{App, Failure, Result, cookie};

use commonfabric_core_engine::ScheduledSink;

pub(crate) const TEXT_SINK: &str = "loopback-text/v1";
pub(crate) const TYPED_RECORD_SINK: &str = "loopback-typed-record/v1";
pub(crate) const RECORD_SINK: &str = "loopback-record/v1";
pub(crate) const TOOL_SINK: &str = "loopback-tool/v1";

pub(crate) mod embedding;
mod streams;
pub(crate) mod tools;
pub(crate) use streams::subscribe;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: SocketAddr,
    idempotent: bool,
    #[serde(default)]
    protected_ceiling: bool,
    #[serde(default)]
    pause_scheduled: bool,
    #[serde(default)]
    tool: Option<tools::Binding>,
    #[serde(default)]
    embedding: Option<embedding::Profile>,
}

/// The installed, origin-fixed text effect capability.
pub(crate) struct Fixture {
    endpoint: SocketAddr,
    address: String,
    idempotent: bool,
    ceiling: Label,
    reply: Label,
    pub(crate) protected: Label,
    gate: Arc<tokio::sync::Mutex<()>>,
    active: Mutex<Option<Active>>,
    streams: streams::Streams,
    scheduled: Notify,
    pause_scheduled: bool,
    pub(crate) tool: Option<tools::Binding>,
    pub(crate) embedding: Option<embedding::Profile>,
}

struct Active {
    id: String,
    actor: String,
    cancel: watch::Sender<bool>,
}

impl Fixture {
    pub(crate) fn parse(config: &str) -> std::result::Result<Self, String> {
        let config: Config = serde_json::from_str(config).map_err(|error| error.to_string())?;
        if !config.endpoint.ip().is_loopback() || config.endpoint.port() == 0 {
            return Err("The installed effect fixture requires a bound loopback socket".into());
        }
        let protected = Label {
            confidentiality: vec![vec![Atom::DisplayableToUser("effect-fixture".into())]],
            integrity: vec![],
        };
        let ceiling = if config.protected_ceiling {
            protected.clone()
        } else {
            Label::default()
        };
        if config.tool.as_ref().is_some_and(|tool| !tool.valid()) {
            return Err("Invalid local tool binding".into());
        }
        if config
            .embedding
            .as_ref()
            .is_some_and(|profile| !profile.valid() || !config.idempotent)
        {
            return Err("An embedding fixture needs a valid idempotent profile".into());
        }
        Ok(Self {
            embedding: config.embedding,
            tool: config.tool,
            endpoint: config.endpoint,
            address: config.endpoint.to_string(),
            idempotent: config.idempotent,
            ceiling,
            reply: Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "loopback-effect-fixture".into(),
                }],
            },
            protected,
            gate: Arc::default(),
            active: Mutex::default(),
            streams: streams::Streams::default(),
            scheduled: Notify::new(),
            pause_scheduled: config.pause_scheduled,
        })
    }

    pub(crate) fn wake_scheduled(&self) {
        self.scheduled.notify_one();
    }

    pub(crate) fn sink(&self) -> db_effects::Sink<'_> {
        self.scheduled_sink(ScheduledSink::Loopback)
    }

    pub(crate) fn scheduled_sink(&self, sink: ScheduledSink) -> db_effects::Sink<'_> {
        db_effects::Sink {
            name: match sink {
                ScheduledSink::Loopback => TEXT_SINK,
                ScheduledSink::LoopbackRecord => RECORD_SINK,
                ScheduledSink::LoopbackTypedRecord => TYPED_RECORD_SINK,
                ScheduledSink::LoopbackTool => TOOL_SINK,
                ScheduledSink::LoopbackEmbedding => embedding::SINK,
            },
            endpoint: &self.address,
            ceiling: &self.ceiling,
            reply: &self.reply,
            idempotent: self.idempotent,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Submit {
    event_id: Uuid,
    handler: Handler,
    text: String,
    ttl_seconds: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Handler {
    PublicEcho,
    ProtectedEcho,
}

fn configured(app: &App) -> Result<Arc<Fixture>> {
    app.effects
        .clone()
        .ok_or_else(|| Failure::new(404, "Effect unavailable"))
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) async fn queue(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Submit>,
) -> Result<Json<Value>> {
    let fixture = configured(&app)?;
    if body.ttl_seconds > 300 {
        return Err(Failure::new(400, "Invalid effect expiry"));
    }
    let token = cookie(&headers, &app.cookie_name);
    let id = app
        .with_store(move |store| {
            store.queue_effect(
                token.as_deref(),
                &fixture,
                &body.event_id.to_string(),
                &body.text,
                matches!(body.handler, Handler::ProtectedEcho),
                now() + i64::from(body.ttl_seconds),
            )
        })
        .await?;
    Ok(Json(json!({"id":id})))
}

pub(crate) async fn status(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    configured(&app)?;
    let token = cookie(&headers, &app.cookie_name);
    app.with_store(move |store| store.effect_status(token.as_deref(), &id, now() as u64))
        .await
        .map(Json)
}

pub(crate) async fn cancel(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    cancel_owned(&app, &headers, id, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StopDialog {
    workload: String,
    verb: String,
    id: String,
}

pub(crate) async fn stop_dialog(
    State(app): State<App>,
    headers: HeaderMap,
    Json(request): Json<StopDialog>,
) -> Result<Json<Value>> {
    cancel_owned(
        &app,
        &headers,
        request.id,
        Some((request.workload, request.verb)),
    )
    .await
}

async fn cancel_owned(
    app: &App,
    headers: &HeaderMap,
    id: String,
    dialog: Option<(String, String)>,
) -> Result<Json<Value>> {
    let fixture = configured(app)?;
    let token = cookie(headers, &app.cookie_name);
    let current = id.clone();
    let (actor, cancelled, change) = app
        .with_store(move |store| {
            store.cancel_effect(
                token.as_deref(),
                &current,
                dialog
                    .as_ref()
                    .map(|(workload, verb)| (workload.as_str(), verb.as_str())),
            )
        })
        .await?;
    if cancelled {
        let active = fixture
            .active
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(attempt) = active
            .as_ref()
            .filter(|item| item.actor == actor && item.id == id)
        {
            attempt.cancel.send_replace(true);
        }
    }
    if let Some(change) = change {
        app.changes.publish(change);
    }
    Ok(Json(json!({"cancelled":cancelled})))
}

type FrameSender = mpsc::Sender<std::result::Result<Frame, Infallible>>;

pub(crate) async fn dispatch(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response> {
    let fixture = configured(&app)?;
    let gate = fixture
        .gate
        .clone()
        .try_lock_owned()
        .map_err(|_| Failure::new(409, "Effect dispatcher is busy"))?;
    let token = cookie(&headers, &app.cookie_name);
    let spec = fixture.clone();
    let current = id.clone();
    let reserved_token = token.clone();
    let (actor, outcome) = app
        .with_store(move |store| {
            store.reserve_effect(reserved_token.as_deref(), &spec, &current, now())
        })
        .await?;
    let attempt = match outcome {
        db_effects::Dispatch::Refused => return Err(Failure::new(422, "Effect refused")),
        db_effects::Dispatch::Finish { stream_allowed } => {
            finish_attempt(&app, id).await?;
            let reply = if stream_allowed {
                json!({"finished":true})
            } else {
                json!({"accepted":true})
            };
            return Ok(Json(reply).into_response());
        }
        db_effects::Dispatch::Send(attempt) => attempt,
    };
    let (send, receive) = mpsc::channel(1);
    let publish = attempt.stream_allowed && attempt.sink == TEXT_SINK;
    tokio::spawn(async move {
        let done = execute_attempt(
            &app,
            &fixture,
            id.clone(),
            actor,
            &attempt,
            publish.then_some((&send, token.as_deref())),
        )
        .await;
        drop(gate);
        if publish
            && let Ok(slot) = send.reserve().await
            && streams::authorized_status(&app, token, id).await.is_ok()
        {
            slot.send(Ok(Frame::default()
                .event(if done.is_ok() { "finished" } else { "failed" })
                .data("{}")));
        }
    });
    if publish {
        Ok(Sse::new(ReceiverStream::new(receive)).into_response())
    } else {
        Ok(Json(json!({"accepted":true})).into_response())
    }
}

pub(crate) fn start_scheduled(app: &App) {
    let Some(fixture) = app.effects.clone().filter(|value| !value.pause_scheduled) else {
        return;
    };
    let app = app.clone();
    tokio::spawn(async move {
        run_scheduled(&fixture.scheduled, || {
            let app = &app;
            let fixture = &fixture;
            async move { dispatch_scheduled(app, fixture).await }
        })
        .await;
    });
}

const CONTENTION_DELAY: Duration = Duration::from_millis(250);

async fn run_scheduled<Fut>(wake: &Notify, mut dispatch: impl FnMut() -> Fut)
where
    Fut: Future<Output = Result<bool>>,
{
    loop {
        match dispatch().await {
            // The item has released its dispatch gate. Let ready interactive
            // requests compete for the gate before starting another item.
            Ok(true) => tokio::task::yield_now().await,
            Ok(false) => wake.notified().await,
            Err(error) if error.store_contention => {
                // Always reenter through durable reservation. An outcome
                // already saved is only finalized; an ambiguous prior
                // non-idempotent attempt is never sent again.
                tokio::time::sleep(CONTENTION_DELAY).await;
            }
            Err(error) => {
                eprintln!("Scheduled effect stopped safely: {}", error.message);
                wake.notified().await;
            }
        }
    }
}

async fn dispatch_scheduled(app: &App, fixture: &Arc<Fixture>) -> Result<bool> {
    let _gate = fixture.gate.lock().await;
    let spec = fixture.clone();
    let Some(dispatch) = app
        .with_store(move |store| store.reserve_scheduled(&spec, now()))
        .await?
    else {
        return Ok(false);
    };
    let id = dispatch.id;
    match dispatch.outcome {
        db_effects::Dispatch::Refused => {}
        db_effects::Dispatch::Finish { .. } => {
            finish_attempt(app, id).await?;
        }
        db_effects::Dispatch::Send(attempt) => {
            execute_attempt(app, fixture, id, dispatch.actor, &attempt, None).await?;
        }
    }
    Ok(true)
}

async fn finish_attempt(app: &App, id: String) -> Result<()> {
    if let Some(change) = app
        .with_store(move |store| store.finish_effect(&id))
        .await?
    {
        app.db.publish_durable_change(&change);
        app.changes.publish(change);
    }
    Ok(())
}

async fn execute_attempt(
    app: &App,
    fixture: &Arc<Fixture>,
    id: String,
    actor: String,
    attempt: &db_effects::Attempt,
    send: Option<(&FrameSender, Option<&str>)>,
) -> Result<()> {
    let (cancel, mut cancelled) = watch::channel(false);
    if attempt.stream_allowed && attempt.sink == TEXT_SINK {
        fixture.streams.begin(&id);
    }
    *fixture
        .active
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(Active {
        id: id.clone(),
        actor,
        cancel,
    });
    let done = async {
        let current = id.clone();
        let stopped = app.with_store(move |store| store.effect_cancelled(&current)).await?;
        let mut write_started = false;
        let outcome = if stopped {
            db_effects::Outcome::Cancelled
        } else {
            let observed = tokio::select! {
                _ = cancelled.changed() => db_effects::Outcome::Cancelled,
                result = tokio::time::timeout(Duration::from_secs(5), connect(app, fixture, &id, attempt, send, &mut write_started)) =>
                    result.ok().and_then(std::result::Result::ok).unwrap_or(db_effects::Outcome::Error),
            };
            match observed {
                db_effects::Outcome::Error | db_effects::Outcome::Cancelled
                    if write_started && !fixture.idempotent => db_effects::Outcome::Unknown,
                other => other,
            }
        };
        // Retain the terminal observation across database contention.
        // Retrying its persistence must not open the connector again.
        loop {
            let spec = fixture.clone();
            let current = id.clone();
            let observed = outcome.clone();
            match app.with_store(move |store| store.record_effect(&spec, &current, observed)).await {
                Err(error) if error.store_contention => tokio::time::sleep(CONTENTION_DELAY).await,
                other => break other?,
            }
        }
        finish_attempt(app, id.clone()).await
    }.await;
    fixture
        .active
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    if attempt.stream_allowed && attempt.sink == TEXT_SINK {
        fixture.streams.end(&id);
    }
    if attempt.sink == TYPED_RECORD_SINK {
        fixture.streams.wake();
    }
    done
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    Chunk(String),
    End,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordEnvelope {
    record: RecordReply,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordReply {
    answer: String,
    count: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypedRecordRequest {
    text: String,
    fields: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypedRecordReply {
    record: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnavailableReply {
    unavailable: bool,
}

fn decode_record(frame: &[u8], fields: &serde_json::Map<String, Value>) -> db_effects::Outcome {
    if let Ok(UnavailableReply { unavailable: true }) = serde_json::from_slice(frame) {
        return db_effects::Outcome::Error;
    }
    let Ok(TypedRecordReply { record }) = serde_json::from_slice(frame) else {
        return db_effects::Outcome::InvalidResponse;
    };
    if record.len() != fields.len()
        || !fields.iter().all(|(name, kind)| {
            let Some(value) = record.get(name) else {
                return false;
            };
            match kind.as_str() {
                Some("string") => value.as_str().is_some_and(|text| text.len() <= 8192),
                Some("number") => value.is_number(),
                Some("boolean") => value.is_boolean(),
                _ => false,
            }
        })
    {
        return db_effects::Outcome::InvalidResponse;
    }
    db_effects::Outcome::Record(record)
}

async fn connect(
    app: &App,
    fixture: &Fixture,
    id: &str,
    attempt: &db_effects::Attempt,
    send: Option<(&FrameSender, Option<&str>)>,
    write_started: &mut bool,
) -> std::result::Result<db_effects::Outcome, Box<dyn std::error::Error + Send + Sync>> {
    let typed = (attempt.sink == TYPED_RECORD_SINK)
        .then(|| serde_json::from_str::<TypedRecordRequest>(&attempt.payload))
        .transpose()?;
    let record = attempt.sink == RECORD_SINK;
    let tool = attempt.sink == TOOL_SINK;
    let mut request = json!({"key":attempt.key(),"text":attempt.payload});
    let embedding = if attempt.sink == embedding::SINK {
        let (wire, profile) = embedding::wire(attempt.key(), &attempt.payload)?;
        request = wire;
        Some(profile)
    } else {
        None
    };
    let fields = if let Some(typed) = &typed {
        let fields = commonfabric_core_engine::response_fields(&typed.fields)
            .ok_or("Invalid stored response contract")?;
        request["text"] = json!(typed.text);
        request["response"] = json!("typed-record");
        request["fields"] = json!(fields);
        Some(fields)
    } else {
        None
    };
    let mut socket = TcpStream::connect(fixture.endpoint).await?;
    if record {
        request["response"] = json!("record");
    }
    if tool {
        let binding = fixture.tool.as_ref().ok_or("Tool binding unavailable")?;
        request["response"] = json!("tool");
        request["handle"] = json!(&binding.handle);
    }
    let mut request = serde_json::to_vec(&request)?;
    request.push(b'\n');
    *write_started = true;
    socket.write_all(&request).await?;
    if record || fields.is_some() || tool || embedding.is_some() {
        const MAX_FRAME: usize = 32 * 1024;
        let mut frame = Vec::new();
        let mut decoder = BufReader::new(socket.take(MAX_FRAME as u64 + 1));
        decoder.read_until(b'\n', &mut frame).await?;
        if frame.len() > MAX_FRAME {
            return Ok(db_effects::Outcome::InvalidResponse);
        }
        if frame.last() != Some(&b'\n') {
            return Ok(db_effects::Outcome::Error);
        }
        if let Some(profile) = embedding.as_ref() {
            return Ok(
                embedding::decode(&frame, profile).unwrap_or(db_effects::Outcome::InvalidResponse)
            );
        }
        if let Some(fields) = fields {
            return Ok(decode_record(&frame, fields));
        }
        if tool {
            return Ok(tools::decode(&frame).unwrap_or(db_effects::Outcome::InvalidResponse));
        }
        let result = if let Ok(RecordEnvelope {
            record: RecordReply { answer, count },
        }) = serde_json::from_slice::<RecordEnvelope>(&frame)
            && answer.len() <= 8 * 1024
        {
            db_effects::Outcome::Record(serde_json::Map::from_iter([
                ("answer".into(), json!(answer)),
                ("count".into(), json!(count)),
            ]))
        } else {
            db_effects::Outcome::InvalidResponse
        };
        return Ok(result);
    }
    let mut decoder = BufReader::new(socket.take(128 * 1024)).lines();
    let mut text = String::new();
    while let Some(frame) = decoder.next_line().await? {
        match serde_json::from_str::<Part>(&frame)? {
            Part::Chunk(chunk) => {
                if text.len().saturating_add(chunk.len()) > 32 * 1024 {
                    return Ok(db_effects::Outcome::Error);
                }
                if chunk.is_empty() {
                    continue;
                }
                text.push_str(&chunk);
                if attempt.stream_allowed {
                    fixture.streams.push(id, &chunk);
                }
                if attempt.stream_allowed
                    && let Some((send, token)) = send
                    && let Ok(slot) = send.reserve().await
                    && streams::authorized_status(app, token.map(str::to_owned), id.into())
                        .await
                        .is_ok()
                {
                    slot.send(Ok(Frame::default()
                        .event("chunk")
                        .data(serde_json::to_string(&chunk)?)));
                }
            }
            Part::End => return Ok(db_effects::Outcome::Text(text)),
        }
    }
    Ok(db_effects::Outcome::Error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scheduled_contention_retries_but_terminal_failure_waits_for_signal() {
        let wake = Arc::new(Notify::new());
        let (seen, mut calls) = mpsc::unbounded_channel();
        let watcher = wake.clone();
        let task = tokio::spawn(async move {
            let mut count = 0;
            run_scheduled(&watcher, || {
                count += 1;
                seen.send(count).unwrap();
                let result = match count {
                    1 => Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        None,
                    )
                    .into()),
                    2 => Err(Failure::new(409, "Effect request conflicts")),
                    _ => Ok(false),
                };
                std::future::ready(result)
            })
            .await;
        });
        assert_eq!(calls.recv().await, Some(1));
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), calls.recv())
                .await
                .unwrap(),
            Some(2),
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(300), calls.recv())
                .await
                .is_err()
        );
        wake.notify_one();
        assert_eq!(calls.recv().await, Some(3));
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
    }
}
